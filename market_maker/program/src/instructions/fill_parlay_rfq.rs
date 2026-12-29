//! CPI entry used by the aggregator for a parlay RFQ fill.
//! Validates config PDA, then transfer from MM ATA.
//!
//! Accounts **(8)** — no market_data:
//! 0. `user`
//! 1. `frontend` (readonly)
//! 2. `config_pda` — aggregator `mm_info` PDA (readonly signer)
//! 3. `mm_config_pda`
//! 4. `mm_token_account`
//! 5. `liability_account`
//! 6. `mint` (readonly)
//! 7. `token_program` (readonly)

use pinocchio::{
   AccountView, Address, ProgramResult, error::ProgramError,
};

use crate::instructions::rfq_helpers::transfer_mm_collateral;
use spamm_aggregator::helpers::verify_invoked_via_aggregator;

pub fn process(program_id: &Address, accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
   let [
      _user,
      _frontend,
      config_pda,
      mm_config_pda,
      mm_token_account,
      liability_account,
      _mint,
      _token_program,
   ] =
      accounts
   else {
      return Err(ProgramError::NotEnoughAccountKeys);
   };

   verify_invoked_via_aggregator(config_pda, program_id)?;

   transfer_mm_collateral(
      program_id,
      mm_config_pda,
      mm_token_account,
      liability_account,
      data,
      "fill_parlay_rfq",
   )
}
