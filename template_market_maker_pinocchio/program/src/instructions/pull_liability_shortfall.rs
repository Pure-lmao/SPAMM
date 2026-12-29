use pinocchio::{account::AccountView, error::ProgramError, hint::unlikely, Address, ProgramResult};
use pinocchio_log::log;

use crate::instructions::token::transfer_from_config;
use spamm_aggregator::{
   helpers::verify_invoked_via_aggregator,
   state::{FillRfqIxData, PULL_LIABILITY_SHORTFALL_IX_DISCRIMINATOR},
};

pub fn process(program_id: &Address, accounts: &mut [AccountView], full_data: &[u8]) -> ProgramResult {
   let [
      mm_info_pda,     // aggregator ["mm_info", mm_program] PDA signer
      config,          // aggregator `verify_mm_config_pda`; `transfer_from_config`
      source,          // aggregator `verify_token_account` (owner = config)
      liability,       // aggregator `verify_token_account` (owner = encumbrance)
      _mint,           // aggregator `verify_mint`
      _token_program,  // aggregator `verify_token_program`
   ] = accounts else {
      log!("pull_liability_shortfall: accounts");
      return Err(ProgramError::NotEnoughAccountKeys);
   };
   verify_invoked_via_aggregator(mm_info_pda, program_id)?;
   let ix = FillRfqIxData::decode(full_data)?;
   if unlikely(ix.instruction_discriminator != PULL_LIABILITY_SHORTFALL_IX_DISCRIMINATOR) {
      return Err(ProgramError::InvalidInstructionData);
   }
   transfer_from_config(program_id, config, source, liability, ix.amount_to_send)
}
