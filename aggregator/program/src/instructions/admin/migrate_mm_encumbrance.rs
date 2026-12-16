//! Temporary migration: resize a legacy 14-byte `MmEncumbrancePda` to the current layout,
//! preserving `discriminator`, `bump`, `encumbrance`, and `open_cashout_tickets`.
//!
//! Accounts (8):
//! 0. `authority` (writable signer) — `config.authority` or `mm_admin`; pays rent top-up
//! 1. `mm_program` (readonly)
//! 2. `mm_config_pda` (readonly)
//! 3. `config_pda` (readonly)
//! 4. `mm_encumbrance_pda` (writable)
//! 5. `mint` (readonly)
//! 6. `rent_sysvar` (readonly)
//! 7. `system_program` (readonly)
//!
//! Data: none.

use pinocchio::{
   AccountView, ProgramResult, address::address_eq, error::ProgramError, hint::unlikely,
};
use pinocchio_log::log;

use crate::{
   ID,
   helpers::{
      derive_encumbrance_pda, top_up_and_resize_pda, verify_authority, verify_config_pda,
      verify_mint, verify_mm_admin, verify_mm_program_executable, verify_rent_sysvar,
      verify_signer, verify_system_program,
   },
   state::{
      MM_ENCUMBRANCE_PDA_DISCRIMINATOR, MM_ENCUMBRANCE_PDA_LEGACY_LEN, MM_ENCUMBRANCE_PDA_LEN,
   },
};

pub const MIGRATE_MM_ENCUMBRANCE_IX_DISCRIMINATOR: u8 = 250;

pub fn process(accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
   let [
      authority,
      mm_program,
      mm_config_pda,
      config_pda,
      mm_encumbrance_pda,
      mint,
      rent_sysvar,
      system_program,
   ] = accounts else {
      log!("migrate_mm_encumbrance: accounts mismatch");
      return Err(ProgramError::NotEnoughAccountKeys);
   };

   if unlikely(!data.is_empty()) {
      return Err(ProgramError::InvalidInstructionData);
   }

   verify_signer(authority)?;
   verify_config_pda(config_pda, false)?;
   verify_mm_program_executable(mm_program)?;
   verify_mint(mint, mint.address())?;
   verify_rent_sysvar(rent_sysvar)?;
   verify_system_program(system_program)?;

   let is_config_auth = verify_authority(authority, config_pda).is_ok();
   if !is_config_auth {
      verify_mm_admin(authority, mm_program, mm_config_pda)?;
   }

   if unlikely(!mm_encumbrance_pda.owned_by(&ID)) {
      return Err(ProgramError::InvalidAccountOwner);
   }
   if unlikely(mm_encumbrance_pda.data_len() != MM_ENCUMBRANCE_PDA_LEGACY_LEN) {
      log!("migrate_mm_encumbrance: expected legacy 14-byte encumbrance pda");
      return Err(ProgramError::InvalidAccountData);
   }

   let bump = {
      let raw = mm_encumbrance_pda.try_borrow()?;
      if unlikely(raw[0] != MM_ENCUMBRANCE_PDA_DISCRIMINATOR) {
         return Err(ProgramError::InvalidAccountData);
      }
      raw[1]
   };
   let expected = derive_encumbrance_pda(mm_program.address(), mint.address(), bump);
   if unlikely(!address_eq(mm_encumbrance_pda.address(), &expected)) {
      return Err(ProgramError::InvalidSeeds);
   }

   top_up_and_resize_pda(
      mm_encumbrance_pda,
      authority,
      rent_sysvar,
      MM_ENCUMBRANCE_PDA_LEN,
   )?;
   {
      let mut raw = mm_encumbrance_pda.try_borrow_mut()?;
      raw[MM_ENCUMBRANCE_PDA_LEGACY_LEN..MM_ENCUMBRANCE_PDA_LEN].fill(0);
   }

   Ok(())
}
