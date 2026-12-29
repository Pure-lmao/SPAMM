//! CPI entry used by the aggregator to pull collateral from the MM ATA for a parlay fill.
//!
//! Accounts **(7)** (aggregator order):
//! 0. `user`
//! 1. `config_pda` — aggregator `mm_info` PDA (readonly signer)
//! 2. `mm_config_pda`
//! 3. `mm_token_account`
//! 4. `liability_account`
//! 5. `mint` (readonly)
//! 6. `token_program` (readonly)

use pinocchio::{
   AccountView, Address, ProgramResult, error::ProgramError, hint::{likely, unlikely},
};
use pinocchio_log::log;

use crate::{
   instructions::token_transfer::transfer_mm_config_signed,
   mm_helpers::mm_config_address_ok,
   state::FillParlayQuoteIxPayload,
};
use spamm_aggregator::helpers::verify_invoked_via_aggregator;

pub fn process(program_id: &Address, accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
   let [
      _user,
      config_pda,
      mm_config_pda,
      mm_token_account,
      liability_account,
      _mint,
      _token_program,
   ] = accounts else {
      log!("fill_parlay_quote: accounts mismatch");
      return Err(ProgramError::NotEnoughAccountKeys);
   };

   verify_invoked_via_aggregator(config_pda, program_id)?;

   if unlikely(!mm_config_address_ok(mm_config_pda, program_id)) {
      log!("fill_parlay_quote: mm config pda invalid");
      return Err(ProgramError::InvalidSeeds);
   }

   let ix_data = FillParlayQuoteIxPayload::decode(data)?;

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
