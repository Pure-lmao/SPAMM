//! Settle a graded boosted single.
//! `settle_fillers` pays stake and market-maker profit as a normal bet.
//! The issuer ATA then pays `actual_profit * boost_bps / 10000`.
//! `actual_profit` is what the market-maker liability ATAs paid on this settle.
//!
//! Accounts: **16** then **5 × N** (`N` = `num_fillers` on the bet).
//! Same shape as `settle_freebet`, with `boost_pda` in the freebet slot.
//! The user ATA is both the stake destination and the profit destination.
//!
//! **Fixed (16)**
//! 0. `signer` (signer)
//! 1. `bet_account` (writable)
//! 2. `bet_feepayer` (writable)
//! 3. `user` (readonly)
//! 4. `user_ata` (writable) — stake destination, market-maker profit, and boost profit
//! 5. `issuer_auth` (writable)
//! 6. `issuer_pda` (writable) — signs the boost transfer
//! 7. `issuer_ata` (writable) — boost profit source
//! 8. `boost_pda` (writable)
//! 9. `config_pda` (readonly)
//! 10. `aggregator_program` (readonly) — self-CPI target for Mode 1 `emit_mode1_log`
//! 11. `mint` (readonly)
//! 12. `token_program` (readonly)
//! 13. `clock_sysvar` (readonly)
//! 14. `result_pda` (readonly) — `EventResultPda` / `MarketResultPda`, or system program if `RolledBack`
//! 15. `event_seq_pda` (readonly) — `EventSeqPDA` for live non-`RolledBack` bets, or system program for pregame / `RolledBack`
//!
//! **Per filler (5 each)**
//! 0. `mm_address` (readonly)
//! 1. `mm_config_pda` (readonly)
//! 2. `mm_encumbrance_pda` (writable)
//! 3. `mm_liability_token_account` (writable)
//! 4. `mm_netting_pda` (writable) — real netting PDA if the fill was netted, else system program
//!
//! Data: none

use core::mem::MaybeUninit;

use pinocchio::{AccountView, ProgramResult, error::ProgramError};
use pinocchio_log::log;

use crate::{
   constants::MAX_NUMBER_OF_MMS,
   errors::SpammError,
   helpers::{
      close_pda_return_rent, finalize_boost_settle, min_amount_for_decimals, require_is_boost,
      verify_boost_settle_accounts, verify_clock_sysvar, verify_config_pda, verify_mint,
      verify_self_program, verify_signer, verify_token_account, verify_token_program,
   },
   instructions::settle::settle_bet::{
      decode_settle_bet_ticket, resolve_single_settle_result, settle_fillers,
      unwind_fillers_encumbrance_after_settle, validate_settle_bet_ticket,
   },
   state::{BetFiller, account_bet::BetResult},
};

pub const SETTLE_BOOSTED_BET_IX_DISCRIMINATOR: u8 = 114;

pub fn process(accounts: &mut [AccountView]) -> ProgramResult {
   let [
      signer,
      bet_account,
      bet_feepayer,
      user,
      user_ata,
      issuer_auth,
      issuer_pda,
      issuer_ata,
      boost_pda,
      our_config_pda,
      aggregator_program,
      mint,
      token_program,
      clock_sysvar,
      result_pda,
      event_seq_pda,
      filler_accounts @ ..,
   ] = accounts else {
      log!("settle_boosted_bet: accounts mismatch");
      return Err(ProgramError::NotEnoughAccountKeys);
   };

   verify_signer(signer)?;
   verify_self_program(aggregator_program)?;
   verify_config_pda(our_config_pda, true)?;
   verify_token_program(token_program)?;
   verify_clock_sysvar(clock_sysvar)?;

   let mut fillers_buf = [const { MaybeUninit::<BetFiller>::uninit() }; MAX_NUMBER_OF_MMS];
   let ticket = decode_settle_bet_ticket(
      bet_account,
      &mut fillers_buf,
      Some(SpammError::InvalidBoost),
   )?;
   let mut header = ticket.header;
   let decimals = verify_mint(mint, &header.market_id.mint)?;
   let min_stake = min_amount_for_decimals(decimals);
   header.result = resolve_single_settle_result(
      header.result,
      result_pda,
      event_seq_pda,
      &header.market_id,
      header.side,
      header.event_state_sequence,
      header.timestamp,
   )?;
   let num_fillers = header.num_fillers as usize;
   let fillers = unsafe {
      core::slice::from_raw_parts(fillers_buf.as_ptr().cast::<BetFiller>(), num_fillers)
   };
   require_is_boost(header.promo_type)?;
   let (boost, issuer_bump) = verify_boost_settle_accounts(
      boost_pda,
      issuer_auth,
      issuer_pda,
      issuer_ata,
      user,
      mint,
      token_program,
      &header.promo_account,
   )?;
   validate_settle_bet_ticket(&header, bet_feepayer, user, filler_accounts)?;
   if header.result != BetResult::Lost {
      verify_token_account(true, user_ata, user, mint, token_program, false)?;
   }

   let (actual_profit, per_filler_paid) = settle_fillers(
      &header,
      fillers,
      user_ata,
      user_ata,
      mint,
      token_program,
      filler_accounts,
   )?;
   unwind_fillers_encumbrance_after_settle(
      our_config_pda,
      &header,
      fillers,
      &per_filler_paid,
      filler_accounts,
   )?;
   close_pda_return_rent(bet_account, bet_feepayer)?;

   finalize_boost_settle(
      signer,
      our_config_pda,
      clock_sysvar,
      header.result,
      header.amount,
      min_stake,
      actual_profit,
      &boost,
      issuer_bump,
      boost_pda,
      issuer_pda,
      issuer_auth,
      issuer_ata,
      user_ata,
   )
}
