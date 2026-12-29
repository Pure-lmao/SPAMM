use pinocchio::{account::AccountView, error::ProgramError, hint::unlikely, Address, ProgramResult};
use pinocchio_log::log;

use crate::{
   checks::{admin_is, token_account},
   instructions::token::transfer_from_config,
};
use spamm_aggregator::{
   constants::U64_LEN,
   helpers::{get_token_account_balance, verify_signer},
};

pub const WITHDRAW_FROM_TOKEN_ACCOUNT_IX_DISCRIMINATOR: u8 = 150;

pub fn process(program_id: &Address, accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
   let [admin, config, source, mint, token_program, destination] = accounts else {
      log!("withdraw: accounts");
      return Err(ProgramError::NotEnoughAccountKeys);
   };
   verify_signer(admin)?;
   if unlikely(!admin_is(admin, config, program_id)) {
      log!("withdraw: admin");
      return Err(ProgramError::IncorrectAuthority);
   }
   token_account(
      source,
      mint,
      token_program,
      Some(config.address()),
   )?;
   token_account(
      destination,
      mint,
      token_program,
      None,
   )?;
   let balance = get_token_account_balance(source)?;
   let amount = if data.is_empty() {
      balance
   } else if data.len() == U64_LEN {
      let bytes: [u8; U64_LEN] = data
         .try_into()
         .map_err(|_| ProgramError::InvalidInstructionData)?;
      u64::from_le_bytes(bytes)
   } else {
      log!("withdraw: data len");
      return Err(ProgramError::InvalidInstructionData);
   };
   if unlikely(amount == 0 || amount > balance) {
      log!("withdraw: amount");
      return Err(ProgramError::InvalidAccountData);
   }
   transfer_from_config(
      program_id,
      config,
      source,
      destination,
      amount,
   )
}
