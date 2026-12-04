use pinocchio::error::ProgramError;
use pinocchio_log::log;
use zeropod::{Layout, ZeroPod};

use spamm_aggregator::state::{EventGameState, MarketId};

/// Get-quote instruction payload (bytes after the router discriminator in `lib.rs`), matching
/// `GetQuoteIxData` minus `instruction_discriminator`
#[derive(Copy, Clone, ZeroPod)]
#[repr(C)]
pub struct GetQuoteIxPayload {
   pub amount: u64,
   pub odds_scaled: u32,
   pub market_id: MarketId,
   pub side: u8,
   pub event_game_state: EventGameState,
   pub event_state_sequence: u16,
}

pub const GET_QUOTE_IX_PAYLOAD_LEN: usize = match GetQuoteIxPayload::SIZE {
   Some(n) => n,
   None => panic!("GetQuoteIxPayload must be fixed-size"),
};

impl GetQuoteIxPayload {
   #[inline(always)]
   pub fn decode(data: &[u8]) -> Result<Self, ProgramError> {
      if data.len() != GET_QUOTE_IX_PAYLOAD_LEN {
         log!(
            "get_quote: ix payload len mismatch got {} want {}",
            data.len(),
            GET_QUOTE_IX_PAYLOAD_LEN
         );
         return Err(ProgramError::InvalidInstructionData);
      }
      // SAFETY: length matches fixed wire size.
      let get_quote_view = unsafe { Self::view_unchecked(data) };
      Ok(Self::own(get_quote_view))
   }
}
