//! Self-CPI event emission instruction (`153`) for Mode 1 `NV1L` records.
//!
//! Emitting `NV1L` records as CPI instruction data stores them in
//! `tx.meta.innerInstructions`, immune to Solana's 10 KB `logMessages` truncation cap.

use pinocchio::{
   AccountView, ProgramResult, address::address_eq, error::ProgramError, hint::unlikely,
};

use crate::constants::CONFIG_PDA;

pub const EMIT_MODE1_LOG_IX_DISCRIMINATOR: u8 = 153;

#[inline(always)]
pub fn process(accounts: &[AccountView], _data: &[u8]) -> ProgramResult {
   let [event_authority] = accounts else {
      return Err(ProgramError::NotEnoughAccountKeys);
   };
   if unlikely(!event_authority.is_signer()) {
      return Err(ProgramError::MissingRequiredSignature);
   }
   if unlikely(!address_eq(event_authority.address(), &CONFIG_PDA)) {
      return Err(ProgramError::InvalidAccountData);
   }
   Ok(())
}
