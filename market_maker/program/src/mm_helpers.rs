use core::result::Result;

use pinocchio::{
   ProgramResult,
   account::AccountView,
   address::{Address, address_eq},
   error::ProgramError,
   hint::unlikely,
};
use pinocchio_log::log;
use zeropod::{Layout, ZeroPod};

use crate::constants::{MM_MARKET_DATA_PDA_SEED, MM_PARLAY_QUOTE_BUFFER_SEED, MM_QUOTE_BUFFER_SEED};
use spamm_aggregator::state::{
   EVENT_STATE_DISCRIMINATOR, EVENT_STATE_HEADER_LEN, EVENT_STATE_SEED, EventGameState, EventId,
   EventStateData, MMQuoteBuffer, MarketId, MARKET_ID_LEN, MM_ACCOUNT_CONFIG_SEED,
   market_id_pda_seed_parts, mm_quote::MMQuoteBufferView,
   MmAccountConfig, MmMarketDataPdaData,
};

#[inline(always)]
pub fn find_mm_config_pda(program_id: &Address) -> (Address, u8) {
   Address::find_program_address(&[MM_ACCOUNT_CONFIG_SEED], program_id)
}

#[inline(always)]
pub fn mm_config_address_ok(config_pda: &AccountView, program_id: &Address) -> bool {
   address_eq(config_pda.address(), &find_mm_config_pda(program_id).0)
}

#[inline(always)]
pub fn find_quote_buffer_pda(program_id: &Address) -> (Address, u8) {
   Address::find_program_address(&[MM_QUOTE_BUFFER_SEED], program_id)
}

#[inline(always)]
pub fn quote_buffer_address_ok(buf: &AccountView, program_id: &Address) -> bool {
   address_eq(buf.address(), &find_quote_buffer_pda(program_id).0)
}

#[inline(always)]
pub fn find_parlay_quote_buffer_pda(program_id: &Address) -> (Address, u8) {
   Address::find_program_address(&[MM_PARLAY_QUOTE_BUFFER_SEED], program_id)
}

#[inline(always)]
pub fn parlay_quote_buffer_address_ok(buf: &AccountView, program_id: &Address) -> bool {
   address_eq(buf.address(), &find_parlay_quote_buffer_pda(program_id).0)
}

/// MM config PDA `["config"]` under `program_id`; `feepayer` must match `admin`.
#[inline(always)]
pub fn verify_mm_config_auth(
   feepayer: &AccountView,
   config_pda: &AccountView,
   program_id: &Address,
) -> Result<(), ProgramError> {
   if unlikely(!mm_config_address_ok(config_pda, program_id)) {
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
fn verify_event_state_core(
   event_state_pda: &AccountView,
   program_id: &Address,
   event_id: &EventId,
   event_game_state: Option<&EventGameState>,
   event_state_sequence: Option<u16>,
   throw_on_fail: bool,
) -> Result<Option<EventStateData>, ProgramError> {
   if unlikely(!event_state_pda.owned_by(program_id)) {
      if throw_on_fail {
         return Err(ProgramError::InvalidAccountOwner);
      }
      log!("verify_event_state: wrong owner");
      return Ok(None);
   }

   let event_state_data = match event_state_pda.try_borrow() {
      Ok(data) => data,
      Err(_) => {
         if throw_on_fail {
            return Err(ProgramError::InvalidAccountData);
         }
         log!("verify_event_state: borrow failed");
         return Ok(None);
      }
   };

   if unlikely(event_state_data.len() < EVENT_STATE_HEADER_LEN) {
      if throw_on_fail {
         return Err(ProgramError::InvalidAccountData);
      }
      log!(
         "verify_event_state: len got {} want>={}",
         event_state_data.len(),
         EVENT_STATE_HEADER_LEN
      );
      return Ok(None);
   }

   // SAFETY: header length checked.
   let event_state_view =
      unsafe { EventStateData::view_unchecked(&event_state_data[..EVENT_STATE_HEADER_LEN]) };
   let state = EventStateData::own(event_state_view);

   if unlikely(state.discriminator != EVENT_STATE_DISCRIMINATOR) {
      if throw_on_fail {
         return Err(ProgramError::InvalidAccountData);
      }
      log!("verify_event_state: bad disc got {}", state.discriminator);
      return Ok(None);
   }

   let event_id_wire = event_id.as_wire_bytes();
   let expected_pda = Address::derive_address(
      &[EVENT_STATE_SEED, event_id_wire.as_slice()],
      Some(state.bump),
      program_id,
   );

   if unlikely(!address_eq(event_state_pda.address(), &expected_pda)) {
      if throw_on_fail {
         return Err(ProgramError::InvalidSeeds);
      }
      log!("verify_event_state: pda mismatch");
      return Ok(None);
   }

   if unlikely(!state.event_id.eq(event_id)) {
      if throw_on_fail {
         return Err(ProgramError::InvalidAccountData);
      }
      log!("verify_event_state: event_id mismatch");
      return Ok(None);
   }

   if let Some(seq) = event_state_sequence {
      if unlikely(state.sequence != seq) {
         if throw_on_fail {
            return Err(ProgramError::InvalidAccountData);
         }
         log!(
            "verify_event_state: seq on_chain {} want {}",
            state.sequence,
            seq
         );
         return Ok(None);
      }
   }

   if let Some(game_state) = event_game_state {
      if unlikely(state.game_state != *game_state) {
         if throw_on_fail {
            return Err(ProgramError::InvalidAccountData);
         }
         log!(
            "verify_event_state: game_state mismatch on_chain_u64 {} want_u64 {}",
            state.game_state.as_u64(),
            game_state.as_u64()
         );
         return Ok(None);
      }
   }

   Ok(Some(state))
}

#[inline(always)]
pub fn verify_event_state_pda(
   event_state_pda: &AccountView,
   program_id: &Address,
   event_id: &EventId,
) -> Result<EventStateData, ProgramError> {
   verify_event_state_core(event_state_pda, program_id, event_id, None, None, true)?
      .ok_or(ProgramError::InvalidAccountData)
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
   verify_event_state_core(
      event_state_pda,
      program_id,
      event_id,
      Some(event_game_state),
      Some(event_state_sequence),
      false,
   )
   .ok()
   .flatten()
   .is_some()
}

/// Market-data PDA: `["market_data", market_id_body, operator, mint]`.
#[inline(always)]
pub fn find_market_data_pda_from_wire(program_id: &Address, market_wire: &[u8; MARKET_ID_LEN]) -> (Address, u8) {
   let (body, operator, mint) = market_id_pda_seed_parts(market_wire);
   let seeds: [&[u8]; 4] = [MM_MARKET_DATA_PDA_SEED, body, operator, mint];
   Address::find_program_address(&seeds, program_id)
}

/// Market-data PDA: `["market_data", market_id_body, operator, mint]`.
#[inline(always)]
pub fn find_market_data_pda(program_id: &Address, market_id: &MarketId) -> (Address, u8) {
   let market_wire = market_id.as_bytes();
   find_market_data_pda_from_wire(program_id, &market_wire)
}

#[inline(always)]
pub fn mm_market_data_pda_ok(market_data: &AccountView, program_id: &Address, market_id: &MarketId) -> bool {
   if unlikely(!market_data.owned_by(program_id)) {
      return false;
   }
   let Ok(data) = market_data.try_borrow() else {
      return false;
   };
   let Ok(bump) = MmMarketDataPdaData::read_bump(data.as_ref()) else {
      return false;
   };
   let market_wire = market_id.as_bytes();
   let (body, operator, mint) = market_id_pda_seed_parts(&market_wire);
   let expected = Address::derive_address(
      &[MM_MARKET_DATA_PDA_SEED, body, operator, mint],
      Some(bump),
      program_id,
   );
   address_eq(market_data.address(), &expected)
}

#[inline(always)]
pub fn check_quote_matches(
   expected: &MMQuoteBuffer,
   account: &MMQuoteBufferView,
   check_odds: bool,
) -> ProgramResult {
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
   if check_odds {
      if unlikely(expected.odds_scaled != account.odds_scaled()) {
         return Err(ProgramError::InvalidInstructionData);
      }
   }
   if unlikely(expected.event_game_state != EventGameState::own(account.event_game_state())) {
      return Err(ProgramError::InvalidInstructionData);
   }
   if unlikely(expected.event_state_sequence != account.event_state_sequence()) {
      return Err(ProgramError::InvalidInstructionData);
   }
   Ok(())
}
