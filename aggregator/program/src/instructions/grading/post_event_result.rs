//! Post a write-once `EventResultPda` for all score-derived markets on `(operator, event_id, period)`.
//!
//! Accounts (6):
//! 0. `authority` (writable signer) — `operator` or `config.authority`; pays rent
//! 1. `config_pda` (readonly)
//! 2. `event_result_pda` (writable)
//! 3. `rent_sysvar` (readonly)
//! 4. `system_program` (readonly)
//! 5. `clock_sysvar` (readonly)
//!
//! Data: [`PostEventResultIxData`] (49 bytes).

use pinocchio::{
   AccountView, ProgramResult, address::address_eq, cpi::{Seed, Signer},
   error::ProgramError, hint::unlikely,
};
use pinocchio_log::log;
use pinocchio_system::ID as SYSTEM_ID;
use zeropod::ZeroPod;

use crate::{
   ID,
   errors::SpammError,
   helpers::{
      clock_unix_timestamp_u32, create_pda_account, find_event_result_pda, get_rent,
      verify_authority, verify_clock_sysvar, verify_config_pda, verify_rent_sysvar, verify_signer,
      verify_system_program,
   },
   state::{
      EVENT_RESULT_DISCRIMINATOR, EVENT_RESULT_LEN, EVENT_RESULT_SEED, EventId, EventResultPdaData,
      EventResultStatus, PostEventResultIxData, SportFamily, sport_family, unpack_fight_outcome,
   },
};

pub const POST_EVENT_RESULT_IX_DISCRIMINATOR: u8 = 102;

pub fn process(accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
   let [
      authority,
      config_pda,
      event_result_pda,
      rent_sysvar,
      system_program,
      clock_sysvar,
   ] = accounts else {
      log!("post_event_result: accounts mismatch");
      return Err(ProgramError::NotEnoughAccountKeys);
   };

   let ix = PostEventResultIxData::view_checked(data)?;
   let status = ix.status();
   if unlikely(
      status != EventResultStatus::Final as u8 && status != EventResultStatus::Cancelled as u8,
   ) {
      log!("post_event_result: status must be Final (1) or Cancelled (2)");
      return Err(ProgramError::InvalidInstructionData);
   }

   verify_signer(authority)?;
   verify_config_pda(config_pda, true)?;
   verify_rent_sysvar(rent_sysvar)?;
   verify_system_program(system_program)?;
   verify_clock_sysvar(clock_sysvar)?;

   let operator = ix.operator();
   if !address_eq(authority.address(), operator) {
      verify_authority(authority, config_pda)?;
   }

   if unlikely(event_result_pda.data_len() != 0 || !event_result_pda.owned_by(&SYSTEM_ID)) {
      log!("post_event_result: result already posted");
      return Err(SpammError::ResultAlreadyPosted.into());
   }

   let period = ix.period();
   let event_id = EventId::own(ix.event_id());
   let family = sport_family(event_id.sport, period);
   if unlikely(family == SportFamily::Generic) {
      log!("post_event_result: generic sport must use MarketResultPda");
      return Err(ProgramError::InvalidInstructionData);
   }
   if family == SportFamily::Combat && status == EventResultStatus::Final as u8 {
      unpack_fight_outcome(event_id.sport, ix.home_score(), ix.away_score())
         .map_err(|_| ProgramError::InvalidInstructionData)?;
   }

   let event_id_wire = event_id.as_wire_bytes();
   let (expected, bump) = find_event_result_pda(operator, &event_id_wire, period);
   if unlikely(!address_eq(event_result_pda.address(), &expected)) {
      log!("post_event_result: event_result_pda seeds mismatch");
      return Err(ProgramError::InvalidSeeds);
   }

   let finalized_at = clock_unix_timestamp_u32(clock_sysvar)?;
   let period_seed = [period];
   let bump_seed = [bump];
   let signer_seeds = [
      Seed::from(EVENT_RESULT_SEED),
      Seed::from(operator.as_ref()),
      Seed::from(event_id_wire.as_slice()),
      Seed::from(period_seed.as_slice()),
      Seed::from(&bump_seed),
   ];
   let signers = [Signer::from(&signer_seeds)];

   let space = EVENT_RESULT_LEN as u64;
   create_pda_account(
      authority,
      event_result_pda,
      get_rent(rent_sysvar, space)?,
      space,
      &ID,
      &signers,
   )?;

   let body = EventResultPdaData {
      discriminator: EVENT_RESULT_DISCRIMINATOR,
      bump,
      status,
      home_score: ix.home_score(),
      away_score: ix.away_score(),
      finalized_at,
   };
   let mut out = event_result_pda.try_borrow_mut()?;
   zeropod::write(&body, out.as_mut())?;
   Ok(())
}
