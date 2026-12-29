//! Boosted RFQ fill for a single bet (user pays stake; issuer settles later).
//!
//! Accounts: **15** fixed + **9** MM.
//!
//! **Fixed (15)**
//! 0. `feepayer` (writable signer)
//! 1. `frontend` (readonly; any account)
//! 2. `user` (readonly signer)
//! 3. `user_ata` (writable) — stake source
//! 4. `issuer_pda` (readonly)
//! 5. `issuer_ata` (readonly)
//! 6. `boost_pda` (writable)
//! 7. `bet_pda` (writable)
//! 8. `config_pda` (readonly)
//! 9. `aggregator_program` (readonly) — self-CPI target for Mode 1 `emit_mode1_log`
//! 10. `mint` (readonly)
//! 11. `token_program` (readonly)
//! 12. `rent_sysvar` (readonly)
//! 13. `system_program` (readonly)
//! 14. `clock_sysvar` (readonly)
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
   helpers::{
      assert_boost_single_fillers, mark_boost_used, prepare_boost_fill, verify_self_program,
   },
   instructions::{fill_bet::FillBetStake, fill_rfq_bet::run_fill_rfq_bet},
   state::{FillRfqBetIxData, PromoType, split_promo_id_prefix},
};

pub const BOOSTED_FILL_RFQ_BET_IX_DISCRIMINATOR: u8 = 32;

#[inline(never)]
pub fn process(accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
   let [
      feepayer,
      frontend,
      user,
      user_ata,
      issuer_pda,
      issuer_ata,
      boost_pda,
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
      log!("boosted_fill_rfq_bet: accounts mismatch");
      return Err(ProgramError::NotEnoughAccountKeys);
   };
   verify_self_program(aggregator_program)?;

   let (boost_id, ix_body) = split_promo_id_prefix(data, SpammError::InvalidBoost)?;
   let (parsed, signature) = FillRfqBetIxData::decode_with_signature(ix_body)?;
   let boost = prepare_boost_fill(
      boost_pda,
      issuer_pda,
      issuer_ata,
      user,
      mint,
      token_program,
      clock_sysvar,
      boost_id,
      parsed.amount,
      1,
      &[parsed.market_id.operator],
   )?;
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
         token_account: user_ata,
         authority: user,
         issuer_sign: None,
         promo_type: PromoType::Boost,
         promo_account: *boost_pda.address(),
         freebet: None,
         boost: Some(&boost),
      },
   )?;
   assert_boost_single_fillers(bet_pda, &boost)?;
   mark_boost_used(boost_pda)
}
