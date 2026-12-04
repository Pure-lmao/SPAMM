use core::result::Result;

use pinocchio::{
   account::AccountView,
   ProgramResult,
   error::ProgramError,
   hint::unlikely,
   address::{Address, address_eq},
};
use spamm_aggregator::helpers::verify_invoked_via_aggregator;
use spamm_aggregator::state::{
   EVENT_STATE_DISCRIMINATOR, EVENT_STATE_HEADER_LEN, EVENT_STATE_SEED, EventGameState,
   EventId, EventStateData, MARKET_ID_LEN, MMQuoteBuffer, MarketId,
   market_id_pda_seed_parts, mm_quote::MMQuoteBufferView, MmAccountConfig, MmMarketDataPdaData,
};
use zeropod::{Layout, ZeroPod};
use crate::constants::{find_config_pda, MM_MARKET_DATA_PDA_SEED};

/// Prepend the SPAMM instruction discriminator so aggregator decode helpers see a full wire buffer.
#[inline(always)]
pub fn spamm_ix_wire<const WIRE_LEN: usize>(
   discriminator: u8,
   data_after_router: &[u8],
) -> Result<[u8; WIRE_LEN], ProgramError> {
   if data_after_router.len() != WIRE_LEN - 1 {
      return Err(ProgramError::InvalidInstructionData);
   }
   let mut wire = [0u8; WIRE_LEN];
   wire[0] = discriminator;
   wire[1..].copy_from_slice(data_after_router);
   Ok(wire)
}

/// Fill CPI must present the aggregator config PDA as a signer.
#[inline(always)]
pub fn verify_aggregator_cpi(config_pda: &AccountView) -> ProgramResult {
   verify_invoked_via_aggregator(config_pda)
}

/// MM config PDA `["config"]` under `program_id`; `feepayer` must match `admin`.
#[inline(always)]
pub fn verify_mm_config_auth(
   program_id: &Address,
   feepayer: &AccountView,
   config_pda: &AccountView,
) -> Result<(), ProgramError> {
   let (expected_config, _) = find_config_pda(program_id);
   if unlikely(!address_eq(config_pda.address(), &expected_config)) {
      return Err(ProgramError::InvalidSeeds);
   }

   let data = config_pda.try_borrow()?;
   let stored_admin = MmAccountConfig::read_admin(data.as_ref())?;

   if unlikely(!address_eq(feepayer.address(), &stored_admin)) {
      return Err(ProgramError::InvalidInstructionData);
   }

   Ok(())
}

#[inline(always)]
pub fn find_event_state_pda(program_id: &Address, event_id: &EventId) -> (Address, u8) {
   let event_id_wire = event_id.as_wire_bytes();
   let seeds: [&[u8]; 2] = [EVENT_STATE_SEED, event_id_wire.as_slice()];
   Address::find_program_address(&seeds, program_id)
}

#[inline(always)]
pub fn verify_event_state_pda(
   event_state_pda: &AccountView,
   program_id: &Address,
   event_id: &EventId,
) -> Result<EventStateData, ProgramError> {
   if unlikely(!event_state_pda.owned_by(program_id)) {
      return Err(ProgramError::InvalidAccountOwner);
   }

   let event_state_data = match event_state_pda.try_borrow() {
      Ok(data) => data,
      Err(_) => return Err(ProgramError::InvalidAccountData),
   };

   if unlikely(event_state_data.len() < EVENT_STATE_HEADER_LEN) {
      return Err(ProgramError::InvalidAccountData);
   }

   // SAFETY: header length checked.
   let event_state_view =
      unsafe { EventStateData::view_unchecked(&event_state_data[..EVENT_STATE_HEADER_LEN]) };
   let state = EventStateData::own(event_state_view);

   if unlikely(state.discriminator != EVENT_STATE_DISCRIMINATOR) {
      return Err(ProgramError::InvalidAccountData);
   }

   let event_id_wire = event_id.as_wire_bytes();
   let expected_pda = Address::derive_address(
      &[EVENT_STATE_SEED, event_id_wire.as_slice()],
      Some(state.bump),
      program_id,
   );

   if unlikely(!address_eq(event_state_pda.address(), &expected_pda)) {
      return Err(ProgramError::InvalidSeeds);
   }

   if unlikely(!state.event_id.eq(event_id)) {
      return Err(ProgramError::InvalidAccountData);
   }

   Ok(state)
}

/// Market-data PDA: `["market_data", market_id_body, operator, mint]`.
#[inline(always)]
pub fn find_market_data_pda_from_wire(program_id: &Address, market_wire: &[u8; MARKET_ID_LEN]) -> (Address, u8) {
   let (body, operator, mint) = market_id_pda_seed_parts(market_wire);
   let seeds: [&[u8]; 4] = [MM_MARKET_DATA_PDA_SEED, body, operator, mint];
   Address::find_program_address(&seeds, program_id)
}

#[inline(always)]
pub fn find_market_data_pda(program_id: &Address, market_id: &MarketId) -> (Address, u8) {
   let market_wire = market_id.as_bytes();
   find_market_data_pda_from_wire(program_id, &market_wire)
}

#[inline(always)]
pub fn verify_market_data_pda(
   mm_market_data_pda: &AccountView,
   program_id: &Address,
   market_id: &MarketId,
) -> Result<(), ProgramError> {
   if unlikely(!mm_market_data_pda.owned_by(program_id)) {
      return Err(ProgramError::InvalidAccountOwner);
   }
   let data = mm_market_data_pda.try_borrow()?;
   let bump = MmMarketDataPdaData::read_bump(data.as_ref())?;

   let market_wire = market_id.as_bytes();
   let (body, operator, mint) = market_id_pda_seed_parts(&market_wire);
   let expected_pda = Address::derive_address(
      &[MM_MARKET_DATA_PDA_SEED, body, operator, mint],
      Some(bump),
      program_id,
   );
   if unlikely(!address_eq(mm_market_data_pda.address(), &expected_pda)) {
      return Err(ProgramError::InvalidSeeds);
   }

   Ok(())
}

/// Event state PDA `["event_state", event_id]`, plus sequence and game state.
#[inline(always)]
pub fn verify_event_state(
   event_state_pda: &AccountView,
   program_id: &Address,
   event_id: &EventId,
   event_game_state: &EventGameState,
   event_state_sequence: u16,
) -> bool {
   if unlikely(!event_state_pda.owned_by(program_id)) {
      return false;
   }

   let event_state_data = match event_state_pda.try_borrow() {
      Ok(data) => data,
      Err(_) => return false,
   };

   if unlikely(event_state_data.len() < EVENT_STATE_HEADER_LEN) {
      return false;
   }

   // SAFETY: header length checked.
   let event_state_view =
      unsafe { EventStateData::view_unchecked(&event_state_data[..EVENT_STATE_HEADER_LEN]) };
   let state = EventStateData::own(event_state_view);
   if unlikely(state.discriminator != EVENT_STATE_DISCRIMINATOR) {
      return false;
   }

   let event_id_wire = event_id.as_wire_bytes();
   let seeds = [EVENT_STATE_SEED, event_id_wire.as_slice()];
   let expected_pda = Address::derive_address(
      &seeds,
      Some(state.bump),
      program_id
   );
   if unlikely(!address_eq(event_state_pda.address(), &expected_pda)) {
      return false;
   }

   if unlikely(state.sequence != event_state_sequence) {
      return false;
   }

   if unlikely(state.game_state != *event_game_state) {
      return false;
   }

   if unlikely(!state.event_id.eq(event_id)) {
      return false;
   }

   true
}

#[inline(always)]
pub fn check_quote_matches(expected: &MMQuoteBuffer, account: &MMQuoteBufferView) -> ProgramResult {
   if unlikely(account.is_used() != 0) {
      return Err(ProgramError::InvalidAccountData);
   }
   if unlikely(!address_eq(&expected.user_address, account.user_address())) {
      return Err(ProgramError::InvalidInstructionData);
   }
   if unlikely(!expected.market_id.eq(&MarketId::own(account.market_id()))) {
      return Err(ProgramError::InvalidInstructionData);
   }
   if unlikely(expected.side != account.side()) {
      return Err(ProgramError::InvalidInstructionData);
   }
   if unlikely(expected.max_amount > account.max_amount()) {
      return Err(ProgramError::InvalidInstructionData);
   }
   if unlikely(expected.odds_scaled != account.odds_scaled()) {
      return Err(ProgramError::InvalidInstructionData);
   }
   if unlikely(expected.event_game_state != EventGameState::own(account.event_game_state())) {
      return Err(ProgramError::InvalidInstructionData);
   }
   if unlikely(expected.event_state_sequence != account.event_state_sequence()) {
      return Err(ProgramError::InvalidInstructionData);
   }
   Ok(())
}
