//! Close an old `EventResultPda` or `MarketResultPda` after `RESULT_PDA_HOLD_OPEN_SECS`
//! and return rent to `config.authority`. Strictly gated to `config.authority`.
//!
//! Accounts (5):
//! 0. `authority` (writable signer) — `config.authority`; receives closed PDA rent
//! 1. `config_pda` (readonly)
//! 2. `result_pda` (writable)
//! 3. `clock_sysvar` (readonly)
//! 4. `system_program` (readonly)
//!
//! Data: none.

use pinocchio::{AccountView, ProgramResult, error::ProgramError, hint::unlikely};
use pinocchio_log::log;

use crate::{
   constants::RESULT_PDA_HOLD_OPEN_SECS,
   helpers::{
      clock_unix_timestamp_u64, close_pda_return_rent, verify_authority, verify_clock_sysvar,
      verify_config_pda, verify_signer, verify_system_program,
   },
   state::read_result_pda_finalized_at,
};

pub const CLOSE_OLD_RESULT_IX_DISCRIMINATOR: u8 = 106;

pub fn process(accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
   let [authority, config_pda, result_pda, clock_sysvar, system_program] = accounts else {
      log!("close_old_result: accounts mismatch");
      return Err(ProgramError::NotEnoughAccountKeys);
   };

   if unlikely(!data.is_empty()) {
      return Err(ProgramError::InvalidInstructionData);
   }

   verify_signer(authority)?;
   verify_config_pda(config_pda, false)?;
   verify_authority(authority, config_pda)?;
   verify_clock_sysvar(clock_sysvar)?;
   verify_system_program(system_program)?;

   let finalized_at = read_result_pda_finalized_at(result_pda)?;
   let now = clock_unix_timestamp_u64(clock_sysvar)?;
   let ready_at = finalized_at
      .checked_add(RESULT_PDA_HOLD_OPEN_SECS as u64)
      .ok_or(ProgramError::ArithmeticOverflow)?;
   if unlikely(now < ready_at) {
      log!("close_old_result: hold-open cooldown has not elapsed");
      return Err(ProgramError::InvalidInstructionData);
   }

   close_pda_return_rent(result_pda, authority)
}
