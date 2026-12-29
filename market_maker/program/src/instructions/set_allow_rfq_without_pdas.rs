//! Admin-only update of `MmAccountConfig::allow_rfq_without_pdas`.
//!
//! Accounts **(3)** (3rd account avoids the 2-account Doppler oracle fast path in `lib.rs`):
//! 0. `admin` (signer)
//! 1. `config_pda` (writable)
//! 2. `system_program` (readonly)
//!
//! Instruction `data`: 1 byte (`0` = false, `1` = true).

use pinocchio::{AccountView, Address, ProgramResult, error::ProgramError, hint::unlikely};
use pinocchio_log::log;
use zeropod::Layout;

use crate::mm_helpers::verify_mm_config_auth;
use spamm_aggregator::{
   helpers::{verify_signer, verify_system_program},
   state::{MmAccountConfig, MM_CONFIG_PDA_HEADER_LEN},
};

pub const SET_ALLOW_RFQ_WITHOUT_PDAS_IX_DISCRIMINATOR: u8 = 103;

pub fn process(program_id: &Address, accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
   if unlikely(data.len() != 1 || data[0] > 1) {
      log!("set_allow_rfq_without_pdas: invalid data");
      return Err(ProgramError::InvalidInstructionData);
   }
   let [admin, config_pda, system_program] = accounts else {
      log!("set_allow_rfq_without_pdas: accounts mismatch");
      return Err(ProgramError::NotEnoughAccountKeys);
   };

   verify_signer(admin)?;
   verify_system_program(system_program)?;
   verify_mm_config_auth(admin, config_pda, program_id)?;

   let mut body = config_pda.try_borrow_mut()?;
   if unlikely(body.len() < MM_CONFIG_PDA_HEADER_LEN) {
      return Err(ProgramError::InvalidAccountData);
   }
   // SAFETY: header length checked.
   let mm_config_view =
      unsafe { MmAccountConfig::view_unchecked_mut(&mut body[..MM_CONFIG_PDA_HEADER_LEN]) };
   mm_config_view.set_allow_rfq_without_pdas(data[0] == 1)?;

   Ok(())
}
