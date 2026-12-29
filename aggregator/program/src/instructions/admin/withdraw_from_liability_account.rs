//! Withdraw free funds from the liability ATA to the MM token account.
//!
//! Accounts: **9**
//! 0. `mm_authority` (writable signer)
//! 1. `mm_program_account` (readonly)
//! 2. `mm_config_pda` (readonly)
//! 3. `mm_encumbrance_pda` (writable) — signs the liability → MM token transfer
//! 4. `mm_liability_token_account` (writable)
//! 5. `mm_token_account` (writable)
//! 6. `config_pda` (readonly) — pause-checked
//! 7. `mint` (readonly)
//! 8. `token_program` (readonly)
//!
//! Data (after router discriminator in `lib.rs`): amount (u64)
use pinocchio::{AccountView, ProgramResult, cpi::{Seed, Signer}, error::ProgramError};
use pinocchio_log::log;
use pinocchio_token::instructions::Transfer;

use crate::{
   errors::SpammError,
   helpers::{
      get_encumbrance, get_token_account_balance, verify_config_pda, verify_mint, verify_mm_admin,
      verify_mm_encumbrance_pda, verify_mm_program_executable, verify_signer,
      verify_token_program, verify_vault_liability_ata, verify_vault_mm_token_account,
   },
   readers::read_u64_le_unchecked,
   state::MM_ENCUMBRANCE_PDA_SEED,
};


pub const WITHDRAW_FROM_LIABILITY_ACCOUNT_IX_DISCRIMINATOR: u8 = 150;

pub fn process(accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {

   let [
      mm_authority,
      mm_program_account,
      mm_config_pda,
      mm_encumbrance_pda,
      mm_liability_token_account,
      mm_token_account,
      config_pda,
      mint,
      token_program,
   ] = accounts else {
      log!("withdraw_from_liability_account: accounts mismatch");
      return Err(ProgramError::NotEnoughAccountKeys);
   };

   verify_signer(&mm_authority)?;
   verify_config_pda(config_pda, true)?;
   verify_mm_program_executable(mm_program_account)?;
   verify_mm_admin(mm_authority, mm_program_account, mm_config_pda)?;
   verify_mint(mint, mint.address())?;
   verify_token_program(token_program)?;

   let Some(valid_mm_encumbrance_pda_bump) =
      verify_mm_encumbrance_pda(mm_encumbrance_pda, mm_program_account, mint.address())
   else {
      log!("withdraw_from_liability_account: invalid mm encumbrance pda");
      return Err(ProgramError::InvalidAccountOwner);
   };

   verify_vault_liability_ata(
      true,
      mm_liability_token_account,
      mm_encumbrance_pda,
      mint,
      token_program,
   )?;
   verify_vault_mm_token_account(
      true,
      mm_token_account,
      mm_config_pda,
      mm_encumbrance_pda,
      mint,
      token_program,
   )?;

   if data.len() != 8 {
      log!("withdraw_from_liability_account: data length mismatch");
      return Err(ProgramError::InvalidInstructionData);
   }

   let amount = unsafe {
      read_u64_le_unchecked(data.as_ptr(), 0)
   };
   if amount == 0 {
      log!("withdraw_from_liability_account: amount must be > 0");
      return Err(ProgramError::InvalidInstructionData);
   }

   let liability_balance = get_token_account_balance(mm_liability_token_account)?;

   let encumbrance = get_encumbrance(mm_encumbrance_pda)?;
   let free_balance = liability_balance
      .checked_sub(encumbrance)
      .ok_or(SpammError::LiabilityUnderwater)?;

   if amount > free_balance {
      log!("withdraw_from_liability_account: amount is greater than free balance");
      return Err(ProgramError::InvalidInstructionData);
   }

   let mm_encumbrance_pda_bump_seed = [valid_mm_encumbrance_pda_bump];
   let encumbrance_pda_seeds = [
      Seed::from(MM_ENCUMBRANCE_PDA_SEED),
      Seed::from(mm_program_account.address().as_ref()),
      Seed::from(mint.address().as_ref()),
      Seed::from(&mm_encumbrance_pda_bump_seed),
   ];

   let encumbrance_pda_signer = Signer::from(&encumbrance_pda_seeds);

   Transfer::new(
      mm_liability_token_account,
      mm_token_account,
      mm_encumbrance_pda,
      amount
   ).invoke_signed(&[encumbrance_pda_signer])?;

   Ok(())
}

