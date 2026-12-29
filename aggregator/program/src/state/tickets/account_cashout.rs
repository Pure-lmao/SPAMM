//! Filling-MM cashout ticket (novation of a single-bet slice).
//!
//! Seeds: **`["cashout", filling_mm, cashout_id_le]`**.
//! Layout: fixed [`CashoutAccountHeader`] + trailing [`BetFiller`] × `num_fillers`.

use core::mem::MaybeUninit;

use pinocchio::{Address, error::ProgramError, hint::unlikely};
use zeropod::{Layout, ZeroPod};

use crate::{
   assert_wire_fields,
   constants::{ADDRESS_LEN, MAX_NUMBER_OF_MMS},
   state::{
      BET_ACCOUNT_DISCRIMINATOR, BetAccountHeader, EventGameState, MarketId, PromoType, MARKET_ID_LEN,
      account_bet::{BET_FILLER_LEN, BetFiller, BetResult},
   },
};

pub const CASHOUT_ACCOUNT_SEED: &[u8] = b"cashout";
pub const CASHOUT_ACCOUNT_DISCRIMINATOR: u8 = 8;

#[derive(Copy, Clone, ZeroPod)]
#[repr(C)]
pub struct CashoutAccountHeader {
   pub discriminator: u8,
   pub bump: u8,
   pub mm: Address,
   pub feepayer: Address,
   pub orig_owner: Address,
   pub orig_bet_id: u64,
   pub cashout_id: u64,
   pub market_id: MarketId,
   pub side: u8,
   pub amount: u64,
   pub payout: u64,
   pub timestamp: u64,
   pub orig_timestamp: u64,
   pub rollback_deadline: u64,
   pub mode0_live_cranked: bool,
   pub orig_event_state_sequence: u16,
   pub orig_event_game_state: EventGameState,
   pub cashout_event_state_sequence: u16,
   pub cashout_event_game_state: EventGameState,
   pub result: BetResult,
   pub num_fillers: u8,
   pub has_live_escrow: bool,
}

assert_wire_fields!(CashoutAccountHeader;
   discriminator: 1,
   bump: 1,
   mm: ADDRESS_LEN,
   feepayer: ADDRESS_LEN,
   orig_owner: ADDRESS_LEN,
   orig_bet_id: 8,
   cashout_id: 8,
   market_id: MARKET_ID_LEN,
   side: 1,
   amount: 8,
   payout: 8,
   timestamp: 8,
   orig_timestamp: 8,
   rollback_deadline: 8,
   mode0_live_cranked: 1,
   orig_event_state_sequence: 2,
   orig_event_game_state: 8,
   cashout_event_state_sequence: 2,
   cashout_event_game_state: 8,
   result: 1,
   num_fillers: 1,
   has_live_escrow: 1,
);

pub const CASHOUT_ACCOUNT_HEADER_LEN: usize = match CashoutAccountHeader::SIZE {
   Some(n) => n,
   None => panic!("CashoutAccountHeader must be fixed-size"),
};
pub const CASHOUT_ACCOUNT_MIN_LEN: usize = CASHOUT_ACCOUNT_HEADER_LEN + BET_FILLER_LEN;
pub const CASHOUT_ACCOUNT_MAX_LEN: usize =
   CASHOUT_ACCOUNT_HEADER_LEN + MAX_NUMBER_OF_MMS * BET_FILLER_LEN;

impl CashoutAccountHeader {
   /// Settle view: `owner` = filling MM, `bet_id` = cashout_id.
   #[inline(always)]
   pub fn as_bet_header(&self) -> BetAccountHeader {
      BetAccountHeader {
         discriminator: BET_ACCOUNT_DISCRIMINATOR,
         bump: self.bump,
         owner: self.mm,
         frontend: Address::default(),
         feepayer: self.feepayer,
         bet_id: self.cashout_id,
         market_id: self.market_id,
         side: self.side,
         amount: self.amount,
         payout: self.payout,
         timestamp: self.orig_timestamp,
         rollback_deadline: self.rollback_deadline,
         mode0_live_cranked: self.mode0_live_cranked,
         promo_type: PromoType::None,
         promo_account: Address::default(),
         event_state_sequence: self.orig_event_state_sequence,
         event_game_state: self.orig_event_game_state,
         result: self.result,
         num_fillers: self.num_fillers,
         has_live_escrow: self.has_live_escrow,
      }
   }
}

#[inline(always)]
pub const fn cashout_account_len(num_fillers: usize) -> usize {
   CASHOUT_ACCOUNT_HEADER_LEN + num_fillers * BET_FILLER_LEN
}

pub struct CashoutAccountData {
   pub discriminator: u8,
   pub bump: u8,
   pub mm: Address,
   pub feepayer: Address,
   pub orig_owner: Address,
   pub orig_bet_id: u64,
   pub cashout_id: u64,
   pub market_id: MarketId,
   pub side: u8,
   pub amount: u64,
   pub payout: u64,
   pub timestamp: u64,
   pub orig_timestamp: u64,
   pub rollback_deadline: u64,
   pub mode0_live_cranked: bool,
   pub orig_event_state_sequence: u16,
   pub orig_event_game_state: EventGameState,
   pub cashout_event_state_sequence: u16,
   pub cashout_event_game_state: EventGameState,
   pub result: BetResult,
   pub num_fillers: u8,
   pub has_live_escrow: bool,
   pub fillers: [BetFiller; MAX_NUMBER_OF_MMS],
}

impl CashoutAccountData {
   #[inline(always)]
   fn validate_header_bytes(data: &[u8]) -> Result<(), ProgramError> {
      if unlikely(data.len() < CASHOUT_ACCOUNT_MIN_LEN || data[0] != CASHOUT_ACCOUNT_DISCRIMINATOR) {
         return Err(ProgramError::InvalidAccountData);
      }
      let view = CashoutAccountHeader::view(&data[..CASHOUT_ACCOUNT_HEADER_LEN])
         .map_err(|_| ProgramError::InvalidAccountData)?;
      let n = view.num_fillers() as usize;
      if unlikely(n < 1 || n > MAX_NUMBER_OF_MMS || data.len() != cashout_account_len(n)) {
         return Err(ProgramError::InvalidAccountData);
      }
      Ok(())
   }

   #[inline(always)]
   pub fn header_view(data: &[u8]) -> Result<&CashoutAccountHeaderView, ProgramError> {
      Self::validate_header_bytes(data)?;
      // SAFETY: validated above.
      Ok(unsafe { CashoutAccountHeader::view_unchecked(&data[..CASHOUT_ACCOUNT_HEADER_LEN]) })
   }

   #[inline(always)]
   pub fn header_view_mut(data: &mut [u8]) -> Result<&mut CashoutAccountHeaderView, ProgramError> {
      Self::validate_header_bytes(data)?;
      // SAFETY: validated above.
      Ok(unsafe { CashoutAccountHeader::view_unchecked_mut(&mut data[..CASHOUT_ACCOUNT_HEADER_LEN]) })
   }

   #[inline(always)]
   pub fn decode_header(data: &[u8]) -> Result<CashoutAccountHeader, ProgramError> {
      Ok(CashoutAccountHeader::own(Self::header_view(data)?))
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

   #[inline(always)]
   pub fn decode_filler(data: &[u8], filler_i: usize) -> Result<BetFiller, ProgramError> {
      let off = CASHOUT_ACCOUNT_HEADER_LEN
         .checked_add(filler_i.checked_mul(BET_FILLER_LEN).ok_or(ProgramError::ArithmeticOverflow)?)
         .ok_or(ProgramError::ArithmeticOverflow)?;
      let end = off
         .checked_add(BET_FILLER_LEN).ok_or(ProgramError::ArithmeticOverflow)?;
      if unlikely(end > data.len()) {
         return Err(ProgramError::InvalidAccountData);
      }
      // SAFETY: slice length equals BET_FILLER_LEN.
      let filler_view = unsafe { BetFiller::view_unchecked(&data[off..end]) };
      Ok(BetFiller::own(filler_view))
   }

   pub fn write_filler(
      data: &mut [u8],
      filler_i: usize,
      filler: &BetFiller,
   ) -> Result<(), ProgramError> {
      let off = CASHOUT_ACCOUNT_HEADER_LEN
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
      zeropod::write(filler, &mut data[off..end])?;
      Ok(())
   }

   #[inline(always)]
   pub fn write_header_and_fillers(
      out: &mut [u8],
      header: &CashoutAccountHeader,
      fillers: &[BetFiller],
   ) -> Result<(), ProgramError> {
      let n = header.num_fillers as usize;
      let expected = cashout_account_len(n);
      if unlikely(out.len() != expected || n < 1 || n > MAX_NUMBER_OF_MMS || fillers.len() < n) {
         return Err(ProgramError::InvalidAccountData);
      }
      zeropod::write(header, &mut out[..CASHOUT_ACCOUNT_HEADER_LEN])?;
      for i in 0..n {
         let off = CASHOUT_ACCOUNT_HEADER_LEN + i * BET_FILLER_LEN;
         zeropod::write(&fillers[i], &mut out[off..off + BET_FILLER_LEN])?;
      }
      Ok(())
   }

   #[inline(always)]
   pub fn write_ticket_result(data: &mut [u8], result: BetResult) -> Result<(), ProgramError> {
      if unlikely(data.len() < CASHOUT_ACCOUNT_HEADER_LEN) {
         return Err(ProgramError::InvalidAccountData);
      }
      // SAFETY: header length checked.
      let cashout_view = unsafe { CashoutAccountHeader::view_unchecked_mut(&mut data[..CASHOUT_ACCOUNT_HEADER_LEN]) };
      cashout_view.set_result(&result)?;
      Ok(())
   }
}
