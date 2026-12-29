//! Transfer `ConfigPda.authority` to a new address provided in the account list.
//!
//! Accounts (3):
//! 0. `authority` (readonly signer) — current `config.authority`
//! 1. `new_authority` (readonly) — new authority address (must be non-default)
//! 2. `config_pda` (writable) — `["config"]`
//!
//! Data: none.

use pinocchio::{
   AccountView, Address, ProgramResult, address::address_eq, error::ProgramError, hint::unlikely,
};
use pinocchio_log::log;

use crate::{
   helpers::{verify_authority, verify_config_pda, verify_signer},
   state::ConfigPdaData,
};

pub const TRANSFER_AUTHORITY_IX_DISCRIMINATOR: u8 = 9;

pub fn process(accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
   let [authority, new_authority, config_pda] = accounts else {
      log!("transfer_authority: accounts mismatch");
      return Err(ProgramError::NotEnoughAccountKeys);
   };

   if unlikely(!data.is_empty()) {
      log!("transfer_authority: instruction data must be empty");
      return Err(ProgramError::InvalidInstructionData);
   }

   verify_signer(authority)?;
   verify_config_pda(config_pda, false)?;
   verify_authority(authority, config_pda)?;

   if unlikely(address_eq(new_authority.address(), &Address::default())) {
      log!("transfer_authority: new_authority cannot be zero address");
      return Err(ProgramError::InvalidAccountData);
   }

   let mut config_data = config_pda.try_borrow_mut()?;
   ConfigPdaData::write_authority(config_data.as_mut(), new_authority.address())?;
   Ok(())
}
