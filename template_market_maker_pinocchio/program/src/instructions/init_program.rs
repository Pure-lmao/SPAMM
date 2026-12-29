use pinocchio::{
   account::AccountView, address::address_eq, cpi::{Seed, Signer}, error::ProgramError, hint::unlikely,
   Address, ProgramResult,
};
use pinocchio_log::log;
use pinocchio_system::ID as SYSTEM_ID;

use spamm_aggregator::{
   constants::ADDRESS_LEN,
   helpers::{
      create_pda_account, get_rent, verify_rent_sysvar, verify_signer, verify_system_program,
   },
   readers::read_address_unchecked,
   state::{
      MmAccountConfig, MM_ACCOUNT_CONFIG_DISCRIMINATOR, MM_ACCOUNT_CONFIG_SEED,
      MM_CONFIG_PDA_HEADER_LEN
   },
};

pub const INIT_PROGRAM_IX_DISCRIMINATOR: u8 = 100;

pub fn process(program_id: &Address, accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
   if unlikely(data.len() != 2 * ADDRESS_LEN) {
      log!("init_program: data len");
      return Err(ProgramError::InvalidInstructionData);
   }
   let admin = unsafe { read_address_unchecked(data.as_ptr(), 0) };
   let rfq_signer = unsafe { read_address_unchecked(data.as_ptr(), ADDRESS_LEN) };

   let [
      feepayer,                 // `verify_signer`; address equals ix admin
      config_pda,               // `Address::find_program_address` (`["config"]`); empty
      rent_sysvar,              // `verify_rent_sysvar`
      system_program,           // `verify_system_program`
   ] = accounts else {
      log!("init_program: accounts");
      return Err(ProgramError::NotEnoughAccountKeys);
   };

   verify_signer(feepayer)?;
   verify_rent_sysvar(rent_sysvar)?;
   verify_system_program(system_program)?;
   if unlikely(!address_eq(feepayer.address(), &admin)) {
      log!("init_program: feepayer must be admin");
      return Err(ProgramError::InvalidInstructionData);
   }
   if unlikely(
      config_pda.data_len() != 0
         || !config_pda.owned_by(&SYSTEM_ID)
   ) {
      log!("init_program: accounts must be empty");
      return Err(ProgramError::InvalidAccountData);
   }

   let (config_addr, config_bump) = Address::find_program_address(&[MM_ACCOUNT_CONFIG_SEED], program_id);
   if unlikely(!address_eq(config_pda.address(), &config_addr)) {
      return Err(ProgramError::InvalidSeeds);
   }

   {
      let bump_seed = [config_bump];
      let signer_seeds = [
         Seed::from(MM_ACCOUNT_CONFIG_SEED),
         Seed::from(&bump_seed as &[u8]),
      ];
      let signers = [Signer::from(&signer_seeds)];
      let space = MM_CONFIG_PDA_HEADER_LEN as u64;
      create_pda_account(
         feepayer,
         config_pda,
         get_rent(rent_sysvar, space)?,
         space,
         program_id,
         &signers,
      )?;
   }
   {
      let mut body = config_pda.try_borrow_mut()?;
      let initial = MmAccountConfig {
         discriminator: MM_ACCOUNT_CONFIG_DISCRIMINATOR,
         bump: config_bump,
         admin,
         rfq_signer,
         allow_rfq_without_pdas: false,
      };
      zeropod::write(&initial, &mut body[..MM_CONFIG_PDA_HEADER_LEN])?;
   }

   Ok(())
}
