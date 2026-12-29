use pinocchio::{account::AccountView, error::ProgramError, hint::unlikely, Address, ProgramResult};
use pinocchio_log::log;
use zeropod::Layout;

use crate::checks::admin_is;
use spamm_aggregator::{
   helpers::verify_signer,
   state::{MmAccountConfig, MM_CONFIG_PDA_HEADER_LEN},
};

pub const SET_ALLOW_RFQ_WITHOUT_PDAS_IX_DISCRIMINATOR: u8 = 103;

pub fn process(program_id: &Address, accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
   if unlikely(data.len() != 1 || data[0] > 1) {
      log!("set_allow_rfq_without_pdas: data");
      return Err(ProgramError::InvalidInstructionData);
   }
   let [
      admin,  // `verify_signer`; `admin_is`
      config, // `admin_is`
   ] = accounts else {
      log!("set_allow_rfq_without_pdas: accounts");
      return Err(ProgramError::NotEnoughAccountKeys);
   };
   verify_signer(admin)?;
   if unlikely(!admin_is(admin, config, program_id)) {
      log!("set_allow_rfq_without_pdas: admin");
      return Err(ProgramError::IncorrectAuthority);
   }
   let mut body = config.try_borrow_mut()?;
   if unlikely(body.len() < MM_CONFIG_PDA_HEADER_LEN) {
      return Err(ProgramError::InvalidAccountData);
   }
   // SAFETY: header length checked.
   let mm_config_view =
      unsafe { MmAccountConfig::view_unchecked_mut(&mut body[..MM_CONFIG_PDA_HEADER_LEN]) };
   mm_config_view.set_allow_rfq_without_pdas(data[0] == 1)?;
   Ok(())
}
