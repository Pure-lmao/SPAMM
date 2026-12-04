use pinocchio::error::ProgramError;
use zeropod::{Layout, ZeroPod};

use spamm_aggregator::state::{EventGameState, MarketId};

/// `get_cashout_quote` payload (bytes after the MM router discriminator), matching
/// [`GetCashoutQuoteIxData`] minus `instruction_discriminator`.
#[derive(Copy, Clone, ZeroPod)]
#[repr(C)]
pub struct GetCashoutQuoteIxPayload {
   /// Stake slice being cashed out.
   pub amount: u64,
   /// Proportional payout removed from the ticket: the slice's face payout at the fill
   /// odds. Fair value = `payout × ODDS_SCALE / current_odds`.
   pub payout: u64,
   /// Floor on the payment; return 0 if it cannot be met.
   pub min_payout: u64,
   pub market_id: MarketId,
   pub side: u8,
   pub event_game_state: EventGameState,
   pub event_state_sequence: u16,
}

pub const GET_CASHOUT_QUOTE_IX_PAYLOAD_LEN: usize = match GetCashoutQuoteIxPayload::SIZE {
   Some(n) => n,
   None => panic!("GetCashoutQuoteIxPayload must be fixed-size"),
};

impl GetCashoutQuoteIxPayload {
   #[inline(always)]
   pub fn decode(data: &[u8]) -> Result<Self, ProgramError> {
      if data.len() != GET_CASHOUT_QUOTE_IX_PAYLOAD_LEN {
         return Err(ProgramError::InvalidInstructionData);
      }
      // SAFETY: length matches fixed wire size.
      let get_cashout_quote_view = unsafe { Self::view_unchecked(data) };
      Ok(Self::own(get_cashout_quote_view))
   }
}
