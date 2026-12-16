//! Add or remove a market operator on the config's approved-netting-operators list.
//!
//! Accounts (2):
//! 0. `authority` (signer) — `config.authority`
//! 1. `config_pda` (writable)
//!
//! Data (33 bytes): `operator: Address (32B)` + `approved: u8 (0 | 1)`.

use pinocchio::{AccountView, ProgramResult, error::ProgramError, hint::unlikely};
use pinocchio_log::log;

use crate::{
   constants::ADDRESS_LEN,
   helpers::{verify_authority, verify_config_pda, verify_signer},
   readers::read_address_ref_unchecked,
   state::ConfigPdaData,
};

pub const SET_NETTING_OPERATOR_APPROVED_IX_DISCRIMINATOR: u8 = 134;

pub fn process(accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
   let [authority, config_pda] = accounts else {
      log!("set_netting_operator_approved: accounts mismatch");
      return Err(ProgramError::NotEnoughAccountKeys);
   };

   if unlikely(data.len() != ADDRESS_LEN + 1) {
      log!("set_netting_operator_approved: data len mismatch");
      return Err(ProgramError::InvalidInstructionData);
   }

   let approved_byte = data[ADDRESS_LEN];
   if unlikely(approved_byte > 1) {
      log!("set_netting_operator_approved: approved must be 0 or 1");
      return Err(ProgramError::InvalidInstructionData);
   }
   let approved = approved_byte == 1;
   // SAFETY: `data.len() == ADDRESS_LEN + 1`.
   let operator = unsafe { read_address_ref_unchecked(data.as_ptr(), 0) };

   verify_signer(authority)?;
   verify_config_pda(config_pda, false)?;
   verify_authority(authority, config_pda)?;

   let mut raw = config_pda.try_borrow_mut()?;
   ConfigPdaData::set_netting_operator_approved(raw.as_mut(), operator, approved)
}
