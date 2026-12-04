//! Parlay quote buffer layout and CPI wire types for MM `get_quote_parlay` / `fill_parlay_quote`.
//!
//! Three packed leg layouts, each with only the fields that path needs:
//! - [`ParlayLegSel`] — fill/quote ix (selection; no per-leg odds or result)
//! - [`ParlayLegQuoted`] — RFQ ix / MM quote buffer (selection + per-leg odds)
//! - [`ParlayLegWire`] — parlay bet account (selection + odds + grade result)


use pinocchio::{Address, error::ProgramError};
use zeropod::{Layout, ZeroPod};

use crate::{
   constants::{MAX_PARLAY_LEGS, ODDS_SCALE},
   state::{
      EventGameState, EventId, MarketId, MARKET_ID_LEN, account_bet::BetResult, ids::INVALID_SPORT,
   },
};

#[inline(always)]
fn placeholder_market_id() -> MarketId {
   MarketId {
      event_id: EventId {
         event: 0,
         league: 0,
         sport: INVALID_SPORT,
      },
      player: 0,
      mkt: 0,
      period: 0,
      is_pregame: false,
      operator: Address::default(),
      mint: Address::default(),
   }
}

/// Packed leg slot used on instruction / account wires.
pub(crate) trait PackedLeg: Copy + Sized {
   const LEN: usize;
   fn decode_slot(data: &[u8]) -> Option<Self>;
   fn encode_slot(&self, out: &mut [u8]);
}

/// User/CPI selection: market, side, event snapshot. No per-leg odds or grade.
#[derive(Copy, Clone, ZeroPod)]
#[repr(C)]
pub struct ParlayLegSel {
   pub market_id: MarketId,
   pub side: u8,
   pub event_state_sequence: u16,
   pub event_game_state: EventGameState,
}

crate::assert_wire_fields!(ParlayLegSel;
   market_id: MARKET_ID_LEN,
   side: 1,
   event_state_sequence: 2,
   event_game_state: 8,
);

pub const PARLAY_LEG_SEL_LEN: usize = match ParlayLegSel::SIZE {
   Some(n) => n,
   None => panic!("ParlayLegSel must be fixed-size"),
};

impl ParlayLegSel {
   #[inline(always)]
   pub fn placeholder() -> Self {
      Self {
         market_id: placeholder_market_id(),
         side: 0,
         event_state_sequence: 0,
         event_game_state: EventGameState::zeroed(),
      }
   }

   #[inline(always)]
   pub fn with_odds(self, odds_scaled: u32) -> ParlayLegQuoted {
      ParlayLegQuoted {
         market_id: self.market_id,
         side: self.side,
         event_state_sequence: self.event_state_sequence,
         event_game_state: self.event_game_state,
         odds_scaled,
      }
   }

   #[inline(always)]
   pub fn with_odds_pending(self, odds_scaled: u32) -> ParlayLegWire {
      self.with_odds(odds_scaled).with_pending()
   }
}

impl PackedLeg for ParlayLegSel {
   const LEN: usize = PARLAY_LEG_SEL_LEN;

   #[inline(always)]
   fn decode_slot(data: &[u8]) -> Option<Self> {
      let leg_sel_view = Self::view(data).ok()?;
      Some(Self::own(leg_sel_view))
   }

   #[inline(always)]
   fn encode_slot(&self, out: &mut [u8]) {
      let _ = zeropod::write(self, out);
   }
}

/// Selection + per-leg odds. RFQ fill ix and MM quote buffer (result is always pending until the bet PDA).
#[derive(Copy, Clone, ZeroPod)]
#[repr(C)]
pub struct ParlayLegQuoted {
   pub market_id: MarketId,
   pub side: u8,
   pub event_state_sequence: u16,
   pub event_game_state: EventGameState,
   /// Per-leg odds from the MM quote (`0` = deliberate same-event companion leg).
   pub odds_scaled: u32,
}

crate::assert_wire_fields!(ParlayLegQuoted;
   market_id: MARKET_ID_LEN,
   side: 1,
   event_state_sequence: 2,
   event_game_state: 8,
   odds_scaled: 4,
);

pub const PARLAY_LEG_QUOTED_LEN: usize = match ParlayLegQuoted::SIZE {
   Some(n) => n,
   None => panic!("ParlayLegQuoted must be fixed-size"),
};

impl ParlayLegQuoted {
   #[inline(always)]
   pub fn placeholder() -> Self {
      ParlayLegSel::placeholder().with_odds(ODDS_SCALE as u32)
   }

   #[inline(always)]
   pub fn sel(self) -> ParlayLegSel {
      ParlayLegSel {
         market_id: self.market_id,
         side: self.side,
         event_state_sequence: self.event_state_sequence,
         event_game_state: self.event_game_state,
      }
   }

   #[inline(always)]
   pub fn with_pending(self) -> ParlayLegWire {
      ParlayLegWire {
         market_id: self.market_id,
         side: self.side,
         event_state_sequence: self.event_state_sequence,
         event_game_state: self.event_game_state,
         odds_scaled: self.odds_scaled,
         result: BetResult::Pending,
      }
   }
}

impl PackedLeg for ParlayLegQuoted {
   const LEN: usize = PARLAY_LEG_QUOTED_LEN;

   #[inline(always)]
   fn decode_slot(data: &[u8]) -> Option<Self> {
      let leg_quoted_view = Self::view(data).ok()?;
      Some(Self::own(leg_quoted_view))
   }

   #[inline(always)]
   fn encode_slot(&self, out: &mut [u8]) {
      let _ = zeropod::write(self, out);
   }
}

/// Stored parlay bet-account leg (selection + odds + grade result).
#[derive(Copy, Clone, ZeroPod)]
#[repr(C)]
pub struct ParlayLegWire {
   pub market_id: MarketId,
   pub side: u8,
   pub event_state_sequence: u16,
   pub event_game_state: EventGameState,
   /// Per-leg odds from the MM quote (`0` = deliberate same-event companion leg).
   pub odds_scaled: u32,
   /// Graded on-chain via `grade_parlay`; `Pending` at creation.
   pub result: BetResult,
}

crate::assert_wire_fields!(ParlayLegWire;
   market_id: MARKET_ID_LEN,
   side: 1,
   event_state_sequence: 2,
   event_game_state: 8,
   odds_scaled: 4,
   result: 1,
);

pub const PARLAY_LEG_WIRE_LEN: usize = match ParlayLegWire::SIZE {
   Some(n) => n,
   None => panic!("ParlayLegWire must be fixed-size"),
};

impl ParlayLegWire {
   /// Unused account-leg placeholder (`odds_scaled = 1.0`, `Pending`).
   #[inline(always)]
   pub fn placeholder() -> Self {
      ParlayLegQuoted::placeholder().with_pending()
   }

   #[inline(always)]
   pub fn sel(self) -> ParlayLegSel {
      self.quoted().sel()
   }

   #[inline(always)]
   pub fn quoted(self) -> ParlayLegQuoted {
      ParlayLegQuoted {
         market_id: self.market_id,
         side: self.side,
         event_state_sequence: self.event_state_sequence,
         event_game_state: self.event_game_state,
         odds_scaled: self.odds_scaled,
      }
   }
}

impl PackedLeg for ParlayLegWire {
   const LEN: usize = PARLAY_LEG_WIRE_LEN;

   #[inline(always)]
   fn decode_slot(data: &[u8]) -> Option<Self> {
      let leg_wire_view = Self::view(data).ok()?;
      Some(Self::own(leg_wire_view))
   }

   #[inline(always)]
   fn encode_slot(&self, out: &mut [u8]) {
      let _ = zeropod::write(self, out);
   }
}

pub const MM_PARLAY_QUOTE_BUFFER_DISCRIMINATOR: u8 = 103;

/// Fixed header for the MM parlay quote buffer. Live legs follow as
/// [`PARLAY_LEG_QUOTED_LEN`] × [`MAX_PARLAY_LEGS`] bytes (unused slots zeroed).
#[derive(Copy, Clone, ZeroPod)]
#[repr(C)]
pub struct MMParlayQuoteBuffer {
   pub discriminator: u8,
   pub is_used: u8,
   pub user_address: Address,
   pub max_amount: u64,
   pub odds_scaled: u32,
   pub num_legs: u8,
}

crate::assert_wire_fields!(MMParlayQuoteBuffer;
   discriminator: 1,
   is_used: 1,
   user_address: 32,
   max_amount: 8,
   odds_scaled: 4,
   num_legs: 1,
);

pub const MM_PARLAY_QUOTE_BUFFER_HEADER_LEN: usize = match MMParlayQuoteBuffer::SIZE {
   Some(n) => n,
   None => panic!("MMParlayQuoteBuffer must be fixed-size"),
};
/// Trailing padded leg table size (`MAX_PARLAY_LEGS` × quoted leg).
pub const PARLAY_LEG_TABLE_LEN: usize = MAX_PARLAY_LEGS * PARLAY_LEG_QUOTED_LEN;
pub const MM_PARLAY_QUOTE_BUFFER_LEN: usize =
   MM_PARLAY_QUOTE_BUFFER_HEADER_LEN + PARLAY_LEG_TABLE_LEN;

impl MMParlayQuoteBuffer {
   #[inline(always)]
   pub fn view(data: &[u8]) -> Result<&MMParlayQuoteBufferView, ProgramError> {
      if data.len() != MM_PARLAY_QUOTE_BUFFER_LEN || data[0] != MM_PARLAY_QUOTE_BUFFER_DISCRIMINATOR {
         return Err(ProgramError::InvalidAccountData);
      }
      // SAFETY: length and discriminator checked.
      Ok(unsafe { Self::view_unchecked(&data[..MM_PARLAY_QUOTE_BUFFER_HEADER_LEN]) })
   }

   #[inline(always)]
   pub fn view_mut(data: &mut [u8]) -> Result<&mut MMParlayQuoteBufferView, ProgramError> {
      if data.len() != MM_PARLAY_QUOTE_BUFFER_LEN || data[0] != MM_PARLAY_QUOTE_BUFFER_DISCRIMINATOR {
         return Err(ProgramError::InvalidAccountData);
      }
      // SAFETY: length and discriminator checked.
      Ok(unsafe { Self::view_unchecked_mut(&mut data[..MM_PARLAY_QUOTE_BUFFER_HEADER_LEN]) })
   }

   #[inline(always)]
   pub fn decode(data: &[u8]) -> Result<Self, ProgramError> {
      Ok(Self::own(Self::view(data)?))
   }

   #[inline(always)]
   pub fn mark_used(data: &mut [u8]) -> Result<(), ProgramError> {
      if data.len() < MM_PARLAY_QUOTE_BUFFER_HEADER_LEN {
         return Err(ProgramError::InvalidAccountData);
      }
      // SAFETY: header length checked.
      let mm_parlay_quote_view =
         unsafe { Self::view_unchecked_mut(&mut data[..MM_PARLAY_QUOTE_BUFFER_HEADER_LEN]) };
      mm_parlay_quote_view.set_is_used(1)?;
      Ok(())
   }

   /// Write header + zero-padded leg table into a full quote-buffer account.
   #[inline(always)]
   pub fn write_fresh_quote(
      out: &mut [u8],
      user_address: Address,
      num_legs: u8,
      max_amount: u64,
      odds_scaled: u32,
      legs: &[ParlayLegQuoted],
   ) -> Result<(), ProgramError> {
      if out.len() != MM_PARLAY_QUOTE_BUFFER_LEN {
         return Err(ProgramError::InvalidInstructionData);
      }
      let n = num_legs as usize;
      if n < 2 || n > MAX_PARLAY_LEGS || legs.len() < n {
         return Err(ProgramError::InvalidInstructionData);
      }
      let header = Self {
         discriminator: MM_PARLAY_QUOTE_BUFFER_DISCRIMINATOR,
         is_used: 0,
         user_address,
         max_amount,
         odds_scaled,
         num_legs,
      };
      zeropod::write(&header, &mut out[..MM_PARLAY_QUOTE_BUFFER_HEADER_LEN])?;
      let legs_out = &mut out[MM_PARLAY_QUOTE_BUFFER_HEADER_LEN..];
      legs_out.fill(0);
      write_parlay_leg_quoted(&mut legs_out[..n * PARLAY_LEG_QUOTED_LEN], &legs[..n])
   }
}

pub const GET_QUOTE_PARLAY_IX_DISCRIMINATOR: u8 = 122;

/// Fixed header for `get_quote_parlay`.
/// `num_legs` is last so trailing live legs start immediately after the header.
#[derive(Copy, Clone, ZeroPod)]
#[repr(C)]
pub struct GetQuoteParlayIxHeader {
   pub instruction_discriminator: u8,
   pub amount: u64,
   pub odds_scaled: u32,
   pub num_legs: u8,
}

crate::assert_wire_fields!(GetQuoteParlayIxHeader;
   instruction_discriminator: 1,
   amount: 8,
   odds_scaled: 4,
   num_legs: 1,
);

pub const GET_QUOTE_PARLAY_IX_HEADER_LEN: usize = match GetQuoteParlayIxHeader::SIZE {
   Some(n) => n,
   None => panic!("GetQuoteParlayIxHeader must be fixed-size"),
};

/// Owned decode of `get_quote_parlay` ix (wire = header + live [`ParlayLegSel`] only).
#[derive(Clone)]
pub struct GetQuoteParlayIxData {
   pub instruction_discriminator: u8,
   pub amount: u64,
   pub odds_scaled: u32,
   pub num_legs: u8,
   /// Capacity buffer; only `0..num_legs` are live / written on the wire.
   pub legs: [ParlayLegSel; MAX_PARLAY_LEGS],
}

impl GetQuoteParlayIxData {
   #[inline(always)]
   pub fn wire_len(num_legs: usize) -> usize {
      GET_QUOTE_PARLAY_IX_HEADER_LEN + num_legs * PARLAY_LEG_SEL_LEN
   }

   /// Max wire size (header + [`MAX_PARLAY_LEGS`](crate::constants::MAX_PARLAY_LEGS)).
   pub const WIRE_LEN: usize =
      GET_QUOTE_PARLAY_IX_HEADER_LEN + MAX_PARLAY_LEGS * PARLAY_LEG_SEL_LEN;

   #[inline(always)]
   pub fn decode(data: &[u8]) -> Result<Self, ProgramError> {
      if data.len() < GET_QUOTE_PARLAY_IX_HEADER_LEN {
         return Err(ProgramError::InvalidInstructionData);
      }
      if data[0] != GET_QUOTE_PARLAY_IX_DISCRIMINATOR {
         return Err(ProgramError::InvalidInstructionData);
      }
      // SAFETY: header length and discriminator checked.
      let get_quote_parlay_view =
         unsafe { GetQuoteParlayIxHeader::view_unchecked(&data[..GET_QUOTE_PARLAY_IX_HEADER_LEN]) };
      let header = GetQuoteParlayIxHeader::own(get_quote_parlay_view);
      let num_legs = header.num_legs as usize;
      let mut legs = empty_parlay_leg_sel_buf::<MAX_PARLAY_LEGS>();
      decode_trailing_parlay_leg_sels(
         data,
         GET_QUOTE_PARLAY_IX_HEADER_LEN,
         num_legs,
         MAX_PARLAY_LEGS,
         0,
         &mut legs,
      )?;
      Ok(Self {
         instruction_discriminator: header.instruction_discriminator,
         amount: header.amount,
         odds_scaled: header.odds_scaled,
         num_legs: header.num_legs,
         legs,
      })
   }

   #[inline(always)]
   pub fn write_wire(&self, out: &mut [u8]) -> Result<(), ProgramError> {
      let n = self.num_legs as usize;
      let expected = Self::wire_len(n);
      if out.len() != expected || n < 2 || n > MAX_PARLAY_LEGS {
         return Err(ProgramError::InvalidInstructionData);
      }
      let header = GetQuoteParlayIxHeader {
         instruction_discriminator: self.instruction_discriminator,
         amount: self.amount,
         odds_scaled: self.odds_scaled,
         num_legs: self.num_legs,
      };
      zeropod::write(&header, &mut out[..GET_QUOTE_PARLAY_IX_HEADER_LEN])?;
      write_parlay_leg_sels(&mut out[GET_QUOTE_PARLAY_IX_HEADER_LEN..], &self.legs[..n])
   }
}

/// One packed leg. Callers walk the instruction or account bytes instead of copying the whole table.
#[inline(always)]
pub(crate) fn decode_packed_leg<T: PackedLeg>(data: &[u8], index: usize) -> Result<T, ProgramError> {
   let off = index.checked_mul(T::LEN).ok_or(ProgramError::ArithmeticOverflow)?;
   let end = off.checked_add(T::LEN).ok_or(ProgramError::ArithmeticOverflow)?;
   if data.len() < end {
      return Err(ProgramError::InvalidInstructionData);
   }
   T::decode_slot(&data[off..end]).ok_or(ProgramError::InvalidInstructionData)
}

#[inline(always)]
fn decode_packed_legs_into<T: PackedLeg>(
   data: &[u8],
   num_legs: usize,
   out: &mut [T],
) -> Result<(), ProgramError> {
   if out.len() < num_legs {
      return Err(ProgramError::InvalidInstructionData);
   }
   for i in 0..num_legs {
      out[i] = decode_packed_leg(data, i)?;
   }
   Ok(())
}

#[inline(always)]
fn decode_trailing_packed_legs<T: PackedLeg>(
   data: &[u8],
   header_len: usize,
   num_legs: usize,
   max_legs: usize,
   trailing_len: usize,
   out: &mut [T],
) -> Result<(), ProgramError> {
   if num_legs < 2 || num_legs > max_legs {
      return Err(ProgramError::InvalidInstructionData);
   }
   let legs_bytes = num_legs
      .checked_mul(T::LEN).ok_or(ProgramError::ArithmeticOverflow)?;
   let body_end = header_len
      .checked_add(legs_bytes).ok_or(ProgramError::ArithmeticOverflow)?;
   let expected = body_end
      .checked_add(trailing_len).ok_or(ProgramError::ArithmeticOverflow)?;
   if data.len() != expected {
      return Err(ProgramError::InvalidInstructionData);
   }
   decode_packed_legs_into(&data[header_len..body_end], num_legs, out)
}

#[inline(always)]
fn write_packed_legs<T: PackedLeg>(out: &mut [u8], legs: &[T]) -> Result<(), ProgramError> {
   let need = legs.len()
      .checked_mul(T::LEN).ok_or(ProgramError::ArithmeticOverflow)?;
   if out.len() < need {
      return Err(ProgramError::InvalidInstructionData);
   }
   for (i, leg) in legs.iter().enumerate() {
      let off = i * T::LEN;
      leg.encode_slot(&mut out[off..off + T::LEN]);
   }
   Ok(())
}

/// Decode `num_legs` contiguous [`ParlayLegSel`] values into `out[0..num_legs]`.
#[inline(always)]
pub fn decode_parlay_leg_sels_into(
   data: &[u8],
   num_legs: usize,
   out: &mut [ParlayLegSel],
) -> Result<(), ProgramError> {
   decode_packed_legs_into(data, num_legs, out)
}

#[inline(always)]
pub fn empty_parlay_leg_sel_buf<const N: usize>() -> [ParlayLegSel; N] {
   [ParlayLegSel::placeholder(); N]
}

#[inline(always)]
pub fn decode_trailing_parlay_leg_sels(
   data: &[u8],
   header_len: usize,
   num_legs: usize,
   max_legs: usize,
   trailing_len: usize,
   out: &mut [ParlayLegSel],
) -> Result<(), ProgramError> {
   decode_trailing_packed_legs(data, header_len, num_legs, max_legs, trailing_len, out)
}

#[inline(always)]
pub fn write_parlay_leg_sels(out: &mut [u8], legs: &[ParlayLegSel]) -> Result<(), ProgramError> {
   write_packed_legs(out, legs)
}

/// Decode `num_legs` contiguous [`ParlayLegQuoted`] values into `out[0..num_legs]`.
#[inline(always)]
pub fn decode_parlay_leg_quoted_into(
   data: &[u8],
   num_legs: usize,
   out: &mut [ParlayLegQuoted],
) -> Result<(), ProgramError> {
   decode_packed_legs_into(data, num_legs, out)
}

#[inline(always)]
pub fn empty_parlay_leg_quoted_buf<const N: usize>() -> [ParlayLegQuoted; N] {
   [ParlayLegQuoted::placeholder(); N]
}

#[inline(always)]
pub fn decode_trailing_parlay_leg_quoted(
   data: &[u8],
   header_len: usize,
   num_legs: usize,
   max_legs: usize,
   trailing_len: usize,
   out: &mut [ParlayLegQuoted],
) -> Result<(), ProgramError> {
   decode_trailing_packed_legs(data, header_len, num_legs, max_legs, trailing_len, out)
}

#[inline(always)]
pub fn write_parlay_leg_quoted(out: &mut [u8], legs: &[ParlayLegQuoted]) -> Result<(), ProgramError> {
   write_packed_legs(out, legs)
}

/// Decode `num_legs` contiguous [`ParlayLegWire`] values into `out[0..num_legs]`.
#[inline(always)]
pub fn decode_parlay_legs_into(
   data: &[u8],
   num_legs: usize,
   out: &mut [ParlayLegWire],
) -> Result<(), ProgramError> {
   decode_packed_legs_into(data, num_legs, out)
}

/// Placeholder capacity buffer for unpadded parlay-account decode.
#[inline(always)]
pub fn empty_parlay_leg_buf<const N: usize>() -> [ParlayLegWire; N] {
   [ParlayLegWire::placeholder(); N]
}

/// Validate `num_legs`, exact wire length (`header + legs + trailing`), decode live account legs into `out`.
#[inline(always)]
pub fn decode_trailing_parlay_legs(
   data: &[u8],
   header_len: usize,
   num_legs: usize,
   max_legs: usize,
   trailing_len: usize,
   out: &mut [ParlayLegWire],
) -> Result<(), ProgramError> {
   decode_trailing_packed_legs(data, header_len, num_legs, max_legs, trailing_len, out)
}

#[inline(always)]
pub fn write_parlay_legs(out: &mut [u8], legs: &[ParlayLegWire]) -> Result<(), ProgramError> {
   write_packed_legs(out, legs)
}

pub const FILL_QUOTE_PARLAY_IX_DISCRIMINATOR: u8 = 123;

#[derive(Copy, Clone, ZeroPod)]
#[repr(C)]
pub struct FillParlayQuoteIxData {
   pub instruction_discriminator: u8,
   pub amount_to_fill: u64,
   pub odds_scaled: u32,
   pub amount_to_send: u64,
}

crate::assert_wire_fields!(FillParlayQuoteIxData;
   instruction_discriminator: 1,
   amount_to_fill: 8,
   odds_scaled: 4,
   amount_to_send: 8,
);

impl FillParlayQuoteIxData {
   pub const WIRE_LEN: usize = match Self::SIZE {
      Some(n) => n,
      None => panic!("FillParlayQuoteIxData must be fixed-size"),
   };

   #[inline(always)]
   pub fn write_wire(&self, out: &mut [u8]) -> Result<(), ProgramError> {
      if out.len() != Self::WIRE_LEN {
         return Err(ProgramError::InvalidInstructionData);
      }
      zeropod::write(self, out)?;
      Ok(())
   }

   #[inline(always)]
   pub fn decode(data: &[u8]) -> Result<Self, ProgramError> {
      if data.len() != Self::WIRE_LEN {
         return Err(ProgramError::InvalidInstructionData);
      }
      if data[0] != FILL_QUOTE_PARLAY_IX_DISCRIMINATOR {
         return Err(ProgramError::InvalidInstructionData);
      }
      // SAFETY: length and discriminator checked.
      let fill_parlay_quote_view = unsafe { Self::view_unchecked(data) };
      Ok(Self::own(fill_parlay_quote_view))
   }
}
