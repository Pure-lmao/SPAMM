//! On-chain parlay bet PDA layout (distinct discriminator from single [`super::account_bet::BetAccountData`]).
//!
//! PDA seeds: **`["parlay", user_address, bet_id_le]`** (see [`PARLAY_BET_ACCOUNT_SEED`]).
//! Layout: fixed [`ParlayBetAccountHeader`] + trailing [`ParlayLegWire`] × `num_legs` (no padding).

use core::mem::MaybeUninit;

use pinocchio::{Address, error::ProgramError, hint::unlikely};
use zeropod::{Layout, ZeroPod};

use crate::{
   constants::{ADDRESS_LEN, MAX_RFQ_PARLAY_LEGS},
   wire_offsets,
};

use crate::state::{
   account_bet::BetResult,
   ids::EventId,
   mm_parlay_quote::{ParlayLegWire, ParlayLegWireView, PARLAY_LEG_WIRE_LEN},
   promo::PromoType,
};

pub const PARLAY_BET_ACCOUNT_SEED: &[u8] = b"parlay";

pub const PARLAY_BET_ACCOUNT_DISCRIMINATOR: u8 = 2;

#[derive(Copy, Clone, ZeroPod)]
#[repr(C)]
pub struct ParlayBetAccountHeader {
   pub discriminator: u8,
   pub bump: u8,
   pub owner: Address,
   pub frontend: Address,
   pub feepayer: Address,
   pub bet_id: u64,
   pub amount: u64,
   pub payout: u64,
   pub timestamp: u64,
   /// `0` if all legs pregame; bucketed deadline for live legs (overridden per-leg by `late_rolled_back_mask`).
   pub rollback_deadline: u64,
   /// Bitmask of leg indices (`0..num_legs`) that underwent a late rollback (`deadline = u64::MAX`).
   pub late_rolled_back_mask: u64,
   pub promo_type: PromoType,
   /// Freebet or boost PDA. Default address when `promo_type` is `None`.
   pub promo_account: Address,
   pub filler_address: Address,
   pub result: BetResult,
   pub num_legs: u8,
   pub is_negated: bool,
   /// `0` = Mode 0 gross-only, `1` = Mode 0 SGP netted on `NettingPda`, `2` = Mode 1 streaming.
   pub netting_mode_flags: u8,
   /// Profit portion tracked inside Mode 0 `NettingPda` (`<= payout - amount`; remainder is unnetted).
   pub netted_grid_profit: u64,
   /// Mode 1 fill sequence (`0` for Mode 0 routes or after a late rollback).
   pub mode1_fill_seq: u64,
   /// `true` while a live cashout escrow PDA is open for this ticket.
   pub has_live_escrow: bool,
}

wire_offsets!(parlay_bet_account_header_offsets for ParlayBetAccountHeader {
   discriminator: 1,
   bump: 1,
   owner: ADDRESS_LEN,
   frontend: ADDRESS_LEN,
   feepayer: ADDRESS_LEN,
   bet_id: 8,
   amount: 8,
   payout: 8,
   timestamp: 8,
   rollback_deadline: 8,
   late_rolled_back_mask: 8,
   promo_type: 1,
   promo_account: ADDRESS_LEN,
   filler_address: ADDRESS_LEN,
   result: 1,
   num_legs: 1,
   is_negated: 1,
   netting_mode_flags: 1,
   netted_grid_profit: 8,
   mode1_fill_seq: 8,
   has_live_escrow: 1,
});

pub const PARLAY_BET_RESULT_OFFSET: usize = parlay_bet_account_header_offsets::result;

pub const PARLAY_BET_HEADER_LEN: usize = match ParlayBetAccountHeader::SIZE {
   Some(n) => n,
   None => panic!("ParlayBetAccountHeader must be fixed-size"),
};
/// Within each trailing [`ParlayLegWire`] slot.
/// Minimum valid account: header + two legs.
pub const PARLAY_BET_ACCOUNT_MIN_LEN: usize = PARLAY_BET_HEADER_LEN + 2 * PARLAY_LEG_WIRE_LEN;

/// Max possible account size (RFQ path).
pub const PARLAY_BET_ACCOUNT_MAX_LEN: usize =
   PARLAY_BET_HEADER_LEN + MAX_RFQ_PARLAY_LEGS * PARLAY_LEG_WIRE_LEN;

/// Exact account length for `num_legs` live legs (no padding).
#[inline(always)]
pub const fn parlay_bet_account_len(num_legs: usize) -> usize {
   PARLAY_BET_HEADER_LEN + num_legs * PARLAY_LEG_WIRE_LEN
}

/// Fields needed for modified-win settlement (no full leg copy).
#[derive(Copy, Clone)]
pub struct ParlayLegSettleView {
   pub event_id: EventId,
   pub odds_scaled: u32,
   pub result: BetResult,
}

/// Compute effective rollback deadline for parlay leg `leg_idx`.
#[inline(always)]
pub const fn parlay_leg_rollback_deadline(
   event_state_sequence: u16,
   header_rollback_deadline: u64,
   late_rolled_back_mask: u64,
   leg_idx: usize,
) -> u64 {
   if event_state_sequence < 2 {
      0
   } else if leg_idx < 64 && (late_rolled_back_mask & (1u64 << leg_idx)) != 0 {
      u64::MAX
   } else {
      header_rollback_deadline
   }
}

/// Owned view used by fill paths (legs packed at the front of a max-sized buffer).
#[derive(Clone)]
pub struct ParlayBetAccountData {
   pub discriminator: u8,
   pub bump: u8,
   pub owner: Address,
   pub frontend: Address,
   pub feepayer: Address,
   pub bet_id: u64,
   pub amount: u64,
   pub payout: u64,
   pub timestamp: u64,
   pub rollback_deadline: u64,
   pub late_rolled_back_mask: u64,
   pub promo_type: PromoType,
   pub promo_account: Address,
   pub filler_address: Address,
   pub result: BetResult,
   pub num_legs: u8,
   pub is_negated: bool,
   pub netting_mode_flags: u8,
   pub netted_grid_profit: u64,
   pub mode1_fill_seq: u64,
   pub has_live_escrow: bool,
   /// Only `0..num_legs` are meaningful.
   pub legs: [ParlayLegWire; MAX_RFQ_PARLAY_LEGS],
}

impl ParlayBetAccountData {
   #[inline(always)]
   fn validate_header_bytes(data: &[u8]) -> Result<(), ProgramError> {
      if unlikely(data.len() < PARLAY_BET_ACCOUNT_MIN_LEN || data[0] != PARLAY_BET_ACCOUNT_DISCRIMINATOR) {
         return Err(ProgramError::InvalidAccountData);
      }
      let parlay_view = ParlayBetAccountHeader::view(&data[..PARLAY_BET_HEADER_LEN])
         .map_err(|_| ProgramError::InvalidAccountData)?;
      let n = parlay_view.num_legs() as usize;
      if unlikely(n < 2 || n > MAX_RFQ_PARLAY_LEGS || data.len() != parlay_bet_account_len(n)) {
         return Err(ProgramError::InvalidAccountData);
      }
      Ok(())
   }

   #[inline(always)]
   pub fn header_view(data: &[u8]) -> Result<&ParlayBetAccountHeaderView, ProgramError> {
      Self::validate_header_bytes(data)?;
      // SAFETY: validated above.
      Ok(unsafe { ParlayBetAccountHeader::view_unchecked(&data[..PARLAY_BET_HEADER_LEN]) })
   }

   #[inline(always)]
   pub fn header_view_mut(data: &mut [u8]) -> Result<&mut ParlayBetAccountHeaderView, ProgramError> {
      Self::validate_header_bytes(data)?;
      // SAFETY: validated above.
      Ok(unsafe { ParlayBetAccountHeader::view_unchecked_mut(&mut data[..PARLAY_BET_HEADER_LEN]) })
   }

   #[inline(always)]
   pub fn decode_header(data: &[u8]) -> Result<ParlayBetAccountHeader, ProgramError> {
      Ok(ParlayBetAccountHeader::own(Self::header_view(data)?))
   }

   /// Caller must have validated `data.len() == parlay_bet_account_len(n)` and `leg_i < n`.
   #[inline(always)]
   pub unsafe fn leg_view_unchecked(data: &[u8], leg_i: usize) -> &ParlayLegWireView {
      let off = PARLAY_BET_HEADER_LEN + leg_i * PARLAY_LEG_WIRE_LEN;
      // SAFETY: caller guarantees `off + PARLAY_LEG_WIRE_LEN <= data.len()`.
      unsafe { ParlayLegWire::view_unchecked(&data[off..off + PARLAY_LEG_WIRE_LEN]) }
   }

   /// Caller must have validated `data.len() == parlay_bet_account_len(n)` and `leg_i < n`.
   #[inline(always)]
   pub unsafe fn leg_view_mut_unchecked(data: &mut [u8], leg_i: usize) -> &mut ParlayLegWireView {
      let off = PARLAY_BET_HEADER_LEN + leg_i * PARLAY_LEG_WIRE_LEN;
      // SAFETY: caller guarantees `off + PARLAY_LEG_WIRE_LEN <= data.len()`.
      unsafe { ParlayLegWire::view_unchecked_mut(&mut data[off..off + PARLAY_LEG_WIRE_LEN]) }
   }

   #[inline(always)]
   fn leg_offset(leg_i: usize) -> Result<usize, ProgramError> {
      PARLAY_BET_HEADER_LEN
         .checked_add(leg_i.checked_mul(PARLAY_LEG_WIRE_LEN).ok_or(ProgramError::ArithmeticOverflow)?)
         .ok_or(ProgramError::ArithmeticOverflow)
   }

   #[inline(always)]
   fn ensure_leg_in_bounds(data: &[u8], leg_i: usize) -> Result<usize, ProgramError> {
      let off = Self::leg_offset(leg_i)?;
      let end = off
         .checked_add(PARLAY_LEG_WIRE_LEN).ok_or(ProgramError::ArithmeticOverflow)?;
      if unlikely(end > data.len()) {
         return Err(ProgramError::InvalidAccountData);
      }
      Ok(off)
   }

   #[inline(always)]
   pub fn read_leg_result(data: &[u8], leg_i: usize) -> Result<BetResult, ProgramError> {
      let off = Self::ensure_leg_in_bounds(data, leg_i)?;
      let leg_view = ParlayLegWire::view(&data[off..off + PARLAY_LEG_WIRE_LEN])
         .map_err(|_| ProgramError::InvalidAccountData)?;
      Ok(BetResult::own(leg_view.result()))
   }

   /// Patch only the leg `result` byte (no full leg rewrite).
   #[inline(always)]
   pub fn write_leg_result(
      data: &mut [u8],
      leg_i: usize,
      result: BetResult,
   ) -> Result<(), ProgramError> {
      let off = Self::ensure_leg_in_bounds(data, leg_i)?;
      // SAFETY: leg bounds checked.
      let leg_view = unsafe { ParlayLegWire::view_unchecked_mut(&mut data[off..off + PARLAY_LEG_WIRE_LEN]) };
      leg_view.set_result(&result)?;
      Ok(())
   }

   #[inline(always)]
   pub fn read_leg_operator<'a>(data: &'a [u8], leg_i: usize) -> Result<&'a Address, ProgramError> {
      let off = Self::ensure_leg_in_bounds(data, leg_i)?;
      // SAFETY: leg bounds checked; MarketId is the leading field of ParlayLegWire.
      let leg_view = unsafe { ParlayLegWire::view_unchecked(&data[off..off + PARLAY_LEG_WIRE_LEN]) };
      Ok(leg_view.market_id().operator())
   }

   #[inline(always)]
   pub fn read_leg_mint<'a>(data: &'a [u8], leg_i: usize) -> Result<&'a Address, ProgramError> {
      let off = Self::ensure_leg_in_bounds(data, leg_i)?;
      // SAFETY: leg bounds checked.
      let leg_view = unsafe { ParlayLegWire::view_unchecked(&data[off..off + PARLAY_LEG_WIRE_LEN]) };
      Ok(leg_view.market_id().mint())
   }

   #[inline(always)]
   pub fn read_leg_settle_view(
      data: &[u8],
      leg_i: usize,
   ) -> Result<ParlayLegSettleView, ProgramError> {
      let off = Self::ensure_leg_in_bounds(data, leg_i)?;
      let leg_view = ParlayLegWire::view(&data[off..off + PARLAY_LEG_WIRE_LEN])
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
   pub fn write_has_live_escrow(data: &mut [u8], has_live_escrow: bool) -> Result<(), ProgramError> {
      if unlikely(data.len() < PARLAY_BET_HEADER_LEN) {
         return Err(ProgramError::InvalidAccountData);
      }
      // SAFETY: header length checked.
      let parlay_view = unsafe { ParlayBetAccountHeader::view_unchecked_mut(&mut data[..PARLAY_BET_HEADER_LEN]) };
      parlay_view.set_has_live_escrow(has_live_escrow)?;
      Ok(())
   }

   #[inline(always)]
   pub fn write_ticket_result(data: &mut [u8], result: BetResult) -> Result<(), ProgramError> {
      if unlikely(data.len() < PARLAY_BET_HEADER_LEN) {
         return Err(ProgramError::InvalidAccountData);
      }
      // SAFETY: header length checked.
      let parlay_view = unsafe { ParlayBetAccountHeader::view_unchecked_mut(&mut data[..PARLAY_BET_HEADER_LEN]) };
      parlay_view.set_result(&result)?;
      Ok(())
   }

   #[inline(always)]
   pub fn patch_amount_payout_result(
      data: &mut [u8],
      amount: u64,
      payout: u64,
      netted_grid_profit: u64,
      result: BetResult,
   ) -> Result<(), ProgramError> {
      if unlikely(data.len() < PARLAY_BET_HEADER_LEN) {
         return Err(ProgramError::InvalidAccountData);
      }
      // SAFETY: header length checked.
      let parlay_view = unsafe { ParlayBetAccountHeader::view_unchecked_mut(&mut data[..PARLAY_BET_HEADER_LEN]) };
      parlay_view.set_amount(amount)?;
      parlay_view.set_payout(payout)?;
      parlay_view.set_netted_grid_profit(netted_grid_profit)?;
      parlay_view.set_result(&result)?;
      Ok(())
   }

   /// Decode a full leg (fill / rare paths). Prefer field accessors for grade/settle.
   #[inline(always)]
   pub fn decode_leg(data: &[u8], leg_i: usize) -> Result<ParlayLegWire, ProgramError> {
      let off = Self::ensure_leg_in_bounds(data, leg_i)?;
      // SAFETY: leg bounds checked.
      let leg_view = unsafe { ParlayLegWire::view_unchecked(&data[off..off + PARLAY_LEG_WIRE_LEN]) };
      Ok(ParlayLegWire::own(leg_view))
   }

   pub fn decode_legs_into(
      data: &[u8],
      n: usize,
      out: &mut [MaybeUninit<ParlayLegWire>],
   ) -> Result<(), ProgramError> {
      if unlikely(n < 2 || n > MAX_RFQ_PARLAY_LEGS || out.len() < n) {
         return Err(ProgramError::InvalidAccountData);
      }
      for i in 0..n {
         out[i].write(Self::decode_leg(data, i)?);
      }
      Ok(())
   }

   /// Write header + one decoded leg at a time.
   #[inline(always)]
   pub fn write_header_and_legs_with<F>(
      out: &mut [u8],
      header: &ParlayBetAccountHeader,
      mut leg_at: F,
   ) -> Result<(), ProgramError>
   where
      F: FnMut(usize) -> Result<ParlayLegWire, ProgramError>,
   {
      let n = header.num_legs as usize;
      let expected = parlay_bet_account_len(n);
      if unlikely(out.len() != expected || n < 2 || n > MAX_RFQ_PARLAY_LEGS) {
         return Err(ProgramError::InvalidAccountData);
      }
      zeropod::write(header, &mut out[..PARLAY_BET_HEADER_LEN])?;
      for i in 0..n {
         let off = PARLAY_BET_HEADER_LEN + i * PARLAY_LEG_WIRE_LEN;
         let mut leg = leg_at(i)?;
         leg.result = BetResult::Pending;
         zeropod::write(&leg, &mut out[off..off + PARLAY_LEG_WIRE_LEN])?;
      }
      Ok(())
   }

   /// Write header + live legs only (avoids stacking a full `MAX_RFQ_PARLAY_LEGS` owned copy).
   #[inline(always)]
   pub fn write_header_and_legs(
      out: &mut [u8],
      header: &ParlayBetAccountHeader,
      legs: &[ParlayLegWire],
   ) -> Result<(), ProgramError> {
      let n = header.num_legs as usize;
      let expected = parlay_bet_account_len(n);
      if unlikely(out.len() != expected || n < 2 || n > MAX_RFQ_PARLAY_LEGS || legs.len() < n) {
         return Err(ProgramError::InvalidAccountData);
      }
      zeropod::write(header, &mut out[..PARLAY_BET_HEADER_LEN])?;
      for i in 0..n {
         let off = PARLAY_BET_HEADER_LEN + i * PARLAY_LEG_WIRE_LEN;
         let mut leg = legs[i];
         leg.result = BetResult::Pending;
         zeropod::write(&leg, &mut out[off..off + PARLAY_LEG_WIRE_LEN])?;
      }
      Ok(())
   }
}
