use pinocchio::{AccountView, Address, error::ProgramError};
use zeropod::{Layout, ZeroPod};

use crate::{
   constants::{ADDRESS_LEN, MAX_PARLAY_LEGS, U32_LEN, U64_LEN},
   readers::read_u32_le_unchecked,
   state::{EventGameState, MarketId},
};

pub struct MMQuote<'a> {
   pub max_amount: u64,
   pub odds_scaled: u32,
   pub mm_address: &'a Address,
   pub mm_token_account: &'a AccountView,
   pub netting_pda_index: usize,
   pub mm_quote_buffer: &'a AccountView,
   pub mm_config_pda: &'a AccountView,
   pub mm_market_data_pda: &'a AccountView,
   pub mm_event_state_pda: &'a AccountView,
   pub encumbrance_pda_index: usize,
   pub encumbrance_pda_bump: u8,
   pub mm_liability_token_account: &'a AccountView,
   pub mm_info_pda: &'a AccountView,
   pub mm_info_bump: u8,
}

#[derive(Copy, Clone, ZeroPod)]
#[repr(C)]
pub struct MMQuoteBuffer {
   pub discriminator: u8,
   pub is_used: u8,
   pub user_address: Address,
   pub market_id: MarketId,
   pub side: u8,
   pub max_amount: u64,
   pub odds_scaled: u32,
   pub event_game_state: EventGameState,
   pub event_state_sequence: u16,
}

crate::assert_wire_fields!(MMQuoteBuffer;
   discriminator: 1,
   is_used: 1,
   user_address: ADDRESS_LEN,
   market_id: crate::state::MARKET_ID_LEN,
   side: 1,
   max_amount: 8,
   odds_scaled: 4,
   event_game_state: 8,
   event_state_sequence: 2,
);

pub const MM_QUOTE_BUFFER_DISCRIMINATOR: u8 = 102;

pub const MM_QUOTE_BUFFER_LEN: usize = match MMQuoteBuffer::SIZE {
   Some(n) => n,
   None => panic!("MMQuoteBuffer must be fixed-size"),
};

impl MMQuoteBuffer {
   #[inline(always)]
   pub fn view(data: &[u8]) -> Result<&MMQuoteBufferView, ProgramError> {
      if data.len() != MM_QUOTE_BUFFER_LEN || data[0] != MM_QUOTE_BUFFER_DISCRIMINATOR {
         return Err(ProgramError::InvalidAccountData);
      }
      // SAFETY: length and discriminator checked.
      Ok(unsafe { Self::view_unchecked(data) })
   }

   #[inline(always)]
   pub fn view_mut(data: &mut [u8]) -> Result<&mut MMQuoteBufferView, ProgramError> {
      if data.len() != MM_QUOTE_BUFFER_LEN || data[0] != MM_QUOTE_BUFFER_DISCRIMINATOR {
         return Err(ProgramError::InvalidAccountData);
      }
      // SAFETY: length and discriminator checked.
      Ok(unsafe { Self::view_unchecked_mut(data) })
   }

   pub fn decode(data: &[u8]) -> Result<Self, ProgramError> {
      Ok(Self::own(Self::view(data)?))
   }

   pub fn write_wire(&self, out: &mut [u8]) -> Result<(), ProgramError> {
      if out.len() != MM_QUOTE_BUFFER_LEN {
         return Err(ProgramError::InvalidInstructionData);
      }
      zeropod::write(self, out)?;
      Ok(())
   }

   #[inline(always)]
   pub fn mark_used(data: &mut [u8]) -> Result<(), ProgramError> {
      if data.len() != MM_QUOTE_BUFFER_LEN {
         return Err(ProgramError::InvalidAccountData);
      }
      // SAFETY: length checked.
      let mm_quote_view = unsafe { Self::view_unchecked_mut(data) };
      mm_quote_view.set_is_used(1)?;
      Ok(())
   }
}

#[derive(Copy, Clone, ZeroPod)]
#[repr(C)]
pub struct QuoteData {
   pub max_amount: u64,
   pub odds_scaled: u32,
}

crate::assert_wire_fields!(QuoteData;
   max_amount: 8,
   odds_scaled: 4,
);

/// Packed CPI return (`u64` + `u32`).
pub const QUOTE_DATA_LEN: usize = match QuoteData::SIZE {
   Some(n) => n,
   None => panic!("QuoteData must be fixed-size"),
};

impl QuoteData {
   /// Peek `max_amount` and `odds_scaled` from the packed MM `get_quote` return.
   #[inline(always)]
   pub fn read_max_amount_and_odds(data: &[u8]) -> Result<(u64, u32), ProgramError> {
      if data.len() != QUOTE_DATA_LEN {
         return Err(ProgramError::InvalidInstructionData);
      }
      // SAFETY: length checked for fixed wire size.
      let quote_data_view = unsafe { Self::view_unchecked(data) };
      Ok((quote_data_view.max_amount(), quote_data_view.odds_scaled()))
   }
}

#[repr(C)]
#[derive(Copy, Clone, ZeroPod)]
pub struct ProxyQuoteData {
   pub mm_address: Address,
   pub max_amount: u64,
   pub odds_scaled: u32,
}

crate::assert_wire_fields!(ProxyQuoteData;
   mm_address: ADDRESS_LEN,
   max_amount: 8,
   odds_scaled: 4,
);

pub const PROXY_QUOTE_DATA_LEN: usize = match ProxyQuoteData::SIZE {
   Some(n) => n,
   None => panic!("ProxyQuoteData must be fixed-size"),
};

/// Packed header for parlay quote return (no pad). Trailing `u32` leg odds follow.
#[derive(Copy, Clone, ZeroPod)]
#[repr(C)]
pub struct GetParlayQuoteReturnHeader {
   pub max_amount: u64,
   pub odds_scaled: u32,
   pub num_legs: u8,
}

crate::assert_wire_fields!(GetParlayQuoteReturnHeader;
   max_amount: 8,
   odds_scaled: 4,
   num_legs: 1,
);

pub const PARLAY_QUOTE_RETURN_HEADER_LEN: usize =
   match GetParlayQuoteReturnHeader::SIZE {
   Some(n) => n,
   None => panic!("GetParlayQuoteReturnHeader must be fixed-size"),
};

/// Parlay MM CPI / proxy return payload (`get_quote_parlay`).
/// Wire: header + `leg_odds(u32) × num_legs` (no pad).
#[derive(Clone)]
pub struct GetParlayQuoteReturnWire {
   pub max_amount: u64,
   pub odds_scaled: u32,
   pub num_legs: u8,
   pub leg_odds: [u32; MAX_PARLAY_LEGS],
}

#[inline(always)]
pub const fn parlay_quote_return_wire_len(num_legs: usize) -> usize {
   PARLAY_QUOTE_RETURN_HEADER_LEN + num_legs * U32_LEN
}

/// Max return wire size (header + [`MAX_PARLAY_LEGS`](crate::constants::MAX_PARLAY_LEGS) odds).
pub const PARLAY_QUOTE_RETURN_WIRE_LEN: usize =
   PARLAY_QUOTE_RETURN_HEADER_LEN + MAX_PARLAY_LEGS * U32_LEN;

impl GetParlayQuoteReturnWire {
   #[inline(always)]
   pub fn live_leg_odds(&self) -> &[u32] {
      &self.leg_odds[..self.num_legs as usize]
   }

   /// Decode header + live odds into `odds_out` (must be at least `num_legs` long).
   pub fn decode_into(
      data: &[u8],
      odds_out: &mut [u32],
   ) -> Result<(u64, u32, u8), ProgramError> {
      if data.len() < PARLAY_QUOTE_RETURN_HEADER_LEN {
         return Err(ProgramError::InvalidInstructionData);
      }
      // SAFETY: header length checked.
      let parlay_quote_return_view = unsafe {
         GetParlayQuoteReturnHeader::view_unchecked(&data[..PARLAY_QUOTE_RETURN_HEADER_LEN])
      };
      let header = GetParlayQuoteReturnHeader::own(parlay_quote_return_view);
      let num_legs = header.num_legs as usize;
      if num_legs > MAX_PARLAY_LEGS || odds_out.len() < num_legs {
         return Err(ProgramError::InvalidInstructionData);
      }
      let expected = parlay_quote_return_wire_len(num_legs);
      if data.len() != expected {
         return Err(ProgramError::InvalidInstructionData);
      }
      for i in 0..num_legs {
         let off = PARLAY_QUOTE_RETURN_HEADER_LEN + i * U32_LEN;
         odds_out[i] = unsafe { read_u32_le_unchecked(data.as_ptr(), off) };
      }
      Ok((header.max_amount, header.odds_scaled, header.num_legs))
   }

   pub fn decode(data: &[u8]) -> Result<Self, ProgramError> {
      let mut leg_odds = [0u32; MAX_PARLAY_LEGS];
      let (max_amount, odds_scaled, num_legs) = Self::decode_into(data, &mut leg_odds)?;
      Ok(Self {
         max_amount,
         odds_scaled,
         num_legs,
         leg_odds,
      })
   }

   pub fn write_wire(&self, out: &mut [u8]) -> Result<(), ProgramError> {
      let n = self.num_legs as usize;
      let expected = parlay_quote_return_wire_len(n);
      if out.len() != expected || n > MAX_PARLAY_LEGS {
         return Err(ProgramError::InvalidInstructionData);
      }
      let header = GetParlayQuoteReturnHeader {
         max_amount: self.max_amount,
         odds_scaled: self.odds_scaled,
         num_legs: self.num_legs,
      };
      zeropod::write(&header, &mut out[..PARLAY_QUOTE_RETURN_HEADER_LEN])?;
      for i in 0..n {
         let off = PARLAY_QUOTE_RETURN_HEADER_LEN + i * U32_LEN;
         out[off..off + U32_LEN].copy_from_slice(&self.leg_odds[i].to_le_bytes());
      }
      Ok(())
   }
}

/// One MM parlay quote from `get_parlay_quote_proxy` return data (unpadded leg odds).
#[derive(Clone)]
pub struct ProxyParlayQuoteData {
   pub mm_address: Address,
   pub max_amount: u64,
   pub odds_scaled: u32,
   pub num_legs: u8,
   pub leg_odds: [u32; MAX_PARLAY_LEGS],
}

pub const PROXY_PARLAY_QUOTE_HEADER_LEN: usize =
   ADDRESS_LEN + U64_LEN + U32_LEN + 1;

#[inline(always)]
pub const fn proxy_parlay_quote_data_len(num_legs: usize) -> usize {
   PROXY_PARLAY_QUOTE_HEADER_LEN + num_legs * U32_LEN
}

/// Max proxy entry size.
pub const PROXY_PARLAY_QUOTE_DATA_LEN: usize =
   PROXY_PARLAY_QUOTE_HEADER_LEN + MAX_PARLAY_LEGS * U32_LEN;

impl ProxyParlayQuoteData {
   #[inline(always)]
   pub fn live_leg_odds(&self) -> &[u32] {
      &self.leg_odds[..self.num_legs as usize]
   }

   pub fn write_wire(&self, out: &mut [u8]) -> Result<(), ProgramError> {
      let n = self.num_legs as usize;
      let expected = proxy_parlay_quote_data_len(n);
      if out.len() != expected {
         return Err(ProgramError::InvalidInstructionData);
      }
      out[0..ADDRESS_LEN].copy_from_slice(self.mm_address.as_ref());
      out[ADDRESS_LEN..ADDRESS_LEN + U64_LEN].copy_from_slice(&self.max_amount.to_le_bytes());
      out[ADDRESS_LEN + U64_LEN..ADDRESS_LEN + U64_LEN + U32_LEN]
         .copy_from_slice(&self.odds_scaled.to_le_bytes());
      out[ADDRESS_LEN + U64_LEN + U32_LEN] = self.num_legs;
      for i in 0..n {
         let off = PROXY_PARLAY_QUOTE_HEADER_LEN + i * U32_LEN;
         out[off..off + U32_LEN].copy_from_slice(&self.leg_odds[i].to_le_bytes());
      }
      Ok(())
   }
}

/// One side odds value in `get_market_quotes_proxy` return data (`odds_scaled` only).
#[repr(C)]
#[derive(Copy, Clone, ZeroPod)]
pub struct ProxyMarketSideOdds {
   pub odds_scaled: u32,
}

crate::assert_wire_fields!(ProxyMarketSideOdds;
   odds_scaled: 4,
);

pub const PROXY_MARKET_SIDE_ODDS_WIRE_LEN: usize = match ProxyMarketSideOdds::SIZE {
   Some(n) => n,
   None => panic!("ProxyMarketSideOdds must be fixed-size"),
};

pub const MARKET_QUOTES_PROXY_RETURN_MAX: usize = 1024;

#[inline(always)]
pub fn proxy_market_mm_entry_wire_len(num_sides: u8) -> usize {
   ADDRESS_LEN + (num_sides as usize) * PROXY_MARKET_SIDE_ODDS_WIRE_LEN
}

/// Max MM rows that fit in return data for `num_sides` (≤ [`crate::constants::MAX_NUMBER_OF_MMS_PROXY`]).
#[inline(always)]
pub fn max_proxy_mms_for_market_quotes(num_sides: u8) -> usize {
   if num_sides == 0 {
      return 0;
   }
   let entry = proxy_market_mm_entry_wire_len(num_sides);
   MARKET_QUOTES_PROXY_RETURN_MAX / entry
}