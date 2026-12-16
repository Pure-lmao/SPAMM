//! Update `live_rollback_bucket_secs` on the aggregator config PDA.
//!
//! Accounts: **3**
//! 0. `authority` (signer)
//! 1. `config_pda` (writable)
//! 2. `system_program` (readonly)
//!
//! Data (4 bytes): `live_rollback_bucket_secs: u32` (little-endian seconds, `<= MAX_LIVE_ROLLBACK_BUCKET_SECS`; `0` disables automatic expiry).

use pinocchio::{AccountView, ProgramResult, error::ProgramError, hint::unlikely};
use pinocchio_log::log;

use crate::{
   constants::{MAX_LIVE_ROLLBACK_BUCKET_SECS, U32_LEN},
   helpers::{verify_authority, verify_config_pda, verify_signer},
   state::ConfigPdaData,
};

pub const SET_LIVE_ROLLBACK_BUCKET_SECS_IX_DISCRIMINATOR: u8 = 8;

pub fn process(accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
   let [authority, config_pda, _system_program] = accounts else {
      log!("set_live_rollback_bucket_secs: accounts mismatch");
      return Err(ProgramError::NotEnoughAccountKeys);
   };

   verify_signer(authority)?;
   verify_config_pda(config_pda, false)?;
   verify_authority(authority, config_pda)?;

   if unlikely(data.len() != U32_LEN) {
      log!("set_live_rollback_bucket_secs: data length must be 4");
      return Err(ProgramError::InvalidInstructionData);
   }

   let bucket_secs = u32::from_le_bytes([data[0], data[1], data[2], data[3]]);
   if unlikely(bucket_secs > MAX_LIVE_ROLLBACK_BUCKET_SECS) {
      log!("set_live_rollback_bucket_secs: bucket_secs exceeds maximum");
      return Err(ProgramError::InvalidInstructionData);
   }

   {
      let mut config_data = config_pda.try_borrow_mut()?;
      ConfigPdaData::write_live_rollback_bucket_secs(config_data.as_mut(), bucket_secs)?;
   }

   Ok(())
}
