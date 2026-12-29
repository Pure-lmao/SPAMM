use pinocchio::{
   account::AccountView,
   address::{address_eq, Address},
   error::ProgramError,
   hint::unlikely,
};

use spamm_aggregator::{
   helpers::{verify_mint, verify_token_program},
   readers::{read_address_ref_unchecked, read_u8_unchecked},
   state::{
      MmAccountConfig, MM_ACCOUNT_CONFIG_DISCRIMINATOR, MM_ACCOUNT_CONFIG_SEED,
      MM_CONFIG_PDA_HEADER_LEN,
   },
};

const TOKEN_ACCOUNT_LEN: usize = 165;
const TOKEN_ACCOUNT_OWNER_OFFSET: usize = 32;

#[inline(always)]
pub fn config_ok(config: &AccountView, program_id: &Address) -> bool {
   if unlikely(!config.owned_by(program_id) || config.data_len() < MM_CONFIG_PDA_HEADER_LEN) {
      return false;
   }
   let disc = unsafe { read_u8_unchecked(config.data_ptr(), 0) };
   if unlikely(disc != MM_ACCOUNT_CONFIG_DISCRIMINATOR) {
      return false;
   }
   let bump = unsafe { read_u8_unchecked(config.data_ptr(), 1) };
   let derived = Address::derive_address(&[MM_ACCOUNT_CONFIG_SEED], Some(bump), program_id);
   address_eq(config.address(), &derived)
}

#[inline(always)]
pub fn admin_is(admin: &AccountView, config: &AccountView, program_id: &Address) -> bool {
   if unlikely(!config_ok(config, program_id)) {
      return false;
   }
   let Ok(data) = config.try_borrow() else {
      return false;
   };
   let Ok(stored) = MmAccountConfig::read_admin(data.as_ref()) else {
      return false;
   };
   address_eq(admin.address(), &stored)
}

#[inline(always)]
pub fn token_account(
   token: &AccountView,
   mint: &AccountView,
   token_program: &AccountView,
   owner: Option<&Address>,
) -> Result<(), ProgramError> {
   verify_mint(mint, mint.address())?;
   verify_token_program(token_program)?;
   if unlikely(!token.owned_by(token_program.address())) {
      return Err(ProgramError::InvalidAccountOwner);
   }
   if unlikely(token.data_len() != TOKEN_ACCOUNT_LEN) {
      return Err(ProgramError::InvalidAccountData);
   }
   let token_mint = unsafe { read_address_ref_unchecked(token.data_ptr(), 0) };
   if unlikely(!address_eq(token_mint, mint.address())) {
      return Err(ProgramError::InvalidAccountData);
   }
   if let Some(owner) = owner {
      let token_owner =
         unsafe { read_address_ref_unchecked(token.data_ptr(), TOKEN_ACCOUNT_OWNER_OFFSET) };
      if unlikely(!address_eq(token_owner, owner)) {
         return Err(ProgramError::IncorrectAuthority);
      }
   }
   Ok(())
}
