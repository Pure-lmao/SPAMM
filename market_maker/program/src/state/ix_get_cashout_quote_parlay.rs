use pinocchio::error::ProgramError;
use zeropod::{Layout, ZeroPod};

/// `get_cashout_quote_parlay` header payload (bytes after the MM router discriminator), matching
/// aggregator `GetCashoutQuoteParlayIxHeader` minus `instruction_discriminator`.
#[derive(Copy, Clone, ZeroPod)]
#[repr(C)]
pub struct GetCashoutQuoteParlayIxHeaderPayload {
   /// Stake slice being cashed out.
   pub amount: u64,
   /// Proportional payout removed from the ticket: the slice's face payout at the fill
   /// odds. Fair value = `payout × ODDS_SCALE / current_combined_odds`.
   pub payout: u64,
   /// Floor on the payment; return 0 if it cannot be met.
   pub min_payout: u64,
   pub is_negated: bool,
   pub num_legs: u8,
}

pub const GET_CASHOUT_QUOTE_PARLAY_IX_PAYLOAD_HEADER_LEN: usize =
   match GetCashoutQuoteParlayIxHeaderPayload::SIZE {
      Some(n) => n,
      None => panic!("GetCashoutQuoteParlayIxHeaderPayload must be fixed-size"),
   };

impl GetCashoutQuoteParlayIxHeaderPayload {
   #[inline(always)]
   pub fn decode(data: &[u8]) -> Result<Self, ProgramError> {
      if data.len() != GET_CASHOUT_QUOTE_PARLAY_IX_PAYLOAD_HEADER_LEN {
         return Err(ProgramError::InvalidInstructionData);
      }
      let get_cashout_quote_parlay_view =
         Self::view(data).map_err(|_| ProgramError::InvalidInstructionData)?;
      Ok(Self::own(get_cashout_quote_parlay_view))
   }
}
