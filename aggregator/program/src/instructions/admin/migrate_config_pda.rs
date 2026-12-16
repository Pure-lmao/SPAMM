//! Temporary migration: resize a legacy 38-byte `ConfigPda` to the current layout,
//! preserving `discriminator`, `status`, `authority`, and `live_cashout_delay`.
//!
//! Accounts (4):
//! 0. `authority` (writable signer) — `config.authority`; pays rent top-up
//! 1. `config_pda` (writable)
//! 2. `rent_sysvar` (readonly)
//! 3. `system_program` (readonly)
//!
//! Data: none.

use pinocchio::{
   AccountView, ProgramResult, address::address_eq, error::ProgramError, hint::unlikely,
};
use pinocchio_log::log;

use crate::{
   ID,
   constants::{CONFIG_PDA, DEFAULT_LIVE_ROLLBACK_BUCKET_SECS},
   helpers::{top_up_and_resize_pda, verify_rent_sysvar, verify_signer, verify_system_program},
   state::{CONFIG_PDA_LEGACY_LEN, CONFIG_PDA_LEN, ConfigPdaData},
};

pub const MIGRATE_CONFIG_PDA_IX_DISCRIMINATOR: u8 = 251;

pub fn process(accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
   let [authority, config_pda, rent_sysvar, system_program] = accounts else {
      log!("migrate_config_pda: accounts mismatch");
      return Err(ProgramError::NotEnoughAccountKeys);
   };

   if unlikely(!data.is_empty()) {
      return Err(ProgramError::InvalidInstructionData);
   }

   verify_signer(authority)?;
   verify_rent_sysvar(rent_sysvar)?;
   verify_system_program(system_program)?;

   if unlikely(!address_eq(config_pda.address(), &CONFIG_PDA)) {
      return Err(ProgramError::InvalidSeeds);
   }
   if unlikely(!config_pda.owned_by(&ID)) {
      return Err(ProgramError::InvalidAccountOwner);
   }
   if unlikely(config_pda.data_len() != CONFIG_PDA_LEGACY_LEN) {
      log!("migrate_config_pda: expected legacy 38-byte config pda");
      return Err(ProgramError::InvalidAccountData);
   }

   let stored_auth = {
      let raw = config_pda.try_borrow()?;
      ConfigPdaData::read_legacy_authority(raw.as_ref())?
   };
   if unlikely(!address_eq(authority.address(), &stored_auth)) {
      return Err(ProgramError::IncorrectAuthority);
   }

   top_up_and_resize_pda(config_pda, authority, rent_sysvar, CONFIG_PDA_LEN)?;
   {
      let mut raw = config_pda.try_borrow_mut()?;
      raw[CONFIG_PDA_LEGACY_LEN..CONFIG_PDA_LEN].fill(0);
      ConfigPdaData::write_live_rollback_bucket_secs(
         raw.as_mut(),
         DEFAULT_LIVE_ROLLBACK_BUCKET_SECS,
      )?;
   }

   Ok(())
}
