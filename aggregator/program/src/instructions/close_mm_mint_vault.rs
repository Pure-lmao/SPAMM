//! Close one mint vault (encumbrance PDA + liability ATA) without removing the MM from the list.
//!
//! Accounts (13):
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
//!
//! Data: none.

use pinocchio::{
   AccountView, ProgramResult, address::address_eq, cpi::{Seed, Signer},
   error::ProgramError, hint::unlikely,
};
use pinocchio_log::log;

use crate::helpers::{
   bump_open_vaults, close_pda_return_rent, get_encumbrance, get_open_cashout_tickets,
   safe_close_ata, verify_associated_token_program, verify_authority, verify_config_pda, verify_mint,
   verify_mm_admin, verify_mm_encumbrance_pda, verify_mm_info_pda, verify_mm_program_executable,
   verify_signer, verify_system_program, verify_token_account, verify_token_program,
};
use crate::state::other::MM_ENCUMBRANCE_PDA_SEED;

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
   ] = accounts else {
      log!("close_mm_mint_vault: accounts mismatch");
      return Err(ProgramError::NotEnoughAccountKeys);
   };

   if unlikely(!data.is_empty()) {
      return Err(ProgramError::InvalidInstructionData);
   }

   verify_signer(authority)?;
   verify_mm_program_executable(mm_program)?;
   verify_config_pda(our_config_pda, false)?;
   verify_mm_admin(mm_admin, mm_program, mm_config_pda)?;
   if !address_eq(authority.address(), mm_admin.address()) {
      verify_authority(authority, our_config_pda)?;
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
   let encumbrance = get_encumbrance(mm_encumbrance_pda)?;
   let open_cashouts = get_open_cashout_tickets(mm_encumbrance_pda)?;
   if unlikely(encumbrance != 0 || open_cashouts != 0) {
      log!("close_mm_mint_vault: encumbrance and open cashouts must be zero");
      return Err(ProgramError::InvalidAccountData);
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
   close_pda_return_rent(mm_encumbrance_pda, mm_admin)?;
   bump_open_vaults(mm_info_pda, -1)?;
   Ok(())
}
