//! MM-owned live event state and market data header prefixes read by the aggregator.

use pinocchio::{error::ProgramError, hint::unlikely};
use zeropod::{Layout, ZeroPod};

use crate::{
   assert_wire_fields,
   state::ids::{EventId, MARKET_ID_LEN, MarketId},
};

pub const EVENT_STATE_SEED: &[u8] = b"event_state";
pub const EVENT_STATE_DISCRIMINATOR: u8 = 104;

/// Packed live snapshot carried on the event-state PDA and echoed in quote / fill instruction data.
/// Wire order is fixed; equality is defined as matching little-endian `u64` over the eight bytes.
#[derive(Copy, Clone, ZeroPod)]
#[repr(C)]
pub struct EventGameState {
   /// Up to four ASCII bytes for the game phase label (e.g. `"PG"`, `"T1"`); shorter labels pad with `0`.
   pub game_phase: [u8; 4],
   pub home_primary: u8,
   pub away_primary: u8,
   pub home_secondary: u8,
   pub away_secondary: u8,
}

assert_wire_fields!(EventGameState;
   game_phase: 4,
   home_primary: 1,
   away_primary: 1,
   home_secondary: 1,
   away_secondary: 1,
);

pub const EVENT_GAME_STATE_LEN: usize = match EventGameState::SIZE {
   Some(n) => n,
   None => panic!("EventGameState must be fixed-size"),
};

impl PartialEq for EventGameState {
   #[inline(always)]
   fn eq(&self, other: &Self) -> bool {
      self.as_u64() == other.as_u64()
   }
}

impl Eq for EventGameState {}

impl EventGameState {
   #[inline(always)]
   pub const fn zeroed() -> Self {
      Self {
         game_phase: [0u8; 4],
         home_primary: 0,
         away_primary: 0,
         home_secondary: 0,
         away_secondary: 0,
      }
   }

   #[inline(always)]
   pub fn as_u64(&self) -> u64 {
      u64::from_le_bytes([
         self.game_phase[0],
         self.game_phase[1],
         self.game_phase[2],
         self.game_phase[3],
         self.home_primary,
         self.away_primary,
         self.home_secondary,
         self.away_secondary,
      ])
   }

   #[inline(always)]
   pub fn decode(data: &[u8]) -> Result<Self, ProgramError> {
      if data.len() < EVENT_GAME_STATE_LEN {
         return Err(ProgramError::InvalidInstructionData);
      }
      // SAFETY: length checked for fixed wire size.
      let game_state_view = unsafe { Self::view_unchecked(&data[..EVENT_GAME_STATE_LEN]) };
      Ok(Self::own(game_state_view))
   }

   #[inline(always)]
   pub fn write_bytes(&self, out: &mut [u8]) -> Result<(), ProgramError> {
      zeropod::write(self, out)?;
      Ok(())
   }
}

/// Fixed prefix of the MM event-state PDA. Accounts may be longer; bytes after this header are MM-owned.
#[derive(Copy, Clone, ZeroPod)]
#[repr(C)]
pub struct EventStateData {
   pub discriminator: u8,
   pub bump: u8,
   pub event_id: EventId,
   pub sequence: u16,
   pub game_state: EventGameState,
}

assert_wire_fields!(EventStateData;
   discriminator: 1,
   bump: 1,
   event_id: EventId::WIRE_SIZE,
   sequence: 2,
   game_state: EVENT_GAME_STATE_LEN,
);

pub const EVENT_STATE_HEADER_LEN: usize = match EventStateData::SIZE {
   Some(n) => n,
   None => panic!("EventStateData must be fixed-size"),
};

pub const EVENT_STATE_EVENT_ID_OFFSET: usize = 2;

impl EventStateData {
   #[inline(always)]
   pub fn event_id_matches(data: &[u8], expected_wire: &[u8; EventId::WIRE_SIZE]) -> bool {
      data.len() >= EVENT_STATE_HEADER_LEN
         && data[EVENT_STATE_EVENT_ID_OFFSET..EVENT_STATE_EVENT_ID_OFFSET + EventId::WIRE_SIZE]
            == *expected_wire
   }

   #[inline(always)]
   pub fn read_bump(data: &[u8]) -> Result<u8, ProgramError> {
      if unlikely(data.len() < EVENT_STATE_HEADER_LEN) {
         return Err(ProgramError::InvalidAccountData);
      }
      // SAFETY: header length checked.
      let event_state_view = unsafe { Self::view_unchecked(&data[..EVENT_STATE_HEADER_LEN]) };
      Ok(event_state_view.bump())
   }

   #[inline(always)]
   pub fn read_sequence(data: &[u8]) -> Result<u16, ProgramError> {
      if unlikely(data.len() < EVENT_STATE_HEADER_LEN) {
         return Err(ProgramError::InvalidAccountData);
      }
      // SAFETY: header length checked.
      let event_state_view = unsafe { Self::view_unchecked(&data[..EVENT_STATE_HEADER_LEN]) };
      Ok(event_state_view.sequence())
   }

   #[inline(always)]
   pub fn read_game_state_u64(data: &[u8]) -> Result<u64, ProgramError> {
      if unlikely(data.len() < EVENT_STATE_HEADER_LEN) {
         return Err(ProgramError::InvalidAccountData);
      }
      // SAFETY: header length checked.
      let event_state_view = unsafe { Self::view_unchecked(&data[..EVENT_STATE_HEADER_LEN]) };
      Ok(EventGameState::own(event_state_view.game_state()).as_u64())
   }
}

pub const MM_MARKET_DATA_PDA_SEED: &[u8] = b"market_data";
pub const MM_MARKET_DATA_PDA_DISCRIMINATOR: u8 = 100;
pub const MM_MARKET_DATA_MARKET_ID_OFFSET: usize = 2;

#[derive(Copy, Clone, ZeroPod)]
#[repr(C)]
pub struct MmMarketDataPdaData {
   pub discriminator: u8,
   pub bump: u8,
   pub market_id: MarketId,
}

assert_wire_fields!(MmMarketDataPdaData;
   discriminator: 1,
   bump: 1,
   market_id: MARKET_ID_LEN,
);

pub const MM_MARKET_DATA_PDA_MIN_LEN: usize = match MmMarketDataPdaData::SIZE {
   Some(n) => n,
   None => panic!("MmMarketDataPdaData must be fixed-size"),
};

impl MmMarketDataPdaData {
   #[inline(always)]
   pub fn read_bump(data: &[u8]) -> Result<u8, ProgramError> {
      if unlikely(data.len() < MM_MARKET_DATA_PDA_MIN_LEN) {
         return Err(ProgramError::InvalidAccountData);
      }
      // SAFETY: length checked.
      let market_data_view = unsafe { Self::view_unchecked(&data[..MM_MARKET_DATA_PDA_MIN_LEN]) };
      Ok(market_data_view.bump())
   }

   #[inline(always)]
   pub fn market_id_matches(data: &[u8], expected_wire: &[u8; MARKET_ID_LEN]) -> bool {
      data.len() >= MM_MARKET_DATA_PDA_MIN_LEN
         && data[MM_MARKET_DATA_MARKET_ID_OFFSET..MM_MARKET_DATA_PDA_MIN_LEN] == *expected_wire
   }
}
