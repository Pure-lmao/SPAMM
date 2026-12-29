use pinocchio::{AccountView, Address, ProgramResult, error::ProgramError, sysvars::clock::Clock};

use crate::{
   readers::read_u64_le_unchecked,
   state::{ConfigPdaData, MmInfoHeader, MmEncumbrancePdaData},
};

/// Token account `amount` field (assumes a verified SPL token account layout).
#[inline(always)]
pub fn get_token_account_balance(token_account: &AccountView) -> Result<u64, ProgramError> {
   const TOKEN_ACCOUNT_AMOUNT_OFFSET: usize = 64;
   Ok(unsafe { read_u64_le_unchecked(token_account.data_ptr(), TOKEN_ACCOUNT_AMOUNT_OFFSET) })
}

/// Total outstanding encumbrance (`encumbrance_mode0 + encumbrance_mode1`) on an MM encumbrance PDA.
pub fn get_encumbrance(encumbrance_pda: &AccountView) -> Result<u64, ProgramError> {
   let data = unsafe {
      core::slice::from_raw_parts(encumbrance_pda.data_ptr(), encumbrance_pda.data_len())
   };
   MmEncumbrancePdaData::read_total_encumbrance(data)
}

/// Mode 0 encumbrance on an MM encumbrance PDA.
pub fn get_encumbrance_mode0(encumbrance_pda: &AccountView) -> Result<u64, ProgramError> {
   let data = unsafe {
      core::slice::from_raw_parts(encumbrance_pda.data_ptr(), encumbrance_pda.data_len())
   };
   MmEncumbrancePdaData::read_encumbrance_mode0(data)
}

/// Mode 1 encumbrance on an MM encumbrance PDA.
pub fn get_encumbrance_mode1(encumbrance_pda: &AccountView) -> Result<u64, ProgramError> {
   let data = unsafe {
      core::slice::from_raw_parts(encumbrance_pda.data_ptr(), encumbrance_pda.data_len())
   };
   MmEncumbrancePdaData::read_encumbrance_mode1(data)
}

/// Open cashout ticket counter on an MM encumbrance PDA.
pub fn get_open_cashout_tickets(encumbrance_pda: &AccountView) -> Result<u32, ProgramError> {
   let data = unsafe {
      core::slice::from_raw_parts(encumbrance_pda.data_ptr(), encumbrance_pda.data_len())
   };
   MmEncumbrancePdaData::read_open_cashout_tickets(data)
}

/// Vault netting mode (`0` = grids/staircases, `1` = streaming proofs, `2` = hybrid).
pub fn get_portfolio_mode(encumbrance_pda: &AccountView) -> Result<u8, ProgramError> {
   let data = unsafe {
      core::slice::from_raw_parts(encumbrance_pda.data_ptr(), encumbrance_pda.data_len())
   };
   MmEncumbrancePdaData::read_portfolio_mode(data)
}

/// Gross open total payout (`stake + reserved_profit`) tracked in Mode 1.
pub fn get_open_total_payout_mode1(encumbrance_pda: &AccountView) -> Result<u64, ProgramError> {
   let data = unsafe {
      core::slice::from_raw_parts(encumbrance_pda.data_ptr(), encumbrance_pda.data_len())
   };
   MmEncumbrancePdaData::read_open_total_payout_mode1(data)
}

/// Configured live rollback bucket size (seconds) on `config_pda`.
pub fn get_live_rollback_bucket_secs(config_pda: &AccountView) -> Result<u32, ProgramError> {
   let data = unsafe { core::slice::from_raw_parts(config_pda.data_ptr(), config_pda.data_len()) };
   ConfigPdaData::read_live_rollback_bucket_secs(data)
}

/// True if `operator` is approved for netting on `config_pda`.
pub fn is_netting_operator_approved(
   config_pda: &AccountView,
   operator: &Address,
) -> Result<bool, ProgramError> {
   let data = unsafe { core::slice::from_raw_parts(config_pda.data_ptr(), config_pda.data_len()) };
   ConfigPdaData::is_netting_operator_approved(data, operator)
}

/// Adjust `open_cashout_tickets` on `encumbrance_pda` by `delta` (`+1` open, `-1` close).
pub fn bump_open_cashout_tickets(encumbrance_pda: &AccountView, delta: i32) -> ProgramResult {
   let mut pda = *encumbrance_pda;
   let mut raw = pda.try_borrow_mut()?;
   let view = MmEncumbrancePdaData::view_checked_mut(raw.as_mut())?;
   let cur = view.open_cashout_tickets();
   let next = if delta >= 0 {
      cur.checked_add(delta as u32)
   } else {
      cur.checked_sub((-delta) as u32)
   }
   .ok_or(ProgramError::ArithmeticOverflow)?;
   view.set_open_cashout_tickets(next)?;
   Ok(())
}

/// Open vault counter on an MM info PDA.
pub fn get_open_vaults(mm_info_pda: &AccountView) -> Result<u8, ProgramError> {
   let data = unsafe {
      core::slice::from_raw_parts(mm_info_pda.data_ptr(), mm_info_pda.data_len())
   };
   MmInfoHeader::read_open_vaults(data)
}

/// Adjust `open_vaults` on `mm_info_pda` by `delta` (`+1` open, `-1` close).
pub fn bump_open_vaults(mm_info_pda: &mut AccountView, delta: i8) -> ProgramResult {
   let mut raw = mm_info_pda.try_borrow_mut()?;
   let cur = MmInfoHeader::read_open_vaults(raw.as_ref())?;
   let next = if delta >= 0 {
      cur.checked_add(delta as u8)
   } else {
      cur.checked_sub((-delta) as u8)
   }
   .ok_or(ProgramError::ArithmeticOverflow)?;
   MmInfoHeader::write_open_vaults(raw.as_mut(), next)
}

/// Unix timestamp from the clock sysvar account.
#[inline(always)]
pub fn clock_unix_timestamp(clock: &AccountView) -> Result<i64, ProgramError> {
   // SAFETY: clock id verified by caller; account is not mutably borrowed.
   Ok(unsafe { Clock::from_bytes_unchecked(clock.borrow_unchecked()) }.unix_timestamp)
}

/// Unix timestamp as `u64` (errors if negative).
#[inline(always)]
pub fn clock_unix_timestamp_u64(clock: &AccountView) -> Result<u64, ProgramError> {
   // SAFETY: clock id verified by caller; account is not mutably borrowed.
   let now_i64 = clock_unix_timestamp(clock)?;
   now_i64.try_into().map_err(|_| ProgramError::InvalidAccountData)
}
