//! Single MM: CPI `get_quote_parlay`, require odds ≥ `min_odds_scaled`, CPI `fill_parlay_quote`, then create parlay bet PDA + ATA.
//!
//! Accounts: **13** fixed, then **7 + 2 × L** for one MM (`L` = `num_legs`).
//!
//! **Fixed (13)**
//! 0. `feepayer` (writable signer)
//! 1. `signal_signer` (readonly; outer signer unless system program)
//! 2. `user` (readonly signer)
//! 3. `user_ata` (writable)
//! 4. `bet_pda` (writable)
//! 5. `bet_ata` (writable)
//! 6. `config_pda` (readonly)
//! 7. `mint` (readonly)
//! 8. `token_program` (readonly)
//! 9. `associated_token_program` (readonly)
//! 10. `rent_sysvar` (readonly)
//! 11. `system_program` (readonly)
//! 12. `clock_sysvar` (readonly)
//!
//! **MM (7 + 2 × L)**
//! 0. `mm_program` (readonly)
//! 1. `mm_config_pda` (writable)
//! 2. `mm_parlay_quote_buffer` (writable)
//! 3. `mm_encumbrance_pda` (writable)
//! 4. `mm_liability_token_account` (writable)
//! 5. `mm_token_account` (writable)
//! 6. `mm_info_pda` (readonly) — checked `!blacklisted` and signs fill CPI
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
   constants::MAX_PARLAY_LEGS, errors::SpammError, helpers::{
      min_amount_for_decimals,
      calc_potential_payout, calc_potential_profit, clock_unix_timestamp_u32, ensure_pda_unused,
      get_encumbrance, get_token_account_balance, require_positive_reserved_profit,
      verify_associated_token_program, verify_clock_sysvar, verify_config_pda, verify_mint,
      verify_mm_config_pda, verify_mm_encumbrance_pda, verify_mm_info_pda,
      verify_mm_program_executable,
      verify_parlay_quote_buffer, verify_rent_sysvar, verify_signal_signer, verify_signer,
      verify_system_program, verify_token_account, verify_token_program,
      fill_helpers::{
         compute_liability_shortfall, create_parlay_bet_account, require_exact_token_increase,
         invoke_mm_get_quote_parlay, parse_parlay_quote_return_for_mm,
      },
      freebet_helpers::{odds_in_freebet_range, require_freebet_mm_allowed, require_freebet_operator_allowed, verify_freebet_for_fill},
      parlay_helpers::{product_scaled_odds, validate_parlay_same_event_odds_at},
   }, instructions::fill_bet::FillBetStake, state::{
      FILL_QUOTE_PARLAY_IX_DISCRIMINATOR, FillParlayQuoteIxData, FillParlayView, MM_INFO_SEED,
      ParlayLegSel, PromoType, mm_parlay_quote::decode_packed_leg, validate_amount_over_min,
      other::MmEncumbrancePdaData,
   },
};

pub const FILL_PARLAY_IX_DISCRIMINATOR: u8 = 11;

/// CPI `get_quote_parlay` via [`invoke_mm_get_quote_parlay`].
#[inline(never)]
fn invoke_get_quote_parlay(
   num_legs: usize,
   amount: u64,
   min_odds_scaled: u32,
   leg_bytes: &[u8],
   user: &AccountView,
   signal_signer: &AccountView,
   clock_sysvar: &AccountView,
   mm_program_account: &AccountView,
   mm_config_pda: &AccountView,
   mm_parlay_quote_buffer: &AccountView,
   leg_accounts: &[AccountView],
) -> Result<(), ProgramError> {
   if !invoke_mm_get_quote_parlay(
      num_legs,
      amount,
      min_odds_scaled,
      leg_bytes,
      user,
      signal_signer,
      clock_sysvar,
      mm_program_account,
      mm_config_pda,
      mm_parlay_quote_buffer,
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
   leg_bytes: &[u8],
   user: &AccountView,
   signal_signer: &AccountView,
   clock_sysvar: &AccountView,
   mint: &AccountView,
   token_program: &AccountView,
   mm_program_account: &AccountView,
   mm_config_pda: &AccountView,
   mm_parlay_quote_buffer: &AccountView,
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

   if !verify_parlay_quote_buffer(mm_parlay_quote_buffer, mm_program_account) {
      #[cfg(feature = "log")]
      log!("fill_parlay: invalid parlay quote buffer");
      return Err(ProgramError::InvalidInstructionData);
   }

   if !verify_token_account(false, mm_token_account, mm_config_pda, mint, token_program, true)? {
      #[cfg(feature = "log")]
      log!("fill_parlay: invalid mm token account");
      return Err(ProgramError::InvalidInstructionData);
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

   if !verify_token_account(false, mm_liability_token_account, mm_encumbrance_pda, mint, token_program, true)? {
      #[cfg(feature = "log")]
      log!("fill_parlay: invalid mm liability token account");
      return Err(ProgramError::InvalidInstructionData);
   }

   invoke_get_quote_parlay(
      num_legs,
      amount,
      min_odds_scaled,
      leg_bytes,
      user,
      signal_signer,
      clock_sysvar,
      mm_program_account,
      mm_config_pda,
      mm_parlay_quote_buffer,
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

   #[cfg(feature = "log")]
   log!("fill_parlay: max_amount: {}, odds_scaled: {}", max_amount, odds_scaled);

   if odds_scaled < min_odds_scaled {
      #[cfg(feature = "log")]
      log!("fill_parlay: quoted odds below min_odds_scaled");
      return Err(SpammError::SlippageExceeded.into());
   }

   Ok((max_amount, odds_scaled))
}

/// CPI `fill_parlay_quote`, refund check, encumbrance write. Fill ix buffer + metas live only in this frame.
#[inline(never)]
fn cpi_fill_parlay_quote_apply(
   max_amount: u64,
   amount: u64,
   min_stake: u64,
   odds_scaled: u32,
   user: &AccountView,
   mint: &AccountView,
   token_program: &AccountView,
   mm_program_account: &AccountView,
   mm_config_pda: &AccountView,
   mm_parlay_quote_buffer: &AccountView,
   mm_encumbrance_pda: &mut AccountView,
   mm_liability_token_account: &AccountView,
   mm_token_account: &AccountView,
   mm_info_pda: &AccountView,
   mm_info_bump: u8,
) -> Result<(u64, u64), ProgramError> {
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

   let (amount_to_send, new_outstanding_liability) = compute_liability_shortfall(
      mm_liability_account_balance_before,
      outstanding_liability,
      gross_margin,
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
      InstructionAccount::new(mm_parlay_quote_buffer.address(), true, false),
      InstructionAccount::new(mm_token_account.address(), true, false),
      InstructionAccount::new(mm_liability_token_account.address(), true, false),
      InstructionAccount::new(mint.address(), false, false),
      InstructionAccount::new(token_program.address(), false, false),
   ];
   let fill_parlay_quote_invoke_accounts = [
      user.as_ref(),
      mm_info_pda.as_ref(),
      mm_config_pda.as_ref(),
      mm_parlay_quote_buffer.as_ref(),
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

   {
      let mut enc_data = mm_encumbrance_pda.try_borrow_mut()?;
      MmEncumbrancePdaData::write_encumbrance(enc_data.as_mut(), new_outstanding_liability)?;
   }

   let filled_payout = calc_potential_payout(amount_to_fill, odds_scaled)?;

   Ok((amount_to_fill, filled_payout))
}


#[inline(never)]
pub fn process(accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
   let [
      feepayer,
      signal_signer,
      user,
      user_ata,
      bet_pda,
      bet_ata,
      config_pda,
      mint,
      token_program,
      associated_token_program,
      rent_sysvar,
      system_program,
      clock_sysvar,
      rest @ ..,
   ] = accounts else {
      #[cfg(feature = "log")]
      log!("fill_parlay: accounts mismatch");
      return Err(ProgramError::NotEnoughAccountKeys);
   };
   decode_and_run_fill_parlay(
      feepayer,
      signal_signer,
      user,
      bet_pda,
      bet_ata,
      config_pda,
      mint,
      token_program,
      associated_token_program,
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
      },
   )
}

/// Owns the fat parlay ix on this frame only. Callers that also hold
/// `FreebetAccountData` must not decode the ix on their own frame.
#[inline(never)]
pub(crate) fn decode_and_run_fill_parlay(
   feepayer: &AccountView,
   signal_signer: &AccountView,
   user: &AccountView,
   bet_pda: &mut AccountView,
   bet_ata: &AccountView,
   config_pda: &AccountView,
   mint: &AccountView,
   token_program: &AccountView,
   associated_token_program: &AccountView,
   rent_sysvar: &AccountView,
   system_program: &AccountView,
   clock_sysvar: &AccountView,
   mm_and_legs: &mut [AccountView],
   data: &[u8],
   stake: FillBetStake<'_>,
) -> ProgramResult {
   let parsed = FillParlayView::decode(data)?;
   run_fill_parlay(
      feepayer,
      signal_signer,
      user,
      bet_pda,
      bet_ata,
      config_pda,
      mint,
      token_program,
      associated_token_program,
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
   signal_signer: &AccountView,
   user: &AccountView,
   bet_pda: &mut AccountView,
   bet_ata: &AccountView,
   config_pda: &AccountView,
   mint: &AccountView,
   token_program: &AccountView,
   associated_token_program: &AccountView,
   rent_sysvar: &AccountView,
   system_program: &AccountView,
   clock_sysvar: &AccountView,
   mm_and_legs: &mut [AccountView],
   parsed: FillParlayView<'_>,
   stake: FillBetStake<'_>,
) -> ProgramResult {
   let [
      mm_program_account,
      mm_config_pda,
      mm_parlay_quote_buffer,
      mm_encumbrance_pda,
      mm_liability_token_account,
      mm_token_account,
      mm_info_pda,
      leg_accounts @ ..,
   ] = mm_and_legs else {
      #[cfg(feature = "log")]
      log!("fill_parlay: accounts mismatch");
      return Err(ProgramError::NotEnoughAccountKeys);
   };

   verify_signer(feepayer)?;
   verify_signer(user)?;
   verify_signal_signer(signal_signer)?;
   verify_token_program(token_program)?;
   verify_associated_token_program(associated_token_program)?;
   verify_rent_sysvar(rent_sysvar)?;
   verify_system_program(system_program)?;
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
      num_legs: num_legs_u8,
      leg_bytes,
   } = parsed;
   let num_legs = num_legs_u8 as usize;
   if unlikely(num_legs == 0) {
      return Err(ProgramError::InvalidInstructionData);
   }
   let bet_mint = parsed.leg(0)?.market_id.mint;
   for i in 1..num_legs {
      if unlikely(!address_eq(&parsed.leg(i)?.market_id.mint, &bet_mint)) {
         return Err(ProgramError::InvalidInstructionData);
      }
   }
   let decimals = verify_mint(mint, &bet_mint)?;
   let min_stake = min_amount_for_decimals(decimals);
   validate_amount_over_min(amount, min_stake, "fill_parlay")?;

   let now = clock_unix_timestamp_u32(clock_sysvar)?;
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
      leg_bytes,
      user,
      signal_signer,
      clock_sysvar,
      mint,
      token_program,
      mm_program_account,
      mm_config_pda,
      mm_parlay_quote_buffer,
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

   let (filled_amount, filled_payout) = cpi_fill_parlay_quote_apply(
      max_amount,
      amount,
      min_stake,
      odds_scaled,
      user,
      mint,
      token_program,
      mm_program_account,
      mm_config_pda,
      mm_parlay_quote_buffer,
      mm_encumbrance_pda,
      mm_liability_token_account,
      mm_token_account,
      mm_info_pda,
      mm_info_bump,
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
      signal_signer,
      user,
      stake.token_account,
      stake.authority,
      bet_pda,
      bet_ata,
      mint,
      token_program,
      rent_sysvar,
      system_program,
      bet_id,
      filled_amount,
      filled_payout,
      now,
      stake.promo_type,
      &stake.promo_account,
      num_legs,
      |i| Ok(parsed.leg(i)?.with_odds_pending(leg_odds[i])),
      mm_program_account.address(),
      stake.issuer_sign,
      "fill_parlay",
   )?;

   Ok(())
}

