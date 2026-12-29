//! Shared domain checks for full `IxData::decode` (not used by field-peek helpers).

use pinocchio::{error::ProgramError, hint::unlikely};
use pinocchio_log::log;

use crate::{
   constants::{MAX_RFQ_PARLAY_LEGS, ODDS_SCALE},
   errors::SpammError,
};

use crate::state::{
   MarketId,
   ids::{EventId, num_sides_for_mkt},
   mm_parlay_quote::{ParlayLegQuoted, ParlayLegSel},
};

#[inline(always)]
fn fast_market_id_hash(mid: &MarketId) -> u64 {
   let b = mid.as_bytes();
   let mut h: u64 = 0xcbf29ce484222325;
   let mut i = 0usize;
   while i + 8 <= b.len() {
      let w = u64::from_le_bytes([
         b[i], b[i + 1], b[i + 2], b[i + 3], b[i + 4], b[i + 5], b[i + 6], b[i + 7],
      ]);
      h ^= w;
      h = h.wrapping_mul(0x100000001b3);
      i += 8;
   }
   while i < b.len() {
      h ^= b[i] as u64;
      h = h.wrapping_mul(0x100000001b3);
      i += 1;
   }
   h
}

pub const IX_ED25519_SIGNATURE_LEN: usize = 64;
pub const FREEBET_ID_PREFIX_LEN: usize = 4;

#[inline(always)]
pub fn split_freebet_id_prefix(data: &[u8]) -> Result<(u32, &[u8]), ProgramError> {
   split_promo_id_prefix(data, SpammError::InvalidFreebet)
}

/// `u32` promo id, then the rest of the instruction. `id == 0` is `empty`.
#[inline(always)]
pub fn split_promo_id_prefix(data: &[u8], empty: SpammError) -> Result<(u32, &[u8]), ProgramError> {
   if unlikely(data.len() < FREEBET_ID_PREFIX_LEN) {
      return Err(ProgramError::InvalidInstructionData);
   }
   let id = u32::from_le_bytes(data[0..4].try_into().unwrap());
   if unlikely(id == 0) {
      return Err(empty.into());
   }
   Ok((id, &data[FREEBET_ID_PREFIX_LEN..]))
}

#[inline(always)]
pub fn validate_side_for_mkt(side: u8, mkt: u16, label: &str) -> Result<(), ProgramError> {
   let Some(num_sides) = num_sides_for_mkt(mkt) else {
      log!("{}: invalid mkt {}", label, mkt);
      return Err(ProgramError::InvalidInstructionData);
   };
   if unlikely(side >= num_sides) {
      log!("{}: side {} out of range for mkt {} (num_sides={})", label, side, mkt, num_sides);
      return Err(ProgramError::InvalidInstructionData);
   }
   Ok(())
}

#[inline(always)]
pub fn validate_event_state_sequence(
   event_state_sequence: u16,
   label: &str,
) -> Result<(), ProgramError> {
   if unlikely(event_state_sequence == 0) {
      log!("{}: event_state_sequence must be greater than 0", label);
      return Err(ProgramError::InvalidInstructionData);
   }
   Ok(())
}

#[inline(always)]
pub fn validate_amount_over_min(amount: u64, min: u64, label: &str) -> Result<(), ProgramError> {
   if unlikely(amount < min) {
      log!("{}: amount below mint minimum", label);
      return Err(ProgramError::InvalidInstructionData);
   }
   Ok(())
}

#[inline(always)]
pub fn validate_odds_above_scale(odds_scaled: u32, label: &str) -> Result<(), ProgramError> {
   if unlikely(odds_scaled <= ODDS_SCALE as u32) {
      log!("{}: odds_scaled must be greater than ODDS_SCALE (1.0)", label);
      return Err(ProgramError::InvalidInstructionData);
   }
   Ok(())
}

#[inline(never)]
pub fn validate_parlay_leg_sels_at<F>(num: usize, mut leg_at: F, label: &str) -> Result<(), ProgramError>
where
   F: FnMut(usize) -> Result<ParlayLegSel, ProgramError>,
{
   let mut hashes = [0u64; MAX_RFQ_PARLAY_LEGS];
   for i in 0..num {
      let leg = leg_at(i)?;
      validate_event_state_sequence(leg.event_state_sequence, label)?;
      validate_side_for_mkt(leg.side, leg.market_id.mkt, label)?;
      let h = fast_market_id_hash(&leg.market_id);
      for prev in 0..i {
         if unlikely(hashes[prev] == h) && leg_at(prev)?.market_id.eq(&leg.market_id) {
            log!("validate_unique_parlay_market_ids: duplicate market_id at legs {} and {}", prev, i);
            return Err(SpammError::ParlayEventRuleViolation.into());
         }
      }
      hashes[i] = h;
   }
   Ok(())
}

#[inline(always)]
pub fn validate_parlay_leg_sels(num: usize, legs: &[ParlayLegSel], label: &str) -> Result<(), ProgramError> {
   validate_parlay_leg_sels_at(
      num,
      |i| legs.get(i).copied().ok_or(ProgramError::InvalidInstructionData),
      label,
   )
}

#[inline(never)]
pub fn validate_parlay_leg_quoted_at<F>(
   num: usize,
   mut leg_at: F,
   is_negated: bool,
   label: &str,
) -> Result<(), ProgramError>
where
   F: FnMut(usize) -> Result<ParlayLegQuoted, ProgramError>,
{
   let mut hashes = [0u64; MAX_RFQ_PARLAY_LEGS];
   let mut groups: [Option<(EventId, bool)>; MAX_RFQ_PARLAY_LEGS] = [None; MAX_RFQ_PARLAY_LEGS];
   let mut group_count = 0usize;

   for i in 0..num {
      let leg = leg_at(i)?;
      validate_event_state_sequence(leg.event_state_sequence, label)?;
      validate_side_for_mkt(leg.side, leg.market_id.mkt, label)?;
      if is_negated {
         if unlikely(leg.odds_scaled != 0) {
            log!("{}: negated parlay legs must have odds_scaled == 0", label);
            return Err(ProgramError::InvalidInstructionData);
         }
      } else {
         if unlikely(leg.odds_scaled > 0 && leg.odds_scaled < ODDS_SCALE as u32) {
            log!("{}: non-zero parlay leg odds must be >= ODDS_SCALE", label);
            return Err(ProgramError::InvalidInstructionData);
         }
         let eid = leg.market_id.event_id;
         let positive = leg.odds_scaled > 0;
         let mut found = false;
         for g in groups.iter_mut().take(group_count) {
            if let Some((ref ge, ref mut has_pos)) = g {
               if ge.eq(&eid) {
                  *has_pos |= positive;
                  found = true;
                  break;
               }
            }
         }
         if !found {
            groups[group_count] = Some((eid, positive));
            group_count += 1;
         }
      }
      let h = fast_market_id_hash(&leg.market_id);
      for prev in 0..i {
         if unlikely(hashes[prev] == h) && leg_at(prev)?.market_id.eq(&leg.market_id) {
            log!("validate_unique_parlay_market_ids: duplicate market_id at legs {} and {}", prev, i);
            return Err(SpammError::ParlayEventRuleViolation.into());
         }
      }
      hashes[i] = h;
   }
   if !is_negated {
      for g in groups.iter().take(group_count) {
         if let Some((_, has_positive)) = g {
            if unlikely(!*has_positive) {
               log!("validate_parlay_same_event_odds: each event group needs at least one positive-odds leg");
               return Err(SpammError::ParlayEventRuleViolation.into());
            }
         }
      }
   }
   Ok(())
}

#[inline(always)]
pub fn validate_parlay_leg_quoted(
   num: usize,
   legs: &[ParlayLegQuoted],
   is_negated: bool,
   label: &str,
) -> Result<(), ProgramError> {
   validate_parlay_leg_quoted_at(
      num,
      |i| legs.get(i).copied().ok_or(ProgramError::InvalidInstructionData),
      is_negated,
      label,
   )
}
