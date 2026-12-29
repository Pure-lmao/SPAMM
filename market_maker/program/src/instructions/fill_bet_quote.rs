//! CPI entry used by the aggregator to fill a leg after quotes are sorted.
//! Validates aggregator signer + MM config PDA, then transfers collateral from MM ATA.
//!
//! Accounts **(9)** (aggregator order):
//! 0. `user`
//! 1. `config_pda` — aggregator `mm_info` PDA (readonly signer)
//! 2. `mm_market_data_pda` — writable; unused here (MM may write on fill)
//! 3. `mm_event_state_pda` — writable, unverified; unused here (MM may write the tail on fill)
//! 4. `mm_config_pda`
//! 5. `mm_token_account` — SPL authority must be the config PDA (`init_program`)
//! 6. `liability_account`
//! 7. `mint` (readonly)
//! 8. `token_program` (readonly)

use pinocchio::{
   AccountView, Address, ProgramResult, error::ProgramError, hint::{likely, unlikely},
};
use pinocchio_log::log;

use crate::{
   instructions::token_transfer::transfer_mm_config_signed,
   mm_helpers::mm_config_address_ok,
   state::FillBetQuoteIxPayload,
};
use spamm_aggregator::helpers::verify_invoked_via_aggregator;

pub fn process(program_id: &Address, accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
   let [
      _user,
      config_pda,
      _mm_market_data_pda,
      _mm_event_state_pda,
      mm_config_pda,
      mm_token_account,
      liability_account,
      _mint,
      _token_program,
   ] = accounts else {
      log!("fill_bet_quote: accounts mismatch");
      return Err(ProgramError::NotEnoughAccountKeys);
   };

   verify_invoked_via_aggregator(config_pda, program_id)?;

   if unlikely(!mm_config_address_ok(mm_config_pda, program_id)) {
      log!("fill_bet_quote: mm config pda invalid");
      return Err(ProgramError::InvalidSeeds);
   }

   let ix_data = FillBetQuoteIxPayload::decode(data)?;

   if likely(ix_data.amount_to_send > 0) {
      transfer_mm_config_signed(
         program_id,
         mm_config_pda,
         mm_token_account,
         liability_account,
         ix_data.amount_to_send,
      )?;
   }

   Ok(())
}
