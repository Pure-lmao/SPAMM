//! Settle a graded boosted single.
//! `settle_fillers` pays stake and market-maker profit as a normal bet.
//! The issuer ATA then pays `actual_profit * boost_bps / 10000`.
//! `actual_profit` is what the market-maker liability ATAs paid on this settle.
//!
//! Accounts: **14** then **5 × N** (`N` = `num_fillers` on the bet).
//! Same shape as `settle_freebet`, with `boost_pda` in the freebet slot.
//! The user ATA is both the stake destination and the profit destination.
//!
//! **Fixed (14)**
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
//! 10. `mint` (readonly)
//! 11. `token_program` (readonly)
//! 12. `clock_sysvar` (readonly)
//! 13. `result_pda` (readonly) — `EventResultPda` / `MarketResultPda`, or system program if `RolledBack`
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

use pinocchio::{AccountView, ProgramResult, cpi::Signer, error::ProgramError};
use pinocchio_log::log;
use pinocchio_token::instructions::Transfer;

use crate::{
   constants::MAX_NUMBER_OF_MMS,
   errors::SpammError,
   helpers::{
      apply_boost_settle_state, clock_unix_timestamp_u64, close_pda_return_rent,
      get_token_account_balance, issuer_signer_seeds, require_is_boost, verify_authority,
      verify_boost_settle_accounts, verify_clock_sysvar, verify_config_pda, verify_mint,
      verify_signer, verify_token_account, verify_token_program,
   },
   instructions::settle::settle_bet::{
      decode_settle_bet_ticket, resolve_single_settle_result, settle_fillers,
      unwind_fillers_encumbrance_after_settle, validate_settle_bet_ticket,
   },
   state::BetFiller,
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
   verify_mint(mint, &header.market_id.mint)?;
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
   verify_token_account(true, user_ata, user, mint, token_program, false)?;

   let (actual_profit, per_filler_paid) = settle_fillers(
      &header,
      fillers,
      user_ata,
      user_ata,
      mint,
      token_program,
      filler_accounts,
   )?;
   unwind_fillers_encumbrance_after_settle(&header, fillers, &per_filler_paid, filler_accounts)?;
   close_pda_return_rent(bet_account, bet_feepayer)?;

   let is_config_authority = verify_authority(signer, our_config_pda).is_ok();
   let now = clock_unix_timestamp_u64(clock_sysvar)?;
   let mut pay = apply_boost_settle_state(
      header.result,
      actual_profit,
      boost.boost_bps,
      now,
      is_config_authority,
      boost_pda,
      issuer_pda,
      issuer_auth,
   )?;
   if pay > 0 && is_config_authority && get_token_account_balance(issuer_ata)? < pay {
      pay = 0;
   }
   if pay > 0 {
      let bump_bytes = [issuer_bump];
      let seeds = issuer_signer_seeds(&boost.issuer_auth, &bump_bytes);
      Transfer::new(
         issuer_ata,
         user_ata,
         issuer_pda,
         pay,
      )
      .invoke_signed(&[Signer::from(&seeds)])?;
   }
   Ok(())
}
