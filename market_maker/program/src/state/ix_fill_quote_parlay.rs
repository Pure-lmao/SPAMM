use pinocchio::error::ProgramError;
use zeropod::{Layout, ZeroPod};

/// `fill_parlay_quote` instruction payload (bytes after the MM router discriminator), matching
/// [`FillParlayQuoteIxData`] minus `instruction_discriminator`.
#[derive(Copy, Clone, ZeroPod)]
#[repr(C)]
pub struct FillParlayQuoteIxPayload {
   pub amount_to_fill: u64,
   pub odds_scaled: u32,
   pub amount_to_send: u64,
}

pub const FILL_QUOTE_PARLAY_IX_PAYLOAD_LEN: usize = match FillParlayQuoteIxPayload::SIZE {
   Some(n) => n,
   None => panic!("FillParlayQuoteIxPayload must be fixed-size"),
};

impl FillParlayQuoteIxPayload {
   #[inline(always)]
   pub fn decode(data: &[u8]) -> Result<Self, ProgramError> {
      if data.len() != FILL_QUOTE_PARLAY_IX_PAYLOAD_LEN {
         return Err(ProgramError::InvalidInstructionData);
      }
      // SAFETY: length matches fixed wire size.
      let fill_parlay_quote_view = unsafe { Self::view_unchecked(data) };
      Ok(Self::own(fill_parlay_quote_view))
   }
}
