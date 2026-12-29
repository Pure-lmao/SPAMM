use pinocchio::{account::AccountView, error::ProgramError, hint::unlikely, Address, ProgramResult};
use pinocchio_log::log;

use crate::instructions::token::transfer_from_config;
use spamm_aggregator::{
   helpers::verify_invoked_via_aggregator,
   state::{FillRfqIxData, FILL_CASHOUT_RFQ_IX_DISCRIMINATOR},
};

pub fn process(
   program_id: &Address,
   accounts: &mut [AccountView],
   full_data: &[u8],
) -> ProgramResult {
   let [
      _user,
      _frontend,
      mm_info_pda,
      _market,
      _event_state,
      config,
      source,
      payment_dest,
      _mint,
      _token_program,
   ] = accounts else {
      log!("fill_cashout_rfq: accounts");
      return Err(ProgramError::NotEnoughAccountKeys);
   };
   verify_invoked_via_aggregator(mm_info_pda, program_id)?;
   let ix = FillRfqIxData::decode(full_data)?;
   if unlikely(ix.instruction_discriminator != FILL_CASHOUT_RFQ_IX_DISCRIMINATOR) {
      return Err(ProgramError::InvalidInstructionData);
   }
   transfer_from_config(
      program_id,
      config,
      source,
      payment_dest,
      ix.amount_to_send,
   )
}
