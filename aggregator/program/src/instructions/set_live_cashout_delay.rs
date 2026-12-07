//! Update `live_cashout_delay` on the aggregator config PDA.
//!
//! Accounts: **3**
//! 0. `authority` (signer)
//! 1. `config_pda` (writable)
//! 2. `system_program` (readonly) — placeholder (avoid 2-account doppler hot path)
//!
//! Data (4 bytes): `live_cashout_delay: u32` (little-endian seconds, `<= MAX_LIVE_CASHOUT_DELAY`).

use pinocchio::{error::ProgramError, hint::unlikely, AccountView, ProgramResult};
use pinocchio_log::log;

use crate::{
   constants::{MAX_LIVE_CASHOUT_DELAY, U32_LEN},
   helpers::{verify_authority, verify_config_pda, verify_signer},
   state::ConfigPdaData,
};

pub const SET_LIVE_CASHOUT_DELAY_IX_DISCRIMINATOR: u8 = 7;

pub fn process(accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
   let [authority, config_pda, _system_program] = accounts else {
      log!("set_live_cashout_delay: accounts mismatch");
      return Err(ProgramError::NotEnoughAccountKeys);
   };

   verify_signer(authority)?;
   verify_config_pda(config_pda, false)?;
   verify_authority(authority, config_pda)?;

   if unlikely(data.len() != U32_LEN) {
      log!("set_live_cashout_delay: data length must be 4");
      return Err(ProgramError::InvalidInstructionData);
   }

   let delay = u32::from_le_bytes([data[0], data[1], data[2], data[3]]);
   if unlikely(delay > MAX_LIVE_CASHOUT_DELAY) {
      log!("set_live_cashout_delay: delay exceeds maximum");
      return Err(ProgramError::InvalidInstructionData);
   }

   {
      let mut config_data = config_pda.try_borrow_mut()?;
      ConfigPdaData::write_live_cashout_delay(config_data.as_mut(), delay)?;
   }

   Ok(())
}
