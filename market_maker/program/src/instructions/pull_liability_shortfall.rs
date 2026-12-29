//! CPI entry used by the aggregator (`finalize_proof_session`) to pull a late-rollback
//! collateral shortfall from the MM's collateral ATA into its liability ATA.
//!
//! Accounts **(6)**:
//! 0. `mm_info_pda` — aggregator `["mm_info", mm_program]` PDA (readonly signer)
//! 1. `mm_config_pda` (writable)
//! 2. `mm_token_account` (writable)
//! 3. `liability_account` (writable)
//! 4. `mint` (readonly)
//! 5. `token_program` (readonly)

use pinocchio::{AccountView, Address, ProgramResult, error::ProgramError};

use crate::instructions::rfq_helpers::transfer_mm_collateral;
use spamm_aggregator::helpers::verify_invoked_via_aggregator;

pub fn process(program_id: &Address, accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
   let [
      mm_info_pda,
      mm_config_pda,
      mm_token_account,
      liability_account,
      _mint,
      _token_program,
   ] = accounts else {
      return Err(ProgramError::NotEnoughAccountKeys);
   };

   verify_invoked_via_aggregator(mm_info_pda, program_id)?;

   transfer_mm_collateral(
      program_id,
      mm_config_pda,
      mm_token_account,
      liability_account,
      data,
      "pull_liability_shortfall",
   )
}
