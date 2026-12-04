use pinocchio::{AccountView, ProgramResult, error::ProgramError, sysvars::clock::Clock};

use crate::{
   readers::read_u64_le_unchecked,
   state::{MmInfoHeader, other::MmEncumbrancePdaData},
};

/// Token account `amount` field (assumes a verified SPL token account layout).
#[inline(always)]
pub fn get_token_account_balance(token_account: &AccountView) -> Result<u64, ProgramError> {
   const TOKEN_ACCOUNT_AMOUNT_OFFSET: usize = 64;
   Ok(unsafe { read_u64_le_unchecked(token_account.data_ptr(), TOKEN_ACCOUNT_AMOUNT_OFFSET) })
}

/// Outstanding encumbrance on an MM encumbrance PDA.
pub fn get_encumbrance(encumbrance_pda: &AccountView) -> Result<u64, ProgramError> {
   let data = unsafe {
      core::slice::from_raw_parts(encumbrance_pda.data_ptr(), encumbrance_pda.data_len())
   };
   MmEncumbrancePdaData::read_encumbrance(data)
}

/// Open cashout ticket counter on an MM encumbrance PDA.
pub fn get_open_cashout_tickets(encumbrance_pda: &AccountView) -> Result<u32, ProgramError> {
   let data = unsafe {
      core::slice::from_raw_parts(encumbrance_pda.data_ptr(), encumbrance_pda.data_len())
   };
   MmEncumbrancePdaData::read_open_cashout_tickets(data)
}

/// Adjust `open_cashout_tickets` on `encumbrance_pda` by `delta` (`+1` open, `-1` close).
pub fn bump_open_cashout_tickets(encumbrance_pda: &AccountView, delta: i32) -> ProgramResult {
   let cur = get_open_cashout_tickets(encumbrance_pda)?;
   let next = if delta >= 0 {
      cur.checked_add(delta as u32)
   } else {
      cur.checked_sub((-delta) as u32)
   }
   .ok_or(ProgramError::ArithmeticOverflow)?;
   let mut pda = *encumbrance_pda;
   let data = unsafe { core::slice::from_raw_parts_mut(pda.data_mut_ptr(), pda.data_len()) };
   MmEncumbrancePdaData::write_open_cashout_tickets(data, next)
}

/// Open vault counter on an MM info PDA.
pub fn get_open_vaults(mm_info_pda: &AccountView) -> Result<u8, ProgramError> {
   let data = unsafe {
      core::slice::from_raw_parts(mm_info_pda.data_ptr(), mm_info_pda.data_len())
   };
   MmInfoHeader::read_open_vaults(data)
}

/// Adjust `open_vaults` on `mm_info_pda` by `delta` (`+1` open, `-1` close).
pub fn bump_open_vaults(mm_info_pda: &AccountView, delta: i8) -> ProgramResult {
   let cur = get_open_vaults(mm_info_pda)?;
   let next = if delta >= 0 {
      cur.checked_add(delta as u8)
   } else {
      cur.checked_sub((-delta) as u8)
   }
   .ok_or(ProgramError::ArithmeticOverflow)?;
   let mut pda = *mm_info_pda;
   let data = unsafe { core::slice::from_raw_parts_mut(pda.data_mut_ptr(), pda.data_len()) };
   MmInfoHeader::write_open_vaults(data, next)
}

/// Unix timestamp from the clock sysvar account.
#[inline(always)]
pub fn clock_unix_timestamp(clock: &AccountView) -> Result<i64, ProgramError> {
   // SAFETY: clock id verified by caller; account is not mutably borrowed.
   Ok(unsafe { Clock::from_bytes_unchecked(clock.borrow_unchecked()) }.unix_timestamp)
}

/// Unix timestamp as `u32` (errors if out of range).
#[inline(always)]
pub fn clock_unix_timestamp_u32(clock: &AccountView) -> Result<u32, ProgramError> {
   // SAFETY: clock id verified by caller; account is not mutably borrowed.
   let now_i64 = clock_unix_timestamp(clock)?;
   now_i64.try_into().map_err(|_| ProgramError::InvalidAccountData)
}
