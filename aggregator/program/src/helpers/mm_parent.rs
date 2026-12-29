use pinocchio::{
   address::address_eq, error::ProgramError, hint::unlikely, AccountView, Address, ProgramResult,
};
use pinocchio_log::log;

use crate::{
   state::{MM_INFO_DISCRIMINATOR, MM_INFO_LEN, MmInfoHeader},
   ID,
};

/// MM `fill_*` CPI: must run under aggregator fill, signed by this MM's `mm_info` PDA.
#[inline(always)]
pub fn verify_invoked_via_aggregator(
   mm_info_pda: &AccountView,
   mm_program_id: &Address,
) -> ProgramResult {
   if unlikely(!mm_info_pda.is_signer()) {
      log!("verify_invoked_via_aggregator: mm_info pda must be a signer");
      return Err(ProgramError::MissingRequiredSignature);
   }
   if unlikely(!mm_info_pda.owned_by(&ID)) {
      log!("verify_invoked_via_aggregator: mm_info pda must be owned by aggregator");
      return Err(ProgramError::InvalidAccountOwner);
   }
   if unlikely(mm_info_pda.data_len() != MM_INFO_LEN) {
      log!("verify_invoked_via_aggregator: mm_info pda length mismatch");
      return Err(ProgramError::InvalidAccountData);
   }
   let data =
      unsafe { core::slice::from_raw_parts(mm_info_pda.data_ptr(), mm_info_pda.data_len()) };
   if unlikely(data[0] != MM_INFO_DISCRIMINATOR) {
      log!("verify_invoked_via_aggregator: mm_info pda discriminator mismatch");
      return Err(ProgramError::InvalidAccountData);
   }
   let stored_mm = MmInfoHeader::read_mm_program(data)?;
   if unlikely(!address_eq(stored_mm, mm_program_id)) {
      log!("verify_invoked_via_aggregator: mm_info pda mm_program mismatch");
      return Err(ProgramError::InvalidSeeds);
   }
   Ok(())
}
