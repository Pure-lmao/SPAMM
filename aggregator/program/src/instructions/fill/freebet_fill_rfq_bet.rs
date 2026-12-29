//! Freebet RFQ fill for a single bet (stake from issuer ATA).
//!
//! Accounts: **14** fixed + **9** MM.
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
//! **MM (9)**
//! 0. `mm_program` (readonly)
//! 1. `mm_config_pda` (writable)
//! 2. `mm_event_state_pda` (writable)
//! 3. `mm_market_data_pda` (writable)
//! 4. `mm_encumbrance_pda` (writable)
//! 5. `mm_liability_token_account` (writable)
//! 6. `mm_token_account` (writable)
//! 7. `mm_netting_pda` (writable) — netting PDA or system program
//! 8. `mm_rfq_register_pda` (writable)
//!
//! Data: `freebet_id: u32` then [`FillRfqBetIxData`] + ed25519 signature.

use pinocchio::{AccountView, ProgramResult, error::ProgramError};
use pinocchio_log::log;

use crate::{
   helpers::{
      freebet_helpers::{decode_and_verify_freebet_for_ix, mark_freebet_used},
      verify_self_program,
   },
   instructions::{fill_bet::FillBetStake, fill_rfq_bet::run_fill_rfq_bet},
   state::{FreebetFillRfqBetIxData, PromoType},
};

pub const FREEBET_FILL_RFQ_BET_IX_DISCRIMINATOR: u8 = 22;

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
      log!("freebet_fill_rfq_bet: accounts mismatch");
      return Err(ProgramError::NotEnoughAccountKeys);
   };
   verify_self_program(aggregator_program)?;

   let decoded = FreebetFillRfqBetIxData::decode(data)?;
   let freebet_id = decoded.freebet_id;
   let parsed = decoded.fill;
   let signature = decoded.signature;
   let (fb, issuer_bump) = decode_and_verify_freebet_for_ix(freebet_pda, issuer_pda, freebet_id)?;
   let auth = fb.issuer_auth;
   run_fill_rfq_bet(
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
      parsed,
      signature,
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
