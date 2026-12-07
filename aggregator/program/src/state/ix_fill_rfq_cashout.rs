use pinocchio::error::ProgramError;
use zeropod::{Layout, ZeroPod};

use crate::assert_wire_fields;

use super::{
   ix_common::IX_ED25519_SIGNATURE_LEN,
   other::EventGameState,
};

#[derive(Copy, Clone, ZeroPod)]
#[repr(C)]
pub struct FillRfqCashoutIxData {
   pub orig_bet_id: u64,
   pub cashout_id: u64,
   pub amount: u64,
   pub min_payout: u64,
   pub max_payment: u64,
   pub offer_expiry: u32,
   pub maker_salt: u64,
   pub event_state_sequence: u16,
   pub event_game_state: EventGameState,
}

assert_wire_fields!(FillRfqCashoutIxData;
   orig_bet_id: 8,
   cashout_id: 8,
   amount: 8,
   min_payout: 8,
   max_payment: 8,
   offer_expiry: 4,
   maker_salt: 8,
   event_state_sequence: 2,
   event_game_state: 8,
);

pub const FILL_RFQ_CASHOUT_IX_BODY_LEN: usize = match FillRfqCashoutIxData::SIZE {
   Some(n) => n,
   None => panic!("FillRfqCashoutIxData must be fixed-size"),
};
pub const FILL_RFQ_CASHOUT_IX_DATA_LEN: usize = FILL_RFQ_CASHOUT_IX_BODY_LEN + IX_ED25519_SIGNATURE_LEN;

impl FillRfqCashoutIxData {
   #[inline(always)]
   pub fn decode_with_signature(data: &[u8]) -> Result<(Self, [u8; IX_ED25519_SIGNATURE_LEN]), ProgramError> {
      if data.len() != FILL_RFQ_CASHOUT_IX_DATA_LEN {
         return Err(ProgramError::InvalidInstructionData);
      }
      // SAFETY: body length checked.
      let fill_rfq_cashout_view = unsafe { Self::view_unchecked(&data[..FILL_RFQ_CASHOUT_IX_BODY_LEN]) };
      let parsed = Self::own(fill_rfq_cashout_view);
      let mut sig = [0u8; IX_ED25519_SIGNATURE_LEN];
      sig.copy_from_slice(&data[FILL_RFQ_CASHOUT_IX_BODY_LEN..]);
      Ok((parsed, sig))
   }

   #[inline(always)]
   pub fn write_wire_with_signature(
      &self,
      signature: &[u8; IX_ED25519_SIGNATURE_LEN],
      out: &mut [u8],
   ) -> Result<(), ProgramError> {
      if out.len() != FILL_RFQ_CASHOUT_IX_DATA_LEN {
         return Err(ProgramError::InvalidInstructionData);
      }
      zeropod::write(self, &mut out[..FILL_RFQ_CASHOUT_IX_BODY_LEN])?;
      out[FILL_RFQ_CASHOUT_IX_BODY_LEN..].copy_from_slice(signature);
      Ok(())
   }
}
