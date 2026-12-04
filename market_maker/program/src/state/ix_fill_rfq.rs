use pinocchio::error::ProgramError;
use zeropod::{Layout, ZeroPod};

/// CPI payload for `fill_bet_rfq` / `fill_parlay_rfq` (bytes after the router
/// discriminator), matching `FillRfqIxData` minus `instruction_discriminator`.
#[derive(Copy, Clone, ZeroPod)]
#[repr(C)]
pub struct FillRfqIxPayload {
   pub amount_to_send: u64,
}

pub const FILL_RFQ_IX_PAYLOAD_LEN: usize = match FillRfqIxPayload::SIZE {
   Some(n) => n,
   None => panic!("FillRfqIxPayload must be fixed-size"),
};

impl FillRfqIxPayload {
   #[inline(always)]
   pub fn decode(data: &[u8]) -> Result<Self, ProgramError> {
      if data.len() != FILL_RFQ_IX_PAYLOAD_LEN {
         return Err(ProgramError::InvalidInstructionData);
      }
      // SAFETY: length matches fixed wire size.
      let fill_rfq_view = unsafe { Self::view_unchecked(data) };
      Ok(Self::own(fill_rfq_view))
   }
}
