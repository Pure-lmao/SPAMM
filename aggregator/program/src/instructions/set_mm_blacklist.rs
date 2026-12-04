//! Aggregator admin instruction to set `blacklisted` (`0` = active, `1` = blacklisted) on an `mm_info` PDA.
//!
//! Accounts (4):
//! 0. `authority` (signer) — aggregator config authority
//! 1. `our_config_pda` (readonly)
//! 2. `mm_program` (readonly)
//! 3. `mm_info_pda` (writable)
//!
//! Data (1 byte): `blacklisted: u8` (`0` or `1`).

use pinocchio::{error::ProgramError, hint::unlikely, AccountView, ProgramResult};
use pinocchio_log::log;

use crate::{
   helpers::{
      verify_authority, verify_config_pda, verify_mm_info_pda, verify_mm_program_executable,
      verify_signer,
   },
   state::MmInfoHeader,
};

pub const SET_MM_BLACKLIST_IX_DISCRIMINATOR: u8 = 6;

pub fn process(accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
   if unlikely(data.len() != 1 || data[0] > 1) {
      log!("set_mm_blacklist: invalid data (expected 1 byte: 0 or 1)");
      return Err(ProgramError::InvalidInstructionData);
   }
   let blacklisted = data[0];

   let [authority, our_config_pda, mm_program, mm_info_pda] = accounts else {
      log!("set_mm_blacklist: accounts mismatch");
      return Err(ProgramError::NotEnoughAccountKeys);
   };

   verify_signer(authority)?;
   verify_config_pda(our_config_pda, false)?;
   verify_authority(authority, our_config_pda)?;
   verify_mm_program_executable(mm_program)?;
   verify_mm_info_pda(mm_info_pda, mm_program, false)?;

   let mut info_data = mm_info_pda.try_borrow_mut()?;
   MmInfoHeader::write_blacklisted(info_data.as_mut(), blacklisted)?;
   Ok(())
}
