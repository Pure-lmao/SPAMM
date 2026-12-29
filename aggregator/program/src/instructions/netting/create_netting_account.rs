//! Create a Mode 0 liability netting account for `(mm_program, event_id, period, operator, mint)`.
//! Requires `operator` to be approved on `config_pda` and the `(mm, mint)` vault to have Mode 0 enabled.
//!
//! Accounts (8):
//! 0. `mm_admin` (writable signer)
//! 1. `mm_program` (readonly)
//! 2. `mm_config_pda` (readonly)
//! 3. `config_pda` (readonly) — pause-checked and approved-operator checked
//! 4. `mm_encumbrance_pda` (readonly) — checked Mode 0 enabled
//! 5. `netting_pda` (writable)
//! 6. `rent_sysvar` (readonly)
//! 7. `system_program` (readonly)
//!
//! Data: [`CreateNettingIxData`] — event_id, period, operator, mint, netting_kind (1|2|3|4; 4 = FightGrid).

use pinocchio::{
   AccountView, ProgramResult, address::address_eq, cpi::{Seed, Signer},
   error::ProgramError, hint::unlikely,
};
use pinocchio_log::log;

use crate::{
   ID,
   errors::SpammError,
   helpers::{
      create_pda_account, ensure_pda_unused, find_netting_pda, get_portfolio_mode, get_rent,
      is_netting_operator_approved, verify_config_pda, verify_mm_admin, verify_mm_encumbrance_pda,
      verify_mm_program_executable, verify_rent_sysvar, verify_signer, verify_system_program,
   },
   state::{
      CreateNettingIxData, NETTING_PDA_SEED, NettingKind, is_mode0_enabled,
      init_netting_account_bytes, initial_netting_alloc_len, sport_family,
   },
};

pub const CREATE_NETTING_ACCOUNT_IX_DISCRIMINATOR: u8 = 130;

pub fn process(accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
   let [
      mm_admin,
      mm_program_account,
      mm_config_pda,
      config_pda,
      mm_encumbrance_pda,
      netting_pda,
      rent_sysvar,
      system_program,
   ] = accounts else {
      log!("create_netting_account: accounts mismatch");
      return Err(ProgramError::NotEnoughAccountKeys);
   };

   verify_signer(mm_admin)?;
   verify_config_pda(config_pda, true)?;
   verify_mm_program_executable(mm_program_account)?;
   verify_mm_admin(mm_admin, mm_program_account, mm_config_pda)?;
   verify_rent_sysvar(rent_sysvar)?;
   verify_system_program(system_program)?;

   let ix = CreateNettingIxData::decode(data)?;
   let kind = NettingKind::from_u8(ix.netting_kind)?;
   let family = sport_family(ix.event_id.sport, ix.period);
   if unlikely(!kind.allowed_for_family(family)) {
      log!("create_netting_account: netting kind not allowed for sport family");
      return Err(ProgramError::InvalidInstructionData);
   }

   if unlikely(!is_netting_operator_approved(config_pda, &ix.operator)?) {
      log!("create_netting_account: operator not approved for netting");
      return Err(SpammError::OperatorNotNettingApproved.into());
   }

   if verify_mm_encumbrance_pda(mm_encumbrance_pda, mm_program_account, &ix.mint).is_none() {
      log!("create_netting_account: invalid mm encumbrance pda");
      return Err(ProgramError::InvalidAccountOwner);
   }
   if unlikely(!is_mode0_enabled(get_portfolio_mode(mm_encumbrance_pda)?)) {
      log!("create_netting_account: vault does not have Mode 0 enabled");
      return Err(SpammError::PortfolioModeMismatch.into());
   }

   ensure_pda_unused(netting_pda, "create_netting_account")?;

   let event_id_wire = ix.event_id.as_wire_bytes();
   let (pda, bump) = find_netting_pda(
      mm_program_account.address(),
      &event_id_wire,
      ix.period,
      &ix.operator,
      &ix.mint,
   );
   if unlikely(!address_eq(netting_pda.address(), &pda)) {
      log!("create_netting_account: netting pda is invalid");
      return Err(ProgramError::InvalidSeeds);
   }

   let period_seed = [ix.period];
   let bump_seed = [bump];
   let signer_seeds = [
      Seed::from(NETTING_PDA_SEED),
      Seed::from(mm_program_account.address().as_ref()),
      Seed::from(event_id_wire.as_slice()),
      Seed::from(period_seed.as_slice()),
      Seed::from(ix.operator.as_ref()),
      Seed::from(ix.mint.as_ref()),
      Seed::from(&bump_seed),
   ];
   let signers = [Signer::from(&signer_seeds)];

   let space = initial_netting_alloc_len(kind, ix.event_id.sport) as u64;
   create_pda_account(
      mm_admin,
      netting_pda,
      get_rent(rent_sysvar, space)?,
      space,
      &ID,
      &signers,
   )?;

   {
      let mut acc_data = netting_pda.try_borrow_mut()?;
      init_netting_account_bytes(acc_data.as_mut(), bump, kind, ix.period, ix.event_id)?;
   }

   Ok(())
}
