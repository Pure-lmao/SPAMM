//! Admin-only update of `MmAccountConfig::rfq_signer`.
//!
//! Accounts **(3)**:
//! 0. `admin` (signer)
//! 1. `config_pda` (writable)
//! 2. `rfq_signer` (readonly) — new ed25519 pubkey written into the config header

use pinocchio::{AccountView, error::ProgramError, hint::unlikely, ProgramResult};
use pinocchio_log::log;
use zeropod::Layout;

use crate::mm_helpers::verify_mm_config_auth;
use spamm_aggregator::{
   helpers::verify_signer,
   state::{MmAccountConfig, MM_CONFIG_PDA_HEADER_LEN},
};

pub const SET_RFQ_SIGNER_IX_DISCRIMINATOR: u8 = 101;

pub fn process(program_id: &pinocchio::Address, accounts: &mut [AccountView]) -> ProgramResult {
   let [admin, config_pda, rfq_signer] = accounts else {
      log!("set_rfq_signer: accounts mismatch");
      return Err(ProgramError::NotEnoughAccountKeys);
   };

   verify_signer(admin)?;
   verify_mm_config_auth(program_id, admin, config_pda)?;

   let mut data = config_pda.try_borrow_mut()?;
   if unlikely(data.len() < MM_CONFIG_PDA_HEADER_LEN) {
      return Err(ProgramError::InvalidAccountData);
   }
   // SAFETY: header length checked.
   let mm_config_view =
      unsafe { MmAccountConfig::view_unchecked_mut(&mut data[..MM_CONFIG_PDA_HEADER_LEN]) };
   mm_config_view.set_rfq_signer(*rfq_signer.address())?;

   Ok(())
}
