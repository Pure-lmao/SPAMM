//! Remove an MM from `mm_list_pda` and close its `mm_info_pda`
//! (mint vaults must be closed first via `close_mm_mint_vault`).
//!
//! Accounts (10):
//! 0. `aggregator_admin` (writable; signer for aggregator-authority path)
//! 1. `mm_admin` (writable; signer for self-deregister path) — receives shrunk `mm_list_pda` + `mm_info_pda` rent
//! 2. `mm_program` (readonly)
//! 3. `mm_config_pda` (readonly)
//! 4. `our_config_pda` (readonly)
//! 5. `mm_list_pda` (writable)
//! 6. `rent_sysvar` (readonly)
//! 7. `system_program` (readonly)
//! 8. `mm_info_pda` (writable)
//! 9. `clock_sysvar` (readonly)
//!
//! Data: none.

use pinocchio::{error::ProgramError, hint::unlikely, AccountView, ProgramResult, Resize};
use pinocchio_log::log;

use crate::{
   helpers::{
      clock_unix_timestamp_u32, close_pda_return_rent, find_mm_program_in_list, get_open_vaults, get_rent, verify_authority, verify_clock_sysvar, verify_config_pda,
      verify_mm_admin, verify_mm_info_pda, verify_mm_list_pda, verify_mm_program_executable,
      verify_rent_sysvar, verify_system_program,
   },
   state::{
      MmListPdaData, MM_LIST_ENTRY_LEN,
      MmInfo, MmInfoHeader, MM_LIST_HEADER_LEN,
   },
};

pub const DEREGISTER_MM_IX_DISCRIMINATOR: u8 = 3;

fn remove_mm_from_list(
   mm_list_pda: &mut AccountView,
   lamport_recipient: &mut AccountView,
   rent_sysvar: &AccountView,
   idx: usize,
   number_of_mms: usize,
) -> ProgramResult {
   if number_of_mms == 0 {
      log!("deregister_mm: mm_list is empty");
      return Err(ProgramError::InvalidAccountData);
   }

   let new_count = number_of_mms - 1;
   {
      let mut list_data = mm_list_pda.try_borrow_mut()?;
      if idx + 1 < number_of_mms {
         let last_off = MM_LIST_HEADER_LEN + (number_of_mms - 1) * MM_LIST_ENTRY_LEN;
         let idx_off = MM_LIST_HEADER_LEN + idx * MM_LIST_ENTRY_LEN;
         let ptr = list_data.as_mut_ptr();
         unsafe {
            core::ptr::copy_nonoverlapping(
               ptr.add(last_off),
               ptr.add(idx_off),
               MM_LIST_ENTRY_LEN,
            );
         }
      }
      MmListPdaData::write_number_of_mms(list_data.as_mut(), new_count as u16)?;
   }

   let new_len = MM_LIST_HEADER_LEN
      .checked_add(
         new_count
            .checked_mul(MM_LIST_ENTRY_LEN)
            .ok_or(ProgramError::ArithmeticOverflow)?,
      )
      .ok_or(ProgramError::ArithmeticOverflow)?;
   let new_rent = get_rent(rent_sysvar, new_len as u64)?;
   let cur_lamports = mm_list_pda.lamports();
   if cur_lamports > new_rent {
      let sweep = cur_lamports - new_rent;
      let recipient_lamports = lamport_recipient.lamports();
      mm_list_pda.set_lamports(new_rent);
      lamport_recipient.set_lamports(recipient_lamports + sweep);
   }
   mm_list_pda.resize(new_len)?;

   Ok(())
}

pub fn process(accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
   let [
      aggregator_admin,
      mm_admin,
      mm_program,
      mm_config_pda,
      our_config_pda,
      mm_list_pda,
      rent_sysvar,
      system_program,
      mm_info_pda,
      clock_sysvar,
   ] = accounts
   else {
      log!("deregister_mm: accounts mismatch");
      return Err(ProgramError::NotEnoughAccountKeys);
   };

   if unlikely(!data.is_empty()) {
      log!("deregister_mm: instruction data must be empty");
      return Err(ProgramError::InvalidInstructionData);
   }

   verify_config_pda(our_config_pda, false)?;
   let agg_signed = aggregator_admin.is_signer();
   let mm_signed = mm_admin.is_signer();
   if agg_signed {
      verify_authority(aggregator_admin, our_config_pda)?;
   } else {
      verify_mm_program_executable(mm_program)?;
      verify_mm_admin(mm_admin, mm_program, mm_config_pda)?;
   }
   if unlikely(!agg_signed && !mm_signed) {
      log!("deregister_mm: aggregator admin or mm admin must sign");
      return Err(ProgramError::MissingRequiredSignature);
   }
   verify_rent_sysvar(rent_sysvar)?;
   verify_system_program(system_program)?;
   verify_clock_sysvar(clock_sysvar)?;
   verify_mm_list_pda(mm_list_pda)?;
   verify_mm_info_pda(mm_info_pda, mm_program, false)?;

   let open_vaults = get_open_vaults(mm_info_pda)?;
   if unlikely(open_vaults != 0) {
      log!("deregister_mm: open_vaults must be zero");
      return Err(ProgramError::InvalidAccountData);
   }

   let now = clock_unix_timestamp_u32(clock_sysvar)?;
   {
      let info_data = mm_info_pda.try_borrow()?;
      if unlikely(!agg_signed && MmInfoHeader::read_blacklisted(info_data.as_ref())? != 0) {
         log!("deregister_mm: blacklisted mm requires aggregator authority");
         return Err(ProgramError::IncorrectAuthority);
      }
      if unlikely(MmInfo::has_active_lines_in_account(info_data.as_ref(), now)?) {
         log!("deregister_mm: active rfq maker_salts remain");
         return Err(ProgramError::InvalidAccountData);
      }
   }

   let (idx, number_of_mms) = find_mm_program_in_list(mm_list_pda, mm_program.address())?;
   remove_mm_from_list(mm_list_pda, mm_admin, rent_sysvar, idx, number_of_mms)?;
   close_pda_return_rent(mm_info_pda, mm_admin)?;

   Ok(())
}
