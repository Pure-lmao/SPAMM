use pinocchio::{account::AccountView, error::ProgramError, hint::unlikely, Address, ProgramResult};
use pinocchio_log::log;
use zeropod::Layout;

use crate::checks::admin_is;
use spamm_aggregator::{
   helpers::verify_signer,
   state::{MmAccountConfig, MM_CONFIG_PDA_HEADER_LEN},
};

pub const SET_RFQ_SIGNER_IX_DISCRIMINATOR: u8 = 101;

pub fn process(program_id: &Address, accounts: &mut [AccountView]) -> ProgramResult {
   let [
      admin,      // `verify_signer`; `admin_is`
      config,     // `admin_is`
      rfq_signer, // pubkey written onto the config; not a PDA
   ] = accounts else {
      log!("set_rfq_signer: accounts");
      return Err(ProgramError::NotEnoughAccountKeys);
   };
   verify_signer(admin)?;
   if unlikely(!admin_is(admin, config, program_id)) {
      log!("set_rfq_signer: admin");
      return Err(ProgramError::IncorrectAuthority);
   }
   let mut body = config.try_borrow_mut()?;
   if unlikely(body.len() < MM_CONFIG_PDA_HEADER_LEN) {
      return Err(ProgramError::InvalidAccountData);
   }
   // SAFETY: header length checked.
   let mm_config_view =
      unsafe { MmAccountConfig::view_unchecked_mut(&mut body[..MM_CONFIG_PDA_HEADER_LEN]) };
   mm_config_view.set_rfq_signer(*rfq_signer.address())?;
   Ok(())
}
