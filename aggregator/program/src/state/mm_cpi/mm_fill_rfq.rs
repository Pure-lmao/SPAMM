//! MM CPI payload for `fill_bet_rfq` / `fill_parlay_rfq` (aggregator → market maker).

use pinocchio::error::ProgramError;
use zeropod::{Layout, ZeroPod};

use crate::assert_wire_fields;

/// Single-bet RFQ collateral CPI (`fill_bet_rfq`).
pub const FILL_BET_RFQ_IX_DISCRIMINATOR: u8 = 130;
/// Parlay RFQ collateral CPI (`fill_parlay_rfq`).
pub const FILL_PARLAY_RFQ_IX_DISCRIMINATOR: u8 = 131;
/// Late-rollback liability shortfall pull CPI (`pull_liability_shortfall`).
pub const PULL_LIABILITY_SHORTFALL_IX_DISCRIMINATOR: u8 = 132;
/// Cashout RFQ payment CPI (`fill_cashout_rfq`).
pub const FILL_CASHOUT_RFQ_IX_DISCRIMINATOR: u8 = 144;
/// Parlay cashout RFQ payment CPI (`fill_cashout_parlay_rfq`).
pub const FILL_CASHOUT_PARLAY_RFQ_IX_DISCRIMINATOR: u8 = 145;

#[derive(Copy, Clone, ZeroPod)]
#[repr(C)]
pub struct FillRfqIxData {
   pub instruction_discriminator: u8,
   pub amount_to_send: u64,
}

assert_wire_fields!(FillRfqIxData;
   instruction_discriminator: 1,
   amount_to_send: 8,
);

impl FillRfqIxData {
   pub const WIRE_LEN: usize = match Self::SIZE {
      Some(n) => n,
      None => panic!("FillRfqIxData must be fixed-size"),
   };

   #[inline(always)]
   pub fn decode(data: &[u8]) -> Result<Self, ProgramError> {
      if data.len() != Self::WIRE_LEN {
         return Err(ProgramError::InvalidInstructionData);
      }
      if data[0] != FILL_BET_RFQ_IX_DISCRIMINATOR
         && data[0] != FILL_PARLAY_RFQ_IX_DISCRIMINATOR
         && data[0] != PULL_LIABILITY_SHORTFALL_IX_DISCRIMINATOR
         && data[0] != FILL_CASHOUT_RFQ_IX_DISCRIMINATOR
         && data[0] != FILL_CASHOUT_PARLAY_RFQ_IX_DISCRIMINATOR
      {
         return Err(ProgramError::InvalidInstructionData);
      }
      // SAFETY: length and discriminator checked.
      let fill_rfq_view = unsafe { Self::view_unchecked(data) };
      Ok(Self::own(fill_rfq_view))
   }

   #[inline(always)]
   pub fn write_wire(&self, out: &mut [u8]) -> Result<(), ProgramError> {
      if out.len() != Self::WIRE_LEN {
         return Err(ProgramError::InvalidInstructionData);
      }
      zeropod::write(self, out)?;
      Ok(())
   }
}
