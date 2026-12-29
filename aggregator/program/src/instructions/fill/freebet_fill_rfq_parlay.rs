//! Freebet RFQ fill for a parlay (stake from issuer ATA).
//!
//! Accounts: **14** fixed + **7** MM.
//!
//! **Fixed (14)**
//! 0. `feepayer` (writable signer)
//! 1. `frontend` (readonly; any account)
//! 2. `user` (readonly signer)
//! 3. `issuer_pda` (readonly) — PDA signer for the stake transfer
//! 4. `issuer_ata` (writable) — stake source
//! 5. `freebet_pda` (writable)
//! 6. `bet_pda` (writable)
//! 7. `config_pda` (readonly)
//! 8. `aggregator_program` (readonly) — self-CPI target for Mode 1 `emit_mode1_log`
//! 9. `mint` (readonly)
//! 10. `token_program` (readonly)
//! 11. `rent_sysvar` (readonly)
//! 12. `system_program` (readonly)
//! 13. `clock_sysvar` (readonly)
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
//! Data: `freebet_id: u32` then RFQ parlay body + ed25519 signature.

use pinocchio::{AccountView, ProgramResult, error::ProgramError};
use pinocchio_log::log;

use crate::{
   helpers::{
      freebet_helpers::{decode_and_verify_freebet_for_ix, mark_freebet_used},
      verify_self_program,
   },
   instructions::{fill_bet::FillBetStake, fill_rfq_parlay::decode_and_run_fill_rfq_parlay},
   state::{PromoType, split_freebet_id_prefix},
};

pub const FREEBET_FILL_RFQ_PARLAY_IX_DISCRIMINATOR: u8 = 23;

#[inline(never)]
pub fn process(accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
   let [
      feepayer,
      frontend,
      user,
      issuer_pda,
      issuer_ata,
      freebet_pda,
      bet_pda,
      config_pda,
      aggregator_program,
      mint,
      token_program,
      rent_sysvar,
      system_program,
      clock_sysvar,
      mm_accounts @ ..,
   ] = accounts else {
      log!("freebet_fill_rfq_parlay: accounts mismatch");
      return Err(ProgramError::NotEnoughAccountKeys);
   };
   verify_self_program(aggregator_program)?;

   let (freebet_id, ix_body) = split_freebet_id_prefix(data)?;
   let (fb, issuer_bump) = decode_and_verify_freebet_for_ix(freebet_pda, issuer_pda, freebet_id)?;
   let auth = fb.issuer_auth;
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
      ix_body,
      FillBetStake {
         token_account: issuer_ata,
         authority: issuer_pda,
         issuer_sign: Some((issuer_bump, auth)),
         promo_type: PromoType::Freebet,
         promo_account: *freebet_pda.address(),
         freebet: Some(&fb),
         boost: None,
      },
   )?;
   mark_freebet_used(freebet_pda)?;
   Ok(())
}
