//! Wire payloads for `post_event_result` (102) and `post_market_result` (103).

use pinocchio::{Address, error::ProgramError, hint::unlikely};
use zeropod::{Layout, ZeroPod};

use crate::{assert_wire_fields, constants::ADDRESS_LEN, state::ids::EventId};

#[derive(Copy, Clone, ZeroPod)]
#[repr(C)]
pub struct PostEventResultIxData {
   pub event_id: EventId,
   pub operator: Address,
   pub period: u8,
   pub status: u8,
   pub home_score: u16,
   pub away_score: u16,
}

assert_wire_fields!(PostEventResultIxData;
   event_id: EventId::WIRE_SIZE,
   operator: ADDRESS_LEN,
   period: 1,
   status: 1,
   home_score: 2,
   away_score: 2,
);

pub const POST_EVENT_RESULT_IX_LEN: usize = match PostEventResultIxData::SIZE {
   Some(n) => n,
   None => panic!("PostEventResultIxData must be fixed-size"),
};

impl PostEventResultIxData {
   #[inline(always)]
   pub fn view_checked(data: &[u8]) -> Result<&PostEventResultIxDataView, ProgramError> {
      if unlikely(data.len() != POST_EVENT_RESULT_IX_LEN) {
         return Err(ProgramError::InvalidInstructionData);
      }
      // SAFETY: length checked.
      Ok(unsafe { Self::view_unchecked(data) })
   }

   #[inline(always)]
   pub fn decode(data: &[u8]) -> Result<Self, ProgramError> {
      Ok(Self::own(Self::view_checked(data)?))
   }
}

#[derive(Copy, Clone, ZeroPod)]
#[repr(C)]
pub struct PostMarketResultIxData {
   pub event_id: EventId,
   pub operator: Address,
   pub player: u64,
   pub mkt: u16,
   pub period: u8,
   pub status: u8,
   pub winning_side: u8,
}

assert_wire_fields!(PostMarketResultIxData;
   event_id: EventId::WIRE_SIZE,
   operator: ADDRESS_LEN,
   player: 8,
   mkt: 2,
   period: 1,
   status: 1,
   winning_side: 1,
);

pub const POST_MARKET_RESULT_IX_LEN: usize = match PostMarketResultIxData::SIZE {
   Some(n) => n,
   None => panic!("PostMarketResultIxData must be fixed-size"),
};

impl PostMarketResultIxData {
   #[inline(always)]
   pub fn view_checked(data: &[u8]) -> Result<&PostMarketResultIxDataView, ProgramError> {
      if unlikely(data.len() != POST_MARKET_RESULT_IX_LEN) {
         return Err(ProgramError::InvalidInstructionData);
      }
      // SAFETY: length checked.
      Ok(unsafe { Self::view_unchecked(data) })
   }

   #[inline(always)]
   pub fn decode(data: &[u8]) -> Result<Self, ProgramError> {
      Ok(Self::own(Self::view_checked(data)?))
   }
}
