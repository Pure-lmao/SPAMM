//! Close one mint vault (encumbrance PDA + liability ATA) without removing the MM from the list.
//! Also verifies that all vault-associated Mode 1 PDAs (`active_book_rows_pda`,
//! `active_book_legs_pda`, `proof_session_pda`, `delta_stage_pda`) are either already closed or
//! idle/empty and closes them, refunding rent to `mm_admin`.
//!
//! Accounts (17):
//! 0. `authority` (signer) — MM config admin or aggregator config authority
//! 1. `mm_admin` (writable) — receives ATA dust and PDA rent
//! 2. `mm_program` (readonly)
//! 3. `mm_config_pda` (readonly)
//! 4. `our_config_pda` (readonly)
//! 5. `mm_encumbrance_pda` (writable)
//! 6. `mm_liability_token_account` (writable)
//! 7. `mm_token_account` (writable) — config ATA; receives leftover liability tokens
//! 8. `mint` (readonly)
//! 9. `token_program` (readonly)
//! 10. `associated_token_program` (readonly)
//! 11. `system_program` (readonly)
//! 12. `mm_info_pda` (writable)
//! 13. `active_book_rows_pda` (writable) — closed if still open (must not be locked by proof session)
//! 14. `active_book_legs_pda` (writable) — closed if still open
//! 15. `proof_session_pda` (writable) — closed if still open (must be idle)
//! 16. `delta_stage_pda` (writable) — closed if still open
//!
//! Data: none.

use pinocchio::{
   AccountView, ProgramResult, address::address_eq, cpi::{Seed, Signer},
   error::ProgramError, hint::unlikely,
};
use pinocchio_log::log;
use pinocchio_system::ID as SYSTEM_ID;
use zeropod::Layout;

use crate::errors::SpammError;
use crate::helpers::{
   bump_open_vaults, close_pda_return_rent, find_active_book_legs_pda, find_active_book_rows_pda,
   find_delta_stage_pda, find_proof_session_pda, safe_close_ata, verify_active_book_legs_pda,
   verify_active_book_rows_pda, verify_associated_token_program, verify_authority,
   verify_config_pda, verify_delta_stage_pda, verify_mint, verify_mm_admin,
   verify_mm_encumbrance_pda, verify_mm_info_pda, verify_mm_program_executable,
   verify_proof_session_pda, verify_signer, verify_system_program, verify_token_account,
   verify_token_program,
};
use crate::state::{
   ACTIVE_BOOK_HEADER_LEN, ActiveBookHeader, BOOK_LOCK_PROOF_SESSION, DeltaStageHeader,
   MM_ENCUMBRANCE_PDA_SEED, MmEncumbrancePdaData, PORTFOLIO_MODE_GRIDS, ProofSessionPdaData,
};

pub const CLOSE_MM_MINT_VAULT_IX_DISCRIMINATOR: u8 = 5;

pub fn process(accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
   let [
      authority,
      mm_admin,
      mm_program,
      mm_config_pda,
      our_config_pda,
      mm_encumbrance_pda,
      mm_liability_token_account,
      mm_token_account,
      mint,
      token_program,
      associated_token_program,
      system_program,
      mm_info_pda,
      active_book_rows_pda,
      active_book_legs_pda,
      proof_session_pda,
      delta_stage_pda,
   ] = accounts else {
      log!("close_mm_mint_vault: accounts mismatch");
      return Err(ProgramError::NotEnoughAccountKeys);
   };

   if unlikely(!data.is_empty()) {
      return Err(ProgramError::InvalidInstructionData);
   }

   verify_signer(authority)?;
   verify_config_pda(our_config_pda, false)?;
   verify_mm_admin(mm_admin, mm_program, mm_config_pda)?;
   let is_config_auth = verify_authority(authority, our_config_pda).is_ok();
   if !is_config_auth {
      verify_mm_program_executable(mm_program)?;
      if unlikely(!address_eq(authority.address(), mm_admin.address())) {
         return Err(ProgramError::IncorrectAuthority);
      }
   }
   verify_system_program(system_program)?;
   verify_token_program(token_program)?;
   verify_associated_token_program(associated_token_program)?;
   verify_mint(mint, mint.address())?;
   verify_token_account(true, mm_liability_token_account, mm_encumbrance_pda, mint, token_program, true)?;
   verify_token_account(true, mm_token_account, mm_config_pda, mint, token_program, true)?;

   verify_mm_info_pda(mm_info_pda, mm_program, false)?;
   let Some(encumbrance_bump) = verify_mm_encumbrance_pda(
      mm_encumbrance_pda,
      mm_program,
      mint.address(),
   ) else {
      log!("close_mm_mint_vault: invalid encumbrance pda");
      return Err(ProgramError::InvalidAccountOwner);
   };
   let (portfolio_mode, open_payout, encumbrance, open_cashouts) = {
      let raw = mm_encumbrance_pda.try_borrow()?;
      let view = MmEncumbrancePdaData::view_checked(raw.as_ref())?;
      (
         view.portfolio_mode(),
         view.open_total_payout_mode1(),
         MmEncumbrancePdaData::total_encumbrance_of(view)?,
         view.open_cashout_tickets(),
      )
   };
   if unlikely(portfolio_mode != PORTFOLIO_MODE_GRIDS) {
      log!("close_mm_mint_vault: switch vault to Mode 0 and close active book first");
      return Err(SpammError::PortfolioModeMismatch.into());
   }
   if unlikely(open_payout != 0) {
      log!("close_mm_mint_vault: open_total_payout must be zero");
      return Err(SpammError::PortfolioBookNotEmpty.into());
   }
   if unlikely(encumbrance != 0 || open_cashouts != 0) {
      log!("close_mm_mint_vault: encumbrance and open cashouts must be zero");
      return Err(ProgramError::InvalidAccountData);
   }

   let book_rows_open =
      !(active_book_rows_pda.data_len() == 0 && active_book_rows_pda.owned_by(&SYSTEM_ID));
   if book_rows_open {
      verify_active_book_rows_pda(active_book_rows_pda, mm_program, mint.address())?;
      let raw = active_book_rows_pda.try_borrow()?;
      let hdr = unsafe { ActiveBookHeader::view_unchecked(&raw[..ACTIVE_BOOK_HEADER_LEN]) };
      if unlikely(hdr.session_locked() == BOOK_LOCK_PROOF_SESSION) {
         return Err(SpammError::ProofSessionActive.into());
      }
   } else {
      let (expected, _) = find_active_book_rows_pda(mm_program.address(), mint.address());
      if unlikely(!address_eq(active_book_rows_pda.address(), &expected)) {
         return Err(ProgramError::InvalidSeeds);
      }
   }

   let book_legs_open =
      !(active_book_legs_pda.data_len() == 0 && active_book_legs_pda.owned_by(&SYSTEM_ID));
   if book_legs_open {
      verify_active_book_legs_pda(active_book_legs_pda, mm_program, mint.address())?;
   } else {
      let (expected, _) = find_active_book_legs_pda(mm_program.address(), mint.address());
      if unlikely(!address_eq(active_book_legs_pda.address(), &expected)) {
         return Err(ProgramError::InvalidSeeds);
      }
   }

   let proof_session_open =
      !(proof_session_pda.data_len() == 0 && proof_session_pda.owned_by(&SYSTEM_ID));
   if proof_session_open {
      verify_proof_session_pda(proof_session_pda, mm_program, mint.address())?;
      let raw = proof_session_pda.try_borrow()?;
      let view = ProofSessionPdaData::view_checked(raw.as_ref())?;
      if unlikely(view.session_active() != 0) {
         return Err(SpammError::ProofSessionActive.into());
      }
      if unlikely(!address_eq(view.payer(), mm_admin.address())) {
         return Err(ProgramError::IncorrectAuthority);
      }
   } else {
      let (expected, _) = find_proof_session_pda(mm_program.address(), mint.address());
      if unlikely(!address_eq(proof_session_pda.address(), &expected)) {
         return Err(ProgramError::InvalidSeeds);
      }
   }

   let delta_stage_open =
      !(delta_stage_pda.data_len() == 0 && delta_stage_pda.owned_by(&SYSTEM_ID));
   if delta_stage_open {
      verify_delta_stage_pda(delta_stage_pda, mm_program, mint.address())?;
      let raw = delta_stage_pda.try_borrow()?;
      let view = DeltaStageHeader::view_checked(raw.as_ref())?;
      if unlikely(!address_eq(view.payer(), mm_admin.address())) {
         return Err(ProgramError::IncorrectAuthority);
      }
   } else {
      let (expected, _) = find_delta_stage_pda(mm_program.address(), mint.address());
      if unlikely(!address_eq(delta_stage_pda.address(), &expected)) {
         return Err(ProgramError::InvalidSeeds);
      }
   }

   let bump_seed = [encumbrance_bump];
   let seeds = [
      Seed::from(MM_ENCUMBRANCE_PDA_SEED),
      Seed::from(mm_program.address().as_ref()),
      Seed::from(mint.address().as_ref()),
      Seed::from(&bump_seed),
   ];
   let signer = Signer::from(&seeds);

   safe_close_ata(
      mm_liability_token_account,
      mm_admin,
      mm_token_account,
      mm_encumbrance_pda,
      &[signer],
   )?;
   if book_rows_open {
      close_pda_return_rent(active_book_rows_pda, mm_admin)?;
   }
   if book_legs_open {
      close_pda_return_rent(active_book_legs_pda, mm_admin)?;
   }
   if proof_session_open {
      close_pda_return_rent(proof_session_pda, mm_admin)?;
   }
   if delta_stage_open {
      close_pda_return_rent(delta_stage_pda, mm_admin)?;
   }
   close_pda_return_rent(mm_encumbrance_pda, mm_admin)?;
   bump_open_vaults(mm_info_pda, -1)?;
   Ok(())
}
