use pinocchio::{error::ProgramError, hint::unlikely};
use pinocchio_log::log;
use zeropod::{Layout, ZeroPod};

use crate::{
   assert_wire_fields,
   constants::MAX_RFQ_PARLAY_LEGS,
   errors::SpammError,
};

use crate::state::{
   ix_common::IX_ED25519_SIGNATURE_LEN,
   ix_fill_parlay_cashout::{CashoutSnapshot, CASHOUT_SNAPSHOT_LEN},
};

#[derive(Copy, Clone, ZeroPod)]
#[repr(C)]
pub struct FillRfqParlayCashoutIxHeader {
   pub orig_bet_id: u64,
   pub cashout_id: u64,
   pub amount: u64,
   pub min_payout: u64,
   pub max_payment: u64,
   pub offer_expiry: u32,
   pub maker_salt: u64,
   pub num_legs: u8,
}

assert_wire_fields!(FillRfqParlayCashoutIxHeader;
   orig_bet_id: 8,
   cashout_id: 8,
   amount: 8,
   min_payout: 8,
   max_payment: 8,
   offer_expiry: 4,
   maker_salt: 8,
   num_legs: 1,
);

pub const FILL_RFQ_PARLAY_CASHOUT_IX_HEADER_LEN: usize =
   match FillRfqParlayCashoutIxHeader::SIZE {
   Some(n) => n,
   None => panic!("FillRfqParlayCashoutIxHeader must be fixed-size"),
};

pub struct FillRfqParlayCashoutIxData {
   pub orig_bet_id: u64,
   pub cashout_id: u64,
   pub amount: u64,
   pub min_payout: u64,
   pub max_payment: u64,
   pub offer_expiry: u32,
   pub maker_salt: u64,
   pub num_legs: u8,
   pub snapshots: [CashoutSnapshot; MAX_RFQ_PARLAY_LEGS],
}

impl FillRfqParlayCashoutIxData {
   /// Never inlined: owns `[...; MAX_RFQ_PARLAY_LEGS]` snapshots plus decode temps.
   #[inline(never)]
   pub fn decode_with_signature(
      data: &[u8],
   ) -> Result<(Self, [u8; IX_ED25519_SIGNATURE_LEN]), ProgramError> {
      if data.len() < FILL_RFQ_PARLAY_CASHOUT_IX_HEADER_LEN + IX_ED25519_SIGNATURE_LEN {
         return Err(ProgramError::InvalidInstructionData);
      }
      // SAFETY: header length checked.
      let fill_rfq_parlay_cashout_view = unsafe {
         FillRfqParlayCashoutIxHeader::view_unchecked(&data[..FILL_RFQ_PARLAY_CASHOUT_IX_HEADER_LEN])
      };
      let header = FillRfqParlayCashoutIxHeader::own(fill_rfq_parlay_cashout_view);
      let n = header.num_legs as usize;
      if unlikely(n < 2 || n > MAX_RFQ_PARLAY_LEGS) {
         log!("fill_rfq_parlay_cashout: num_legs must be in 2..={}", MAX_RFQ_PARLAY_LEGS);
         return Err(SpammError::InvalidParlayLegCount.into());
      }
      let body_len = FILL_RFQ_PARLAY_CASHOUT_IX_HEADER_LEN + n * CASHOUT_SNAPSHOT_LEN;
      if data.len() != body_len + IX_ED25519_SIGNATURE_LEN {
         return Err(ProgramError::InvalidInstructionData);
      }
      let mut parsed = Self {
         orig_bet_id: header.orig_bet_id,
         cashout_id: header.cashout_id,
         amount: header.amount,
         min_payout: header.min_payout,
         max_payment: header.max_payment,
         offer_expiry: header.offer_expiry,
         maker_salt: header.maker_salt,
         num_legs: header.num_legs,
         snapshots: [CashoutSnapshot::zeroed(); MAX_RFQ_PARLAY_LEGS],
      };
      for i in 0..n {
         let off = FILL_RFQ_PARLAY_CASHOUT_IX_HEADER_LEN + i * CASHOUT_SNAPSHOT_LEN;
         parsed.snapshots[i] = CashoutSnapshot::decode_at(data, off)?;
      }
      let mut sig = [0u8; IX_ED25519_SIGNATURE_LEN];
      sig.copy_from_slice(&data[body_len..]);
      Ok((parsed, sig))
   }

   #[inline(always)]
   pub fn write_wire_with_signature(
      &self,
      signature: &[u8; IX_ED25519_SIGNATURE_LEN],
      out: &mut [u8],
   ) -> Result<(), ProgramError> {
      let n = self.num_legs as usize;
      let body_len = FILL_RFQ_PARLAY_CASHOUT_IX_HEADER_LEN + n * CASHOUT_SNAPSHOT_LEN;
      if out.len() != body_len + IX_ED25519_SIGNATURE_LEN {
         return Err(ProgramError::InvalidInstructionData);
      }
      let header = FillRfqParlayCashoutIxHeader {
         orig_bet_id: self.orig_bet_id,
         cashout_id: self.cashout_id,
         amount: self.amount,
         min_payout: self.min_payout,
         max_payment: self.max_payment,
         offer_expiry: self.offer_expiry,
         maker_salt: self.maker_salt,
         num_legs: self.num_legs,
      };
      zeropod::write(&header, &mut out[..FILL_RFQ_PARLAY_CASHOUT_IX_HEADER_LEN])?;
      for i in 0..n {
         let off = FILL_RFQ_PARLAY_CASHOUT_IX_HEADER_LEN + i * CASHOUT_SNAPSHOT_LEN;
         self.snapshots[i].write_at(out, off)?;
      }
      out[body_len..].copy_from_slice(signature);
      Ok(())
   }
}
