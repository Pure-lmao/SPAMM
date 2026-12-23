//! Settle a graded boosted parlay.
//! Stake and market-maker profit follow a normal parlay settle.
//! The issuer ATA then pays `actual_profit * boost_bps / 10000`.
//! `actual_profit` is what the market maker liability ATA paid on this settle.
//!
//! Accounts: **19**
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
//! 13. `mm_address` (readonly)
//! 14. `mm_config_pda` (readonly)
//! 15. `mm_encumbrance_pda` (writable)
//! 16. `mm_liability_token_account` (writable)
//! 17. `mm_netting_pda` (writable) — Mode 0 SGP netting PDA if netted, else system program
//! 18. `result_pda` (readonly) — Result PDA for early-loss fast path, else system program
//!
//! No cashout escrow / dest-encumbrance metas — boosts cannot be cashed out.
//!
//! Data: empty for already-folded ticket settlement, or 1 byte `[losing_leg_idx]` for early-loss fast path.

use pinocchio::{AccountView, ProgramResult, cpi::Signer, error::ProgramError};
use pinocchio_log::log;
use pinocchio_token::instructions::Transfer;

use crate::{
   helpers::{
      apply_boost_settle_state, clock_unix_timestamp_u64, get_token_account_balance,
      issuer_signer_seeds, require_is_boost, verify_authority, verify_boost_settle_accounts,
      verify_clock_sysvar, verify_config_pda, verify_signer, verify_token_program,
   },
   instructions::settle::settle_parlay::{decode_settle_parlay_ticket, settle_parlay_core},
};

pub const SETTLE_BOOSTED_PARLAY_IX_DISCRIMINATOR: u8 = 115;

pub fn process(accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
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
      mm_address,
      mm_config_pda,
      mm_encumbrance_pda,
      mm_liability_token_account,
      mm_netting_pda,
      result_pda,
      event_seq_pdas @ ..,
   ] = accounts else {
      log!("settle_boosted_parlay: accounts mismatch");
      return Err(ProgramError::NotEnoughAccountKeys);
   };

   verify_signer(signer)?;
   verify_config_pda(our_config_pda, true)?;
   verify_token_program(token_program)?;
   verify_clock_sysvar(clock_sysvar)?;
   let (ticket, _is_cashout) = decode_settle_parlay_ticket(bet_account, false)?;
   require_is_boost(ticket.promo_type)?;
   let (boost, issuer_bump) = verify_boost_settle_accounts(
      boost_pda,
      issuer_auth,
      issuer_pda,
      issuer_ata,
      user,
      mint,
      token_program,
      &ticket.promo_account,
   )?;
   // Promo settles have no cashout escrow. `true` skips that account.
   let (result, _amount, actual_profit, _decimals) = settle_parlay_core(
      signer,
      bet_account,
      bet_feepayer,
      user,
      user_ata,
      user_ata,
      our_config_pda,
      mint,
      token_program,
      mm_address,
      mm_config_pda,
      mm_encumbrance_pda,
      mm_liability_token_account,
      None,
      None,
      mm_netting_pda,
      result_pda,
      event_seq_pdas,
      data,
      true,
      Some(ticket),
   )?;

   let is_config_authority = verify_authority(signer, our_config_pda).is_ok();
   let now = clock_unix_timestamp_u64(clock_sysvar)?;
   let mut pay = apply_boost_settle_state(
      result,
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
