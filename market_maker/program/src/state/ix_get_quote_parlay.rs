use pinocchio::error::ProgramError;
use zeropod::{Layout, ZeroPod};

/// Header of `get_quote_parlay` payload (bytes after the MM router discriminator).
#[derive(Copy, Clone, ZeroPod)]
#[repr(C)]
struct GetQuoteParlayIxHeaderPayload {
   amount: u64,
   odds_scaled: u32,
   is_negated: bool,
   num_legs: u8,
}

/// Decoded header fields of the `get_quote_parlay` payload.
///
/// Trailing legs are decoded per-slot by the caller (streamed straight into the
/// quoted-leg buffer) to keep the BPF stack frame small — there is deliberately
/// no owned `[ParlayLegSel; MAX_PARLAY_LEGS]` staging buffer.
#[derive(Copy, Clone)]
pub struct GetQuoteParlayIxHeader {
   pub amount: u64,
   pub odds_scaled: u32,
   pub is_negated: bool,
   pub num_legs: u8,
}

/// Header size of payload (without disc): amount + odds + is_negated + num_legs.
pub const GET_QUOTE_PARLAY_IX_PAYLOAD_HEADER_LEN: usize =
   match GetQuoteParlayIxHeaderPayload::SIZE {
      Some(n) => n,
      None => panic!("GetQuoteParlayIxHeaderPayload must be fixed-size"),
   };

impl GetQuoteParlayIxHeader {
   #[inline(always)]
   pub fn decode(data: &[u8]) -> Result<Self, ProgramError> {
      if data.len() < GET_QUOTE_PARLAY_IX_PAYLOAD_HEADER_LEN {
         return Err(ProgramError::InvalidInstructionData);
      }
      let get_quote_parlay_view =
         GetQuoteParlayIxHeaderPayload::view(&data[..GET_QUOTE_PARLAY_IX_PAYLOAD_HEADER_LEN])
            .map_err(|_| ProgramError::InvalidInstructionData)?;
      let header = GetQuoteParlayIxHeaderPayload::own(get_quote_parlay_view);
      Ok(Self {
         amount: header.amount,
         odds_scaled: header.odds_scaled,
         is_negated: header.is_negated,
         num_legs: header.num_legs,
      })
   }
}
