
use pinocchio::error::ProgramError;
use zeropod::{Layout, ZeroPod};

use crate::{
   assert_wire_fields,
   state::{EventGameState, MarketId, MARKET_ID_LEN},
};

pub const GET_QUOTE_IX_DISCRIMINATOR: u8 = 120;

#[derive(Copy, Clone, ZeroPod)]
#[repr(C)]
pub struct GetQuoteIxData {
   pub instruction_discriminator: u8,
   pub amount: u64,
   pub odds_scaled: u32,
   pub market_id: MarketId,
   pub side: u8,
   pub event_game_state: EventGameState,
   pub event_state_sequence: u16,
}

assert_wire_fields!(GetQuoteIxData;
   instruction_discriminator: 1,
   amount: 8,
   odds_scaled: 4,
   market_id: MARKET_ID_LEN,
   side: 1,
   event_game_state: 8,
   event_state_sequence: 2,
);

impl GetQuoteIxData {
   pub const WIRE_LEN: usize = match Self::SIZE {
      Some(n) => n,
      None => panic!("GetQuoteIxData must be fixed-size"),
   };

   /// Overwrite only `side` on an already-packed buffer (market-quotes proxy).
   #[inline(always)]
   pub fn set_side_on_wire(buf: &mut [u8; Self::WIRE_LEN], side: u8) {
      // SAFETY: fixed wire buffer.
      let quote_view = unsafe { Self::view_unchecked_mut(buf.as_mut_slice()) };
      let _ = quote_view.set_side(side);
   }

   #[inline(always)]
   pub fn write_wire(&self, out: &mut [u8]) -> Result<(), ProgramError> {
      if out.len() != Self::WIRE_LEN {
         return Err(ProgramError::InvalidInstructionData);
      }
      zeropod::write(self, out)?;
      Ok(())
   }

   pub fn decode(data: &[u8]) -> Result<Self, ProgramError> {
      if data.len() != Self::WIRE_LEN {
         return Err(ProgramError::InvalidInstructionData);
      }
      if data[0] != GET_QUOTE_IX_DISCRIMINATOR {
         return Err(ProgramError::InvalidInstructionData);
      }
      // SAFETY: length and discriminator checked.
      let quote_view = unsafe { Self::view_unchecked(data) };
      Ok(Self::own(quote_view))
   }
}
