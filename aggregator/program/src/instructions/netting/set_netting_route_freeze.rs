//! Toggle `NettingCommonHeader.route_new_to_mode1` (`0` = normal, `1` = freeze new fills to Mode 1)
//! on a Mode 0 `NettingPda` inside a Mode 2 (Hybrid) vault.
//!
//! Accounts (6):
//! 0. `authority` (signer) — `config.authority` or `mm_admin`
//! 1. `config_pda` (readonly)
//! 2. `mm_program` (readonly)
//! 3. `mm_config_pda` (readonly)
//! 4. `mm_encumbrance_pda` (readonly) — `portfolio_mode == PORTFOLIO_MODE_HYBRID`
//! 5. `mm_netting_pda` (writable)
//!
//! Data (`NETTING_SCOPE_IX_LEN + 1` bytes): `NettingScopeIxData` + `frozen: u8` (`0` | `1`).

use pinocchio::{
   AccountView, ProgramResult, error::ProgramError, hint::unlikely,
};
use pinocchio_log::log;

use crate::{
   errors::SpammError,
   helpers::{
      get_portfolio_mode, verify_config_pda, verify_mm_encumbrance_pda,
      verify_mm_program_executable, verify_mode1_prover_auth, verify_netting_pda,
   },
   state::{
      NETTING_FREEZE_OFFSET, NETTING_SCOPE_IX_LEN, NettingScopeIxData, PORTFOLIO_MODE_HYBRID,
   },
};

pub const SET_NETTING_ROUTE_FREEZE_IX_DISCRIMINATOR: u8 = 132;

pub fn process(accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
   let [
      authority,
      config_pda,
      mm_program,
      mm_config_pda,
      mm_encumbrance_pda,
      mm_netting_pda,
   ] = accounts else {
      log!("set_netting_route_freeze: accounts mismatch");
      return Err(ProgramError::NotEnoughAccountKeys);
   };

   if unlikely(data.len() != NETTING_SCOPE_IX_LEN + 1) {
      log!("set_netting_route_freeze: data len mismatch");
      return Err(ProgramError::InvalidInstructionData);
   }
   let frozen = data[NETTING_SCOPE_IX_LEN];
   if unlikely(frozen > 1) {
      log!("set_netting_route_freeze: invalid frozen flag");
      return Err(ProgramError::InvalidInstructionData);
   }
   let scope = NettingScopeIxData::decode(&data[..NETTING_SCOPE_IX_LEN])?;

   verify_config_pda(config_pda, true)?;
   verify_mm_program_executable(mm_program)?;
   verify_mode1_prover_auth(authority, config_pda, mm_program, mm_config_pda)?;

   if verify_mm_encumbrance_pda(mm_encumbrance_pda, mm_program, &scope.mint).is_none() {
      log!("set_netting_route_freeze: invalid mm encumbrance pda");
      return Err(ProgramError::InvalidAccountOwner);
   }
   if unlikely(get_portfolio_mode(mm_encumbrance_pda)? != PORTFOLIO_MODE_HYBRID) {
      log!("set_netting_route_freeze: vault is not in Mode 2 (Hybrid)");
      return Err(SpammError::PortfolioModeMismatch.into());
   }

   let event_wire = scope.event_id.as_wire_bytes();
   if unlikely(!verify_netting_pda(
      mm_netting_pda,
      mm_program,
      &event_wire,
      scope.period,
      &scope.operator,
      &scope.mint,
   )) {
      log!("set_netting_route_freeze: invalid netting pda");
      return Err(ProgramError::InvalidAccountData);
   }

   let mut raw = mm_netting_pda.try_borrow_mut()?;
   raw[NETTING_FREEZE_OFFSET] = frozen;
   Ok(())
}
