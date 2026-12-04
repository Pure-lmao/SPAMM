//! Append an MM program id to `mm_list_pda` and create its `mm_info_pda` (`blacklisted = 1`).
//!
//! Accounts (10):
//! 0. `mm_admin` (writable signer)
//! 1. `mm_program` (readonly)
//! 2. `mm_config_pda` (readonly)
//! 3. `our_config_pda` (readonly)
//! 4. `mm_list_pda` (writable)
//! 5. `rent_sysvar` (readonly)
//! 6. `system_program` (readonly)
//! 7. `mm_quote_buffer` (readonly)
//! 8. `mm_parlay_quote_buffer` (readonly)
//! 9. `mm_info_pda` (writable)
//!
//! Data: none.

use pinocchio::{
   address::address_eq,
   cpi::{Seed, Signer},
   error::ProgramError,
   hint::unlikely,
   AccountView, ProgramResult, Resize,
};
use pinocchio_log::log;
use pinocchio_system::instructions::Transfer;

use crate::{
   helpers::{
      create_pda_account, ensure_mm_program_not_in_list, ensure_pda_unused, find_mm_info_pda,
      get_rent, verify_config_pda, verify_mm_admin, verify_mm_list_pda,
      verify_mm_program_executable, verify_parlay_quote_buffer, verify_quote_buffer,
      verify_rent_sysvar, verify_signer, verify_system_program,
   },
   state::{
      other::{MmListPdaData, MM_LIST_ENTRY_LEN},
      MmInfo, RfqRegisterLine, MM_INFO_DISCRIMINATOR, MM_INFO_LEN, MM_INFO_RFQ_LINES, MM_INFO_SEED,
      MM_LIST_HEADER_LEN,
   },
   writers::write_arbitrary_bytes_unchecked,
   ID,
};

pub const REGISTER_MM_IX_DISCRIMINATOR: u8 = 2;

pub fn process(accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
   let [
      mm_admin,
      mm_program,
      mm_config_pda,
      our_config_pda,
      mm_list_pda,
      rent_sysvar,
      system_program,
      mm_quote_buffer,
      mm_parlay_quote_buffer,
      mm_info_pda,
   ] = accounts
   else {
      log!("register_mm: accounts mismatch");
      return Err(ProgramError::NotEnoughAccountKeys);
   };

   if unlikely(!data.is_empty()) {
      log!("register_mm: instruction data must be empty");
      return Err(ProgramError::InvalidInstructionData);
   }

   verify_signer(mm_admin)?;
   verify_mm_program_executable(mm_program)?;
   verify_mm_admin(mm_admin, mm_program, mm_config_pda)?;
   verify_rent_sysvar(rent_sysvar)?;
   verify_system_program(system_program)?;
   verify_config_pda(our_config_pda, false)?;
   verify_mm_list_pda(mm_list_pda)?;
   if unlikely(!verify_quote_buffer(mm_quote_buffer, mm_program)) {
      log!("register_mm: quote buffer is invalid");
      return Err(ProgramError::InvalidAccountData);
   }
   if unlikely(!verify_parlay_quote_buffer(mm_parlay_quote_buffer, mm_program)) {
      log!("register_mm: parlay quote buffer is invalid");
      return Err(ProgramError::InvalidAccountData);
   }
   ensure_pda_unused(mm_info_pda, "register_mm")?;

   let (expected_info, info_bump) = find_mm_info_pda(mm_program.address());
   if unlikely(!address_eq(mm_info_pda.address(), &expected_info)) {
      log!("register_mm: mm_info pda mismatch");
      return Err(ProgramError::InvalidSeeds);
   }

   let number_of_mms = ensure_mm_program_not_in_list(mm_list_pda, mm_program.address())?;

   let expected_len = MM_LIST_HEADER_LEN
      .checked_add(
         number_of_mms
            .checked_mul(MM_LIST_ENTRY_LEN)
            .ok_or(ProgramError::ArithmeticOverflow)?,
      )
      .ok_or(ProgramError::ArithmeticOverflow)?;
   let new_len = expected_len
      .checked_add(MM_LIST_ENTRY_LEN)
      .ok_or(ProgramError::ArithmeticOverflow)?;
   let new_rent = get_rent(rent_sysvar, new_len as u64)?;
   let cur_lamports = mm_list_pda.lamports();
   if new_rent > cur_lamports {
      Transfer {
         from: mm_admin,
         to: mm_list_pda,
         lamports: new_rent - cur_lamports,
      }
      .invoke()?;
   }

   mm_list_pda.resize(new_len)?;

   let addr_off = MM_LIST_HEADER_LEN + number_of_mms * MM_LIST_ENTRY_LEN;
   let mm_addr = mm_program.address().as_ref();
   {
      let mut list_data = mm_list_pda.try_borrow_mut()?;
      unsafe {
         write_arbitrary_bytes_unchecked(list_data.as_mut_ptr(), addr_off, mm_addr);
      }
      MmListPdaData::write_number_of_mms(list_data.as_mut(), (number_of_mms + 1) as u16)?;
   }

   let bump_seed = [info_bump];
   let info_seeds = [
      Seed::from(MM_INFO_SEED),
      Seed::from(mm_program.address().as_ref()),
      Seed::from(&bump_seed),
   ];
   let info_signers = [Signer::from(&info_seeds)];
   let info_space = MM_INFO_LEN as u64;
   create_pda_account(
      mm_admin,
      mm_info_pda,
      get_rent(rent_sysvar, info_space)?,
      info_space,
      &ID,
      &info_signers,
   )?;

   let info = MmInfo {
      discriminator: MM_INFO_DISCRIMINATOR,
      bump: info_bump,
      blacklisted: 1,
      open_vaults: 0,
      lines: [RfqRegisterLine::empty(); MM_INFO_RFQ_LINES],
   };
   {
      let mut acc_data = mm_info_pda.try_borrow_mut()?;
      info.write_to_account(acc_data.as_mut())?;
   }

   Ok(())
}
