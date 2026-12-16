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
use pinocchio_system::instructions::CreateAccount;

use crate::state::InitProgramIxPayload;
use spamm_aggregator::{
   helpers::{
      get_rent, verify_rent_sysvar, verify_signer, verify_system_program,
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

   if unlikely(config_pda.lamports() > 0 || config_pda.data_len() != 0) {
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
      CreateAccount {
         from: feepayer,
         to: config_pda,
         lamports: get_rent(rent_sysvar, config_space)?,
         space: config_space,
         owner: program_id,
      }
      .invoke_signed(&signers)?;
   }

   {
      let mut data = config_pda.try_borrow_mut()?;
      let initial = MmAccountConfig {
         discriminator: MM_ACCOUNT_CONFIG_DISCRIMINATOR,
         bump: config_bump,
         admin: parsed.admin,
         rfq_signer: parsed.rfq_signer,
      };
      zeropod::write(&initial, &mut data[..MM_CONFIG_PDA_HEADER_LEN])?;
   }

   Ok(())
}
