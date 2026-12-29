//! Config-PDA-signed SPL transfers used by MM fill instructions.

use pinocchio::{
   AccountView, Address, ProgramResult, cpi::{Seed, Signer}, error::ProgramError,
   hint::{likely, unlikely},
};
use pinocchio_token::instructions::Transfer;

use crate::mm_helpers::mm_config_address_ok;
use spamm_aggregator::state::{MM_ACCOUNT_CONFIG_SEED, MmAccountConfig};

#[inline(never)]
pub fn transfer_mm_config_signed(
   program_id: &Address,
   mm_config_pda: &AccountView,
   from: &AccountView,
   to: &AccountView,
   amount: u64,
) -> ProgramResult {
   if unlikely(!mm_config_address_ok(mm_config_pda, program_id)) {
      return Err(ProgramError::InvalidSeeds);
   }
   let data = mm_config_pda.try_borrow()?;
   let bump = MmAccountConfig::read_bump(data.as_ref())?;
   drop(data);
   if likely(amount > 0) {
      let bump_ref = [bump];
      let signer_seeds = [
         Seed::from(MM_ACCOUNT_CONFIG_SEED),
         Seed::from(&bump_ref as &[u8]),
      ];
      let signers = [Signer::from(&signer_seeds)];
      Transfer::new(from, to, mm_config_pda, amount).invoke_signed(&signers)?;
   }
   Ok(())
}
