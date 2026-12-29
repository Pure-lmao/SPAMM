//! Switch an `(mm, mint)` vault between Mode 0 (per-event grids/staircases), Mode 1
//! (portfolio streaming proofs), and Mode 2 (hybrid). Allowed only when the vault has zero
//! encumbrance, zero open Mode 1 reserved profit, zero open cashout tickets, and no active book.
//!
//! Accounts (7):
//! 0. `mm_admin` (signer)
//! 1. `mm_program` (readonly)
//! 2. `mm_config_pda` (readonly)
//! 3. `config_pda` (readonly)
//! 4. `mm_encumbrance_pda` (writable)
//! 5. `mint` (readonly)
//! 6. `active_book_rows_pda` (readonly) — must be uninitialized when switching
//!
//! Data (1 byte): `portfolio_mode: u8` (`0` = grids/staircases, `1` = portfolio streaming, `2` = hybrid `PORTFOLIO_MODE_HYBRID`).

use pinocchio::{
   AccountView, ProgramResult, address::address_eq, error::ProgramError, hint::unlikely,
};
use pinocchio_log::log;
use pinocchio_system::ID as SYSTEM_ID;

use crate::{
   errors::SpammError,
   helpers::{
      find_active_book_rows_pda, verify_config_pda, verify_mint, verify_mm_admin,
      verify_mm_encumbrance_pda, verify_mm_program_executable, verify_signer,
   },
   state::{
      MmEncumbrancePdaData, PORTFOLIO_MODE_GRIDS, PORTFOLIO_MODE_HYBRID, PORTFOLIO_MODE_STREAMING,
   },
};

pub const SET_VAULT_PORTFOLIO_MODE_IX_DISCRIMINATOR: u8 = 135;

pub fn process(accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
   let [
      mm_admin,
      mm_program,
      mm_config_pda,
      config_pda,
      mm_encumbrance_pda,
      mint,
      active_book_rows_pda,
   ] = accounts else {
      log!("set_vault_portfolio_mode: accounts mismatch");
      return Err(ProgramError::NotEnoughAccountKeys);
   };

   if unlikely(data.len() != 1) {
      log!("set_vault_portfolio_mode: data len mismatch");
      return Err(ProgramError::InvalidInstructionData);
   }
   let mode = data[0];
   if unlikely(
      mode != PORTFOLIO_MODE_GRIDS
         && mode != PORTFOLIO_MODE_STREAMING
         && mode != PORTFOLIO_MODE_HYBRID,
   ) {
      log!("set_vault_portfolio_mode: invalid portfolio_mode");
      return Err(ProgramError::InvalidInstructionData);
   }

   verify_signer(mm_admin)?;
   verify_config_pda(config_pda, true)?;
   verify_mm_program_executable(mm_program)?;
   verify_mm_admin(mm_admin, mm_program, mm_config_pda)?;
   verify_mint(mint, mint.address())?;

   if verify_mm_encumbrance_pda(mm_encumbrance_pda, mm_program, mint.address()).is_none() {
      log!("set_vault_portfolio_mode: invalid mm encumbrance pda");
      return Err(ProgramError::InvalidAccountOwner);
   }

   let (expected_book, _) = find_active_book_rows_pda(mm_program.address(), mint.address());
   if unlikely(!address_eq(active_book_rows_pda.address(), &expected_book)) {
      log!("set_vault_portfolio_mode: active_book_rows_pda seeds mismatch");
      return Err(ProgramError::InvalidSeeds);
   }
   if unlikely(
      active_book_rows_pda.data_len() != 0 || !active_book_rows_pda.owned_by(&SYSTEM_ID),
   ) {
      log!("set_vault_portfolio_mode: close active book before changing mode");
      return Err(SpammError::PortfolioBookNotEmpty.into());
   }

   let mut raw = mm_encumbrance_pda.try_borrow_mut()?;
   let view = MmEncumbrancePdaData::view_checked_mut(raw.as_mut())?;
   if unlikely(
      view.encumbrance_mode0() != 0
         || view.encumbrance_mode1() != 0
         || view.open_total_payout_mode1() != 0
         || view.open_cashout_tickets() != 0,
   ) {
      log!(
         "set_vault_portfolio_mode: vault must have zero encumbrance, reserved profit, and cashouts"
      );
      return Err(SpammError::PortfolioBookNotEmpty.into());
   }

   view.set_portfolio_mode(mode)?;
   Ok(())
}
