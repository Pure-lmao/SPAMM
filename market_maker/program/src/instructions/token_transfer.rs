//! Config-PDA-signed SPL transfers used by MM fill instructions.

use pinocchio::{
   AccountView, ProgramResult, address::address_eq, cpi::{Seed, Signer}, error::ProgramError,
   hint::{likely, unlikely},
};
use pinocchio_token::instructions::Transfer;

use pinocchio::Address;

use spamm_aggregator::state::{MmAccountConfig, MM_ACCOUNT_CONFIG_SEED};

#[inline(never)]
pub fn transfer_mm_config_signed(
   mm_config_pda: &AccountView,
   from: &AccountView,
   to: &AccountView,
   amount: u64,
) -> ProgramResult {
   let data = mm_config_pda.try_borrow()?;
   let bump = MmAccountConfig::read_bump(data.as_ref())?;
   drop(data);
   let expected = Address::derive_address(&[MM_ACCOUNT_CONFIG_SEED], Some(bump), &mm_config_pda.owner());
   if unlikely(!address_eq(mm_config_pda.address(), &expected)) {
      return Err(ProgramError::InvalidSeeds);
   }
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
