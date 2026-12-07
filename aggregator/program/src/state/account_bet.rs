//! On-chain single-bet PDA layout.
//!
//! PDA seeds: **`["bet", user_address, bet_id_le]`** (see [`BET_ACCOUNT_SEED`]).
//! Layout: fixed [`BetAccountHeader`] + trailing [`BetFiller`] × `num_fillers` (no padding).

use core::mem::MaybeUninit;

use pinocchio::{Address, error::ProgramError, hint::unlikely};
use pinocchio_log::log;
use zeropod::{Layout, ZeroPod};

use crate::{
   assert_wire_fields,
   constants::{ADDRESS_LEN, MAX_NUMBER_OF_MMS},
   state::{EventGameState, MarketId, MARKET_ID_LEN},
   wire_offsets,
};

use super::promo::PromoType;

pub const BET_ACCOUNT_SEED: &[u8] = b"bet";
pub const BET_ACCOUNT_DISCRIMINATOR: u8 = 1;

#[derive(Copy, Clone, ZeroPod)]
#[repr(C)]
pub struct BetFiller {
   pub mm_address: Address,
   pub amount: u64,
   /// Gross profit reserved at fill (`calc_potential_profit`). Cashout splits this
   /// so remaining + cashed always sum to the original reservation.
   pub reserved_profit: u64,
   pub odds_scaled: u32,
   pub is_potentially_netted: bool,
}

assert_wire_fields!(BetFiller;
   mm_address: ADDRESS_LEN,
   amount: 8,
   reserved_profit: 8,
   odds_scaled: 4,
   is_potentially_netted: 1,
);

pub const BET_FILLER_LEN: usize = match BetFiller::SIZE {
   Some(n) => n,
   None => panic!("BetFiller must be fixed-size"),
};

#[repr(u8)]
#[derive(Copy, Clone, ZeroPod, PartialEq, Eq)]
#[borsh(use_discriminant = true)]
pub enum BetResult {
   Pending = 0,
   Won = 1,
   Lost = 2,
   HalfWon = 3,
   HalfLost = 4,
   Push = 5,
   Cancelled = 6,
   RolledBack = 7,
   /// Parlay ticket with void and/or half legs; settle recomputes payout from leg odds.
   ModifiedWin = 8,
   /// 100% live cashout: escrow exists; not settleable until claim or revert.
   CashedOut = 9,
}

/// `grade_parlay` ix: skip updating this leg slot.
pub const GRADE_PARLAY_LEG_SKIP: u8 = 255;

impl BetResult {
   #[inline(always)]
   pub fn from_u8(value: u8) -> Result<Self, ProgramError> {
      match value {
         0 => Ok(Self::Pending),
         1 => Ok(Self::Won),
         2 => Ok(Self::Lost),
         3 => Ok(Self::HalfWon),
         4 => Ok(Self::HalfLost),
         5 => Ok(Self::Push),
         6 => Ok(Self::Cancelled),
         7 => Ok(Self::RolledBack),
         8 => Ok(Self::ModifiedWin),
         9 => Ok(Self::CashedOut),
         _ => {
            log!("invalid BetResult byte");
            Err(ProgramError::InvalidAccountData)
         }
      }
   }

   /// Leg/ticket grade bytes accepted by `grade_bets` / `grade_parlay` (1..=7; excludes `Pending`, `ModifiedWin`, and `CashedOut`).
   #[inline(always)]
   pub fn try_from_grade_byte(value: u8) -> Option<Self> {
      match value {
         1..=7 => Self::from_u8(value).ok(),
         _ => None,
      }
   }

   #[inline(always)]
   pub fn is_void_like(self) -> bool {
      matches!(self, Self::Push | Self::Cancelled | Self::RolledBack)
   }

   #[inline(always)]
   pub fn is_half(self) -> bool {
      matches!(self, Self::HalfWon | Self::HalfLost)
   }
}

#[derive(Copy, Clone, ZeroPod)]
#[repr(C)]
pub struct BetAccountHeader {
   pub discriminator: u8,
   pub bump: u8,
   pub owner: Address,
   pub signal_signer: Address,
   pub feepayer: Address,
   pub bet_id: u64,
   pub market_id: MarketId,
   pub side: u8,
   pub amount: u64,
   pub payout: u64,
   pub timestamp: u32,
   pub promo_type: PromoType,
   /// Freebet or boost PDA. Default address when `promo_type` is `None`.
   pub promo_account: Address,
   pub event_state_sequence: u16,
   pub event_game_state: EventGameState,
   pub result: BetResult,
   pub num_fillers: u8,
}

wire_offsets!(bet_account_header_offsets for BetAccountHeader {
   discriminator: 1,
   bump: 1,
   owner: ADDRESS_LEN,
   signal_signer: ADDRESS_LEN,
   feepayer: ADDRESS_LEN,
   bet_id: 8,
   market_id: MARKET_ID_LEN,
   side: 1,
   amount: 8,
   payout: 8,
   timestamp: 4,
   promo_type: 1,
   promo_account: ADDRESS_LEN,
   event_state_sequence: 2,
   event_game_state: 8,
   result: 1,
   num_fillers: 1,
});

/// GPA / memcmp offsets (must stay in sync with `aggregator/sdk/ts` readers).
pub const BET_RESULT_OFFSET: usize = bet_account_header_offsets::result;
pub const BET_OWNER_OFFSET: usize = bet_account_header_offsets::owner;
pub const BET_AMOUNT_OFFSET: usize = bet_account_header_offsets::amount;
pub const BET_BET_ID_OFFSET: usize = bet_account_header_offsets::bet_id;
pub const BET_MARKET_ID_OFFSET: usize = bet_account_header_offsets::market_id;

pub const BET_ACCOUNT_HEADER_LEN: usize = match BetAccountHeader::SIZE {
   Some(n) => n,
   None => panic!("BetAccountHeader must be fixed-size"),
};

pub const BET_ACCOUNT_MIN_LEN: usize = BET_ACCOUNT_HEADER_LEN + BET_FILLER_LEN;
pub const BET_ACCOUNT_MAX_LEN: usize =
   BET_ACCOUNT_HEADER_LEN + MAX_NUMBER_OF_MMS * BET_FILLER_LEN;

#[inline(always)]
pub const fn bet_account_len(num_fillers: usize) -> usize {
   BET_ACCOUNT_HEADER_LEN + num_fillers * BET_FILLER_LEN
}

/// Owned view used by fill/settle (fillers packed at the front of a max-sized buffer).
#[derive(Clone)]
pub struct BetAccountData {
   pub discriminator: u8,
   pub bump: u8,
   pub owner: Address,
   pub signal_signer: Address,
   pub feepayer: Address,
   pub bet_id: u64,
   pub market_id: MarketId,
   pub side: u8,
   pub amount: u64,
   pub payout: u64,
   pub timestamp: u32,
   pub promo_type: PromoType,
   pub promo_account: Address,
   pub event_state_sequence: u16,
   pub event_game_state: EventGameState,
   pub result: BetResult,
   pub num_fillers: u8,
   /// Only `0..num_fillers` are meaningful.
   pub fillers: [BetFiller; MAX_NUMBER_OF_MMS],
}

impl BetAccountData {
   #[inline(always)]
   fn validate_header_bytes(data: &[u8]) -> Result<(), ProgramError> {
      if unlikely(data.len() < BET_ACCOUNT_MIN_LEN || data[0] != BET_ACCOUNT_DISCRIMINATOR) {
         return Err(ProgramError::InvalidAccountData);
      }
      let _ = PromoType::from_u8(data[bet_account_header_offsets::promo_type])?;
      let _ = BetResult::from_u8(data[bet_account_header_offsets::result])?;
      let n = data[bet_account_header_offsets::num_fillers] as usize;
      if unlikely(n < 1 || n > MAX_NUMBER_OF_MMS || data.len() != bet_account_len(n)) {
         return Err(ProgramError::InvalidAccountData);
      }
      Ok(())
   }

   #[inline(always)]
   pub fn header_view(data: &[u8]) -> Result<&BetAccountHeaderView, ProgramError> {
      Self::validate_header_bytes(data)?;
      // SAFETY: length, discriminator, filler count, and enum bytes validated above.
      Ok(unsafe { BetAccountHeader::view_unchecked(&data[..BET_ACCOUNT_HEADER_LEN]) })
   }

   #[inline(always)]
   pub fn header_view_mut(data: &mut [u8]) -> Result<&mut BetAccountHeaderView, ProgramError> {
      Self::validate_header_bytes(data)?;
      // SAFETY: length, discriminator, filler count, and enum bytes validated above.
      Ok(unsafe { BetAccountHeader::view_unchecked_mut(&mut data[..BET_ACCOUNT_HEADER_LEN]) })
   }

   #[inline(always)]
   pub fn decode_header(data: &[u8]) -> Result<BetAccountHeader, ProgramError> {
      Ok(BetAccountHeader::own(Self::header_view(data)?))
   }

   /// Caller must have validated `data.len() == bet_account_len(n)` and `filler_i < n`.
   #[inline(always)]
   pub unsafe fn filler_view_unchecked(data: &[u8], filler_i: usize) -> &BetFillerView {
      let off = BET_ACCOUNT_HEADER_LEN + filler_i * BET_FILLER_LEN;
      // SAFETY: caller guarantees `off + BET_FILLER_LEN <= data.len()`.
      unsafe { BetFiller::view_unchecked(&data[off..off + BET_FILLER_LEN]) }
   }

   pub fn decode_fillers_into(
      data: &[u8],
      n: usize,
      out: &mut [MaybeUninit<BetFiller>],
   ) -> Result<(), ProgramError> {
      if unlikely(n < 1 || n > MAX_NUMBER_OF_MMS || out.len() < n) {
         return Err(ProgramError::InvalidAccountData);
      }
      for i in 0..n {
         out[i].write(Self::decode_filler(data, i)?);
      }
      Ok(())
   }

   fn decode_filler(data: &[u8], filler_i: usize) -> Result<BetFiller, ProgramError> {
      let off = BET_ACCOUNT_HEADER_LEN
         .checked_add(
            filler_i
               .checked_mul(BET_FILLER_LEN)
               .ok_or(ProgramError::ArithmeticOverflow)?,
         )
         .ok_or(ProgramError::ArithmeticOverflow)?;
      let end = off
         .checked_add(BET_FILLER_LEN)
         .ok_or(ProgramError::ArithmeticOverflow)?;
      if unlikely(end > data.len()) {
         return Err(ProgramError::InvalidAccountData);
      }
      // SAFETY: slice length equals BET_FILLER_LEN.
      let filler_view = unsafe { BetFiller::view_unchecked(&data[off..end]) };
      Ok(BetFiller::own(filler_view))
   }

   #[inline(always)]
   pub fn write_header_and_fillers(
      out: &mut [u8],
      header: &BetAccountHeader,
      fillers: &[BetFiller],
   ) -> Result<(), ProgramError> {
      let n = header.num_fillers as usize;
      let expected = bet_account_len(n);
      if unlikely(out.len() != expected || n < 1 || n > MAX_NUMBER_OF_MMS || fillers.len() < n) {
         return Err(ProgramError::InvalidAccountData);
      }
      zeropod::write(header, &mut out[..BET_ACCOUNT_HEADER_LEN])?;
      for i in 0..n {
         let off = BET_ACCOUNT_HEADER_LEN + i * BET_FILLER_LEN;
         zeropod::write(&fillers[i], &mut out[off..off + BET_FILLER_LEN])?;
      }
      Ok(())
   }

   #[inline(always)]
   pub fn write_ticket_result(data: &mut [u8], result: BetResult) -> Result<(), ProgramError> {
      if unlikely(data.len() < BET_ACCOUNT_HEADER_LEN) {
         return Err(ProgramError::InvalidAccountData);
      }
      // SAFETY: header length checked.
      let bet_view = unsafe { BetAccountHeader::view_unchecked_mut(&mut data[..BET_ACCOUNT_HEADER_LEN]) };
      bet_view.set_result(&result)?;
      Ok(())
   }
}
