//! Create the aggregator config PDA and the MM list PDA.
//!
//! Accounts (5):
//! 0. `authority` (writable signer) — pays rent; stored as initial config authority
//! 1. `config_pda` (writable)
//! 2. `mm_list_pda` (writable)
//! 3. `rent_sysvar` (readonly)
//! 4. `system_program` (readonly)
//!
//! Data: none.

use pinocchio::{
   AccountView, ProgramResult, address::address_eq, cpi::{Seed, Signer},
   error::ProgramError, hint::unlikely,
};
use pinocchio_log::log;
use crate::{
   ID,
   constants::{
      CONFIG_PDA_BUMP, CONFIG_PDA_SEED, MM_LIST_BUMP, MM_LIST_PDA,
      MM_LIST_PDA_SEED,
   },
   helpers::{
      create_pda_account, ensure_pda_unused, get_rent, verify_config_pda, verify_rent_sysvar,
      verify_signer, verify_system_program,
   },
   state::{
      CONFIG_PDA_DISCRIMINATOR, CONFIG_PDA_LEN, ConfigPdaData,
      MM_LIST_HEADER_LEN, MM_LIST_PDA_DISCRIMINATOR,
   },
   writers::write_arbitrary_bytes_unchecked,
};

pub const INIT_PROGRAM_IX_DISCRIMINATOR: u8 = 0;

pub fn process(accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
   let [
      authority,
      config_pda,
      mm_list_pda,
      rent_sysvar,
      system_program,
   ] = accounts else {
      log!("init_program: accounts mismatch");
      return Err(ProgramError::NotEnoughAccountKeys);
   };

   if unlikely(!data.is_empty()) {
      log!("init_program: instruction data must be empty");
      return Err(ProgramError::InvalidInstructionData);
   }

   verify_signer(&authority)?;
   verify_rent_sysvar(&rent_sysvar)?;
   verify_system_program(&system_program)?;

   //-----CONFIG PDA-----

   ensure_pda_unused(config_pda, "init_program config")?;
   verify_config_pda(&config_pda, false)?;

   let config_bump_seed = [CONFIG_PDA_BUMP];
   let signer_seeds: [Seed<'_>; 2] = [
      Seed::from(CONFIG_PDA_SEED),
      Seed::from(&config_bump_seed as &[u8]),
   ];
   let config_signer = Signer::from(&signer_seeds);

   let config_space = CONFIG_PDA_LEN as u64;
   create_pda_account(
      authority,
      config_pda,
      get_rent(rent_sysvar, config_space)?,
      config_space,
      &ID,
      &[config_signer],
   )?;

   let body = ConfigPdaData {
      discriminator: CONFIG_PDA_DISCRIMINATOR,
      status: 0,
      authority: *authority.address(),
      live_cashout_delay: 0,
   };
   {
      let mut out = config_pda.try_borrow_mut()?;
      zeropod::write(&body, out.as_mut())?;
   }

   //-----MM LIST PDA-----

   ensure_pda_unused(mm_list_pda, "init_program mm_list")?;

   if unlikely(!address_eq(mm_list_pda.address(), &MM_LIST_PDA)) {
      log!("init_program: mm_list pda address mismatch");
      return Err(ProgramError::InvalidSeeds);
   }

   let mm_list_bump_seed = [MM_LIST_BUMP];
   let mm_list_signer_seeds = [
      Seed::from(MM_LIST_PDA_SEED),
      Seed::from(&mm_list_bump_seed as &[u8]),
   ];
   let mm_list_signers = [Signer::from(&mm_list_signer_seeds)];

   let mm_list_space = MM_LIST_HEADER_LEN as u64;
   create_pda_account(
      authority,
      mm_list_pda,
      get_rent(rent_sysvar, mm_list_space)?,
      mm_list_space,
      &ID,
      &mm_list_signers,
   )?;

   unsafe {
      let p = mm_list_pda.data_mut_ptr();
      write_arbitrary_bytes_unchecked(p, 0, &[MM_LIST_PDA_DISCRIMINATOR, 0, 0]);
   }

   Ok(())
}