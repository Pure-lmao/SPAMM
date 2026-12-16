//! Signed-quote RFQ fill for a parlay (one MM).
//!
//! Accounts: **11** fixed + **7** MM.
//!
//! **Fixed (11)**
//! 0. `feepayer` (writable signer)
//! 1. `frontend` (readonly; any account)
//! 2. `user` (readonly signer)
//! 3. `user_ata` (writable)
//! 4. `bet_pda` (writable)
//! 5. `config_pda` (readonly)
//! 6. `mint` (readonly)
//! 7. `token_program` (readonly)
//! 8. `rent_sysvar` (readonly)
//! 9. `system_program` (readonly)
//! 10. `clock_sysvar` (readonly)
//!
//! **MM (7)**
//! 0. `mm_program` (readonly)
//! 1. `mm_config_pda` (writable)
//! 2. `mm_encumbrance_pda` (writable)
//! 3. `mm_liability_token_account` (writable)
//! 4. `mm_token_account` (writable)
//! 5. `mm_info_pda` (writable)
//! 6. `mm_netting_pda` (writable) — Mode 0 same-game SGP netting PDA, or system program placeholder
//!
//! Data: [`FillRfqParlayView`] + ed25519 signature.

use pinocchio::{
   AccountView, Address, ProgramResult, address::address_eq, cpi::{Seed, Signer, invoke_signed},
   error::ProgramError, hint::unlikely,
   instruction::{InstructionAccount, InstructionView},
};
use pinocchio_log::log;

use crate::{
   constants::RFQ_NETWORK_DOMAIN,
   errors::SpammError,
   helpers::{
      calc_potential_payout, calc_potential_profit, clock_unix_timestamp_u32, ensure_pda_unused,
      fill_helpers::{
         commit_parlay_mode0_netting, compute_liability_shortfall, create_parlay_bet_account,
         prepare_parlay_mode0_netting, require_exact_token_increase,
      },
      freebet_helpers::{
         odds_in_freebet_range, require_freebet_mm_allowed, require_freebet_operator_allowed,
         transfer_stake, verify_freebet_for_fill,
      },
      get_encumbrance, get_live_rollback_bucket_secs, get_portfolio_mode,
      get_token_account_balance, min_amount_for_decimals, require_positive_reserved_profit,
      verify_clock_sysvar, verify_config_pda, verify_mint, verify_mm_config_pda,
      verify_mm_encumbrance_pda, verify_mm_info_pda, verify_mm_program_executable,
      verify_rent_sysvar, frontend_cpi_account, verify_signer, verify_system_program,
      verify_token_account, verify_token_program,
   },
   instructions::fill::fill_bet::FillBetStake,
   rfq_verify::verify_rfq_ed25519_signature_parts,
   state::{
      ConfigPdaData, FILL_PARLAY_RFQ_IX_DISCRIMINATOR, FillRfqIxData, FillRfqParlayView,
      MM_INFO_SEED, MmAccountConfig, MmEncumbrancePdaData, PORTFOLIO_MODE_STREAMING, PromoType,
      RFQ_PARLAY_MESSAGE_HEADER_LEN, RFQ_PARLAY_MESSAGE_KIND, RfqParlayMessageHeader,
      account_mm_info::consume_rfq_maker_salt,
      account_portfolio::record_mode1_fill_parlay_with,
      parlay_leg_rollback_deadline, validate_amount_over_min,
   },
};

pub const FILL_RFQ_PARLAY_IX_DISCRIMINATOR: u8 = 13;

#[inline(never)]
fn verify_rfq_parlay_ed25519(
   user: &Address,
   mm_program: &Address,
   mm_config_pda: &AccountView,
   parsed_ix: &FillRfqParlayView,
   signature: &[u8; 64],
) -> Result<(), ProgramError> {
   let rfq_signer = MmAccountConfig::read_rfq_signer(mm_config_pda.try_borrow()?.as_ref())?;
   let mut header = [0u8; RFQ_PARLAY_MESSAGE_HEADER_LEN];
   RfqParlayMessageHeader {
      network_domain: RFQ_NETWORK_DOMAIN,
      kind: RFQ_PARLAY_MESSAGE_KIND,
      user: *user,
      bet_id: parsed_ix.bet_id,
      max_stake: parsed_ix.max_stake,
      odds_scaled: parsed_ix.odds_scaled,
      offer_expiry: parsed_ix.offer_expiry,
      maker_salt: parsed_ix.maker_salt,
      mm_program_id: *mm_program,
      num_legs: parsed_ix.num_legs,
   }
   .write_header(&mut header)?;
   verify_rfq_ed25519_signature_parts(&rfq_signer, signature, &[&header, parsed_ix.leg_bytes])
}

#[inline(never)]
pub fn process(accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
   let [
      feepayer,
      frontend,
      user,
      user_ata,
      bet_pda,
      config_pda,
      mint,
      token_program,
      rent_sysvar,
      system_program,
      clock_sysvar,
      mm_accounts @ ..,
   ] = accounts else {
      log!("fill_rfq_parlay: accounts mismatch");
      return Err(ProgramError::NotEnoughAccountKeys);
   };
   decode_and_run_fill_rfq_parlay(
      feepayer,
      frontend,
      user,
      bet_pda,
      config_pda,
      mint,
      token_program,
      rent_sysvar,
      system_program,
      clock_sysvar,
      mm_accounts,
      data,
      FillBetStake {
         token_account: user_ata,
         authority: user,
         issuer_sign: None,
         promo_type: PromoType::None,
         promo_account: Address::default(),
         freebet: None,
      },
   )
}

/// Owns the fat RFQ-parlay ix on this frame only. Callers that also hold
/// `FreebetAccountData` must not inline this (and must not decode the ix themselves).
#[inline(never)]
pub(crate) fn decode_and_run_fill_rfq_parlay(
   feepayer: &AccountView,
   frontend: &AccountView,
   user: &AccountView,
   bet_pda: &mut AccountView,
   config_pda: &AccountView,
   mint: &AccountView,
   token_program: &AccountView,
   rent_sysvar: &AccountView,
   system_program: &AccountView,
   clock_sysvar: &AccountView,
   mm_accounts: &mut [AccountView],
   data: &[u8],
   stake: FillBetStake<'_>,
) -> ProgramResult {
   let (parsed_ix, signature) = FillRfqParlayView::decode(data)?;
   run_fill_rfq_parlay(
      feepayer,
      frontend,
      user,
      bet_pda,
      config_pda,
      mint,
      token_program,
      rent_sysvar,
      system_program,
      clock_sysvar,
      mm_accounts,
      &parsed_ix,
      signature,
      stake,
   )
}

#[inline(never)]
pub(crate) fn run_fill_rfq_parlay(
   feepayer: &AccountView,
   frontend: &AccountView,
   user: &AccountView,
   bet_pda: &mut AccountView,
   config_pda: &AccountView,
   mint: &AccountView,
   token_program: &AccountView,
   rent_sysvar: &AccountView,
   system_program: &AccountView,
   clock_sysvar: &AccountView,
   mm_accounts: &mut [AccountView],
   parsed_ix: &FillRfqParlayView,
   signature: [u8; 64],
   stake: FillBetStake<'_>,
) -> ProgramResult {
   let [
      mm_program_account,
      mm_config_pda,
      mm_encumbrance_pda,
      mm_liability_token_account,
      mm_token_account,
      mm_info_pda,
      mm_netting_pda,
   ] = mm_accounts else {
      log!("fill_rfq_parlay: accounts mismatch");
      return Err(ProgramError::NotEnoughAccountKeys);
   };

   verify_signer(&feepayer)?;
   verify_signer(&user)?;
   verify_token_program(token_program)?;
   verify_rent_sysvar(rent_sysvar)?;
   verify_system_program(system_program)?;
   let frontend_cpi = frontend_cpi_account(frontend, system_program);
   verify_clock_sysvar(clock_sysvar)?;
   verify_token_account(true, stake.token_account, stake.authority, mint, token_program, stake.issuer_sign.is_some())?;
   verify_config_pda(config_pda, true)?;
   ensure_pda_unused(bet_pda, "fill_rfq_parlay")?;

   let bet_id = parsed_ix.bet_id;
   let amount = parsed_ix.amount;
   let odds_scaled = parsed_ix.odds_scaled;
   let num_legs_u8 = parsed_ix.num_legs;
   let num_legs = num_legs_u8 as usize;
   if unlikely(num_legs == 0) {
      return Err(ProgramError::InvalidInstructionData);
   }
   let first_leg = parsed_ix.leg(0)?;
   let bet_mint = first_leg.market_id.mint;
   let mut any_live = !first_leg.market_id.is_pregame;
   for i in 1..num_legs {
      let leg_i = parsed_ix.leg(i)?;
      if unlikely(!address_eq(&leg_i.market_id.mint, &bet_mint)) {
         log!("fill_rfq_parlay: leg mints differ");
         return Err(ProgramError::InvalidInstructionData);
      }
      if !leg_i.market_id.is_pregame {
         any_live = true;
      }
   }
   let decimals = verify_mint(mint, &bet_mint)?;
   let min_stake = min_amount_for_decimals(decimals);
   validate_amount_over_min(amount, min_stake, "fill_rfq_parlay")?;

   let now = clock_unix_timestamp_u32(clock_sysvar)?;
   if unlikely(now > parsed_ix.offer_expiry) {
      log!("fill_rfq_parlay: quote expired");
      return Err(SpammError::QuoteExpired.into());
   }
   let rollback_deadline = if any_live {
      let bucket_secs = get_live_rollback_bucket_secs(config_pda)?;
      ConfigPdaData::compute_rollback_deadline(now, bucket_secs)
   } else {
      0
   };

   if let Some(fb) = stake.freebet {
      verify_freebet_for_fill(fb, user.address(), &bet_mint, amount, num_legs_u8, now)?;
      require_freebet_mm_allowed(fb, mm_program_account.address())?;
      for i in 0..num_legs {
         require_freebet_operator_allowed(fb, &parsed_ix.leg(i)?.market_id.operator)?;
      }
      if !odds_in_freebet_range(odds_scaled, fb) {
         return Err(SpammError::FreebetOddsOutOfRange.into());
      }
   }

   verify_mm_program_executable(mm_program_account)?;
   if unlikely(!verify_mm_config_pda(mm_config_pda, mm_program_account)) {
      log!("fill_rfq_parlay: invalid mm config pda");
      return Err(SpammError::MmNotRegistered.into());
   }
   let mm_info_bump = verify_mm_info_pda(mm_info_pda, mm_program_account, true)?;

   verify_rfq_parlay_ed25519(
      user.address(),
      mm_program_account.address(),
      mm_config_pda,
      parsed_ix,
      &signature,
   )?;
   consume_rfq_maker_salt(
      mm_info_pda,
      now,
      parsed_ix.offer_expiry,
      parsed_ix.maker_salt,
   )?;

   if unlikely(!verify_token_account(false, mm_token_account, mm_config_pda, mint, token_program, true)?) {
      log!("fill_rfq_parlay: invalid mm token account");
      return Err(ProgramError::InvalidAccountData);
   }
   if verify_mm_encumbrance_pda(mm_encumbrance_pda, mm_program_account, mint.address()).is_none() {
      log!("fill_rfq_parlay: invalid encumbrance pda");
      return Err(ProgramError::InvalidAccountData);
   }
   if unlikely(!verify_token_account(
      false,
      mm_liability_token_account,
      mm_encumbrance_pda,
      mint,
      token_program,
      true,
   )?) {
      log!("fill_rfq_parlay: invalid mm liability token account");
      return Err(ProgramError::InvalidAccountData);
   }

   let Ok(mm_liability_account_balance_before) = get_token_account_balance(mm_liability_token_account) else {
      log!("fill_rfq_parlay: failed to read liability balance");
      return Err(ProgramError::InvalidAccountData);
   };
   let Ok(outstanding_liability) = get_encumbrance(mm_encumbrance_pda) else {
      log!("fill_rfq_parlay: failed to read encumbrance");
      return Err(ProgramError::InvalidAccountData);
   };

   let Ok(gross_margin) = calc_potential_profit(amount, odds_scaled) else {
      log!("fill_rfq_parlay: failed to calc potential profit");
      return Err(ProgramError::InvalidInstructionData);
   };
   require_positive_reserved_profit(amount, gross_margin)?;

   let (netting_mode_flags, netted_grid_profit) = cpi_fill_rfq_parlay_apply(
      feepayer,
      frontend_cpi,
      user,
      mint,
      token_program,
      rent_sysvar,
      mm_program_account,
      mm_config_pda,
      mm_encumbrance_pda,
      mm_liability_token_account,
      mm_token_account,
      mm_info_pda,
      mm_netting_pda,
      mm_info_bump,
      mm_liability_account_balance_before,
      outstanding_liability,
      amount,
      gross_margin,
      num_legs,
      rollback_deadline,
      &stake,
      parsed_ix,
   )?;

   let filled_payout = calc_potential_payout(amount, odds_scaled)?;
   create_parlay_bet_from_rfq_legs(
      feepayer,
      frontend,
      user,
      stake,
      bet_pda,
      rent_sysvar,
      bet_id,
      amount,
      filled_payout,
      now,
      rollback_deadline,
      num_legs,
      netting_mode_flags,
      netted_grid_profit,
      parsed_ix,
      mm_program_account.address(),
   )
}

#[inline(never)]
fn cpi_fill_rfq_parlay_apply(
   feepayer: &AccountView,
   frontend: &AccountView,
   user: &AccountView,
   mint: &AccountView,
   token_program: &AccountView,
   rent_sysvar: &AccountView,
   mm_program_account: &AccountView,
   mm_config_pda: &AccountView,
   mm_encumbrance_pda: &mut AccountView,
   mm_liability_token_account: &AccountView,
   mm_token_account: &AccountView,
   mm_info_pda: &AccountView,
   mm_netting_pda: &mut AccountView,
   mm_info_bump: u8,
   mm_liability_account_balance_before: u64,
   outstanding_liability: u64,
   amount: u64,
   gross_margin: u64,
   num_legs: usize,
   rollback_deadline: u32,
   stake: &FillBetStake<'_>,
   parsed_ix: &FillRfqParlayView,
) -> Result<(u8, u64), ProgramError> {
   let netting_plan = prepare_parlay_mode0_netting(
      mm_encumbrance_pda,
      mm_netting_pda,
      mm_program_account,
      amount,
      gross_margin,
      num_legs,
      |i| {
         let leg = parsed_ix.leg(i)?;
         Ok((leg.market_id, leg.side, leg.odds_scaled))
      },
   )?;

   let effective_liab_bal = mm_liability_account_balance_before
      .checked_add(amount)
      .ok_or(ProgramError::ArithmeticOverflow)?;
   let (amount_to_send, new_outstanding_liability) = compute_liability_shortfall(
      effective_liab_bal,
      outstanding_liability,
      netting_plan.encumbrance_delta,
   )?;

   let fill_ix_data = FillRfqIxData {
      instruction_discriminator: FILL_PARLAY_RFQ_IX_DISCRIMINATOR,
      amount_to_send,
   };
   let mut fill_ix_buf = [0u8; FillRfqIxData::WIRE_LEN];
   fill_ix_data.write_wire(&mut fill_ix_buf)?;

   let fill_rfq_ix_account_metas = [
      InstructionAccount::new(user.address(), false, false),
      InstructionAccount::new(frontend.address(), false, false),
      InstructionAccount::new(mm_info_pda.address(), false, true),
      InstructionAccount::new(mm_config_pda.address(), true, false),
      InstructionAccount::new(mm_token_account.address(), true, false),
      InstructionAccount::new(mm_liability_token_account.address(), true, false),
      InstructionAccount::new(mint.address(), false, false),
      InstructionAccount::new(token_program.address(), false, false),
   ];
   let fill_rfq_invoke_accounts = [
      user.as_ref(),
      frontend.as_ref(),
      mm_info_pda.as_ref(),
      mm_config_pda.as_ref(),
      mm_token_account.as_ref(),
      mm_liability_token_account.as_ref(),
      mint.as_ref(),
      token_program.as_ref(),
   ];
   let mm_info_bump_seed = [mm_info_bump];
   let seeds = [
      Seed::from(MM_INFO_SEED),
      Seed::from(mm_program_account.address().as_ref()),
      Seed::from(&mm_info_bump_seed),
   ];
   invoke_signed(
      &InstructionView {
         program_id: mm_program_account.address(),
         accounts: &fill_rfq_ix_account_metas,
         data: &fill_ix_buf,
      },
      &fill_rfq_invoke_accounts,
      &[Signer::from(&seeds)],
   )?;

   require_exact_token_increase(
      mm_liability_token_account,
      mm_liability_account_balance_before,
      amount_to_send,
   )?;

   transfer_stake(
      stake.token_account,
      mm_liability_token_account,
      stake.authority,
      amount,
      stake.issuer_sign,
   )?;

   commit_parlay_mode0_netting(mm_netting_pda, &netting_plan, feepayer, rent_sysvar)?;

   if get_portfolio_mode(mm_encumbrance_pda)? == PORTFOLIO_MODE_STREAMING {
      record_mode1_fill_parlay_with(
         mm_encumbrance_pda,
         new_outstanding_liability,
         amount,
         gross_margin,
         num_legs,
         |i| {
            let leg = parsed_ix.leg(i)?;
            let leg_deadline = parlay_leg_rollback_deadline(
               leg.market_id.is_pregame,
               rollback_deadline,
               0,
               i,
            );
            Ok((leg.market_id, leg.side, leg_deadline, leg.odds_scaled))
         },
      )?;
   } else {
      let mut enc_data = mm_encumbrance_pda.try_borrow_mut()?;
      MmEncumbrancePdaData::write_encumbrance(enc_data.as_mut(), new_outstanding_liability)?;
   }

   Ok((netting_plan.netting_mode_flags, netting_plan.netted_grid_profit))
}

#[inline(never)]
fn create_parlay_bet_from_rfq_legs(
   feepayer: &AccountView,
   frontend: &AccountView,
   user: &AccountView,
   stake: FillBetStake<'_>,
   bet_pda: &mut AccountView,
   rent_sysvar: &AccountView,
   bet_id: u64,
   amount: u64,
   filled_payout: u64,
   now: u32,
   rollback_deadline: u32,
   num_legs: usize,
   netting_mode_flags: u8,
   netted_grid_profit: u64,
   parsed_ix: &FillRfqParlayView,
   mm_program: &Address,
) -> ProgramResult {
   create_parlay_bet_account(
      feepayer,
      frontend,
      user,
      bet_pda,
      rent_sysvar,
      bet_id,
      amount,
      filled_payout,
      now,
      rollback_deadline,
      stake.promo_type,
      &stake.promo_account,
      num_legs,
      netting_mode_flags,
      netted_grid_profit,
      |i| Ok(parsed_ix.leg(i)?.with_pending()),
      mm_program,
      "fill_rfq_parlay",
   )
}

