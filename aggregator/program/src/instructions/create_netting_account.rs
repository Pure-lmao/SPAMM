//! Create a liability netting account for an event / operator / mint scope.
//!
//! Accounts (6):
//! 0. `mm_admin` (writable signer)
//! 1. `mm_program` (readonly)
//! 2. `mm_config_pda` (readonly)
//! 3. `netting_pda` (writable)
//! 4. `rent_sysvar` (readonly)
//! 5. `system_program` (readonly)
//!
//! Data: [`NettingScopeIxData`] — event id, operator, mint.

use pinocchio::{
   AccountView, ProgramResult, address::address_eq, cpi::{Seed, Signer},
   error::ProgramError, hint::unlikely,
};
use pinocchio_log::log;
use crate::{
   ID,
   helpers::{
      create_pda_account, ensure_pda_unused, find_netting_pda, get_rent, verify_mm_admin,
      verify_mm_program_executable, verify_rent_sysvar, verify_signer, verify_system_program,
   },
   state::{
      NETTING_ACCOUNT_ALLOC_LEN, NETTING_HEADER_LEN, NETTING_PDA_DISCRIMINATOR, NETTING_PDA_SEED,
      NettingPdaDataHeader, NettingScopeIxData,
   },
};

pub const CREATE_NETTING_ACCOUNT_IX_DISCRIMINATOR: u8 = 130;

pub fn process(accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
   let [
      mm_admin,
      mm_program_account,
      mm_config_pda,
      netting_pda,
      rent_sysvar,
      system_program,
   ] = accounts else {
      log!("create_netting_account: accounts mismatch");
      return Err(ProgramError::NotEnoughAccountKeys);
   };

   verify_signer(&mm_admin)?;
   verify_mm_admin(mm_admin, mm_program_account, mm_config_pda)?;
   verify_rent_sysvar(&rent_sysvar)?;
   verify_system_program(&system_program)?;
   verify_mm_program_executable(&mm_program_account)?;

   let scope = NettingScopeIxData::decode(data)?;
   let event_id = scope.event_id;

   ensure_pda_unused(netting_pda, "create_netting_account")?;

   let event_id_wire = event_id.as_wire_bytes();
   let (pda, bump) = find_netting_pda(
      mm_program_account.address(),
      &event_id_wire,
      &scope.operator,
      &scope.mint,
   );
   if unlikely(!address_eq(netting_pda.address(), &pda)) {
      log!("create_netting_account: netting pda is invalid");
      return Err(ProgramError::InvalidSeeds);
   }

   let bump_seed = [bump];
   let signer_seeds = [
      Seed::from(NETTING_PDA_SEED),
      Seed::from(mm_program_account.address().as_ref()),
      Seed::from(event_id_wire.as_slice()),
      Seed::from(scope.operator.as_ref()),
      Seed::from(scope.mint.as_ref()),
      Seed::from(&bump_seed),
   ];
   let signers = [Signer::from(&signer_seeds)];

   let space = NETTING_ACCOUNT_ALLOC_LEN as u64;
   create_pda_account(
      mm_admin,
      netting_pda,
      get_rent(rent_sysvar, space)?,
      space,
      &ID,
      &signers,
   )?;

   let header = NettingPdaDataHeader {
      discriminator: NETTING_PDA_DISCRIMINATOR,
      bump,
      event_id,
      open_home: 0,
      open_away: 0,
      open_draw: 0,
      number_of_lines: 0,
   };
   {
      let mut acc_data = netting_pda.try_borrow_mut()?;
      zeropod::write(&header, &mut acc_data[..NETTING_HEADER_LEN])?;
   }

   Ok(())
}
