//! Migration instruction for existing online market makers (disc 253; temporary):
//! creates `mm_info_pda` (`["mm_info", mm_program]`), sets `open_vaults` from the verified
//! `(mint, mm_encumbrance_pda)` pairs, copies any RFQ lines from the legacy
//! `["rfq_register", mm_program]` PDA, and closes the legacy RFQ register PDA if present.
//!
//! Accounts: **8** fixed + **2 × M** (`mint`, `mm_encumbrance_pda`) pairs.
//! 0. `authority` (writable signer) — aggregator config authority
//! 1. `mm_program` (readonly)
//! 2. `our_config_pda` (readonly)
//! 3. `mm_list_pda` (readonly)
//! 4. `mm_info_pda` (writable)
//! 5. `legacy_rfq_register_pda` (writable) — existing `["rfq_register", mm_program]` PDA or `system_program`
//! 6. `rent_sysvar` (readonly)
//! 7. `system_program` (readonly)
//! Rest (2 × M): `(mint [readonly], mm_encumbrance_pda [readonly])`
//!
//! Data (1 byte): `blacklisted: u8` (`0` = active, `1` = blacklisted).

use pinocchio::{
   address::address_eq,
   cpi::{Seed, Signer},
   error::ProgramError,
   hint::unlikely,
   AccountView, ProgramResult,
};
use pinocchio_log::log;
use pinocchio_system::ID as SYSTEM_ID;
use zeropod::{Layout, ZeroPod};

use crate::{
   helpers::{
      close_pda_return_rent, create_pda_account, ensure_pda_unused, find_mm_info_pda,
      find_mm_program_in_list, get_rent, verify_authority, verify_config_pda,
      verify_legacy_rfq_register_pda, verify_mint, verify_mm_encumbrance_pda, verify_mm_list_pda,
      verify_mm_program_executable, verify_rent_sysvar, verify_signer, verify_system_program,
   },
   state::{
      LEGACY_RFQ_REGISTER_HEADER_LEN, MM_INFO_DISCRIMINATOR, MM_INFO_LEN, MM_INFO_RFQ_LINES,
      MM_INFO_SEED, MmInfo, RFQ_REGISTER_LINE_LEN, RfqRegisterLine,
   },
   ID,
};

pub const CREATE_MM_AUTH_IX_DISCRIMINATOR: u8 = 253;

pub fn process(accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
   if unlikely(data.len() != 1 || data[0] > 1) {
      log!("create_mm_auth: invalid data (expected 1 byte: 0 or 1)");
      return Err(ProgramError::InvalidInstructionData);
   }
   let blacklisted = data[0];

   let [
      authority,
      mm_program,
      our_config_pda,
      mm_list_pda,
      mm_info_pda,
      legacy_rfq_register_pda,
      rent_sysvar,
      system_program,
      vault_pairs @ ..,
   ] = accounts
   else {
      log!("create_mm_auth: accounts mismatch");
      return Err(ProgramError::NotEnoughAccountKeys);
   };

   if unlikely(vault_pairs.len() % 2 != 0) {
      log!("create_mm_auth: vault_pairs must be (mint, encumbrance) pairs");
      return Err(ProgramError::NotEnoughAccountKeys);
   }
   let num_vaults = vault_pairs.len() / 2;
   let open_vaults: u8 = num_vaults
      .try_into()
      .map_err(|_| ProgramError::InvalidInstructionData)?;

   verify_signer(authority)?;
   verify_config_pda(our_config_pda, false)?;
   verify_authority(authority, our_config_pda)?;
   verify_mm_program_executable(mm_program)?;
   verify_mm_list_pda(mm_list_pda)?;
   find_mm_program_in_list(mm_list_pda, mm_program.address())?;
   verify_rent_sysvar(rent_sysvar)?;
   verify_system_program(system_program)?;
   ensure_pda_unused(mm_info_pda, "create_mm_auth")?;

   let (expected_info, bump) = find_mm_info_pda(mm_program.address());
   if unlikely(!address_eq(mm_info_pda.address(), &expected_info)) {
      log!("create_mm_auth: mm_info pda mismatch");
      return Err(ProgramError::InvalidSeeds);
   }

   // Reject duplicate mints across vault pairs and verify each encumbrance PDA.
   for i in 0..num_vaults {
      let mint_i = *vault_pairs[i * 2].address();
      for j in 0..i {
         if unlikely(address_eq(&mint_i, vault_pairs[j * 2].address())) {
            log!("create_mm_auth: duplicate mint");
            return Err(ProgramError::InvalidInstructionData);
         }
      }
      verify_mint(&vault_pairs[i * 2], &mint_i)?;
      if verify_mm_encumbrance_pda(&vault_pairs[i * 2 + 1], mm_program, &mint_i).is_none() {
         log!("create_mm_auth: invalid encumbrance pda");
         return Err(ProgramError::InvalidAccountData);
      }
   }

   // Copy RFQ lines from legacy register if present, then close it.
   let mut lines = [RfqRegisterLine::empty(); MM_INFO_RFQ_LINES];
   let close_legacy = !address_eq(legacy_rfq_register_pda.address(), &SYSTEM_ID);
   if close_legacy {
      if unlikely(!verify_legacy_rfq_register_pda(
         legacy_rfq_register_pda,
         mm_program,
      )) {
         log!("create_mm_auth: invalid legacy rfq register pda");
         return Err(ProgramError::InvalidAccountData);
      }
      let raw = legacy_rfq_register_pda.try_borrow()?;
      let buf = raw.as_ref();
      for i in 0..MM_INFO_RFQ_LINES {
         let off = LEGACY_RFQ_REGISTER_HEADER_LEN + i * RFQ_REGISTER_LINE_LEN;
         let view =
            unsafe { RfqRegisterLine::view_unchecked(&buf[off..off + RFQ_REGISTER_LINE_LEN]) };
         lines[i] = RfqRegisterLine::own(view);
      }
      drop(raw);
   }

   let bump_seed = [bump];
   let signer_seeds = [
      Seed::from(MM_INFO_SEED),
      Seed::from(mm_program.address().as_ref()),
      Seed::from(&bump_seed),
   ];
   let signers = [Signer::from(&signer_seeds)];

   let space = MM_INFO_LEN as u64;
   create_pda_account(
      authority,
      mm_info_pda,
      get_rent(rent_sysvar, space)?,
      space,
      &ID,
      &signers,
   )?;

   let info = MmInfo {
      discriminator: MM_INFO_DISCRIMINATOR,
      bump,
      blacklisted,
      open_vaults,
      lines,
   };
   {
      let mut acc_data = mm_info_pda.try_borrow_mut()?;
      info.write_to_account(acc_data.as_mut())?;
   }

   if close_legacy {
      close_pda_return_rent(legacy_rfq_register_pda, authority)?;
   }

   Ok(())
}
