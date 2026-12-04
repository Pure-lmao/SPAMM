//! Boosted RFQ fill for a single bet (user pays stake; issuer settles later).
//!
//! Accounts: **16** fixed + **9** MM.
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
//! Data: `boost_id: u32` then [`FillRfqBetIxData`] + ed25519 signature.

use pinocchio::{AccountView, ProgramResult, error::ProgramError};
use pinocchio_log::log;

use crate::{
   errors::SpammError,
   state::PromoType,
   helpers::{
      assert_boost_single_fillers, clock_unix_timestamp_u32, decode_and_verify_boost, mark_boost_used,
      verify_boost_before_fill, verify_clock_sysvar, verify_token_account, verify_token_program,
   },
   instructions::{
      fill_bet::FillBetStake,
      fill_rfq_bet::run_fill_rfq_bet,
   },
   state::{split_promo_id_prefix, FillRfqBetIxData},
};

pub const BOOSTED_FILL_RFQ_BET_IX_DISCRIMINATOR: u8 = 32;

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
      log!("boosted_fill_rfq_bet: accounts mismatch");
      return Err(ProgramError::NotEnoughAccountKeys);
   };

   let (boost_id, ix_body) = split_promo_id_prefix(data, SpammError::InvalidBoost)?;
   let (parsed, signature) = FillRfqBetIxData::decode_with_signature(ix_body)?;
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
      parsed.amount,
      1,
      &[parsed.market_id.operator],
      now,
   )?;
   run_fill_rfq_bet(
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
      parsed,
      signature,
      FillBetStake {
         token_account: user_ata,
         authority: user,
         issuer_sign: None,
         promo_type: PromoType::Boost,
         promo_account: *boost_pda.address(),
         freebet: None,
      },
   )?;
   assert_boost_single_fillers(bet_pda, &boost)?;
   mark_boost_used(boost_pda)
}
