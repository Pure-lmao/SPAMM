//! One-time setup: create `["config"]` PDA.
//!
//! Accounts **(4)**:
//! 0. `feepayer` (signer)
//! 1. `config_pda` (writable, empty)
//! 2. `rent_sysvar` (readonly)
//! 3. `system_program` (readonly)
//!
//! Instruction `data`: [`InitProgramIxPayload`] — `admin` + `rfq_signer` pubkeys (`admin` must equal `feepayer`).

use pinocchio::{
   AccountView, Address, ProgramResult,
   address::address_eq,
   cpi::{Seed, Signer},
   error::ProgramError,
   hint::unlikely,
};
use pinocchio_log::log;
use pinocchio_system::ID as SYSTEM_ID;

use crate::state::InitProgramIxPayload;
use spamm_aggregator::{
   helpers::{
      create_pda_account, get_rent, verify_rent_sysvar, verify_signer, verify_system_program,
   },
   state::{
      MmAccountConfig, MM_CONFIG_PDA_HEADER_LEN, MM_ACCOUNT_CONFIG_SEED,
      MM_ACCOUNT_CONFIG_DISCRIMINATOR,
   },
};

pub const INIT_PROGRAM_IX_DISCRIMINATOR: u8 = 100;

pub fn process(program_id: &Address, accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
   let parsed = InitProgramIxPayload::decode(data)?;
   let [
      feepayer,
      config_pda,
      rent_sysvar,
      system_program,
   ] = accounts else {
      log!("init_program: accounts mismatch");
      return Err(ProgramError::NotEnoughAccountKeys);
   };

   verify_signer(feepayer)?;
   verify_rent_sysvar(rent_sysvar)?;
   verify_system_program(system_program)?;

   if unlikely(!address_eq(feepayer.address(), &parsed.admin)) {
      log!("init_program: feepayer must match admin");
      return Err(ProgramError::InvalidInstructionData);
   }

   if unlikely(config_pda.data_len() != 0 || !config_pda.owned_by(&SYSTEM_ID)) {
      log!("init_program: config pda must be empty");
      return Err(ProgramError::InvalidAccountData);
   }

   let (config_addr, config_bump) = Address::find_program_address(&[MM_ACCOUNT_CONFIG_SEED], program_id);
   if unlikely(!address_eq(config_pda.address(), &config_addr)) {
      log!("init_program: config pda invalid");
      return Err(ProgramError::InvalidSeeds);
   }

   {
      let config_b = [config_bump];
      let config_signer = [
         Seed::from(MM_ACCOUNT_CONFIG_SEED),
         Seed::from(&config_b as &[u8]),
      ];
      let signers = [Signer::from(&config_signer)];

      let config_space = MM_CONFIG_PDA_HEADER_LEN as u64;
      create_pda_account(
         feepayer,
         config_pda,
         get_rent(rent_sysvar, config_space)?,
         config_space,
         program_id,
         &signers,
      )?;
   }

   {
      let mut data = config_pda.try_borrow_mut()?;
      let initial = MmAccountConfig {
         discriminator: MM_ACCOUNT_CONFIG_DISCRIMINATOR,
         bump: config_bump,
         admin: parsed.admin,
         rfq_signer: parsed.rfq_signer,
         allow_rfq_without_pdas: false,
      };
      zeropod::write(&initial, &mut data[..MM_CONFIG_PDA_HEADER_LEN])?;
   }

   Ok(())
}
