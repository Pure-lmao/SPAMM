use pinocchio::error::ProgramError;
use zeropod::{Layout, ZeroPod};

use crate::{
   assert_wire_fields,
   state::{EventGameState, MarketId, MARKET_ID_LEN},
};

pub const FILL_BET_QUOTE_IX_DISCRIMINATOR: u8 = 121;

#[derive(Copy, Clone, ZeroPod)]
#[repr(C)]
pub struct FillBetQuoteIxData {
   pub instruction_discriminator: u8,
   pub amount_to_fill: u64,
   pub odds_scaled: u32,
   pub market_id: MarketId,
   pub side: u8,
   pub event_game_state: EventGameState,
   pub event_state_sequence: u16,
   pub amount_to_send: u64,
}

assert_wire_fields!(FillBetQuoteIxData;
   instruction_discriminator: 1,
   amount_to_fill: 8,
   odds_scaled: 4,
   market_id: MARKET_ID_LEN,
   side: 1,
   event_game_state: 8,
   event_state_sequence: 2,
   amount_to_send: 8,
);

impl FillBetQuoteIxData {
   pub const WIRE_LEN: usize = match Self::SIZE {
      Some(n) => n,
      None => panic!("FillBetQuoteIxData must be fixed-size"),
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
      if data[0] != FILL_BET_QUOTE_IX_DISCRIMINATOR {
         return Err(ProgramError::InvalidInstructionData);
      }
      // SAFETY: length and discriminator checked.
      let fill_bet_quote_view = unsafe { Self::view_unchecked(data) };
      Ok(Self::own(fill_bet_quote_view))
   }
}
