//! Shared account checks. Quote paths treat a failed check as a zero quote.

use anchor_lang::{
   prelude::{AccountInfo, Pubkey},
   solana_program::{
      program_error::ProgramError,
      program_memory::sol_memcmp,
      pubkey::PUBKEY_BYTES,
   },
};
use zeropod::{Layout, ZeroPod};

use crate::constants::{AGGREGATOR_ID, CONFIG_PDA, ID};
use spamm_aggregator::state::{
   MM_INFO_DISCRIMINATOR, MM_INFO_LEN, MmInfoHeader, MmMarketDataPdaData,
   EventGameState, EventId, EventStateData, MarketId,
   EVENT_STATE_DISCRIMINATOR, EVENT_STATE_HEADER_LEN,
   MM_ACCOUNT_CONFIG_DISCRIMINATOR, MM_CONFIG_PDA_HEADER_LEN, MM_MARKET_DATA_PDA_DISCRIMINATOR,
   MM_MARKET_DATA_PDA_MIN_LEN,
};

pub fn encumbrance_pda(mint: Pubkey) -> Pubkey {
   let aggregator = Pubkey::new_from_array(spamm_aggregator::ID.to_bytes());
   Pubkey::find_program_address(
      &[b"encumbrance", ID.as_ref(), mint.as_ref()],
      &aggregator,
   ).0
}

#[inline(always)]
fn keys_eq(a: &Pubkey, b: &Pubkey) -> bool {
   sol_memcmp(a.as_ref(), b.as_ref(), PUBKEY_BYTES) == 0
}

#[inline(always)]
pub fn config_ok(config: &AccountInfo, program_id: &Pubkey) -> bool {
   keys_eq(config.key, &CONFIG_PDA)
      && keys_eq(config.owner, program_id)
      && config.data_len() >= MM_CONFIG_PDA_HEADER_LEN
      && config.try_borrow_data().map(|d| d[0] == MM_ACCOUNT_CONFIG_DISCRIMINATOR).unwrap_or(false)
}


#[inline(always)]
pub fn market_ok(market: &AccountInfo, program_id: &Pubkey, market_id: &MarketId) -> bool {
   if !keys_eq(market.owner, program_id) {
      return false;
   }
   if market.data_len() < MM_MARKET_DATA_PDA_MIN_LEN {
      return false;
   }
   let Ok(data) = market.try_borrow_data() else {
      return false;
   };
   if data[0] != MM_MARKET_DATA_PDA_DISCRIMINATOR {
      return false;
   }
   MmMarketDataPdaData::market_id_matches(&data, &market_id.as_bytes())
}

#[inline(always)]
pub fn event_ok(
   event_state: &AccountInfo,
   program_id: &Pubkey,
   event_id: &EventId,
   sequence: u16,
   game_state: &EventGameState,
) -> bool {
   if !keys_eq(event_state.owner, program_id) {
      return false;
   }
   if event_state.data_len() < EVENT_STATE_HEADER_LEN {
      return false;
   }
   let Ok(data) = event_state.try_borrow_data() else {
      return false;
   };
   // SAFETY: header length checked above.
   let event_state_view =
      unsafe { EventStateData::view_unchecked(&data[..EVENT_STATE_HEADER_LEN]) };
   let state = EventStateData::own(event_state_view);
   if state.discriminator != EVENT_STATE_DISCRIMINATOR {
      return false;
   }
   if !state.event_id.eq(event_id) {
      return false;
   }
   if state.sequence != sequence {
      return false;
   }
   state.game_state == *game_state
}

#[inline(always)]
pub fn invoked_via_aggregator(mm_info: &AccountInfo) -> Result<(), ProgramError> {
   if !mm_info.is_signer {
      return Err(ProgramError::MissingRequiredSignature);
   }
   if !keys_eq(mm_info.owner, &AGGREGATOR_ID) {
      return Err(ProgramError::InvalidAccountOwner);
   }
   let data = mm_info.try_borrow_data()?;
   if data.len() != MM_INFO_LEN || data[0] != MM_INFO_DISCRIMINATOR {
      return Err(ProgramError::InvalidAccountData);
   }
   let stored_mm = MmInfoHeader::read_mm_program(&data)
      .map_err(|_| ProgramError::InvalidAccountData)?;
   if sol_memcmp(stored_mm.as_ref(), ID.as_ref(), PUBKEY_BYTES) != 0 {
      return Err(ProgramError::InvalidSeeds);
   }
   Ok(())
}
