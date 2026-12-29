//! Settle a graded freebet parlay.
//! Stake → issuer ATA; profit → user ATA (both from filler's liability ATA).
//!
//! Accounts: **20** fixed + trailing `event_seq_pdas` (`20..`)
//! 0. `signer` (signer)
//! 1. `bet_account` (writable)
//! 2. `bet_feepayer` (writable)
//! 3. `user` (readonly)
//! 4. `user_ata` (writable)
//! 5. `issuer_auth` (writable)
//! 6. `issuer_pda` (writable)
//! 7. `issuer_ata` (writable)
//! 8. `freebet_pda` (writable)
//! 9. `config_pda` (readonly)
//! 10. `aggregator_program` (readonly) — self-CPI target for Mode 1 `emit_mode1_log`
//! 11. `mint` (readonly)
//! 12. `token_program` (readonly)
//! 13. `clock_sysvar` (readonly)
//! 14. `mm_address` (readonly)
//! 15. `mm_config_pda` (readonly)
//! 16. `mm_encumbrance_pda` (writable)
//! 17. `mm_liability_token_account` (writable)
//! 18. `mm_netting_pda` (writable) — Mode 0 SGP netting PDA if netted, else system program
//! 19. `result_pda` (readonly) — Result PDA for early-loss fast path, else system program
//! 20.. `event_seq_pdas` (readonly, optional) — unique `EventSeqPDA`s for live non-`RolledBack` legs
//!
//! No cashout escrow / dest-encumbrance metas — freebets cannot be cashed out.
//!
//! Data: empty for already-folded ticket settlement, or 1 byte `[losing_leg_idx]` for early-loss fast path.

use pinocchio::{AccountView, ProgramResult, error::ProgramError};
use pinocchio_log::log;

use crate::{
   helpers::{
      clock_unix_timestamp_u64,
      freebet_helpers::{
         apply_freebet_settle_state, require_is_freebet, verify_freebet_settle_preamble,
      },
      min_amount_for_decimals, verify_clock_sysvar, verify_config_pda, verify_self_program,
      verify_signer, verify_token_program,
   },
   instructions::settle::settle_parlay::{decode_settle_parlay_ticket, settle_parlay_core},
};

pub const SETTLE_FREEBET_PARLAY_IX_DISCRIMINATOR: u8 = 113;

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
      freebet_pda,
      our_config_pda,
      aggregator_program,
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
      log!("settle_freebet_parlay: accounts mismatch");
      return Err(ProgramError::NotEnoughAccountKeys);
   };

   verify_signer(signer)?;
   verify_self_program(aggregator_program)?;
   verify_config_pda(our_config_pda, true)?;
   verify_token_program(token_program)?;
   verify_clock_sysvar(clock_sysvar)?;

   let (ticket, _is_cashout) = decode_settle_parlay_ticket(bet_account, true)?;
   require_is_freebet(ticket.promo_type)?;
   verify_freebet_settle_preamble(
      &ticket.promo_account,
      user,
      issuer_auth,
      issuer_pda,
      issuer_ata,
      freebet_pda,
      mint,
      token_program,
   )?;

   let (result, amount, _, decimals) = settle_parlay_core(
      signer,
      bet_account,
      bet_feepayer,
      user,
      issuer_ata,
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
   let min_stake = min_amount_for_decimals(decimals);

   let now = clock_unix_timestamp_u64(clock_sysvar)?;
   apply_freebet_settle_state(
      result,
      amount,
      min_stake,
      now,
      freebet_pda,
      issuer_pda,
      issuer_auth,
   )
}
