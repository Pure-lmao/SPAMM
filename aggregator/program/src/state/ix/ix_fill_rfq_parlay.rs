
use pinocchio::{error::ProgramError, hint::unlikely};
use pinocchio_log::log;
use zeropod::{Layout, ZeroPod};

#[cfg(not(target_os = "solana"))]
extern crate alloc;

use crate::{
   assert_wire_fields,
   constants::MAX_RFQ_PARLAY_LEGS,
   errors::SpammError,
   helpers::parlay_helpers::ensure_parlay_odds_product_matches_at,
};

use crate::state::{
   ix_common::{
      validate_amount_over_min, validate_odds_above_scale,
      validate_parlay_leg_quoted_at, IX_ED25519_SIGNATURE_LEN,
   },
   mm_parlay_quote::{
      decode_packed_leg, ParlayLegQuoted, PARLAY_LEG_QUOTED_LEN,
   },
};
#[cfg(not(target_os = "solana"))]
use crate::state::mm_parlay_quote::write_parlay_leg_quoted;

/// Fixed prefix; `num_legs` is last so trailing legs start immediately after the header.
#[derive(Copy, Clone, ZeroPod)]
#[repr(C)]
pub struct FillRfqParlayIxHeader {
   pub bet_id: u64,
   pub amount: u64,
   pub odds_scaled: u32,
   pub max_stake: u64,
   pub offer_expiry: u64,
   pub maker_salt: u64,
   pub is_negated: bool,
   pub num_legs: u8,
}

assert_wire_fields!(FillRfqParlayIxHeader;
   bet_id: 8,
   amount: 8,
   odds_scaled: 4,
   max_stake: 8,
   offer_expiry: 8,
   maker_salt: 8,
   is_negated: 1,
   num_legs: 1,
);

pub const FILL_RFQ_PARLAY_IX_HEADER_LEN: usize = match FillRfqParlayIxHeader::SIZE {
   Some(n) => n,
   None => panic!("FillRfqParlayIxHeader must be fixed-size"),
};

/// Header fields plus the packed live-leg bytes already in the instruction.
#[derive(Copy, Clone)]
pub struct FillRfqParlayView<'a> {
   pub bet_id: u64,
   pub amount: u64,
   pub max_stake: u64,
   pub odds_scaled: u32,
   pub offer_expiry: u64,
   pub maker_salt: u64,
   pub is_negated: bool,
   pub num_legs: u8,
   pub leg_bytes: &'a [u8],
}

impl<'a> FillRfqParlayView<'a> {
   #[inline(always)]
   pub fn leg(&self, index: usize) -> Result<ParlayLegQuoted, ProgramError> {
      decode_packed_leg(self.leg_bytes, index)
   }

   /// Checks the header, one leg at a time, and the odds product. Returns the trailing signature.
   #[inline(never)]
   pub fn decode(data: &'a [u8]) -> Result<(Self, [u8; IX_ED25519_SIGNATURE_LEN]), ProgramError> {
      if data.len() < FILL_RFQ_PARLAY_IX_HEADER_LEN + IX_ED25519_SIGNATURE_LEN {
         return Err(ProgramError::InvalidInstructionData);
      }
      let fill_rfq_parlay_view =
         FillRfqParlayIxHeader::view(&data[..FILL_RFQ_PARLAY_IX_HEADER_LEN])
            .map_err(|_| ProgramError::InvalidInstructionData)?;
      let header = FillRfqParlayIxHeader::own(fill_rfq_parlay_view);
      let num = header.num_legs as usize;
      const LABEL: &str = "fill_rfq_parlay";
      if unlikely(num < 2 || num > MAX_RFQ_PARLAY_LEGS) {
         log!("{}: num_legs must be in 2..={}", LABEL, MAX_RFQ_PARLAY_LEGS);
         return Err(SpammError::InvalidParlayLegCount.into());
      }
      let legs_len = num.checked_mul(PARLAY_LEG_QUOTED_LEN).ok_or(ProgramError::ArithmeticOverflow)?;
      let body_len = FILL_RFQ_PARLAY_IX_HEADER_LEN
         .checked_add(legs_len).ok_or(ProgramError::ArithmeticOverflow)?;
      let expected = body_len
         .checked_add(IX_ED25519_SIGNATURE_LEN).ok_or(ProgramError::ArithmeticOverflow)?;
      if data.len() != expected {
         return Err(ProgramError::InvalidInstructionData);
      }
      let parsed = Self {
         bet_id: header.bet_id,
         amount: header.amount,
         max_stake: header.max_stake,
         odds_scaled: header.odds_scaled,
         offer_expiry: header.offer_expiry,
         maker_salt: header.maker_salt,
         is_negated: header.is_negated,
         num_legs: header.num_legs,
         leg_bytes: &data[FILL_RFQ_PARLAY_IX_HEADER_LEN..body_len],
      };
      validate_amount_over_min(parsed.amount, 1, LABEL)?;
      if unlikely(parsed.amount > parsed.max_stake) {
         log!("{}: amount exceeds max_stake", LABEL);
         return Err(SpammError::StakeExceedsMaxStake.into());
      }
      validate_odds_above_scale(parsed.odds_scaled, LABEL)?;
      validate_parlay_leg_quoted_at(num, |i| parsed.leg(i), parsed.is_negated, LABEL)?;
      if !parsed.is_negated {
         ensure_parlay_odds_product_matches_at(num, |i| parsed.leg(i), parsed.odds_scaled)?;
      }
      let mut sig = [0u8; IX_ED25519_SIGNATURE_LEN];
      sig.copy_from_slice(&data[body_len..]);
      Ok((parsed, sig))
   }
}

/// Host builder for `fill_rfq_parlay` wire bytes. On-chain decode is [`FillRfqParlayView`].
pub struct FillRfqParlayIxData {
   pub bet_id: u64,
   pub amount: u64,
   pub max_stake: u64,
   pub odds_scaled: u32,
   pub offer_expiry: u64,
   pub maker_salt: u64,
   pub is_negated: bool,
   pub num_legs: u8,
   /// Capacity buffer; only `0..num_legs` are written on the wire.
   #[cfg(not(target_os = "solana"))]
   pub legs: alloc::boxed::Box<[ParlayLegQuoted; MAX_RFQ_PARLAY_LEGS]>,
}

impl FillRfqParlayIxData {
   pub fn body_len(num_legs: usize) -> usize {
      FILL_RFQ_PARLAY_IX_HEADER_LEN + num_legs * PARLAY_LEG_QUOTED_LEN
   }

   #[inline(always)]
   pub fn wire_len(num_legs: usize) -> usize {
      Self::body_len(num_legs) + IX_ED25519_SIGNATURE_LEN
   }

   #[cfg(not(target_os = "solana"))]
   #[inline(always)]
   pub fn live_legs(&self) -> &[ParlayLegQuoted] {
      &self.legs[..self.num_legs as usize]
   }

   #[cfg(not(target_os = "solana"))]
   #[inline(always)]
   pub fn write_wire_with_signature(
      &self,
      signature: &[u8; IX_ED25519_SIGNATURE_LEN],
      out: &mut [u8],
   ) -> Result<(), ProgramError> {
      let n = self.num_legs as usize;
      let expected = Self::wire_len(n);
      if out.len() != expected {
         return Err(ProgramError::InvalidInstructionData);
      }
      let header = FillRfqParlayIxHeader {
         bet_id: self.bet_id,
         amount: self.amount,
         odds_scaled: self.odds_scaled,
         max_stake: self.max_stake,
         offer_expiry: self.offer_expiry,
         maker_salt: self.maker_salt,
         is_negated: self.is_negated,
         num_legs: self.num_legs,
      };
      zeropod::write(&header, &mut out[..FILL_RFQ_PARLAY_IX_HEADER_LEN])?;
      write_parlay_leg_quoted(&mut out[FILL_RFQ_PARLAY_IX_HEADER_LEN..Self::body_len(n)], self.live_legs())?;
      out[Self::body_len(n)..].copy_from_slice(signature);
      Ok(())
   }
}
