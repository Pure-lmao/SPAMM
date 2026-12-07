//! Boosted RFQ fill for a parlay (user pays stake; issuer settles later).
//!
//! Accounts: **16** fixed + **6** MM.
//!
//! **Fixed (16)**
//! 0. `feepayer` (writable signer)
//! 1. `signal_signer` (readonly; outer signer unless system program)
//! 2. `user` (readonly signer)
//! 3. `user_ata` (writable) — stake source
//! 4. `issuer_pda` (readonly)
//! 5. `issuer_ata` (readonly)
//! 6. `boost_pda` (writable)
//! 7. `bet_pda` (writable)
//! 8. `bet_ata` (writable)
//! 9. `config_pda` (readonly)
//! 10. `mint` (readonly)
//! 11. `token_program` (readonly)
//! 12. `associated_token_program` (readonly)
//! 13. `rent_sysvar` (readonly)
//! 14. `system_program` (readonly)
//! 15. `clock_sysvar` (readonly)
//!
//! **MM (6)**
//! 0. `mm_program` (readonly)
//! 1. `mm_config_pda` (writable)
//! 2. `mm_encumbrance_pda` (writable)
//! 3. `mm_liability_token_account` (writable)
//! 4. `mm_token_account` (writable)
//! 5. `mm_rfq_register_pda` (writable)
//!
//! Data: `boost_id: u32` then RFQ parlay body + ed25519 signature.

use pinocchio::{AccountView, ProgramResult, error::ProgramError};
use pinocchio_log::log;
use zeropod::Layout;

use crate::{
   errors::SpammError,
   state::PromoType,
   helpers::{
      assert_boost_parlay, clock_unix_timestamp_u32, decode_and_verify_boost, mark_boost_used,
      verify_boost_before_fill, verify_clock_sysvar, verify_token_account, verify_token_program,
   },
   instructions::{
      fill_bet::FillBetStake,
      fill_rfq_parlay::decode_and_run_fill_rfq_parlay,
   },
   state::{
      ix_fill_rfq_parlay::FillRfqParlayIxHeader, split_promo_id_prefix,
      FILL_RFQ_PARLAY_IX_HEADER_LEN,
   },
};

pub const BOOSTED_FILL_RFQ_PARLAY_IX_DISCRIMINATOR: u8 = 33;

#[inline(never)]
pub fn process(accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
   let [
      feepayer,
      signal_signer,
      user,
      user_ata,
      issuer_pda,
      issuer_ata,
      boost_pda,
      bet_pda,
      bet_ata,
      config_pda,
      mint,
      token_program,
      associated_token_program,
      rent_sysvar,
      system_program,
      clock_sysvar,
      mm_accounts @ ..,
   ] = accounts else {
      log!("boosted_fill_rfq_parlay: accounts mismatch");
      return Err(ProgramError::NotEnoughAccountKeys);
   };

   let (boost_id, ix_body) = split_promo_id_prefix(data, SpammError::InvalidBoost)?;
   if ix_body.len() < FILL_RFQ_PARLAY_IX_HEADER_LEN {
      return Err(ProgramError::InvalidInstructionData);
   }
   let header_view = FillRfqParlayIxHeader::view(
      &ix_body[..FILL_RFQ_PARLAY_IX_HEADER_LEN],
   )
   .map_err(|_| ProgramError::InvalidInstructionData)?;
   let amount = header_view.amount();
   let num_legs = header_view.num_legs();
   verify_token_program(token_program)?;
   verify_clock_sysvar(clock_sysvar)?;
   let boost = decode_and_verify_boost(
      boost_pda,
      issuer_pda,
      boost_id,
      mint.address(),
   )?;
   verify_token_account(true, issuer_ata, issuer_pda, mint, token_program, true)?;
   let now = clock_unix_timestamp_u32(clock_sysvar)?;
   verify_boost_before_fill(
      &boost,
      user.address(),
      amount,
      num_legs,
      &[],
      now,
   )?;
   decode_and_run_fill_rfq_parlay(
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
      mm_accounts,
      ix_body,
      FillBetStake {
         token_account: user_ata,
         authority: user,
         issuer_sign: None,
         promo_type: PromoType::Boost,
         promo_account: *boost_pda.address(),
         freebet: None,
      },
   )?;
   assert_boost_parlay(bet_pda, &boost)?;
   mark_boost_used(boost_pda)
}
