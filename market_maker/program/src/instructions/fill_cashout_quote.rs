//! MM `fill_cashout_quote` (disc 141): transfer `amount_to_send` from MM ATA to payment dest.
//!
//! Accounts **(9)** — match aggregator:
//! 0. `user` (readonly)
//! 1. `config_pda` — aggregator `mm_info` PDA (readonly signer)
//! 2. `mm_market_data_pda` (writable)
//! 3. `mm_event_state_pda` (writable)
//! 4. `mm_config_pda` (writable)
//! 5. `mm_token_account` (writable)
//! 6. `payment_dest` (writable)
//! 7. `mint` (readonly)
//! 8. `token_program` (readonly)

use pinocchio::{
   AccountView, Address, ProgramResult, error::ProgramError, hint::{likely, unlikely},
};
use pinocchio_log::log;

use crate::{
   instructions::token_transfer::transfer_mm_config_signed,
   mm_helpers::mm_config_address_ok,
   state::FillCashoutQuoteIxPayload,
};
use spamm_aggregator::helpers::verify_invoked_via_aggregator;

pub fn process(program_id: &Address, accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
   let [
      _user,
      config_pda,
      _mm_market_data,
      _mm_event_state,
      mm_config_pda,
      mm_token_account,
      payment_dest,
      _mint,
      _token_program,
   ] = accounts else {
      log!("fill_cashout_quote: accounts mismatch");
      return Err(ProgramError::NotEnoughAccountKeys);
   };

   verify_invoked_via_aggregator(config_pda, program_id)?;

   if unlikely(!mm_config_address_ok(mm_config_pda, program_id)) {
      return Err(ProgramError::InvalidSeeds);
   }

   let ix_data = FillCashoutQuoteIxPayload::decode(data)?;

   if likely(ix_data.amount_to_send > 0) {
      transfer_mm_config_signed(
         program_id,
         mm_config_pda,
         mm_token_account,
         payment_dest,
         ix_data.amount_to_send,
      )?;
   }

   Ok(())
}
