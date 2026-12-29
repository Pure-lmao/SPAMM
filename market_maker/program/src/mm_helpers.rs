use core::result::Result;

use pinocchio::{
   account::AccountView,
   address::{Address, address_eq},
   error::ProgramError,
   hint::unlikely,
};
use pinocchio_log::log;
use zeropod::{Layout, ZeroPod};

use crate::constants::MM_MARKET_DATA_PDA_SEED;
use spamm_aggregator::state::{
   EVENT_STATE_DISCRIMINATOR, EVENT_STATE_HEADER_LEN, EVENT_STATE_SEED, EventGameState, EventId,
   EventStateData, MarketId, MARKET_ID_LEN, MM_ACCOUNT_CONFIG_DISCRIMINATOR,
   MM_ACCOUNT_CONFIG_SEED, MM_CONFIG_PDA_HEADER_LEN, MM_MARKET_DATA_PDA_DISCRIMINATOR,
   MM_MARKET_DATA_PDA_MIN_LEN,
   MmMarketDataPdaData, market_id_pda_seed_parts, MmAccountConfig,
};

pub const MM_MARKET_DATA_SEQ_OFFSET: usize = MM_MARKET_DATA_PDA_MIN_LEN;
pub const MM_MARKET_DATA_BODY_OFFSET: usize = MM_MARKET_DATA_SEQ_OFFSET + 4;

#[inline(always)]
pub fn mm_config_address_ok(config_pda: &AccountView, program_id: &Address) -> bool {
   if unlikely(!config_pda.owned_by(program_id) || config_pda.data_len() < MM_CONFIG_PDA_HEADER_LEN) {
      return false;
   }
   let data = unsafe { core::slice::from_raw_parts(config_pda.data_ptr(), 2) };
   if unlikely(data[0] != MM_ACCOUNT_CONFIG_DISCRIMINATOR) {
      return false;
   }
   let derived = Address::derive_address(&[MM_ACCOUNT_CONFIG_SEED], Some(data[1]), program_id);
   address_eq(config_pda.address(), &derived)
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
   mm_market_data_wire_ok(market_data, program_id, &market_id.as_bytes())
}

#[inline(always)]
pub fn mm_market_data_wire_ok(
   market_data: &AccountView,
   program_id: &Address,
   market_wire: &[u8; MARKET_ID_LEN],
) -> bool {
   if unlikely(!market_data.owned_by(program_id) || market_data.data_len() < MM_MARKET_DATA_PDA_MIN_LEN) {
      return false;
   }
   let data = unsafe {
      core::slice::from_raw_parts(market_data.data_ptr(), MM_MARKET_DATA_PDA_MIN_LEN)
   };
   if unlikely(data[0] != MM_MARKET_DATA_PDA_DISCRIMINATOR) {
      return false;
   }
   MmMarketDataPdaData::market_id_matches(data, market_wire)
}
