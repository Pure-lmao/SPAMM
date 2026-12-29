//! Filling-MM cashout ticket (novation of a parlay slice).
//!
//! Seeds: **`["cashout_parlay", filling_mm, cashout_id_le]`**.
//! Layout: fixed [`CashoutParlayHeader`] + trailing [`CashoutParlayLeg`] × `num_legs`.

use core::mem::MaybeUninit;

use pinocchio::{Address, error::ProgramError, hint::unlikely};
use zeropod::{Layout, ZeroPod};

use crate::{
   assert_wire_fields,
   constants::{ADDRESS_LEN, MAX_RFQ_PARLAY_LEGS},
   state::{
      EventGameState, MARKET_ID_LEN,
      account_bet::BetResult,
      account_parlay_bet::ParlayLegSettleView,
      ids::{EventId, MarketId},
   },
};

pub const CASHOUT_PARLAY_ACCOUNT_SEED: &[u8] = b"cashout_parlay";
pub const CASHOUT_PARLAY_ACCOUNT_DISCRIMINATOR: u8 = 9;

#[derive(Copy, Clone, ZeroPod)]
#[repr(C)]
pub struct CashoutParlayLeg {
   pub market_id: MarketId,
   pub side: u8,
   pub orig_event_state_sequence: u16,
   pub orig_event_game_state: EventGameState,
   pub cashout_event_state_sequence: u16,
   pub cashout_event_game_state: EventGameState,
   pub odds_scaled: u32,
   pub result: BetResult,
}

assert_wire_fields!(CashoutParlayLeg;
   market_id: MARKET_ID_LEN,
   side: 1,
   orig_event_state_sequence: 2,
   orig_event_game_state: 8,
   cashout_event_state_sequence: 2,
   cashout_event_game_state: 8,
   odds_scaled: 4,
   result: 1,
);

pub const CASHOUT_PARLAY_LEG_LEN: usize = match CashoutParlayLeg::SIZE {
   Some(n) => n,
   None => panic!("CashoutParlayLeg must be fixed-size"),
};

#[derive(Copy, Clone, ZeroPod)]
#[repr(C)]
pub struct CashoutParlayHeader {
   pub discriminator: u8,
   pub bump: u8,
   pub mm: Address,
   pub feepayer: Address,
   /// Original ticket owner (user). Escrow PDA seeds stay `(user, orig_bet_id)`.
   pub orig_owner: Address,
   pub orig_bet_id: u64,
   pub cashout_id: u64,
   pub amount: u64,
   pub payout: u64,
   pub timestamp: u64,
   pub orig_timestamp: u64,
   pub rollback_deadline: u64,
   pub late_rolled_back_mask: u64,
   pub result: BetResult,
   pub original_filler_address: Address,
   pub num_legs: u8,
   pub is_negated: bool,
   pub netting_mode_flags: u8,
   pub netted_grid_profit: u64,
   pub mode1_fill_seq: u64,
   pub has_live_escrow: bool,
}

assert_wire_fields!(CashoutParlayHeader;
   discriminator: 1,
   bump: 1,
   mm: ADDRESS_LEN,
   feepayer: ADDRESS_LEN,
   orig_owner: ADDRESS_LEN,
   orig_bet_id: 8,
   cashout_id: 8,
   amount: 8,
   payout: 8,
   timestamp: 8,
   orig_timestamp: 8,
   rollback_deadline: 8,
   late_rolled_back_mask: 8,
   result: 1,
   original_filler_address: ADDRESS_LEN,
   num_legs: 1,
   is_negated: 1,
   netting_mode_flags: 1,
   netted_grid_profit: 8,
   mode1_fill_seq: 8,
   has_live_escrow: 1,
);

pub const CASHOUT_PARLAY_HEADER_LEN: usize = match CashoutParlayHeader::SIZE {
   Some(n) => n,
   None => panic!("CashoutParlayHeader must be fixed-size"),
};
pub const CASHOUT_PARLAY_ACCOUNT_MIN_LEN: usize =
   CASHOUT_PARLAY_HEADER_LEN + 2 * CASHOUT_PARLAY_LEG_LEN;
pub const CASHOUT_PARLAY_ACCOUNT_MAX_LEN: usize =
   CASHOUT_PARLAY_HEADER_LEN + MAX_RFQ_PARLAY_LEGS * CASHOUT_PARLAY_LEG_LEN;

#[inline(always)]
pub const fn cashout_parlay_account_len(num_legs: usize) -> usize {
   CASHOUT_PARLAY_HEADER_LEN + num_legs * CASHOUT_PARLAY_LEG_LEN
}

pub struct CashoutParlayAccountData {
   pub discriminator: u8,
   pub bump: u8,
   pub mm: Address,
   pub feepayer: Address,
   pub orig_owner: Address,
   pub orig_bet_id: u64,
   pub cashout_id: u64,
   pub amount: u64,
   pub payout: u64,
   pub timestamp: u64,
   pub orig_timestamp: u64,
   pub rollback_deadline: u64,
   pub late_rolled_back_mask: u64,
   pub result: BetResult,
   pub original_filler_address: Address,
   pub num_legs: u8,
   pub is_negated: bool,
   pub netting_mode_flags: u8,
   pub netted_grid_profit: u64,
   pub mode1_fill_seq: u64,
   pub has_live_escrow: bool,
   pub legs: [CashoutParlayLeg; MAX_RFQ_PARLAY_LEGS],
}

impl CashoutParlayAccountData {
   #[inline(always)]
   fn validate_header_bytes(data: &[u8]) -> Result<(), ProgramError> {
      if unlikely(data.len() < CASHOUT_PARLAY_ACCOUNT_MIN_LEN || data[0] != CASHOUT_PARLAY_ACCOUNT_DISCRIMINATOR) {
         return Err(ProgramError::InvalidAccountData);
      }
      let view = CashoutParlayHeader::view(&data[..CASHOUT_PARLAY_HEADER_LEN])
         .map_err(|_| ProgramError::InvalidAccountData)?;
      let n = view.num_legs() as usize;
      if unlikely(n < 2 || n > MAX_RFQ_PARLAY_LEGS || data.len() != cashout_parlay_account_len(n)) {
         return Err(ProgramError::InvalidAccountData);
      }
      Ok(())
   }

   #[inline(always)]
   pub fn header_view(data: &[u8]) -> Result<&CashoutParlayHeaderView, ProgramError> {
      Self::validate_header_bytes(data)?;
      // SAFETY: validated above.
      Ok(unsafe { CashoutParlayHeader::view_unchecked(&data[..CASHOUT_PARLAY_HEADER_LEN]) })
   }

   #[inline(always)]
   pub fn header_view_mut(data: &mut [u8]) -> Result<&mut CashoutParlayHeaderView, ProgramError> {
      Self::validate_header_bytes(data)?;
      // SAFETY: validated above.
      Ok(unsafe { CashoutParlayHeader::view_unchecked_mut(&mut data[..CASHOUT_PARLAY_HEADER_LEN]) })
   }

   #[inline(always)]
   pub fn decode_header(data: &[u8]) -> Result<CashoutParlayHeader, ProgramError> {
      Ok(CashoutParlayHeader::own(Self::header_view(data)?))
   }

   /// Caller must have validated `data.len() == cashout_parlay_account_len(n)` and `leg_i < n`.
   #[inline(always)]
   pub unsafe fn leg_view_unchecked(data: &[u8], leg_i: usize) -> &CashoutParlayLegView {
      let off = CASHOUT_PARLAY_HEADER_LEN + leg_i * CASHOUT_PARLAY_LEG_LEN;
      // SAFETY: caller guarantees `off + CASHOUT_PARLAY_LEG_LEN <= data.len()`.
      unsafe { CashoutParlayLeg::view_unchecked(&data[off..off + CASHOUT_PARLAY_LEG_LEN]) }
   }

   /// Caller must have validated `data.len() == cashout_parlay_account_len(n)` and `leg_i < n`.
   #[inline(always)]
   pub unsafe fn leg_view_mut_unchecked(data: &mut [u8], leg_i: usize) -> &mut CashoutParlayLegView {
      let off = CASHOUT_PARLAY_HEADER_LEN + leg_i * CASHOUT_PARLAY_LEG_LEN;
      // SAFETY: caller guarantees `off + CASHOUT_PARLAY_LEG_LEN <= data.len()`.
      unsafe { CashoutParlayLeg::view_unchecked_mut(&mut data[off..off + CASHOUT_PARLAY_LEG_LEN]) }
   }

   #[inline(always)]
   fn leg_offset(leg_i: usize) -> Result<usize, ProgramError> {
      CASHOUT_PARLAY_HEADER_LEN
         .checked_add(leg_i.checked_mul(CASHOUT_PARLAY_LEG_LEN).ok_or(ProgramError::ArithmeticOverflow)?)
         .ok_or(ProgramError::ArithmeticOverflow)
   }

   #[inline(always)]
   fn ensure_leg_in_bounds(data: &[u8], leg_i: usize) -> Result<usize, ProgramError> {
      let off = Self::leg_offset(leg_i)?;
      let end = off
         .checked_add(CASHOUT_PARLAY_LEG_LEN).ok_or(ProgramError::ArithmeticOverflow)?;
      if unlikely(end > data.len()) {
         return Err(ProgramError::InvalidAccountData);
      }
      Ok(off)
   }

   #[inline(always)]
   pub fn read_leg_result(data: &[u8], leg_i: usize) -> Result<BetResult, ProgramError> {
      let off = Self::ensure_leg_in_bounds(data, leg_i)?;
      let leg_view = CashoutParlayLeg::view(&data[off..off + CASHOUT_PARLAY_LEG_LEN])
         .map_err(|_| ProgramError::InvalidAccountData)?;
      Ok(BetResult::own(leg_view.result()))
   }

   #[inline(always)]
   pub fn write_leg_result(
      data: &mut [u8],
      leg_i: usize,
      result: BetResult,
   ) -> Result<(), ProgramError> {
      let off = Self::ensure_leg_in_bounds(data, leg_i)?;
      // SAFETY: leg bounds checked.
      let leg_view = unsafe { CashoutParlayLeg::view_unchecked_mut(&mut data[off..off + CASHOUT_PARLAY_LEG_LEN]) };
      leg_view.set_result(&result)?;
      Ok(())
   }

   #[inline(always)]
   pub fn read_leg_operator<'a>(data: &'a [u8], leg_i: usize) -> Result<&'a Address, ProgramError> {
      let off = Self::ensure_leg_in_bounds(data, leg_i)?;
      // SAFETY: leg bounds checked.
      let leg_view = unsafe { CashoutParlayLeg::view_unchecked(&data[off..off + CASHOUT_PARLAY_LEG_LEN]) };
      Ok(leg_view.market_id().operator())
   }

   #[inline(always)]
   pub fn read_leg_mint<'a>(data: &'a [u8], leg_i: usize) -> Result<&'a Address, ProgramError> {
      let off = Self::ensure_leg_in_bounds(data, leg_i)?;
      // SAFETY: leg bounds checked.
      let leg_view = unsafe { CashoutParlayLeg::view_unchecked(&data[off..off + CASHOUT_PARLAY_LEG_LEN]) };
      Ok(leg_view.market_id().mint())
   }

   #[inline(always)]
   pub fn read_leg_settle_view(
      data: &[u8],
      leg_i: usize,
   ) -> Result<ParlayLegSettleView, ProgramError> {
      let off = Self::ensure_leg_in_bounds(data, leg_i)?;
      let leg_view = CashoutParlayLeg::view(&data[off..off + CASHOUT_PARLAY_LEG_LEN])
         .map_err(|_| ProgramError::InvalidAccountData)?;
      let event_id = EventId::own(leg_view.market_id().event_id());
      let odds_scaled = leg_view.odds_scaled();
      let result = BetResult::own(leg_view.result());
      Ok(ParlayLegSettleView {
         event_id,
         odds_scaled,
         result,
      })
   }

   #[inline(always)]
   pub fn write_ticket_result(data: &mut [u8], result: BetResult) -> Result<(), ProgramError> {
      if unlikely(data.len() < CASHOUT_PARLAY_HEADER_LEN) {
         return Err(ProgramError::InvalidAccountData);
      }
      // SAFETY: header length checked.
      let cashout_parlay_view =
         unsafe { CashoutParlayHeader::view_unchecked_mut(&mut data[..CASHOUT_PARLAY_HEADER_LEN]) };
      cashout_parlay_view.set_result(&result)?;
      Ok(())
   }

   #[inline(always)]
   pub fn decode_leg(data: &[u8], leg_i: usize) -> Result<CashoutParlayLeg, ProgramError> {
      let off = Self::ensure_leg_in_bounds(data, leg_i)?;
      let leg_view = CashoutParlayLeg::view(&data[off..off + CASHOUT_PARLAY_LEG_LEN])
         .map_err(|_| ProgramError::InvalidAccountData)?;
      Ok(CashoutParlayLeg::own(leg_view))
   }

   pub fn decode_legs_into(
      data: &[u8],
      n: usize,
      out: &mut [MaybeUninit<CashoutParlayLeg>],
   ) -> Result<(), ProgramError> {
      if unlikely(n < 2 || n > MAX_RFQ_PARLAY_LEGS || out.len() < n) {
         return Err(ProgramError::InvalidAccountData);
      }
      for i in 0..n {
         out[i].write(Self::decode_leg(data, i)?);
      }
      Ok(())
   }

   #[inline(always)]
   pub fn write_header_and_legs_with<F>(
      out: &mut [u8],
      header: &CashoutParlayHeader,
      mut leg_at: F,
   ) -> Result<(), ProgramError>
   where
      F: FnMut(usize) -> Result<CashoutParlayLeg, ProgramError>,
   {
      let n = header.num_legs as usize;
      let expected = cashout_parlay_account_len(n);
      if unlikely(out.len() != expected || n < 2 || n > MAX_RFQ_PARLAY_LEGS) {
         return Err(ProgramError::InvalidAccountData);
      }
      zeropod::write(header, &mut out[..CASHOUT_PARLAY_HEADER_LEN])?;
      for i in 0..n {
         let off = CASHOUT_PARLAY_HEADER_LEN + i * CASHOUT_PARLAY_LEG_LEN;
         let mut leg = leg_at(i)?;
         if header.result == BetResult::Pending {
            leg.result = BetResult::Pending;
         }
         zeropod::write(&leg, &mut out[off..off + CASHOUT_PARLAY_LEG_LEN])?;
      }
      Ok(())
   }

   #[inline(always)]
   pub fn write_header_and_legs(
      out: &mut [u8],
      header: &CashoutParlayHeader,
      legs: &[CashoutParlayLeg],
   ) -> Result<(), ProgramError> {
      let n = header.num_legs as usize;
      let expected = cashout_parlay_account_len(n);
      if unlikely(out.len() != expected || n < 2 || n > MAX_RFQ_PARLAY_LEGS || legs.len() < n) {
         return Err(ProgramError::InvalidAccountData);
      }
      zeropod::write(header, &mut out[..CASHOUT_PARLAY_HEADER_LEN])?;
      for i in 0..n {
         let off = CASHOUT_PARLAY_HEADER_LEN + i * CASHOUT_PARLAY_LEG_LEN;
         let mut leg = legs[i];
         if header.result == BetResult::Pending {
            leg.result = BetResult::Pending;
         }
         zeropod::write(&leg, &mut out[off..off + CASHOUT_PARLAY_LEG_LEN])?;
      }
      Ok(())
   }
}
