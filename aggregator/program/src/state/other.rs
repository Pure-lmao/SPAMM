use pinocchio::cpi::Seed;
use pinocchio::{error::ProgramError, hint::unlikely, Address};
use zeropod::{Layout, ZeroPod};

use crate::{
   assert_wire_fields,
   constants::{ADDRESS_LEN, CONFIG_PDA_BUMP, CONFIG_PDA_SEED},
   state::EventId,
};

#[derive(Copy, Clone, ZeroPod)]
#[repr(C)]
pub struct ConfigPdaData {
   pub discriminator: u8,
   pub status: u8,
   pub authority: Address,
   pub live_cashout_delay: u32,
}

assert_wire_fields!(ConfigPdaData;
   discriminator: 1,
   status: 1,
   authority: ADDRESS_LEN,
   live_cashout_delay: 4,
);

pub const CONFIG_PDA_DISCRIMINATOR: u8 = 4;
/// Aggregator config PDA packed size (`discriminator` + `status` + `authority` + `live_cashout_delay`).
pub const CONFIG_PDA_LEN: usize = match ConfigPdaData::SIZE {
   Some(n) => n,
   None => panic!("ConfigPdaData must be fixed-size"),
};
pub const CONFIG_PDA_BUMP_SEED: [u8; 1] = [CONFIG_PDA_BUMP];
pub fn config_signer_seeds() -> [Seed<'static>; 2] {
   [
      Seed::from(CONFIG_PDA_SEED),
      Seed::from(&CONFIG_PDA_BUMP_SEED),
   ]
}

impl ConfigPdaData {
   #[inline(always)]
   pub fn read_status(data: &[u8]) -> Result<u8, ProgramError> {
      if unlikely(data.len() < CONFIG_PDA_LEN) {
         return Err(ProgramError::InvalidAccountData);
      }
      // SAFETY: length checked.
      let config_view = unsafe { Self::view_unchecked(&data[..CONFIG_PDA_LEN]) };
      Ok(config_view.status())
   }

   #[inline(always)]
   pub fn read_authority(data: &[u8]) -> Result<Address, ProgramError> {
      if unlikely(data.len() < CONFIG_PDA_LEN) {
         return Err(ProgramError::InvalidAccountData);
      }
      // SAFETY: length checked.
      let config_view = unsafe { Self::view_unchecked(&data[..CONFIG_PDA_LEN]) };
      Ok(*config_view.authority())
   }

   #[inline(always)]
   pub fn read_live_cashout_delay(data: &[u8]) -> Result<u32, ProgramError> {
      if unlikely(data.len() < CONFIG_PDA_LEN) {
         return Err(ProgramError::InvalidAccountData);
      }
      // SAFETY: length checked.
      let config_view = unsafe { Self::view_unchecked(&data[..CONFIG_PDA_LEN]) };
      Ok(config_view.live_cashout_delay())
   }

   #[inline(always)]
   pub fn write_status(data: &mut [u8], status: u8) -> Result<(), ProgramError> {
      if unlikely(data.len() < CONFIG_PDA_LEN) {
         return Err(ProgramError::InvalidAccountData);
      }
      // SAFETY: length checked.
      let config_view = unsafe { Self::view_unchecked_mut(&mut data[..CONFIG_PDA_LEN]) };
      config_view.set_status(status)?;
      Ok(())
   }

   #[inline(always)]
   pub fn write_live_cashout_delay(data: &mut [u8], delay: u32) -> Result<(), ProgramError> {
      if unlikely(data.len() < CONFIG_PDA_LEN) {
         return Err(ProgramError::InvalidAccountData);
      }
      // SAFETY: length checked.
      let config_view = unsafe { Self::view_unchecked_mut(&mut data[..CONFIG_PDA_LEN]) };
      config_view.set_live_cashout_delay(delay)?;
      Ok(())
   }
}

#[derive(Copy, Clone, ZeroPod)]
#[repr(C)]
pub struct MmListPdaData {
   pub discriminator: u8,
   pub number_of_mms: u16,
   //tail
   //pub mms: [Address; number_of_mms],
}

assert_wire_fields!(MmListPdaData;
   discriminator: 1,
   number_of_mms: 2,
);

pub const MM_LIST_PDA_DISCRIMINATOR: u8 = 3;
pub const MM_LIST_HEADER_LEN: usize = match MmListPdaData::SIZE {
   Some(n) => n,
   None => panic!("MmListPdaData must be fixed-size"),
};
pub const MM_LIST_ENTRY_LEN: usize = ADDRESS_LEN;

impl MmListPdaData {
   #[inline(always)]
   pub fn read_number_of_mms(data: &[u8]) -> Result<u16, ProgramError> {
      if unlikely(data.len() < MM_LIST_HEADER_LEN) {
         return Err(ProgramError::InvalidAccountData);
      }
      // SAFETY: length checked.
      let mm_list_view = unsafe { Self::view_unchecked(&data[..MM_LIST_HEADER_LEN]) };
      Ok(mm_list_view.number_of_mms())
   }

   #[inline(always)]
   pub fn write_number_of_mms(data: &mut [u8], number_of_mms: u16) -> Result<(), ProgramError> {
      if unlikely(data.len() < MM_LIST_HEADER_LEN) {
         return Err(ProgramError::InvalidAccountData);
      }
      // SAFETY: length checked.
      let mm_list_view = unsafe { Self::view_unchecked_mut(&mut data[..MM_LIST_HEADER_LEN]) };
      mm_list_view.set_number_of_mms(number_of_mms)?;
      Ok(())
   }
}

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

impl EventStateData {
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
#[derive(Copy, Clone, ZeroPod)]
#[repr(C)]
pub struct MmMarketDataPdaData {
   pub discriminator: u8,
   pub bump: u8,
   // anything else they want
}

assert_wire_fields!(MmMarketDataPdaData;
   discriminator: 1,
   bump: 1,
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
}

pub const MM_ENCUMBRANCE_PDA_SEED: &[u8] = b"encumbrance";
pub const MM_ENCUMBRANCE_PDA_DISCRIMINATOR: u8 = 5;
#[derive(Copy, Clone, ZeroPod)]
#[repr(C)]
pub struct MmEncumbrancePdaData {
   pub discriminator: u8,
   pub bump: u8,
   /// Sum of per-line peaks (and unnetted ticket P). Withdraw/deregister reserve.
   pub encumbrance: u64,
   /// Open cashout tickets where this MM is the filling MM for this mint.
   pub open_cashout_tickets: u32,
}

assert_wire_fields!(MmEncumbrancePdaData;
   discriminator: 1,
   bump: 1,
   encumbrance: 8,
   open_cashout_tickets: 4,
);

pub const MM_ENCUMBRANCE_PDA_LEN: usize = match MmEncumbrancePdaData::SIZE {
   Some(n) => n,
   None => panic!("MmEncumbrancePdaData must be fixed-size"),
};

impl MmEncumbrancePdaData {
   #[inline(always)]
   pub fn read_bump(data: &[u8]) -> Result<u8, ProgramError> {
      if unlikely(data.len() < MM_ENCUMBRANCE_PDA_LEN) {
         return Err(ProgramError::InvalidAccountData);
      }
      let encumbrance_view = unsafe { Self::view_unchecked(&data[..MM_ENCUMBRANCE_PDA_LEN]) };
      Ok(encumbrance_view.bump())
   }

   #[inline(always)]
   pub fn read_encumbrance(data: &[u8]) -> Result<u64, ProgramError> {
      if unlikely(data.len() < MM_ENCUMBRANCE_PDA_LEN) {
         return Err(ProgramError::InvalidAccountData);
      }
      let encumbrance_view = unsafe { Self::view_unchecked(&data[..MM_ENCUMBRANCE_PDA_LEN]) };
      Ok(encumbrance_view.encumbrance())
   }

   #[inline(always)]
   pub fn read_open_cashout_tickets(data: &[u8]) -> Result<u32, ProgramError> {
      if unlikely(data.len() < MM_ENCUMBRANCE_PDA_LEN) {
         return Err(ProgramError::InvalidAccountData);
      }
      let encumbrance_view = unsafe { Self::view_unchecked(&data[..MM_ENCUMBRANCE_PDA_LEN]) };
      Ok(encumbrance_view.open_cashout_tickets())
   }

   #[inline(always)]
   pub fn write_encumbrance(data: &mut [u8], encumbrance: u64) -> Result<(), ProgramError> {
      if unlikely(data.len() < MM_ENCUMBRANCE_PDA_LEN) {
         return Err(ProgramError::InvalidAccountData);
      }
      let encumbrance_view =
         unsafe { Self::view_unchecked_mut(&mut data[..MM_ENCUMBRANCE_PDA_LEN]) };
      encumbrance_view.set_encumbrance(encumbrance)?;
      Ok(())
   }

   #[inline(always)]
   pub fn write_open_cashout_tickets(
      data: &mut [u8],
      open_cashout_tickets: u32,
   ) -> Result<(), ProgramError> {
      if unlikely(data.len() < MM_ENCUMBRANCE_PDA_LEN) {
         return Err(ProgramError::InvalidAccountData);
      }
      let encumbrance_view =
         unsafe { Self::view_unchecked_mut(&mut data[..MM_ENCUMBRANCE_PDA_LEN]) };
      encumbrance_view.set_open_cashout_tickets(open_cashout_tickets)?;
      Ok(())
   }
}
