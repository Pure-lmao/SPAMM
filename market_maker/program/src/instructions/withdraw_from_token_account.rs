//! Withdraw MM collateral ATA balance to a destination ATA.
//!
//! Accounts **(6)**:
//! 0. `admin` (writable signer) — must match config admin
//! 1. `config_pda` (readonly)
//! 2. `token_account` (writable) — MM ATA (authority = config PDA)
//! 3. `mint` (readonly)
//! 4. `token_program` (readonly)
//! 5. `destination_ata` (writable)
//!
//! Data: empty (full balance) or `u64` LE amount.

use pinocchio::{
   AccountView, Address, ProgramResult,
   address::address_eq,
   cpi::{Seed, Signer},
   error::ProgramError,
   hint::unlikely,
};
use pinocchio_log::log;
use pinocchio_token::instructions::Transfer;
use spamm_aggregator::{
   constants::U64_LEN,
   helpers::{get_token_account_balance, verify_mint, verify_signer, verify_token_account, verify_token_program},
   readers::read_address_ref_unchecked,
   state::{MmAccountConfig, MM_ACCOUNT_CONFIG_SEED},
};

use crate::mm_helpers::verify_mm_config_auth;

const TOKEN_ACCOUNT_LEN: usize = 165;
pub const WITHDRAW_FROM_TOKEN_ACCOUNT_IX_DISCRIMINATOR: u8 = 150;

pub fn process(program_id: &Address, accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
   let [
      admin,
      config_pda,
      token_account,
      mint,
      token_program,
      destination_ata,
   ] = accounts else {
      log!("withdraw_from_token_account: accounts mismatch");
      return Err(ProgramError::NotEnoughAccountKeys);
   };

   verify_signer(admin)?;
   verify_mm_config_auth(admin, config_pda, program_id)?;
   verify_mint(mint, mint.address())?;
   verify_token_program(token_program)?;
   verify_token_account(
      true,
      token_account,
      config_pda,
      mint,
      token_program,
      true,
   )?;
   if unlikely(!destination_ata.owned_by(token_program.address())) {
      log!("withdraw_from_token_account: destination wrong owner");
      return Err(ProgramError::InvalidAccountOwner);
   }
   if unlikely(destination_ata.data_len() != TOKEN_ACCOUNT_LEN) {
      log!("withdraw_from_token_account: destination bad len");
      return Err(ProgramError::InvalidAccountData);
   }
   let dest_mint = unsafe { read_address_ref_unchecked(destination_ata.data_ptr(), 0) };
   if unlikely(!address_eq(dest_mint, mint.address())) {
      log!("withdraw_from_token_account: destination mint mismatch");
      return Err(ProgramError::InvalidAccountData);
   }

   let balance = get_token_account_balance(token_account)?;
   let amount = if data.is_empty() {
      balance
   } else if data.len() == U64_LEN {
      let bytes: [u8; U64_LEN] = data
         .try_into()
         .map_err(|_| ProgramError::InvalidInstructionData)?;
      u64::from_le_bytes(bytes)
   } else {
      log!("withdraw_from_token_account: invalid data len");
      return Err(ProgramError::InvalidInstructionData);
   };

   if unlikely(amount == 0 || amount > balance) {
      log!("withdraw_from_token_account: invalid amount");
      return Err(ProgramError::InvalidInstructionData);
   }

   let mm_config_pda_data = config_pda.try_borrow()?;
   let bump = MmAccountConfig::read_bump(mm_config_pda_data.as_ref())?;
   let config_bump_seed = [bump];
   let config_pda_seeds = [
      Seed::from(MM_ACCOUNT_CONFIG_SEED),
      Seed::from(&config_bump_seed),
   ];

   let config_signer = Signer::from(&config_pda_seeds);

   Transfer::new(
      token_account,
      destination_ata,
      config_pda,
      amount,
   ).invoke_signed(&[config_signer])?;

   Ok(())
}