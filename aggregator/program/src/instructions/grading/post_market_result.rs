//! Post a write-once `MarketResultPda` for player props and non-score markets.
//!
//! Accounts (6):
//! 0. `authority` (writable signer) — `operator` or `config.authority`; pays rent
//! 1. `config_pda` (readonly)
//! 2. `market_result_pda` (writable)
//! 3. `rent_sysvar` (readonly)
//! 4. `system_program` (readonly)
//! 5. `clock_sysvar` (readonly)
//!
//! Data: [`PostMarketResultIxData`] (56 bytes).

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
      clock_unix_timestamp_u64, create_pda_account, find_market_result_pda, get_rent,
      verify_authority, verify_clock_sysvar, verify_config_pda, verify_rent_sysvar, verify_signer,
      verify_system_program,
   },
   state::{
      EventId, MARKET_RESULT_DISCRIMINATOR, MARKET_RESULT_LEN, MARKET_RESULT_SEED,
      MarketResultPdaData, MarketResultStatus, PostMarketResultIxData, ids::num_sides_for_mkt,
      market_uses_event_result_parts, split_market_info,
   },
};

pub const POST_MARKET_RESULT_IX_DISCRIMINATOR: u8 = 103;

pub fn process(accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
   let [
      authority,
      config_pda,
      market_result_pda,
      rent_sysvar,
      system_program,
      clock_sysvar,
   ] = accounts else {
      log!("post_market_result: accounts mismatch");
      return Err(ProgramError::NotEnoughAccountKeys);
   };

   let ix = PostMarketResultIxData::view_checked(data)?;
   let event_id = EventId::own(ix.event_id());
   let player = ix.player();
   let mkt = ix.mkt();
   let period = ix.period();
   let status = ix.status();
   let winning_side = ix.winning_side();

   if unlikely(market_uses_event_result_parts(event_id.sport, period, player, mkt)) {
      log!("post_market_result: market routes to EventResultPda");
      return Err(ProgramError::InvalidInstructionData);
   }

   let Some(num_sides) = num_sides_for_mkt(mkt) else {
      log!("post_market_result: unknown mkt");
      return Err(ProgramError::InvalidInstructionData);
   };

   match status {
      x if x == MarketResultStatus::Resolved as u8 => {
         if unlikely(winning_side >= num_sides) {
            log!("post_market_result: winning_side out of range");
            return Err(ProgramError::InvalidInstructionData);
         }
      }
      x if x == MarketResultStatus::HalfWin as u8 => {
         let expected_side = split_market_info(event_id.sport, player, mkt)
            .and_then(|info| info.quarter_half_win_side);
         if unlikely(expected_side != Some(winning_side)) {
            log!("post_market_result: HalfWin requires quarter-ball market and matching side");
            return Err(ProgramError::InvalidInstructionData);
         }
      }
      x if x == MarketResultStatus::Cancelled as u8 => {}
      x if x == MarketResultStatus::Push as u8 => {
         let allows_push = split_market_info(event_id.sport, player, mkt)
            .map(|info| info.has_push)
            .unwrap_or(true);
         if unlikely(!allows_push) {
            log!("post_market_result: Push not allowed on non-pushable market");
            return Err(ProgramError::InvalidInstructionData);
         }
      }
      _ => {
         log!("post_market_result: invalid status");
         return Err(ProgramError::InvalidInstructionData);
      }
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

   if unlikely(market_result_pda.data_len() != 0 || !market_result_pda.owned_by(&SYSTEM_ID)) {
      log!("post_market_result: result already posted");
      return Err(SpammError::ResultAlreadyPosted.into());
   }

   let event_id_wire = event_id.as_wire_bytes();
   let (expected, bump) =
      find_market_result_pda(operator, &event_id_wire, player, mkt, period);
   if unlikely(!address_eq(market_result_pda.address(), &expected)) {
      log!("post_market_result: market_result_pda seeds mismatch");
      return Err(ProgramError::InvalidSeeds);
   }

   let finalized_at = clock_unix_timestamp_u64(clock_sysvar)?;
   let player_le = player.to_le_bytes();
   let mkt_le = mkt.to_le_bytes();
   let period_seed = [period];
   let bump_seed = [bump];
   let signer_seeds = [
      Seed::from(MARKET_RESULT_SEED),
      Seed::from(operator.as_ref()),
      Seed::from(event_id_wire.as_slice()),
      Seed::from(player_le.as_slice()),
      Seed::from(mkt_le.as_slice()),
      Seed::from(period_seed.as_slice()),
      Seed::from(&bump_seed),
   ];
   let signers = [Signer::from(&signer_seeds)];

   let space = MARKET_RESULT_LEN as u64;
   create_pda_account(
      authority,
      market_result_pda,
      get_rent(rent_sysvar, space)?,
      space,
      &ID,
      &signers,
   )?;

   let body = MarketResultPdaData {
      discriminator: MARKET_RESULT_DISCRIMINATOR,
      bump,
      status,
      winning_side,
      finalized_at,
   };
   let mut out = market_result_pda.try_borrow_mut()?;
   zeropod::write(&body, out.as_mut())?;
   Ok(())
}
