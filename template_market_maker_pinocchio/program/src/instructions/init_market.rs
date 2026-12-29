use pinocchio::{
   account::AccountView, address::{address_eq}, cpi::{Seed, Signer}, error::ProgramError, hint::unlikely,
   ProgramResult, Address
};
use pinocchio_log::log;
use pinocchio_system::ID as SYSTEM_ID;

use crate::checks::admin_is;
use spamm_aggregator::{
   helpers::{create_pda_account, get_rent, verify_rent_sysvar, verify_signer, verify_system_program},
   state::{
      market_id_pda_seed_parts, MarketId, MmMarketDataPdaData,
      MM_MARKET_DATA_PDA_DISCRIMINATOR, MM_MARKET_DATA_PDA_MIN_LEN, MM_MARKET_DATA_PDA_SEED,
   },
};

pub const INIT_MARKET_IX_DISCRIMINATOR: u8 = 111;

pub fn process(program_id: &Address, accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
   let market_id = MarketId::decode(data).ok_or(ProgramError::InvalidInstructionData)?;
   let [
      feepayer,       // `verify_signer`; `admin_is`
      config,         // `admin_is`
      market,         // `Address::find_program_address`; empty
      rent_sysvar,    // `verify_rent_sysvar`
      system_program, // `verify_system_program`
   ] = accounts else {
      log!("init_market: accounts");
      return Err(ProgramError::NotEnoughAccountKeys);
   };
   verify_signer(feepayer)?;
   verify_rent_sysvar(rent_sysvar)?;
   verify_system_program(system_program)?;
   if unlikely(!admin_is(feepayer, config, program_id)) {
      log!("init_market: admin");
      return Err(ProgramError::IncorrectAuthority);
   }
   if unlikely(market.data_len() != 0 || !market.owned_by(&SYSTEM_ID)) {
      log!("init_market: account must be empty");
      return Err(ProgramError::InvalidAccountData);
   }

   let wire = market_id.as_bytes();
   let (body, operator, mint) = market_id_pda_seed_parts(&wire);
   let (pda, bump) = Address::find_program_address(
      &[MM_MARKET_DATA_PDA_SEED, body, operator, mint],
      program_id,
   );
   if unlikely(!address_eq(market.address(), &pda)) {
      return Err(ProgramError::InvalidSeeds);
   }

   let space = MM_MARKET_DATA_PDA_MIN_LEN as u64;
   let bump_seed = [bump];
   let signer_seeds = [
      Seed::from(MM_MARKET_DATA_PDA_SEED),
      Seed::from(body),
      Seed::from(operator),
      Seed::from(mint),
      Seed::from(&bump_seed as &[u8]),
   ];
   let signers = [Signer::from(&signer_seeds)];
   create_pda_account(
      feepayer,
      market,
      get_rent(rent_sysvar, space)?,
      space,
      program_id,
      &signers,
   )?;
   let mut body = market.try_borrow_mut()?;
   let initial = MmMarketDataPdaData {
      discriminator: MM_MARKET_DATA_PDA_DISCRIMINATOR,
      bump,
      market_id,
   };
   zeropod::write(&initial, &mut body[..MM_MARKET_DATA_PDA_MIN_LEN])?;
   Ok(())
}
