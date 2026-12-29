use pinocchio::{
   account::AccountView,
   cpi::{Seed, Signer},
   error::ProgramError,
   hint::unlikely,
   Address, ProgramResult,
};
use pinocchio_token::instructions::Transfer;

use crate::checks::config_ok;
use spamm_aggregator::state::{MmAccountConfig, MM_ACCOUNT_CONFIG_SEED};

#[inline(never)]
pub fn transfer_from_config(
   program_id: &Address,
   config: &AccountView,
   from: &AccountView,
   to: &AccountView,
   amount: u64,
) -> ProgramResult {
   if unlikely(!config_ok(config, program_id)) {
      return Err(ProgramError::InvalidSeeds);
   }
   if amount == 0 {
      return Ok(());
   }
   let data = config.try_borrow()?;
   let bump = MmAccountConfig::read_bump(data.as_ref())?;
   drop(data);
   let bump_seed = [bump];
   let seeds = [
      Seed::from(MM_ACCOUNT_CONFIG_SEED),
      Seed::from(&bump_seed as &[u8]),
   ];
   let signers = [Signer::from(&seeds)];
   Transfer::new(
      from,
      to,
      config,
      amount,
   )
   .invoke_signed(&signers)
}
