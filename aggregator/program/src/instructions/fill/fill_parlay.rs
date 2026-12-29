//! Single MM: CPI `get_quote_parlay`, require odds = `min_odds_scaled`, CPI `fill_parlay_quote`, then create parlay bet PDA.
//!
//! Accounts: **12** fixed, then **7 + 2 × L** for one MM (`L` = `num_legs`).
//!
//! **Fixed (12)**
//! 0. `feepayer` (writable signer)
//! 1. `frontend` (readonly; any account)
//! 2. `user` (readonly signer)
//! 3. `user_ata` (writable)
//! 4. `bet_pda` (writable)
//! 5. `config_pda` (readonly)
//! 6. `aggregator_program` (readonly) — self-CPI target for Mode 1 `emit_mode1_log`
//! 7. `mint` (readonly)
//! 8. `token_program` (readonly)
//! 9. `rent_sysvar` (readonly)
//! 10. `system_program` (readonly)
//! 11. `clock_sysvar` (readonly)
//!
//! **MM (7 + 2 × L)**
//! 0. `mm_program` (readonly)
//! 1. `mm_config_pda` (writable)
//! 2. `mm_encumbrance_pda` (writable)
//! 3. `mm_liability_token_account` (writable)
//! 4. `mm_token_account` (writable)
//! 5. `mm_info_pda` (readonly) — checked `!blacklisted` and signs fill CPI
//! 6. `mm_netting_pda` (writable) — Mode 0 same-game SGP netting PDA, or system program placeholder
//! 7+2*i. `mm_market_data_pda` (readonly),
//!    `mm_event_state_pda` (readonly) per leg *i*
//!
//! Data (after router discriminator): header (`bet_id`, `amount`, `min_odds_scaled`, `num_legs`)
//! + [`ParlayLegSel`] × `num_legs` only (no padding; max [`MAX_PARLAY_LEGS`]).

use pinocchio::{
   AccountView, Address, ProgramResult, address::address_eq, cpi::{Seed, Signer, invoke_signed},
   error::ProgramError, hint::unlikely, instruction::{InstructionAccount, InstructionView},
};
#[cfg(feature = "log")]
use pinocchio_log::log;

use crate::{
   constants::{MAX_PARLAY_LEGS, ODDS_SCALE},
   errors::SpammError,
   helpers::{
      calc_potential_payout, calc_potential_profit, clock_unix_timestamp_u64, ensure_pda_unused,
      fill_helpers::{
         compute_liability_shortfall, create_parlay_bet_account,
         invoke_mm_get_quote_parlay, parse_parlay_quote_return_for_mm,
         prepare_parlay_mode0_netting, require_exact_token_increase,
      },
      freebet_helpers::{
         odds_in_freebet_range, require_freebet_mm_allowed, require_freebet_operator_allowed,
         transfer_stake, verify_freebet_for_fill,
      },
      get_encumbrance, get_encumbrance_mode0, get_encumbrance_mode1, get_live_rollback_bucket_secs,
      get_token_account_balance, min_amount_for_decimals,
      parlay_helpers::{product_scaled_odds, validate_parlay_same_event_odds_at},
      require_positive_reserved_profit, verify_clock_sysvar, verify_config_pda, verify_mint,
      verify_mm_config_pda, verify_mm_encumbrance_pda, verify_mm_info_pda,
      verify_mm_program_executable, verify_rent_sysvar, verify_self_program,
      frontend_cpi_account, verify_signer, verify_system_program, verify_token_account,
      verify_token_program, verify_vault_liability_ata, verify_vault_mm_token_account,
   },
   instructions::fill::fill_bet::FillBetStake,
   state::{
      ConfigPdaData, FILL_QUOTE_PARLAY_IX_DISCRIMINATOR, FillParlayQuoteIxData, FillParlayView,
      MM_INFO_SEED, MmEncumbrancePdaData, ParlayLegSel, PromoType,
      account_bet::NETTING_ROUTE_MODE1_STREAMING,
      account_portfolio::record_mode1_fill_parlay_with,
      mm_parlay_quote::decode_packed_leg, parlay_leg_rollback_deadline, validate_amount_over_min,
   },
};

pub const FILL_PARLAY_IX_DISCRIMINATOR: u8 = 11;

/// CPI `get_quote_parlay` via [`invoke_mm_get_quote_parlay`].
#[inline(never)]
fn invoke_get_quote_parlay(
   num_legs: usize,
   amount: u64,
   min_odds_scaled: u32,
   is_negated: bool,
   leg_bytes: &[u8],
   user: &AccountView,
   frontend: &AccountView,
   clock_sysvar: &AccountView,
   mm_program_account: &AccountView,
   mm_config_pda: &AccountView,
   leg_accounts: &[AccountView],
) -> Result<(), ProgramError> {
   if !invoke_mm_get_quote_parlay(
      num_legs,
      amount,
      min_odds_scaled,
      is_negated,
      leg_bytes,
      user,
      frontend,
      clock_sysvar,
      mm_program_account,
      mm_config_pda,
      leg_accounts,
   ) {
      #[cfg(feature = "log")]
      log!("fill_parlay: failed to invoke get quote parlay ix");
      return Err(ProgramError::InvalidInstructionData);
   }
   Ok(())
}

/// Quote CPI + return parse. Large ix/metas live only in [`invoke_get_quote_parlay`].
#[inline(never)]
fn cpi_get_quote_parlay(
   num_legs: usize,
   amount: u64,
   min_odds_scaled: u32,
   is_negated: bool,
   leg_bytes: &[u8],
   user: &AccountView,
   frontend: &AccountView,
   clock_sysvar: &AccountView,
   mint: &AccountView,
   token_program: &AccountView,
   mm_program_account: &AccountView,
   mm_config_pda: &AccountView,
   mm_encumbrance_pda: &AccountView,
   mm_liability_token_account: &AccountView,
   mm_token_account: &AccountView,
   leg_accounts: &mut [AccountView],
   leg_odds_out: &mut [u32],
) -> Result<(u64, u32), ProgramError> {
   if !verify_mm_config_pda(mm_config_pda, mm_program_account) {
      #[cfg(feature = "log")]
      log!("fill_parlay: invalid mm config pda");
      return Err(SpammError::MmNotRegistered.into());
   }

   let Some(_encumbrance_pda_bump) = verify_mm_encumbrance_pda(
      mm_encumbrance_pda,
      mm_program_account,
      mint.address(),
   ) else {
      #[cfg(feature = "log")]
      log!("fill_parlay: invalid encumbrance pda");
      return Err(ProgramError::InvalidInstructionData);
   };

   if !verify_vault_mm_token_account(
      false,
      mm_token_account,
      mm_config_pda,
      mm_encumbrance_pda,
      mint,
      token_program,
   )? {
      #[cfg(feature = "log")]
      log!("fill_parlay: invalid mm token account");
      return Err(ProgramError::InvalidInstructionData);
   }

   if !verify_vault_liability_ata(
      false,
      mm_liability_token_account,
      mm_encumbrance_pda,
      mint,
      token_program,
   )? {
      #[cfg(feature = "log")]
      log!("fill_parlay: invalid mm liability token account");
      return Err(ProgramError::InvalidInstructionData);
   }

   invoke_get_quote_parlay(
      num_legs,
      amount,
      min_odds_scaled,
      is_negated,
      leg_bytes,
      user,
      frontend,
      clock_sysvar,
      mm_program_account,
      mm_config_pda,
      leg_accounts,
   )?;

   if unlikely(leg_odds_out.len() < num_legs) {
      return Err(ProgramError::InvalidInstructionData);
   }
   let Some((max_amount, odds_scaled, num_ret)) =
      parse_parlay_quote_return_for_mm(mm_program_account, leg_odds_out).filter(|(m, _, _)| *m > 0)
   else {
      #[cfg(feature = "log")]
      log!("fill_parlay: empty quote from mm");
      return Err(ProgramError::InvalidInstructionData);
   };

   if unlikely(num_ret as usize != num_legs) {
      #[cfg(feature = "log")]
      log!("fill_parlay: mm returned num_legs mismatch");
      return Err(ProgramError::InvalidInstructionData);
   }
   if is_negated {
      for i in 0..num_legs {
         if unlikely(leg_odds_out[i] != 0) {
            #[cfg(feature = "log")]
            log!("fill_parlay: negated parlay leg odds must be 0");
            return Err(SpammError::ParlayOddsMismatch.into());
         }
      }
   } else {
      for i in 0..num_legs {
         if unlikely(leg_odds_out[i] > 0 && leg_odds_out[i] < ODDS_SCALE as u32) {
            #[cfg(feature = "log")]
            log!("fill_parlay: non-zero parlay leg odds must be >= ODDS_SCALE");
            return Err(ProgramError::InvalidInstructionData);
         }
      }
      let product = product_scaled_odds(&leg_odds_out[..num_legs])?;
      if unlikely(product != odds_scaled) {
         #[cfg(feature = "log")]
         log!("fill_parlay: parlay odds product mismatch");
         return Err(SpammError::ParlayOddsMismatch.into());
      }
      validate_parlay_same_event_odds_at(num_legs, |i| {
         let sel: ParlayLegSel = decode_packed_leg(leg_bytes, i)?;
         Ok(sel.with_odds(leg_odds_out[i]))
      })?;
   }

   #[cfg(feature = "log")]
   log!("fill_parlay: max_amount: {}, odds_scaled: {}", max_amount, odds_scaled);

   if odds_scaled < min_odds_scaled {
      #[cfg(feature = "log")]
      log!("fill_parlay: quoted odds below min_odds_scaled");
      return Err(SpammError::SlippageExceeded.into());
   }

   Ok((max_amount, odds_scaled))
}

/// CPI `fill_parlay_quote`, refund check, Mode 0 SGP netting + encumbrance write.
#[inline(never)]
fn cpi_fill_parlay_quote_apply(
   max_amount: u64,
   amount: u64,
   min_stake: u64,
   odds_scaled: u32,
   is_negated: bool,
   num_legs: usize,
   leg_bytes: &[u8],
   leg_odds: &[u32],
   feepayer: &AccountView,
   user: &AccountView,
   config_pda: &AccountView,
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
   rollback_deadline: u64,
   stake: &FillBetStake<'_>,
) -> Result<(u64, u64, u8, u64, u64), ProgramError> {
   let amount_to_fill = if max_amount > amount { amount } else { max_amount };
   if unlikely(amount_to_fill < min_stake) {
      #[cfg(feature = "log")]
      log!("fill_parlay: amount_to_fill below mint minimum");
      return Err(ProgramError::InvalidInstructionData);
   }

   let Ok(mm_liability_account_balance_before) = get_token_account_balance(mm_liability_token_account) else {
      #[cfg(feature = "log")]
      log!("fill_parlay: failed to get mm liability account balance before");
      return Err(ProgramError::InvalidAccountData);
   };

   let Ok(outstanding_liability) = get_encumbrance(mm_encumbrance_pda) else {
      return Err(ProgramError::InvalidAccountData);
   };

   let Ok(gross_margin) = calc_potential_profit(amount_to_fill, odds_scaled) else {
      return Err(ProgramError::InvalidInstructionData);
   };
   require_positive_reserved_profit(amount_to_fill, gross_margin)?;

   let netting_plan = prepare_parlay_mode0_netting(
      mm_encumbrance_pda,
      mm_netting_pda,
      mm_program_account,
      feepayer,
      rent_sysvar,
      amount_to_fill,
      gross_margin,
      is_negated,
      num_legs,
      |i| {
         let sel: ParlayLegSel = decode_packed_leg(leg_bytes, i)?;
         Ok((sel.market_id, sel.side, leg_odds[i], sel.event_state_sequence))
      },
   )?;

   let effective_liab_bal = mm_liability_account_balance_before
      .checked_add(amount_to_fill)
      .ok_or(ProgramError::ArithmeticOverflow)?;
   let (amount_to_send, _new_outstanding_liability) = compute_liability_shortfall(
      effective_liab_bal,
      outstanding_liability,
      netting_plan.encumbrance_delta,
   )?;

   let fill_ix_data = FillParlayQuoteIxData {
      instruction_discriminator: FILL_QUOTE_PARLAY_IX_DISCRIMINATOR,
      amount_to_fill,
      odds_scaled,
      amount_to_send,
   };
   let mut fill_ix_buf = [0u8; FillParlayQuoteIxData::WIRE_LEN];
   let Ok(()) = fill_ix_data.write_wire(&mut fill_ix_buf) else {
      return Err(ProgramError::InvalidInstructionData);
   };

   let fill_parlay_quote_ix_account_metas = [
      InstructionAccount::new(user.address(), false, false),
      InstructionAccount::new(mm_info_pda.address(), false, true),
      InstructionAccount::new(mm_config_pda.address(), true, false),
      InstructionAccount::new(mm_token_account.address(), true, false),
      InstructionAccount::new(mm_liability_token_account.address(), true, false),
      InstructionAccount::new(mint.address(), false, false),
      InstructionAccount::new(token_program.address(), false, false),
   ];
   let fill_parlay_quote_invoke_accounts = [
      user.as_ref(),
      mm_info_pda.as_ref(),
      mm_config_pda.as_ref(),
      mm_token_account.as_ref(),
      mm_liability_token_account.as_ref(),
      mint.as_ref(),
      token_program.as_ref(),
   ];
   let fill_parlay_quote_ix = InstructionView {
      program_id: mm_program_account.address(),
      accounts: &fill_parlay_quote_ix_account_metas,
      data: &fill_ix_buf,
   };
   let mm_info_bump_seed = [mm_info_bump];
   let seeds = [
      Seed::from(MM_INFO_SEED),
      Seed::from(mm_program_account.address().as_ref()),
      Seed::from(&mm_info_bump_seed),
   ];
   let Ok(()) = invoke_signed(
      &fill_parlay_quote_ix,
      &fill_parlay_quote_invoke_accounts,
      &[Signer::from(&seeds)],
   ) else {
      return Err(ProgramError::InvalidInstructionData);
   };

   require_exact_token_increase(
      mm_liability_token_account,
      mm_liability_account_balance_before,
      amount_to_send,
   )?;

   transfer_stake(
      stake.token_account,
      mm_liability_token_account,
      stake.authority,
      amount_to_fill,
      stake.issuer_sign,
   )?;

   let mode1_fill_seq = if netting_plan.netting_mode_flags == NETTING_ROUTE_MODE1_STREAMING {
      let next_enc_mode1 = get_encumbrance_mode1(mm_encumbrance_pda)?
         .checked_add(netting_plan.encumbrance_delta)
         .ok_or(ProgramError::ArithmeticOverflow)?;
      record_mode1_fill_parlay_with(
         config_pda,
         mm_encumbrance_pda,
         next_enc_mode1,
         amount_to_fill,
         gross_margin,
         is_negated,
         num_legs,
         |i| {
            let sel: ParlayLegSel = decode_packed_leg(leg_bytes, i)?;
            let leg_deadline = parlay_leg_rollback_deadline(
               sel.event_state_sequence,
               rollback_deadline,
               0,
               i,
            );
            Ok((sel.market_id, sel.side, leg_deadline, leg_odds[i]))
         },
      )?
   } else {
      let next_enc_mode0 = get_encumbrance_mode0(mm_encumbrance_pda)?
         .checked_add(netting_plan.encumbrance_delta)
         .ok_or(ProgramError::ArithmeticOverflow)?;
      let mut enc_data = mm_encumbrance_pda.try_borrow_mut()?;
      MmEncumbrancePdaData::write_encumbrance_mode0(enc_data.as_mut(), next_enc_mode0)?;
      0
   };

   let filled_payout = calc_potential_payout(amount_to_fill, odds_scaled)?;

   Ok((
      amount_to_fill,
      filled_payout,
      netting_plan.netting_mode_flags,
      netting_plan.netted_grid_profit,
      mode1_fill_seq,
   ))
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
      aggregator_program,
      mint,
      token_program,
      rent_sysvar,
      system_program,
      clock_sysvar,
      rest @ ..,
   ] = accounts else {
      #[cfg(feature = "log")]
      log!("fill_parlay: accounts mismatch");
      return Err(ProgramError::NotEnoughAccountKeys);
   };
   verify_self_program(aggregator_program)?;
   let _ = decode_and_run_fill_parlay(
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
      rest,
      data,
      FillBetStake {
         token_account: user_ata,
         authority: user,
         issuer_sign: None,
         promo_type: PromoType::None,
         promo_account: Address::default(),
         freebet: None,
         boost: None,
      },
   )?;
   Ok(())
}

/// Owns the fat parlay ix on this frame only. Callers that also hold
/// `FreebetAccountData` must not decode the ix on their own frame.
#[inline(never)]
pub(crate) fn decode_and_run_fill_parlay(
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
   mm_and_legs: &mut [AccountView],
   data: &[u8],
   stake: FillBetStake<'_>,
) -> Result<u32, ProgramError> {
   let parsed = FillParlayView::decode(data)?;
   run_fill_parlay(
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
      mm_and_legs,
      parsed,
      stake,
   )
}

#[inline(never)]
pub(crate) fn run_fill_parlay(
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
   mm_and_legs: &mut [AccountView],
   parsed: FillParlayView<'_>,
   stake: FillBetStake<'_>,
) -> Result<u32, ProgramError> {
   let [
      mm_program_account,
      mm_config_pda,
      mm_encumbrance_pda,
      mm_liability_token_account,
      mm_token_account,
      mm_info_pda,
      mm_netting_pda,
      leg_accounts @ ..,
   ] = mm_and_legs else {
      #[cfg(feature = "log")]
      log!("fill_parlay: accounts mismatch");
      return Err(ProgramError::NotEnoughAccountKeys);
   };

   verify_signer(feepayer)?;
   verify_signer(user)?;
   verify_token_program(token_program)?;
   verify_rent_sysvar(rent_sysvar)?;
   verify_system_program(system_program)?;
   let frontend_cpi = frontend_cpi_account(frontend, system_program);
   verify_clock_sysvar(clock_sysvar)?;
   verify_token_account(true, stake.token_account, stake.authority, mint, token_program, stake.issuer_sign.is_some())?;
   verify_config_pda(config_pda, true)?;
   verify_mm_program_executable(mm_program_account)?;
   let mm_info_bump = verify_mm_info_pda(mm_info_pda, mm_program_account, true)?;
   ensure_pda_unused(bet_pda, "fill_parlay")?;

   let FillParlayView {
      bet_id,
      amount,
      min_odds_scaled,
      is_negated,
      num_legs: num_legs_u8,
      leg_bytes,
   } = parsed;
   let num_legs = num_legs_u8 as usize;
   if unlikely(num_legs == 0) {
      return Err(ProgramError::InvalidInstructionData);
   }
   let first_leg = parsed.leg(0)?;
   let bet_mint = first_leg.market_id.mint;
   let mut any_live = first_leg.event_state_sequence >= 2;
   for i in 1..num_legs {
      let leg_i = parsed.leg(i)?;
      if unlikely(!address_eq(&leg_i.market_id.mint, &bet_mint)) {
         return Err(ProgramError::InvalidInstructionData);
      }
      if leg_i.event_state_sequence >= 2 {
         any_live = true;
      }
   }
   let decimals = verify_mint(mint, &bet_mint)?;
   let min_stake = min_amount_for_decimals(decimals);
   validate_amount_over_min(amount, min_stake, "fill_parlay")?;

   let now = clock_unix_timestamp_u64(clock_sysvar)?;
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
         require_freebet_operator_allowed(fb, &parsed.leg(i)?.market_id.operator)?;
      }
   }

   let expected_leg_accounts = num_legs.saturating_mul(2);
   if leg_accounts.len() != expected_leg_accounts {
      #[cfg(feature = "log")]
      log!("fill_parlay: mm accounts mismatch");
      return Err(ProgramError::NotEnoughAccountKeys);
   }

   let mut leg_odds = [0u32; MAX_PARLAY_LEGS];
   let (max_amount, odds_scaled) = cpi_get_quote_parlay(
      num_legs,
      amount,
      min_odds_scaled,
      is_negated,
      leg_bytes,
      user,
      frontend_cpi,
      clock_sysvar,
      mint,
      token_program,
      mm_program_account,
      mm_config_pda,
      mm_encumbrance_pda,
      mm_liability_token_account,
      mm_token_account,
      leg_accounts,
      &mut leg_odds,
   )?;

   if let Some(fb) = stake.freebet {
      if !odds_in_freebet_range(odds_scaled, fb) {
         return Err(SpammError::FreebetOddsOutOfRange.into());
      }
   }

   let (filled_amount, filled_payout, netting_mode_flags, netted_grid_profit, mode1_fill_seq) =
      cpi_fill_parlay_quote_apply(
         max_amount,
         amount,
         min_stake,
         odds_scaled,
         is_negated,
         num_legs,
         leg_bytes,
         &leg_odds,
         feepayer,
         user,
         config_pda,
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
         rollback_deadline,
         &stake,
      )?;

   if filled_amount != amount {
      if stake.freebet.is_some() {
         return Err(SpammError::FreebetAmountMismatch.into());
      }
      if stake.promo_type == PromoType::Boost {
         return Err(SpammError::BoostAmountMismatch.into());
      }
   }

   create_parlay_bet_account(
      feepayer,
      frontend,
      user,
      bet_pda,
      rent_sysvar,
      bet_id,
      filled_amount,
      filled_payout,
      now,
      rollback_deadline,
      stake.promo_type,
      &stake.promo_account,
      is_negated,
      num_legs,
      netting_mode_flags,
      netted_grid_profit,
      mode1_fill_seq,
      |i| Ok(parsed.leg(i)?.with_odds_pending(leg_odds[i])),
      mm_program_account.address(),
      "fill_parlay",
   )?;

   Ok(odds_scaled)
}

