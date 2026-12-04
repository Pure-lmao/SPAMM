use pinocchio::error::ProgramError;
use zeropod::{Layout, ZeroPod};

use spamm_aggregator::state::{EventGameState, MarketId};

/// `fill_cashout_quote` payload (bytes after the MM router discriminator), matching
/// [`FillCashoutQuoteIxData`] minus `instruction_discriminator`.
#[derive(Copy, Clone, ZeroPod)]
#[repr(C)]
pub struct FillCashoutQuoteIxPayload {
   pub amount: u64,
   pub amount_to_send: u64,
   pub market_id: MarketId,
   pub side: u8,
   pub event_game_state: EventGameState,
   pub event_state_sequence: u16,
}

pub const FILL_CASHOUT_QUOTE_IX_PAYLOAD_LEN: usize = match FillCashoutQuoteIxPayload::SIZE {
   Some(n) => n,
   None => panic!("FillCashoutQuoteIxPayload must be fixed-size"),
};

impl FillCashoutQuoteIxPayload {
   #[inline(always)]
   pub fn decode(data: &[u8]) -> Result<Self, ProgramError> {
      if data.len() != FILL_CASHOUT_QUOTE_IX_PAYLOAD_LEN {
         return Err(ProgramError::InvalidInstructionData);
      }
      // SAFETY: length matches fixed wire size.
      let fill_cashout_quote_view = unsafe { Self::view_unchecked(data) };
      Ok(Self::own(fill_cashout_quote_view))
   }
}
