use pinocchio::error::ProgramError;
use zeropod::{Layout, ZeroPod};

/// `fill_cashout_parlay_quote` payload (bytes after the MM router discriminator), matching
/// [`FillCashoutParlayQuoteIxData`] minus `instruction_discriminator`.
#[derive(Copy, Clone, ZeroPod)]
#[repr(C)]
pub struct FillCashoutParlayQuoteIxPayload {
   pub amount: u64,
   pub amount_to_send: u64,
}

pub const FILL_CASHOUT_PARLAY_QUOTE_IX_PAYLOAD_LEN: usize =
   match FillCashoutParlayQuoteIxPayload::SIZE {
      Some(n) => n,
      None => panic!("FillCashoutParlayQuoteIxPayload must be fixed-size"),
   };

impl FillCashoutParlayQuoteIxPayload {
   #[inline(always)]
   pub fn decode(data: &[u8]) -> Result<Self, ProgramError> {
      if data.len() != FILL_CASHOUT_PARLAY_QUOTE_IX_PAYLOAD_LEN {
         return Err(ProgramError::InvalidInstructionData);
      }
      // SAFETY: length matches fixed wire size.
      let fill_cashout_parlay_quote_view = unsafe { Self::view_unchecked(data) };
      Ok(Self::own(fill_cashout_parlay_quote_view))
   }
}
