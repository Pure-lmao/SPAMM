use pinocchio::error::ProgramError;
use zeropod::{Layout, ZeroPod};

use spamm_aggregator::state::{EventGameState, MarketId};

/// `fill_bet_quote` instruction payload (bytes after the MM router discriminator), matching
/// [`FillBetQuoteIxData`] minus `instruction_discriminator`.
#[derive(Copy, Clone, ZeroPod)]
#[repr(C)]
pub struct FillBetQuoteIxPayload {
   pub amount_to_fill: u64,
   pub odds_scaled: u32,
   pub market_id: MarketId,
   pub side: u8,
   pub event_game_state: EventGameState,
   pub event_state_sequence: u16,
   pub amount_to_send: u64,
}

pub const FILL_BET_QUOTE_IX_PAYLOAD_LEN: usize = match FillBetQuoteIxPayload::SIZE {
   Some(n) => n,
   None => panic!("FillBetQuoteIxPayload must be fixed-size"),
};

impl FillBetQuoteIxPayload {
   #[inline(always)]
   pub fn decode(data: &[u8]) -> Result<Self, ProgramError> {
      if data.len() != FILL_BET_QUOTE_IX_PAYLOAD_LEN {
         return Err(ProgramError::InvalidInstructionData);
      }
      // SAFETY: length matches fixed wire size.
      let fill_bet_quote_view = unsafe { Self::view_unchecked(data) };
      Ok(Self::own(fill_bet_quote_view))
   }
}
