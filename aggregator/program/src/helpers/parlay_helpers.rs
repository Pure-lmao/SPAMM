//! Shared parlay odds layout, ticket folding, and modified-win settlement math.

use pinocchio::{AccountView, Address, error::ProgramError, hint::unlikely};
use pinocchio_log::log;
use zeropod::ZeroPod;

use crate::{
   constants::{MAX_RFQ_PARLAY_LEGS, ODDS_SCALE},
   errors::SpammError,
   helpers::verify_netting_pda_for_address,
   state::{
      GridLegSpec, MarketId,
      account_bet::BetResult,
      account_cashout_parlay::CashoutParlayAccountData,
      account_netting::apply_settle_sgp_netting,
      account_parlay_bet::{ParlayBetAccountData, ParlayLegSettleView},
      account_portfolio::compute_parlay_ticket_type_hash_with,
      ids::{EventId, INVALID_SPORT},
      mm_parlay_quote::{ParlayLegQuoted, ParlayLegSel, ParlayLegWire},
      parlay_leg_rollback_deadline,
   },
};

/// Market id on any packed parlay-leg layout.
pub trait HasParlayMarketId {
   fn market_id(&self) -> &MarketId;
}

impl HasParlayMarketId for ParlayLegSel {
   #[inline(always)]
   fn market_id(&self) -> &MarketId {
      &self.market_id
   }
}

impl HasParlayMarketId for ParlayLegQuoted {
   #[inline(always)]
   fn market_id(&self) -> &MarketId {
      &self.market_id
   }
}

impl HasParlayMarketId for ParlayLegWire {
   #[inline(always)]
   fn market_id(&self) -> &MarketId {
      &self.market_id
   }
}

/// Per-leg odds + market (quoted / stored legs).
pub trait ParlayLegOddsView: HasParlayMarketId {
   fn odds_scaled(&self) -> u32;
}

impl ParlayLegOddsView for ParlayLegQuoted {
   #[inline(always)]
   fn odds_scaled(&self) -> u32 {
      self.odds_scaled
   }
}

impl ParlayLegOddsView for ParlayLegWire {
   #[inline(always)]
   fn odds_scaled(&self) -> u32 {
      self.odds_scaled
   }
}

/// Read `(market_id, side, odds_scaled, event_state_sequence)` from leg `i` of a validated
/// `Parlay` or `CashoutParlay`.
///
/// # Safety
/// Caller must have validated `acc_data` layout and `i < num_legs`.
#[inline(always)]
pub unsafe fn read_parlay_leg_tuple(
   acc_data: &[u8],
   is_cashout: bool,
   i: usize,
) -> (MarketId, u8, u32, u16) {
   if is_cashout {
      let leg = unsafe { CashoutParlayAccountData::leg_view_unchecked(acc_data, i) };
      (
         MarketId::own(leg.market_id()),
         leg.side(),
         leg.odds_scaled(),
         leg.orig_event_state_sequence(),
      )
   } else {
      let leg = unsafe { ParlayBetAccountData::leg_view_unchecked(acc_data, i) };
      (
         MarketId::own(leg.market_id()),
         leg.side(),
         leg.odds_scaled(),
         leg.event_state_sequence(),
      )
   }
}

/// Read `(market_id, side, event_state_sequence, result)` from leg `i` of a validated
/// `Parlay` or `CashoutParlay`.
///
/// # Safety
/// Caller must have validated `acc_data` layout and `i < num_legs`.
#[inline(always)]
pub unsafe fn read_parlay_leg_settle_meta(
   acc_data: &[u8],
   is_cashout: bool,
   i: usize,
) -> (MarketId, u8, u16, BetResult) {
   if is_cashout {
      let leg = unsafe { CashoutParlayAccountData::leg_view_unchecked(acc_data, i) };
      (
         MarketId::own(leg.market_id()),
         leg.side(),
         leg.orig_event_state_sequence(),
         BetResult::own(leg.result()),
      )
   } else {
      let leg = unsafe { ParlayBetAccountData::leg_view_unchecked(acc_data, i) };
      (
         MarketId::own(leg.market_id()),
         leg.side(),
         leg.event_state_sequence(),
         BetResult::own(leg.result()),
      )
   }
}

/// Compute Mode 1 `ticket_type_hash` directly from a validated `Parlay` or `CashoutParlay` buffer.
///
/// # Safety
/// Caller must have validated `acc_data` layout and `num_legs`.
#[inline(always)]
pub unsafe fn compute_parlay_tth_from_account(
   acc_data: &[u8],
   is_cashout: bool,
   num_legs: usize,
   is_negated: bool,
   rollback_deadline: u64,
   late_rolled_back_mask: u64,
) -> Result<[u8; 32], ProgramError> {
   compute_parlay_ticket_type_hash_with(num_legs, is_negated, |i| {
      let (mid, side, odds, seq) = unsafe { read_parlay_leg_tuple(acc_data, is_cashout, i) };
      let leg_deadline = parlay_leg_rollback_deadline(
         seq,
         rollback_deadline,
         late_rolled_back_mask,
         i,
      );
      Ok((mid, side, leg_deadline, odds))
   })
}

/// Unwind a Mode 0 SGP netted `Parlay` or `CashoutParlay` on settle or self-fill cashout.
#[inline(never)]
pub fn unwind_parlay_mode0_sgp(
   bet_account: &AccountView,
   is_cashout: bool,
   num_legs: usize,
   amount: u64,
   mm_address: &Address,
   mm_netting_pda: &mut AccountView,
   netted_grid_profit: u64,
) -> Result<u64, ProgramError> {
   let empty_leg = GridLegSpec {
      sport: 0,
      period: 0,
      player: 0,
      mkt: 0,
      side: 0,
      is_pregame: true,
      odds_scaled: 0,
   };
   let mut legs = [empty_leg; MAX_RFQ_PARLAY_LEGS];
   let mut all_pregame = true;
   let (event_wire, period, operator, mint) = {
      let raw = bet_account.try_borrow()?;
      let acc_data = raw.as_ref();
      let mut first_mid = None;
      for i in 0..num_legs {
         // SAFETY: layout validated by caller.
         let (mid, side, odds, seq) = unsafe { read_parlay_leg_tuple(acc_data, is_cashout, i) };
         if i == 0 {
            first_mid = Some(mid);
         }
         let is_pregame = seq < 2;
         if !is_pregame {
            all_pregame = false;
         }
         legs[i] = GridLegSpec {
            sport: mid.event_id.sport,
            period: mid.period,
            player: mid.player,
            mkt: mid.mkt,
            side,
            is_pregame,
            odds_scaled: odds,
         };
      }
      let first = first_mid.ok_or(ProgramError::InvalidAccountData)?;
      (
         first.event_id.as_wire_bytes(),
         first.period,
         first.operator,
         first.mint,
      )
   };

   let cancel_payout = if all_pregame { amount } else { 0 };
   if netted_grid_profit == 0 && cancel_payout == 0 {
      return Ok(0);
   }

   if unlikely(!verify_netting_pda_for_address(
      mm_netting_pda,
      mm_address,
      &event_wire,
      period,
      &operator,
      &mint,
   )) {
      log!("unwind_parlay_mode0_sgp: invalid Mode 0 SGP netting pda");
      return Err(ProgramError::InvalidAccountData);
   }

   apply_settle_sgp_netting(
      mm_netting_pda,
      period,
      &legs[..num_legs],
      netted_grid_profit,
      cancel_payout,
   )
}

/// Fold ticket result from per-leg result bytes already on the account.
#[inline(always)]
pub fn fold_parlay_ticket_result_from_account(
   data: &[u8],
   num_legs: usize,
   is_negated: bool,
) -> Result<BetResult, ProgramError> {
   let mut fold = ParlayFoldState::default();
   for i in 0..num_legs {
      fold.observe(ParlayBetAccountData::read_leg_result(data, i)?)?;
   }
   Ok(fold.finish(is_negated))
}

/// Fold ticket result from per-leg result bytes on a cashout-parlay account.
#[inline(always)]
pub fn fold_cashout_parlay_ticket_result_from_account(
   data: &[u8],
   num_legs: usize,
   is_negated: bool,
) -> Result<BetResult, ProgramError> {
   let mut fold = ParlayFoldState::default();
   for i in 0..num_legs {
      fold.observe(CashoutParlayAccountData::read_leg_result(data, i)?)?;
   }
   Ok(fold.finish(is_negated))
}

/// True if any live parlay leg is `RolledBack` (ticket fold may still be `Pending`).
#[inline(always)]
pub fn any_parlay_leg_rolled_back(
   data: &[u8],
   num_legs: usize,
) -> Result<bool, ProgramError> {
   for i in 0..num_legs {
      if ParlayBetAccountData::read_leg_result(data, i)? == BetResult::RolledBack {
         return Ok(true);
      }
   }
   Ok(false)
}

/// True if any cashout-parlay leg is `RolledBack`.
#[inline(always)]
pub fn any_cashout_parlay_leg_rolled_back(
   data: &[u8],
   num_legs: usize,
) -> Result<bool, ProgramError> {
   for i in 0..num_legs {
      if CashoutParlayAccountData::read_leg_result(data, i)? == BetResult::RolledBack {
         return Ok(true);
      }
   }
   Ok(false)
}

/// Fold accumulator. `all_*` flags start `true` (neutral identity) so an
/// all-`Won` / all-void / all-`RolledBack` fold can ever be detected; each
/// `observe` clears the flags the observed result invalidates.
struct ParlayFoldState {
   any_lost: bool,
   any_modified: bool,
   any_rolled_back: bool,
   any_pending: bool,
   all_won: bool,
   all_void: bool,
   all_rolled_back: bool,
}

impl Default for ParlayFoldState {
   fn default() -> Self {
      Self {
         any_lost: false,
         any_modified: false,
         any_rolled_back: false,
         any_pending: false,
         all_won: true,
         all_void: true,
         all_rolled_back: true,
      }
   }
}

impl ParlayFoldState {
   fn observe(&mut self, result: BetResult) -> Result<(), ProgramError> {
      match result {
         BetResult::Pending => {
            self.any_pending = true;
            self.all_won = false;
            self.all_void = false;
            self.all_rolled_back = false;
         }
         BetResult::Lost => {
            self.any_lost = true;
            self.all_won = false;
            self.all_void = false;
            self.all_rolled_back = false;
         }
         BetResult::Won => {
            self.all_void = false;
            self.all_rolled_back = false;
         }
         BetResult::HalfWon | BetResult::HalfLost => {
            self.any_modified = true;
            self.all_won = false;
            self.all_void = false;
            self.all_rolled_back = false;
         }
         BetResult::Push | BetResult::Cancelled => {
            self.any_modified = true;
            self.all_won = false;
            self.all_rolled_back = false;
         }
         BetResult::RolledBack => {
            self.any_modified = true;
            self.any_rolled_back = true;
            self.all_won = false;
         }
         BetResult::ModifiedWin | BetResult::CashedOut => {
            log!("ParlayFoldState::observe: invalid leg result (ModifiedWin or CashedOut)");
            return Err(ProgramError::InvalidAccountData);
         }
      }
      Ok(())
   }

   fn finish(self, is_negated: bool) -> BetResult {
      if is_negated {
         // Precedence 2: any void/push/cancel/half/rollback voids the whole ticket to stake.
         if self.any_modified {
            if self.any_rolled_back {
               return BetResult::RolledBack;
            }
            return BetResult::Cancelled;
         }
         if self.any_pending {
            return BetResult::Pending;
         }
         if self.any_lost {
            return BetResult::Won;
         }
         if self.all_won {
            return BetResult::Lost;
         }
         return BetResult::Pending;
      }
      if self.any_lost {
         return BetResult::Lost;
      }
      if self.all_void {
         if self.all_rolled_back {
            return BetResult::RolledBack;
         }
         return BetResult::Cancelled;
      }
      if self.all_won {
         return BetResult::Won;
      }
      if self.any_pending {
         return BetResult::Pending;
      }
      if self.any_modified {
         return BetResult::ModifiedWin;
      }
      BetResult::Pending
   }
}


/// Product of leg odds with `odds_scaled > 0` (one `/ ODDS_SCALE` per leg). Checked; no wrap.
pub fn product_parlay_odds<L: ParlayLegOddsView>(num_legs: usize, legs: &[L]) -> Result<u32, ProgramError> {
   let mut prod = ODDS_SCALE;
   for i in 0..num_legs {
      let leg = legs.get(i).ok_or(ProgramError::InvalidInstructionData)?;
   #[cfg(feature = "log")]
   log!("product_parlay_odds: leg {} odds_scaled {}", i, leg.odds_scaled());
      let leg_odds = leg.odds_scaled();
      if leg_odds > 0 {
         if unlikely(leg_odds < ODDS_SCALE as u32) {
            return Err(ProgramError::InvalidInstructionData);
         }
         prod = prod
            .checked_mul(leg_odds as u128).ok_or(ProgramError::ArithmeticOverflow)?
            .checked_div(ODDS_SCALE).ok_or(ProgramError::ArithmeticOverflow)?;
      }
   }
   prod.try_into().map_err(|_| ProgramError::ArithmeticOverflow)
}

/// Same-event companion rules for active legs (`0..num_legs`) — O(n) group scan.
pub fn validate_parlay_same_event_odds<L: ParlayLegOddsView + Copy>(
   num_legs: usize,
   legs: &[L],
) -> Result<(), ProgramError> {
   validate_parlay_same_event_odds_at(num_legs, |i| {
      legs.get(i).copied().ok_or(ProgramError::InvalidInstructionData)
   })
}

/// Same rules as [`validate_parlay_same_event_odds`], reading one leg at a time.
#[inline(never)]
pub fn validate_parlay_same_event_odds_at<L, F>(
   num_legs: usize,
   mut leg_at: F,
) -> Result<(), ProgramError>
where
   L: ParlayLegOddsView,
   F: FnMut(usize) -> Result<L, ProgramError>,
{
   let mut groups: [Option<(EventId, bool)>; MAX_RFQ_PARLAY_LEGS] = [None; MAX_RFQ_PARLAY_LEGS];
   let mut group_count = 0usize;

   for i in 0..num_legs {
      let leg = leg_at(i)?;
      let eid = leg.market_id().event_id;
      let positive = leg.odds_scaled() > 0;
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

   for g in groups.iter().take(group_count) {
      let Some((_, has_positive)) = g else {
         continue;
      };
      if !*has_positive {
         log!("validate_parlay_same_event_odds: each event group needs at least one positive-odds leg");
         return Err(SpammError::ParlayEventRuleViolation.into());
      }
   }
   Ok(())
}

/// Product of already-decoded per-leg odds (`0` odds are skipped, same as [`product_parlay_odds`]).
#[inline(always)]
pub fn product_scaled_odds(odds: &[u32]) -> Result<u32, ProgramError> {
   let mut prod = ODDS_SCALE;
   for (_i, &leg_odds) in odds.iter().enumerate() {
      #[cfg(feature = "log")]
      log!("product_parlay_odds: leg {} odds_scaled {}", _i, leg_odds);
      if leg_odds > 0 {
         if unlikely(leg_odds < ODDS_SCALE as u32) {
            return Err(ProgramError::InvalidInstructionData);
         }
         prod = prod
            .checked_mul(leg_odds as u128).ok_or(ProgramError::ArithmeticOverflow)?
            .checked_div(ODDS_SCALE).ok_or(ProgramError::ArithmeticOverflow)?;
      }
   }
   prod.try_into().map_err(|_| ProgramError::ArithmeticOverflow)
}

/// Reject two live legs that share the same `MarketId` (including opposite sides).
/// `leg_at` is called again for each pair so the caller never holds the full table.
#[inline(never)]
pub fn validate_unique_parlay_market_ids_at<L, F>(
   num_legs: usize,
   mut leg_at: F,
) -> Result<(), ProgramError>
where
   L: HasParlayMarketId,
   F: FnMut(usize) -> Result<L, ProgramError>,
{
   for i in 0..num_legs {
      let a = leg_at(i)?;
      for j in (i + 1)..num_legs {
         let b = leg_at(j)?;
         if a.market_id().eq(b.market_id()) {
            log!("validate_unique_parlay_market_ids: duplicate market_id at legs {} and {}", i, j);
            return Err(SpammError::ParlayEventRuleViolation.into());
         }
      }
   }
   Ok(())
}

/// Reject two live legs that share the same `MarketId` (including opposite sides).
#[inline(always)]
pub fn validate_unique_parlay_market_ids<L: HasParlayMarketId + Copy>(
   num_legs: usize,
   legs: &[L],
) -> Result<(), ProgramError> {
   validate_unique_parlay_market_ids_at(num_legs, |i| {
      legs.get(i).copied().ok_or(ProgramError::InvalidInstructionData)
   })
}

pub fn ensure_parlay_odds_product_matches<L: ParlayLegOddsView + Copy>(
   num_legs: usize,
   legs: &[L],
   expected_odds: u32,
) -> Result<(), ProgramError> {
   ensure_parlay_odds_product_matches_at(
      num_legs,
      |i| legs.get(i).copied().ok_or(ProgramError::InvalidInstructionData),
      expected_odds,
   )
}

/// Same check as [`ensure_parlay_odds_product_matches`], decoding one leg per step.
#[inline(always)]
pub fn ensure_parlay_odds_product_matches_at<L, F>(
   num_legs: usize,
   mut leg_at: F,
   expected_odds: u32,
) -> Result<(), ProgramError>
where
   L: ParlayLegOddsView,
   F: FnMut(usize) -> Result<L, ProgramError>,
{
   let mut prod = ODDS_SCALE;
   for i in 0..num_legs {
      let leg = leg_at(i)?;
   #[cfg(feature = "log")]
   log!("product_parlay_odds: leg {} odds_scaled {}", i, leg.odds_scaled());
      let leg_odds = leg.odds_scaled();
      if leg_odds > 0 {
         if unlikely(leg_odds < ODDS_SCALE as u32) {
            return Err(ProgramError::InvalidInstructionData);
         }
         prod = prod
            .checked_mul(leg_odds as u128).ok_or(ProgramError::ArithmeticOverflow)?
            .checked_div(ODDS_SCALE).ok_or(ProgramError::ArithmeticOverflow)?;
      }
   }
   let product: u32 = prod.try_into().map_err(|_| ProgramError::ArithmeticOverflow)?;
   if unlikely(product != expected_odds) {
      log!("parlay odds product mismatch");
      return Err(SpammError::ParlayOddsMismatch.into());
   }
   Ok(())
}

/// Modified-win settlement from account bytes (reads only event_id / odds / result per leg).
pub fn compute_modified_parlay_settlement_from_account(
   stake: u64,
   data: &[u8],
   num_legs: usize,
) -> Result<(u64, bool), ProgramError> {
   let mut views = [ParlayLegSettleView {
      event_id: EventId {
         event: 0,
         league: 0,
         sport: INVALID_SPORT,
      },
      odds_scaled: 0,
      result: BetResult::Pending,
   }; MAX_RFQ_PARLAY_LEGS];
   for i in 0..num_legs {
      views[i] = ParlayBetAccountData::read_leg_settle_view(data, i)?;
   }
   compute_modified_parlay_settlement(stake, num_legs, &views[..num_legs])
}

/// Modified-win settlement from cashout-parlay account bytes.
pub fn compute_modified_cashout_parlay_settlement_from_account(
   stake: u64,
   data: &[u8],
   num_legs: usize,
) -> Result<(u64, bool), ProgramError> {
   let mut views = [ParlayLegSettleView {
      event_id: EventId {
         event: 0,
         league: 0,
         sport: INVALID_SPORT,
      },
      odds_scaled: 0,
      result: BetResult::Pending,
   }; MAX_RFQ_PARLAY_LEGS];
   for i in 0..num_legs {
      views[i] = CashoutParlayAccountData::read_leg_settle_view(data, i)?;
   }
   compute_modified_parlay_settlement(stake, num_legs, &views[..num_legs])
}

/// Apply a full-win factor: `acc * odds / ODDS_SCALE`.
#[inline(always)]
fn apply_settlement_won(acc: u128, odds: u128) -> Result<u128, ProgramError> {
   acc.checked_mul(odds)
      .and_then(|x| x.checked_div(ODDS_SCALE))
      .ok_or(ProgramError::ArithmeticOverflow)
}

/// Apply a half-win factor: `acc * (odds + ODDS_SCALE) / (2 * ODDS_SCALE)`.
#[inline(always)]
fn apply_settlement_half_won(acc: u128, odds: u128) -> Result<u128, ProgramError> {
   let two_scale = ODDS_SCALE
      .checked_mul(2).ok_or(ProgramError::ArithmeticOverflow)?;
   let half_factor = odds
      .checked_add(ODDS_SCALE).ok_or(ProgramError::ArithmeticOverflow)?;
   acc.checked_mul(half_factor)
      .and_then(|x| x.checked_div(two_scale))
      .ok_or(ProgramError::ArithmeticOverflow)
}

/// Modified-win settlement: returns `(user_return, is_full_loss)`.
///
/// Priced legs (`odds > 0`) multiply their own settlement factors (bookie SGP:
/// Won@2 × HalfWon@2 → 3.0). Event groups still handle void/cancel drops and
/// zero-odds companions: a `@0` HalfWon/HalfLost never multiplies as fake 1.0×;
/// if no priced leg already took that grade, it demotes the group's priced product.
pub fn compute_modified_parlay_settlement(
   stake: u64,
   num_legs: usize,
   legs: &[ParlayLegSettleView],
) -> Result<(u64, bool), ProgramError> {
   let mut dropped = [false; MAX_RFQ_PARLAY_LEGS];

   let mut group_rep = [usize::MAX; MAX_RFQ_PARLAY_LEGS];
   let mut group_drop = [false; MAX_RFQ_PARLAY_LEGS];
   let mut group_count = 0usize;

   for i in 0..num_legs {
      let leg = legs.get(i).ok_or(ProgramError::InvalidInstructionData)?;
      if leg.result == BetResult::Lost {
         return Ok((0, true));
      }
      let eid = leg.event_id;
      let mut gidx = None;
      for g in 0..group_count {
         let rep = group_rep[g];
         let rep_leg = legs.get(rep).ok_or(ProgramError::InvalidInstructionData)?;
         if eid.eq(&rep_leg.event_id) {
            gidx = Some(g);
            break;
         }
      }
      let g = match gidx {
         Some(g) => g,
         None => {
            if unlikely(group_count >= MAX_RFQ_PARLAY_LEGS) {
               return Err(ProgramError::InvalidInstructionData);
            }
            let g = group_count;
            group_rep[g] = i;
            group_count += 1;
            g
         }
      };
      if leg.result == BetResult::Cancelled
         || (leg.odds_scaled == 0 && leg.result.is_void_like())
      {
         group_drop[g] = true;
      }
   }

   for i in 0..num_legs {
      let leg = legs.get(i).ok_or(ProgramError::InvalidInstructionData)?;
      let eid = leg.event_id;
      for g in 0..group_count {
         if !group_drop[g] {
            continue;
         }
         let rep = group_rep[g];
         let rep_leg = legs.get(rep).ok_or(ProgramError::InvalidInstructionData)?;
         if eid.eq(&rep_leg.event_id) {
            dropped[i] = true;
            break;
         }
      }
   }

   let mut acc = ODDS_SCALE;
   for g in 0..group_count {
      if group_drop[g] {
         continue;
      }
      let rep = group_rep[g];
      let rep_leg = legs.get(rep).ok_or(ProgramError::InvalidInstructionData)?;
      let eid = rep_leg.event_id;

      let mut group_acc = ODDS_SCALE;
      let mut priced_half_won = false;
      let mut priced_half_lost = false;
      let mut zero_half_won = false;
      let mut zero_half_lost = false;

      for i in 0..num_legs {
         if dropped[i] {
            continue;
         }
         let leg = legs.get(i).ok_or(ProgramError::InvalidInstructionData)?;
         if !leg.event_id.eq(&eid) {
            continue;
         }
         match leg.result {
            BetResult::Lost => {
               return Ok((0, true));
            }
            BetResult::Pending | BetResult::ModifiedWin | BetResult::CashedOut => {
               log!("compute_modified_parlay_settlement: invalid leg result");
               return Err(ProgramError::InvalidAccountData);
            }
            BetResult::Won
            | BetResult::HalfWon
            | BetResult::HalfLost
            | BetResult::Push
            | BetResult::Cancelled
            | BetResult::RolledBack => {}
         }

         if leg.odds_scaled > 0 {
            let odds = leg.odds_scaled as u128;
            match leg.result {
               BetResult::Won => {
                  group_acc = apply_settlement_won(group_acc, odds)?;
               }
               BetResult::HalfWon => {
                  group_acc = apply_settlement_half_won(group_acc, odds)?;
                  priced_half_won = true;
               }
               BetResult::HalfLost => {
                  group_acc = group_acc
                     .checked_div(2)
                     .ok_or(ProgramError::ArithmeticOverflow)?;
                  priced_half_lost = true;
               }
               BetResult::Push | BetResult::Cancelled | BetResult::RolledBack => {}
               BetResult::Lost
               | BetResult::Pending
               | BetResult::ModifiedWin
               | BetResult::CashedOut => {}
            }
         } else {
            match leg.result {
               BetResult::HalfWon => {
                  zero_half_won = true;
               }
               BetResult::HalfLost => {
                  zero_half_lost = true;
               }
               BetResult::Won
               | BetResult::Push
               | BetResult::Cancelled
               | BetResult::RolledBack
               | BetResult::Lost
               | BetResult::Pending
               | BetResult::ModifiedWin
               | BetResult::CashedOut => {}
            }
         }
      }

      // @0 HalfWon with no priced HalfWon: demote full-win product → half-win on it.
      if zero_half_won && !priced_half_won && group_acc > ODDS_SCALE {
         group_acc = apply_settlement_half_won(ODDS_SCALE, group_acc)?;
      }
      if zero_half_lost && !priced_half_lost {
         group_acc = group_acc
            .checked_div(2)
            .ok_or(ProgramError::ArithmeticOverflow)?;
      }

      acc = acc
         .checked_mul(group_acc)
         .and_then(|x| x.checked_div(ODDS_SCALE))
         .ok_or(ProgramError::ArithmeticOverflow)?;
   }

   let user_return = (stake as u128)
      .checked_mul(acc).and_then(|x| x.checked_div(ODDS_SCALE)).ok_or(ProgramError::ArithmeticOverflow)?
      .try_into()
      .map_err(|_| ProgramError::ArithmeticOverflow)?;

   Ok((user_return, false))
}

#[cfg(test)]
mod tests {
   use super::*;
   use pinocchio::Address;
   use pinocchio::error::ProgramError;
   use crate::errors::SpammError;
   use crate::state::{EventGameState, MarketId};

   fn mid(event: u64, odds: u32) -> ParlayLegQuoted {
      ParlayLegQuoted {
         market_id: MarketId {
            event_id: EventId { event, league: 1, sport: 1 },
            player: 0,
            mkt: 400,
            period: 1,
            operator: Address::new_from_array([1u8; 32]),
            mint: Address::new_from_array([2u8; 32]),
         },
         side: 0,
         event_state_sequence: 1,
         event_game_state: EventGameState::zeroed(),
         odds_scaled: odds,
      }
   }

   #[test]
   fn product_of_eighteen_even_money_legs_fits_u32() {
      let legs: [ParlayLegQuoted; 18] = core::array::from_fn(|i| mid(i as u64 + 1, 20_000));
      assert_eq!(product_parlay_odds(18, &legs).unwrap(), 2_621_440_000);
   }

   #[test]
   fn product_of_nineteen_even_money_legs_overflows_u32() {
      let legs: [ParlayLegQuoted; 19] = core::array::from_fn(|i| mid(i as u64 + 1, 20_000));
      assert_eq!(
         product_parlay_odds(19, &legs).unwrap_err(),
         ProgramError::ArithmeticOverflow
      );
   }

   #[test]
   fn same_event_zero_odds_companion_is_ok() {
      let legs = [mid(1, 20_000), {
         let mut c = mid(1, 0);
         c.side = 1;
         c.market_id.mkt = 401;
         c
      }];
      validate_parlay_same_event_odds(2, &legs).unwrap();
   }

   #[test]
   fn same_event_all_zero_odds_is_event_rule_violation() {
      let legs = [mid(1, 0), mid(1, 0)];
      assert_eq!(
         validate_parlay_same_event_odds(2, &legs).unwrap_err(),
         ProgramError::Custom(SpammError::ParlayEventRuleViolation as u32)
      );
   }

   #[test]
   fn odds_product_mismatch_is_off_by_one() {
      let legs = [mid(1, 20_000), mid(2, 20_000)];
      ensure_parlay_odds_product_matches(2, &legs, 40_000).unwrap();
      assert_eq!(
         ensure_parlay_odds_product_matches(2, &legs, 39_999).unwrap_err(),
         ProgramError::Custom(SpammError::ParlayOddsMismatch as u32)
      );
   }

   fn settle_leg(event: u64, odds: u32, result: BetResult) -> ParlayLegSettleView {
      ParlayLegSettleView {
         event_id: EventId { event, league: 1, sport: 1 },
         odds_scaled: odds,
         result,
      }
   }

   #[test]
   fn independent_half_won_then_won_matches_prior_math() {
      let legs = [
         settle_leg(1, 20_000, BetResult::HalfWon),
         settle_leg(2, 20_000, BetResult::Won),
      ];
      let (ret, lost) = compute_modified_parlay_settlement(4_000_000, 2, &legs).unwrap();
      assert!(!lost);
      assert_eq!(ret, 12_000_000);
   }

   #[test]
   fn sgp_priced_won_and_half_won_multiplies_leg_factors() {
      // -0.75 @ 2 HalfWon × player score @ 2 Won → 1.5 × 2 = 3.0
      let legs = [
         settle_leg(1, 20_000, BetResult::HalfWon),
         settle_leg(1, 20_000, BetResult::Won),
      ];
      let (ret, lost) = compute_modified_parlay_settlement(100_000_000, 2, &legs).unwrap();
      assert!(!lost);
      assert_eq!(ret, 300_000_000);
   }

   #[test]
   fn sgp_half_won_on_companion_matches_half_won_on_priced_leg() {
      let stake = 100_000_000u64;
      let a = [
         settle_leg(1, 40_000, BetResult::Won),
         settle_leg(1, 0, BetResult::HalfWon),
      ];
      let b = [
         settle_leg(1, 40_000, BetResult::HalfWon),
         settle_leg(1, 0, BetResult::Won),
      ];
      let (ret_a, lost_a) = compute_modified_parlay_settlement(stake, 2, &a).unwrap();
      let (ret_b, lost_b) = compute_modified_parlay_settlement(stake, 2, &b).unwrap();
      assert!(!lost_a && !lost_b);
      // Half-win at 4.0x → (4+1)/2 = 2.5x
      assert_eq!(ret_a, 250_000_000);
      assert_eq!(ret_b, 250_000_000);
   }

   #[test]
   fn sgp_both_won_still_pays_full_combined_odds() {
      let legs = [
         settle_leg(1, 40_000, BetResult::Won),
         settle_leg(1, 0, BetResult::Won),
      ];
      let (ret, lost) = compute_modified_parlay_settlement(100_000_000, 2, &legs).unwrap();
      assert!(!lost);
      assert_eq!(ret, 400_000_000);
   }

   #[test]
   fn sgp_lost_leg_with_cancelled_same_event_is_lost() {
      let legs = [
         settle_leg(1, 20_000, BetResult::Lost),
         settle_leg(1, 0, BetResult::Cancelled),
         settle_leg(2, 20_000, BetResult::Won),
      ];
      let (ret, lost) = compute_modified_parlay_settlement(100_000_000, 3, &legs).unwrap();
      assert!(lost);
      assert_eq!(ret, 0);
   }

   fn fold_negated(results: &[BetResult]) -> BetResult {
      let mut fold = ParlayFoldState::default();
      for &r in results {
         fold.observe(r).unwrap();
      }
      fold.finish(true)
   }

   #[test]
   fn negated_parlay_fold_precedence2_exhaustive() {
      let all = [
         BetResult::Won,
         BetResult::Lost,
         BetResult::Pending,
         BetResult::Push,
         BetResult::Cancelled,
         BetResult::HalfWon,
         BetResult::HalfLost,
         BetResult::RolledBack,
      ];
      let is_void = |r: BetResult| {
         matches!(
            r,
            BetResult::Push
               | BetResult::Cancelled
               | BetResult::HalfWon
               | BetResult::HalfLost
               | BetResult::RolledBack
         )
      };
      let expected = |rs: &[BetResult]| -> BetResult {
         if rs.contains(&BetResult::RolledBack) {
            BetResult::RolledBack
         } else if rs.iter().any(|&r| is_void(r)) {
            BetResult::Cancelled
         } else if rs.contains(&BetResult::Pending) {
            BetResult::Pending
         } else if rs.contains(&BetResult::Lost) {
            BetResult::Won
         } else {
            BetResult::Lost
         }
      };

      for &a in &all {
         for &b in &all {
            let ab = [a, b];
            let ba = [b, a];
            let exp = expected(&ab) as u8;
            assert_eq!(fold_negated(&ab) as u8, exp);
            assert_eq!(fold_negated(&ba) as u8, exp);
            for &c in &all {
               let abc = [a, b, c];
               assert_eq!(fold_negated(&abc) as u8, expected(&abc) as u8);
            }
         }
      }
   }
}
