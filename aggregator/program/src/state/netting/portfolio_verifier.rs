//! Pure Mode 1 DFS proof verifier math (shared between `step_verify_tree` and native fuzzing).

use pinocchio::{error::ProgramError, hint::unlikely};
use pinocchio_log::log;

use crate::{
   constants::{MAX_RFQ_PARLAY_LEGS, ODDS_SCALE},
   errors::SpammError,
   state::{
      grading::account_result::{
         evaluate_fight_market, evaluate_score_market, market_uses_event_result_parts,
      },
      ids::{EventId, SOCCER, SportFamily, sport_family},
      netting::{
         account_portfolio::{
            BookLeg, BookRow, DROP_KIND_EVENT_CANCEL, DROP_KIND_LIVE_ROLLBACK,
            DROP_KIND_MARKET_HALF_LOST, DROP_KIND_MARKET_PUSH, ISLAND_MASK_WORDS,
            MAX_CLIQUE_GROUPS, MAX_FRAME_DROPS,
            MAX_ISLAND_ROWS, StackFrame, leg_is_rollbackable, pack_drop_meta, unpack_drop_kind,
            unpack_drop_win_side,
         },
         netting_grids::{
            FIXED_GRID_CELLS, MAX_FIGHT_GRID_CELLS, band_bounds, band_rep,
            evaluate_margin_total_market, fight_grid_cell_count, fight_grid_market_eligible,
            fight_grid_rep_outcome, find_cut, fixed_grid_market_eligible, fixed_grid_rep_score,
            is_impossible_2d_box, single_payout_for_result_ceil, staircase_cuts_for_market,
         },
      },
      tickets::account_bet::BetResult,
   },
};

/// Max cutpoints per axis in Mode 1 `LeafEventStaircase` (13 x 13 = 169 stack cells).
pub const MAX_LEAF_STAIRCASE_CUTS: usize = 12;
pub const MAX_LEAF_STAIRCASE_CELLS: usize =
   (MAX_LEAF_STAIRCASE_CUTS + 1) * (MAX_LEAF_STAIRCASE_CUTS + 1);

/// Outcome classification for `SplitMarket`.
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub struct SplitMarketInfo {
   pub num_sides: u8,
   pub has_push: bool,
   /// `Some(half_win_side)` for `.25` / `.75` quarter-ball lines where one side `HalfWon`s and the
   /// other side `HalfLost`s at the exact quarter-ball boundary.
   pub quarter_half_win_side: Option<u8>,
}

/// Deterministic `SplitMarket` metadata from `(sport, player, mkt)`. Never trusted from caller.
#[inline(always)]
pub fn split_market_info(sport: u8, player: u64, mkt: u16) -> Option<SplitMarketInfo> {
   if player != 0 {
      return match mkt {
         11000..=11199 => Some(SplitMarketInfo {
            num_sides: 2,
            has_push: false,
            quarter_half_win_side: None,
         }),
         11200.. => Some(SplitMarketInfo {
            num_sides: 2,
            has_push: (mkt & 1) == 0,
            quarter_half_win_side: None,
         }),
         _ => None,
      };
   }

   match mkt {
      0 => Some(SplitMarketInfo {
         num_sides: 2,
         has_push: true,
         quarter_half_win_side: None,
      }),
      1 => Some(SplitMarketInfo {
         num_sides: 3,
         has_push: false,
         quarter_half_win_side: None,
      }),
      4 => Some(SplitMarketInfo {
         num_sides: 2,
         has_push: false,
         quarter_half_win_side: None,
      }),
      // Double Chance sides overlap; cannot raw-split (net via 1X2 split or LeafEventGrid).
      5 => None,
      6 => Some(SplitMarketInfo {
         num_sides: 6,
         has_push: false,
         quarter_half_win_side: None,
      }),
      7 => Some(SplitMarketInfo {
         num_sides: 9,
         has_push: false,
         quarter_half_win_side: None,
      }),
      10..=50 => Some(SplitMarketInfo {
         num_sides: 2,
         has_push: false,
         quarter_half_win_side: None,
      }),
      51..=99 => {
         let q = (mkt - 50) as i32;
         match q.rem_euclid(4) {
            2 => Some(SplitMarketInfo {
               num_sides: 2,
               has_push: false,
               quarter_half_win_side: None,
            }),
            0 => Some(SplitMarketInfo {
               num_sides: 2,
               has_push: true,
               quarter_half_win_side: None,
            }),
            1 => Some(SplitMarketInfo {
               num_sides: 2,
               has_push: false,
               quarter_half_win_side: Some(1),
            }),
            _ => Some(SplitMarketInfo {
               num_sides: 2,
               has_push: false,
               quarter_half_win_side: Some(0),
            }),
         }
      }
      100..=299 => Some(SplitMarketInfo {
         num_sides: 2,
         has_push: (mkt & 1) == 0,
         quarter_half_win_side: None,
      }),
      300..=499 => {
         let q = (mkt as i32) - 400;
         match q.rem_euclid(4) {
            2 => Some(SplitMarketInfo {
               num_sides: 2,
               has_push: false,
               quarter_half_win_side: None,
            }),
            0 => Some(SplitMarketInfo {
               num_sides: 2,
               has_push: true,
               quarter_half_win_side: None,
            }),
            1 => Some(SplitMarketInfo {
               num_sides: 2,
               has_push: false,
               quarter_half_win_side: Some(0),
            }),
            _ => Some(SplitMarketInfo {
               num_sides: 2,
               has_push: false,
               quarter_half_win_side: Some(1),
            }),
         }
      }
      600 => Some(SplitMarketInfo {
         num_sides: 2,
         has_push: false,
         quarter_half_win_side: None,
      }),
      601 => Some(SplitMarketInfo {
         num_sides: 4,
         has_push: false,
         quarter_half_win_side: None,
      }),
      602 => Some(SplitMarketInfo {
         num_sides: 9,
         has_push: false,
         quarter_half_win_side: None,
      }),
      1000..=3999 => Some(SplitMarketInfo {
         num_sides: 2,
         has_push: (mkt & 1) == 0,
         quarter_half_win_side: None,
      }),
      _ => {
         let _ = sport;
         None
      }
   }
}

/// True if two `BookLeg`s from an approved operator are guaranteed mutually exclusive
/// (both non-rollbackable at `session_ts`, non-pushable, non-overlapping).
pub fn legs_strictly_conflict(a: &BookLeg, b: &BookLeg, session_ts: u64) -> bool {
   if leg_is_rollbackable(a, session_ts) || leg_is_rollbackable(b, session_ts) {
      return false;
   }
   if a.operator_idx != b.operator_idx || !a.event_id.eq(&b.event_id) || a.period != b.period {
      return false;
   }
   let family = sport_family(a.event_id.sport, a.period);
   // 1. Distinct Correct Scores on same event/period (Scoreline sports only).
   if matches!(family, SportFamily::ScorelineLow | SportFamily::ScorelineHigh)
      && a.player == 0
      && b.player == 0
      && (10000..=10909).contains(&a.mkt)
      && (10000..=10909).contains(&b.mkt)
      && a.mkt != b.mkt
   {
      return true;
   }
   // 2. Distinct Combat round-betting sides on same event/period/market (603 or 604).
   if family == SportFamily::Combat
      && a.player == 0
      && b.player == 0
      && a.mkt == b.mkt
      && (a.mkt == 603 || a.mkt == 604)
      && a.side != b.side
   {
      return true;
   }
   // 3. Distinct Nth Scorer players (both side 0 = Yes) on same event/period/mkt.
   if a.mkt == b.mkt
      && (11100..=11199).contains(&a.mkt)
      && a.side == 0
      && b.side == 0
      && a.player != b.player
   {
      return true;
   }
   // 4. Different sides on same cleanly-splittable, non-pushable, non-quarter-ball market.
   // 2-sided `MarketResultPda` markets can grade `HalfWin` (both sides pay), so exclude them.
   if a.player == b.player && a.mkt == b.mkt && a.side != b.side {
      if let Some(info) = split_market_info(a.event_id.sport, a.player, a.mkt) {
         let uses_event = market_uses_event_result_parts(
            a.event_id.sport,
            a.period,
            a.player,
            a.mkt,
         );
         if !info.has_push
            && info.quarter_half_win_side.is_none()
            && (info.num_sides != 2 || uses_event)
         {
            return true;
         }
      }
   }
   false
}

/// Deterministic `modified_win_max_profit` for a `BookRow` given `(stake, reserved_profit, legs)`.
/// Drops the single smallest priced leg and computes a ceiling-rounded upper bound on the remaining
/// priced-leg product so exact payouts have zero slack while preserving rounding soundness.
pub fn compute_book_row_mod_max_profit(
   stake: u64,
   reserved_profit: u64,
   legs: &[BookLeg],
) -> Result<(u64, bool), ProgramError> {
   if legs.len() <= 1 || reserved_profit == 0 {
      return Ok((0, false));
   }
   let first_event = legs[0].event_id;
   let first_leg = &legs[0];
   let mut is_multi_event = false;
   let mut has_distinct_result_pdas = false;
   let mut priced_count = 0usize;
   let mut min_priced_odds = u32::MAX;
   let mut min_priced_idx = 0usize;
   let mut any_live_or_pushable_priced = false;
   let mut any_zero_half_losable = false;

   for (i, leg) in legs.iter().enumerate() {
      if !leg.event_id.eq(&first_event) {
         is_multi_event = true;
      }
      if i > 0 && !leg_shares_result_pda(leg, first_leg) {
         has_distinct_result_pdas = true;
      }
      if leg.odds_scaled > 0 {
         priced_count += 1;
         if leg.odds_scaled < min_priced_odds {
            min_priced_odds = leg.odds_scaled;
            min_priced_idx = i;
         }
         let can_push = split_market_info(leg.event_id.sport, leg.player, leg.mkt)
            .map(|info| info.has_push || info.quarter_half_win_side.is_some())
            .unwrap_or(true);
         if leg.rollback_deadline != 0 || can_push {
            any_live_or_pushable_priced = true;
         }
      } else if !any_zero_half_losable {
         let uses_event = market_uses_event_result_parts(
            leg.event_id.sport,
            leg.period,
            leg.player,
            leg.mkt,
         );
         if !uses_event
            || split_market_info(leg.event_id.sport, leg.player, leg.mkt)
               .map(|info| info.quarter_half_win_side.is_some())
               .unwrap_or(true)
         {
            any_zero_half_losable = true;
         }
      }
   }

   let zero_hl_profit = if priced_count >= 1 && any_zero_half_losable {
      let mut full_acc = ODDS_SCALE;
      for leg in legs {
         if leg.odds_scaled == 0 {
            continue;
         }
         let num = full_acc
            .checked_mul(leg.odds_scaled as u128)
            .ok_or(ProgramError::ArithmeticOverflow)?;
         full_acc = num
            .checked_add(ODDS_SCALE - 1)
            .ok_or(ProgramError::ArithmeticOverflow)?
            / ODDS_SCALE;
      }
      let half_payout = (stake as u128)
         .checked_mul(full_acc)
         .ok_or(ProgramError::ArithmeticOverflow)?
         .checked_add(2 * ODDS_SCALE - 1)
         .ok_or(ProgramError::ArithmeticOverflow)?
         / (2 * ODDS_SCALE);
      let mod_profit = half_payout.saturating_sub(stake as u128);
      core::cmp::min(mod_profit, reserved_profit as u128) as u64
   } else {
      0
   };

   if priced_count < 2 || (!has_distinct_result_pdas && !any_live_or_pushable_priced) {
      return Ok((zero_hl_profit, is_multi_event));
   }

   let mut acc = ODDS_SCALE;
   for (i, leg) in legs.iter().enumerate() {
      if i == min_priced_idx || leg.odds_scaled == 0 {
         continue;
      }
      let num = acc
         .checked_mul(leg.odds_scaled as u128)
         .ok_or(ProgramError::ArithmeticOverflow)?;
      acc = num
         .checked_add(ODDS_SCALE - 1)
         .ok_or(ProgramError::ArithmeticOverflow)?
         / ODDS_SCALE;
   }
   let mod_payout = (stake as u128)
      .checked_mul(acc)
      .ok_or(ProgramError::ArithmeticOverflow)?
      .checked_add(ODDS_SCALE - 1)
      .ok_or(ProgramError::ArithmeticOverflow)?
      / ODDS_SCALE;
   let mod_profit = mod_payout.saturating_sub(stake as u128);
   let drop_profit = core::cmp::min(mod_profit, reserved_profit as u128) as u64;
   Ok((core::cmp::max(drop_profit, zero_hl_profit), is_multi_event))
}

#[inline(always)]
pub fn mask_get(mask: &[u64; ISLAND_MASK_WORDS], idx: usize) -> bool {
   (mask[idx >> 6] & (1u64 << (idx & 63))) != 0
}

#[inline(always)]
pub fn mask_set(mask: &mut [u64; ISLAND_MASK_WORDS], idx: usize) {
   mask[idx >> 6] |= 1u64 << (idx & 63);
}

#[inline(always)]
pub fn mask_clear(mask: &mut [u64; ISLAND_MASK_WORDS], idx: usize) {
   mask[idx >> 6] &= !(1u64 << (idx & 63));
}

#[inline(always)]
pub fn same_market_key(a: &BookLeg, b: &BookLeg) -> bool {
   a.operator_idx == b.operator_idx
      && a.event_id.eq(&b.event_id)
      && a.player == b.player
      && a.mkt == b.mkt
      && a.period == b.period
}

/// True if `leg` and `target` grade from the exact same on-chain Result PDA
/// (`EventResultPda` per `(operator, event_id, period)` or `MarketResultPda` per market key).
#[inline(always)]
pub fn leg_shares_result_pda(leg: &BookLeg, target: &BookLeg) -> bool {
   if leg.operator_idx != target.operator_idx
      || !leg.event_id.eq(&target.event_id)
      || leg.period != target.period
   {
      return false;
   }
   if market_uses_event_result_parts(
      target.event_id.sport,
      target.period,
      target.player,
      target.mkt,
   ) {
      market_uses_event_result_parts(leg.event_id.sport, leg.period, leg.player, leg.mkt)
   } else {
      leg.player == target.player && leg.mkt == target.mkt
   }
}

/// Integer margin bounds `(m_lo, m_hi)` implied when `(target.mkt, win_side)` wins.
#[inline(always)]
fn target_margin_bounds(target: &BookLeg, win_side: u8) -> Option<(Option<i32>, Option<i32>)> {
   if target.player != 0 {
      return None;
   }
   match target.mkt {
      0 if target.event_id.sport != SOCCER => match win_side {
         0 => Some((Some(1), None)),
         1 => Some((None, Some(-1))),
         _ => None,
      },
      1 => match win_side {
         0 => Some((Some(1), None)),
         1 => Some((None, Some(-1))),
         2 => Some((Some(0), Some(0))),
         _ => None,
      },
      100..=299 => {
         let line_h = (target.mkt as i32) - 200;
         match win_side {
            0 => Some((Some((2 - line_h).div_euclid(2)), None)),
            1 => Some((None, Some((-1 - line_h).div_euclid(2)))),
            _ => None,
         }
      }
      _ => None,
   }
}

/// True if `leg` strictly evaluates to `Lost` for every integer margin in `[m_lo, m_hi]`.
#[inline(always)]
fn leg_loses_on_margin_bounds(leg: &BookLeg, m_lo: Option<i32>, m_hi: Option<i32>) -> bool {
   if leg.player != 0 {
      return false;
   }
   match leg.mkt {
      0 if leg.event_id.sport != SOCCER => match leg.side {
         0 => m_hi.is_some_and(|h| h <= -1),
         1 => m_lo.is_some_and(|l| l >= 1),
         _ => false,
      },
      1 => match leg.side {
         0 => m_hi.is_some_and(|h| h <= 0),
         1 => m_lo.is_some_and(|l| l >= 0),
         2 => m_lo.is_some_and(|l| l >= 1) || m_hi.is_some_and(|h| h <= -1),
         _ => false,
      },
      5 => match leg.side {
         0 => m_lo.is_some_and(|l| l >= 1),
         1 => m_hi.is_some_and(|h| h <= -1),
         2 => m_lo == Some(0) && m_hi == Some(0),
         _ => false,
      },
      100..=299 => {
         let leg_lh = (leg.mkt as i32) - 200;
         match leg.side {
            0 => m_hi.is_some_and(|h| 2 * h + leg_lh < 0),
            1 => m_lo.is_some_and(|l| 2 * l + leg_lh > 0),
            _ => false,
         }
      }
      _ => false,
   }
}

/// Integer total bounds `(t_lo, t_hi)` implied when `(target.mkt, win_side)` wins.
#[inline(always)]
fn target_total_bounds(target: &BookLeg, win_side: u8) -> Option<(Option<i32>, Option<i32>)> {
   if target.player != 0 || !(1000..=1999).contains(&target.mkt) {
      return None;
   }
   let line_h = (target.mkt - 1000) as i32;
   match win_side {
      0 => Some((Some((line_h + 2).div_euclid(2)), None)),
      1 => Some((None, Some((line_h - 1).div_euclid(2)))),
      _ => None,
   }
}

/// True if `leg` strictly evaluates to `Lost` for every integer total in `[t_lo, t_hi]`.
#[inline(always)]
fn leg_loses_on_total_bounds(leg: &BookLeg, t_lo: Option<i32>, t_hi: Option<i32>) -> bool {
   if leg.player != 0 || !(1000..=1999).contains(&leg.mkt) {
      return false;
   }
   let leg_lh = (leg.mkt - 1000) as i32;
   match leg.side {
      0 => t_hi.is_some_and(|h| 2 * h < leg_lh),
      1 => t_lo.is_some_and(|l| 2 * l > leg_lh),
      _ => false,
   }
}

#[inline(always)]
pub fn leg_loses_on_split(leg: &BookLeg, target: &BookLeg, win_side: u8) -> bool {
   if same_market_key(leg, target) {
      return leg.side != win_side;
   }
   if leg.operator_idx != target.operator_idx
      || !leg.event_id.eq(&target.event_id)
      || leg.period != target.period
   {
      return false;
   }
   if !matches!(
      sport_family(target.event_id.sport, target.period),
      SportFamily::ScorelineLow | SportFamily::ScorelineHigh
   ) {
      return false;
   }
   if let Some((m_lo, m_hi)) = target_margin_bounds(target, win_side) {
      if leg_loses_on_margin_bounds(leg, m_lo, m_hi) {
         return true;
      }
   }
   if let Some((t_lo, t_hi)) = target_total_bounds(target, win_side) {
      if leg_loses_on_total_bounds(leg, t_lo, t_hi) {
         return true;
      }
   }
   false
}

#[inline(always)]
fn push_frame_drop(frame: &mut StackFrame, leg_idx: u32, kind: u8, win_side: u8) {
   let meta = pack_drop_meta(kind, win_side);
   let n = frame.num_drops as usize;
   for i in 0..n {
      if frame.drop_legs[i] == leg_idx && frame.drop_meta[i] == meta {
         return;
      }
   }
   if n < MAX_FRAME_DROPS {
      frame.drop_legs[n] = leg_idx;
      frame.drop_meta[n] = meta;
      frame.num_drops = (n + 1) as u8;
   }
}

/// Evaluate the tight, idempotent `ModifiedWin` profit upper bound for a `mod_mask` row given the
/// ancestor `drops` recorded along the DFS path. Drops to `0` once all priced legs are dropped.
pub fn eval_mod_row_profit<FL>(
   cur: &StackFrame,
   row: &BookRow,
   session_ts: u64,
   mut get_leg: FL,
) -> Result<u64, ProgramError>
where
   FL: FnMut(u32) -> Result<BookLeg, ProgramError>,
{
   let n_drops = cur.num_drops as usize;
   if n_drops == 0 || row.modified_win_max_profit == 0 {
      return Ok(row.modified_win_max_profit);
   }
   let mut drop_legs = [BookLeg::ZERO; MAX_FRAME_DROPS];
   for d in 0..n_drops {
      drop_legs[d] = get_leg(cur.drop_legs[d])?;
   }

   let mut acc = ODDS_SCALE;
   let mut surviving_priced = 0usize;
   for l in 0..(row.num_legs as u32) {
      let leg = get_leg(row.leg_start + l)?;
      if leg.odds_scaled == 0 {
         continue;
      }
      let mut is_dropped = false;
      for d in 0..n_drops {
         let meta = cur.drop_meta[d];
         let kind = unpack_drop_kind(meta);
         let win_side = unpack_drop_win_side(meta);
         let dl = &drop_legs[d];
         let matches = match kind {
            DROP_KIND_EVENT_CANCEL => leg_shares_result_pda(&leg, dl),
            DROP_KIND_MARKET_PUSH => same_market_key(&leg, dl),
            DROP_KIND_MARKET_HALF_LOST => same_market_key(&leg, dl) && leg.side != win_side,
            DROP_KIND_LIVE_ROLLBACK => {
               leg_is_rollbackable(&leg, session_ts) && leg_loses_on_split(&leg, dl, win_side)
            }
            _ => false,
         };
         if matches {
            is_dropped = true;
            break;
         }
      }
      if !is_dropped {
         surviving_priced += 1;
         let num = acc
            .checked_mul(leg.odds_scaled as u128)
            .ok_or(ProgramError::ArithmeticOverflow)?;
         acc = num
            .checked_add(ODDS_SCALE - 1)
            .ok_or(ProgramError::ArithmeticOverflow)?
            / ODDS_SCALE;
      }
   }

   if surviving_priced == 0 {
      return Ok(0);
   }
   let mod_payout = (row.stake as u128)
      .checked_mul(acc)
      .ok_or(ProgramError::ArithmeticOverflow)?
      .checked_add(ODDS_SCALE - 1)
      .ok_or(ProgramError::ArithmeticOverflow)?
      / ODDS_SCALE;
   let mod_profit = mod_payout.saturating_sub(row.stake as u128);
   let capped = core::cmp::min(mod_profit, row.modified_win_max_profit as u128) as u64;
   Ok(capped)
}

/// Evaluate `LeafSum` total payout across `full_mask`, `mod_mask`, and `stake_only_mask`.
pub fn eval_leaf_sum<FR, FL>(
   cur: &StackFrame,
   island_len: usize,
   session_ts: u64,
   mut get_row: FR,
   mut get_leg: FL,
) -> Result<u64, ProgramError>
where
   FR: FnMut(usize) -> Result<BookRow, ProgramError>,
   FL: FnMut(u32) -> Result<BookLeg, ProgramError>,
{
   let mut sum = 0u64;
   for li in 0..island_len {
      let in_full = mask_get(&cur.full_mask, li);
      let in_mod = mask_get(&cur.mod_mask, li);
      let in_stake_only = mask_get(&cur.stake_only_mask, li);
      if !in_full && !in_mod && !in_stake_only {
         continue;
      }
      let row = get_row(li)?;
      let add = if in_full {
         row.stake
            .checked_add(row.reserved_profit)
            .ok_or(ProgramError::ArithmeticOverflow)?
      } else if in_mod {
         let mod_p = eval_mod_row_profit(cur, &row, session_ts, &mut get_leg)?;
         row.stake
            .checked_add(mod_p)
            .ok_or(ProgramError::ArithmeticOverflow)?
      } else {
         row.stake
      };
      sum = sum.checked_add(add).ok_or(ProgramError::ArithmeticOverflow)?;
   }
   Ok(sum)
}

/// Evaluate `SplitMarket` children for `cur` on `target`, pushing onto `out_children[..*out_len]`
/// in LIFO stack order (extra children pushed first so side `0` pops first).
pub fn build_split_children<FR, FL>(
   cur: &StackFrame,
   island_len: usize,
   target: &BookLeg,
   target_global_leg_idx: u32,
   info: SplitMarketInfo,
   session_ts: u64,
   mut get_row: FR,
   mut get_leg: FL,
   out_children: &mut [StackFrame; 12],
) -> Result<usize, ProgramError>
where
   FR: FnMut(usize) -> Result<BookRow, ProgramError>,
   FL: FnMut(u32) -> Result<BookLeg, ProgramError>,
{
   let mut out_len = 0usize;

   let mut touching_result_rows = 0usize;
   let mut has_other_market_on_result = false;
   for local_i in 0..island_len {
      if !mask_get(&cur.full_mask, local_i) && !mask_get(&cur.mod_mask, local_i) {
         continue;
      }
      let row = get_row(local_i)?;
      let mut touches_result = false;
      for l in 0..(row.num_legs as u32) {
         let leg = get_leg(row.leg_start + l)?;
         if leg_shares_result_pda(&leg, target) {
            touches_result = true;
            if !same_market_key(&leg, target) {
               has_other_market_on_result = true;
            }
         }
      }
      if touches_result {
         touching_result_rows += 1;
      }
   }

   // 1. Push outcome children FIRST in reverse `(num_sides - 1)..=0` so they sit at the lowest
   //    stack offsets (`depth + 0`, `depth + 1`, ...), while small Half/Push/Cancel frames sit on
   //    top, pop first, and close immediately in a single LeafSum op.
   for s in (0..info.num_sides).rev() {
      let mut child = *cur;
      let mut any_live_downgraded = false;
      for local_i in 0..island_len {
         if !mask_get(&cur.full_mask, local_i) && !mask_get(&cur.mod_mask, local_i) {
            continue;
         }
         let row = get_row(local_i)?;
         let mut killed_firm = false;
         let mut killed_rollbackable = false;
         for l in 0..(row.num_legs as u32) {
            let leg = get_leg(row.leg_start + l)?;
            if leg_loses_on_split(&leg, target, s) {
               if !leg_is_rollbackable(&leg, session_ts) {
                  killed_firm = true;
                  break;
               } else {
                  killed_rollbackable = true;
               }
            }
         }
         if killed_firm {
            mask_clear(&mut child.full_mask, local_i);
            mask_clear(&mut child.mod_mask, local_i);
            mask_clear(&mut child.stake_only_mask, local_i);
         } else if killed_rollbackable {
            if row.num_legs <= 1 || row.modified_win_max_profit == 0 {
               mask_clear(&mut child.full_mask, local_i);
               mask_clear(&mut child.mod_mask, local_i);
               mask_set(&mut child.stake_only_mask, local_i);
            } else {
               mask_clear(&mut child.full_mask, local_i);
               mask_set(&mut child.mod_mask, local_i);
               mask_clear(&mut child.stake_only_mask, local_i);
               any_live_downgraded = true;
            }
         }
      }
      if any_live_downgraded {
         push_frame_drop(
            &mut child,
            target_global_leg_idx,
            DROP_KIND_LIVE_ROLLBACK,
            s,
         );
      }
      out_children[out_len] = child;
      out_len += 1;
   }

   // 2. Push Half child for `.25` / `.75` quarter-ball lines.
   if let Some(hw_side) = info.quarter_half_win_side {
      let mut half_frame = *cur;
      for local_i in 0..island_len {
         if !mask_get(&cur.full_mask, local_i) && !mask_get(&cur.mod_mask, local_i) {
            continue;
         }
         let row = get_row(local_i)?;
         let mut has_hl_side = false;
         for l in 0..(row.num_legs as u32) {
            let leg = get_leg(row.leg_start + l)?;
            if same_market_key(&leg, target) && leg.side != hw_side {
               has_hl_side = true;
               break;
            }
         }
         if !has_hl_side {
            continue;
         }
         if row.num_legs <= 1 || row.modified_win_max_profit == 0 {
            mask_clear(&mut half_frame.full_mask, local_i);
            mask_clear(&mut half_frame.mod_mask, local_i);
            mask_set(&mut half_frame.stake_only_mask, local_i);
         } else {
            mask_clear(&mut half_frame.full_mask, local_i);
            mask_set(&mut half_frame.mod_mask, local_i);
            mask_clear(&mut half_frame.stake_only_mask, local_i);
         }
      }
      push_frame_drop(
         &mut half_frame,
         target_global_leg_idx,
         DROP_KIND_MARKET_HALF_LOST,
         hw_side,
      );
      out_children[out_len] = half_frame;
      out_len += 1;
   }

   // 3. Push Push child if target market can Push and isn't already identical to Cancel.
   let emitted_cancel = touching_result_rows >= 1;
   if info.has_push && !(emitted_cancel && !has_other_market_on_result) {
      let mut push_frame = *cur;
      for local_i in 0..island_len {
         if !mask_get(&cur.full_mask, local_i) && !mask_get(&cur.mod_mask, local_i) {
            continue;
         }
         let row = get_row(local_i)?;
         let mut touches_mkt = false;
         for l in 0..(row.num_legs as u32) {
            let leg = get_leg(row.leg_start + l)?;
            if same_market_key(&leg, target) {
               touches_mkt = true;
               break;
            }
         }
         if !touches_mkt {
            continue;
         }
         if row.num_legs <= 1 || row.modified_win_max_profit == 0 {
            mask_clear(&mut push_frame.full_mask, local_i);
            mask_clear(&mut push_frame.mod_mask, local_i);
            mask_set(&mut push_frame.stake_only_mask, local_i);
         } else {
            mask_clear(&mut push_frame.full_mask, local_i);
            mask_set(&mut push_frame.mod_mask, local_i);
            mask_clear(&mut push_frame.stake_only_mask, local_i);
         }
      }
      push_frame_drop(
         &mut push_frame,
         target_global_leg_idx,
         DROP_KIND_MARKET_PUSH,
         0,
      );
      out_children[out_len] = push_frame;
      out_len += 1;
   }

   // 4. Push Result-PDA-scoped Cancel child LAST (pops FIRST) if any alive row shares `target`'s Result PDA.
   if emitted_cancel {
      let mut cancel_frame = *cur;
      for local_i in 0..island_len {
         if !mask_get(&cur.full_mask, local_i) && !mask_get(&cur.mod_mask, local_i) {
            continue;
         }
         let row = get_row(local_i)?;
         let mut touches_result = false;
         let mut all_legs_share_result = true;
         for l in 0..(row.num_legs as u32) {
            let leg = get_leg(row.leg_start + l)?;
            if leg_shares_result_pda(&leg, target) {
               touches_result = true;
            } else {
               all_legs_share_result = false;
            }
         }
         if !touches_result {
            continue;
         }
         if all_legs_share_result || row.modified_win_max_profit == 0 {
            mask_clear(&mut cancel_frame.full_mask, local_i);
            mask_clear(&mut cancel_frame.mod_mask, local_i);
            mask_set(&mut cancel_frame.stake_only_mask, local_i);
         } else {
            mask_clear(&mut cancel_frame.full_mask, local_i);
            mask_set(&mut cancel_frame.mod_mask, local_i);
            mask_clear(&mut cancel_frame.stake_only_mask, local_i);
         }
      }
      push_frame_drop(
         &mut cancel_frame,
         target_global_leg_idx,
         DROP_KIND_EVENT_CANCEL,
         0,
      );
      out_children[out_len] = cancel_frame;
      out_len += 1;
   }

   Ok(out_len)
}

#[inline(always)]
fn non_full_row_payout<FL>(
   cur: &StackFrame,
   row: &BookRow,
   in_stake_only: bool,
   session_ts: u64,
   get_leg: &mut FL,
) -> Result<u64, ProgramError>
where
   FL: FnMut(u32) -> Result<BookLeg, ProgramError>,
{
   if in_stake_only {
      return Ok(row.stake);
   }
   let mod_p = eval_mod_row_profit(cur, row, session_ts, get_leg)?;
   row.stake
      .checked_add(mod_p)
      .ok_or(ProgramError::ArithmeticOverflow)
}

#[inline(always)]
fn row_cancel_contrib(row: &BookRow, all_legs_share_target_pda: bool) -> Result<u64, ProgramError> {
   if all_legs_share_target_pda {
      Ok(row.stake)
   } else {
      row.stake
         .checked_add(row.modified_win_max_profit)
         .ok_or(ProgramError::ArithmeticOverflow)
   }
}

/// Evaluate `LeafEventGrid` on a stack-local 83-cell `FixedScorelineGrid` for `(operator_idx, event_id, period)`.
/// Returns `max(grid_peak, cancel_total) + other_extra` under total-payout semantics.
#[inline(never)]
pub fn eval_leaf_event_grid<FR, FL>(
   cur: &StackFrame,
   island_len: usize,
   target_op_idx: u8,
   target_event: &EventId,
   target_period: u8,
   session_ts: u64,
   mut get_row: FR,
   mut get_leg: FL,
) -> Result<u64, ProgramError>
where
   FR: FnMut(usize) -> Result<BookRow, ProgramError>,
   FL: FnMut(u32) -> Result<BookLeg, ProgramError>,
{
   let mut cells = [0u64; FIXED_GRID_CELLS];
   let mut cancel_total = 0u64;
   let mut other_extra = 0u64;
   let mut elig_legs = [(0u16, 0u8); MAX_RFQ_PARLAY_LEGS];

   for local_i in 0..island_len {
      let in_full = mask_get(&cur.full_mask, local_i);
      let in_mod = mask_get(&cur.mod_mask, local_i);
      let in_stake_only = mask_get(&cur.stake_only_mask, local_i);
      if !in_full && !in_mod && !in_stake_only {
         continue;
      }
      let row = get_row(local_i)?;
      if !in_full {
         let payout = non_full_row_payout(cur, &row, in_stake_only, session_ts, &mut get_leg)?;
         other_extra = other_extra
            .checked_add(payout)
            .ok_or(ProgramError::ArithmeticOverflow)?;
         continue;
      }

      let n_legs = row.num_legs as usize;
      if unlikely(n_legs == 0 || n_legs > MAX_RFQ_PARLAY_LEGS) {
         return Err(ProgramError::InvalidAccountData);
      }
      let mut has_live_multi_risk = false;
      let mut all_legs_share_target_pda = true;
      let mut n_elig = 0usize;
      let mut single_is_rb = false;
      for l in 0..n_legs {
         let leg = get_leg(row.leg_start + l as u32)?;
         if l == 0 {
            single_is_rb = leg_is_rollbackable(&leg, session_ts);
         }
         if leg.operator_idx == target_op_idx
            && leg.event_id.eq(target_event)
            && leg.period == target_period
         {
            if n_legs > 1 && leg_is_rollbackable(&leg, session_ts) {
               has_live_multi_risk = true;
            }
            if fixed_grid_market_eligible(leg.event_id.sport, leg.period, leg.player, leg.mkt) {
               elig_legs[n_elig] = (leg.mkt, leg.side);
               n_elig += 1;
            }
            if !market_uses_event_result_parts(leg.event_id.sport, leg.period, leg.player, leg.mkt)
            {
               all_legs_share_target_pda = false;
            }
         } else {
            all_legs_share_target_pda = false;
         }
      }

      let gross = row
         .stake
         .checked_add(row.reserved_profit)
         .ok_or(ProgramError::ArithmeticOverflow)?;

      if n_elig == 0 || has_live_multi_risk {
         other_extra = other_extra
            .checked_add(gross)
            .ok_or(ProgramError::ArithmeticOverflow)?;
         continue;
      }

      let cancel_contrib = row_cancel_contrib(&row, all_legs_share_target_pda)?;
      cancel_total = cancel_total
         .checked_add(cancel_contrib)
         .ok_or(ProgramError::ArithmeticOverflow)?;

      if n_legs == 1 {
         let (leg_mkt, leg_side) = elig_legs[0];
         for idx in 0..FIXED_GRID_CELLS {
            let (h, a) = fixed_grid_rep_score(idx);
            let res = evaluate_score_market(leg_mkt, leg_side, h, a)?;
            let contrib =
               single_payout_for_result_ceil(res, row.stake, row.reserved_profit, single_is_rb);
            cells[idx] = cells[idx]
               .checked_add(contrib)
               .ok_or(ProgramError::ArithmeticOverflow)?;
         }
      } else {
         for idx in 0..FIXED_GRID_CELLS {
            let (h, a) = fixed_grid_rep_score(idx);
            let mut alive = true;
            for &(leg_mkt, leg_side) in &elig_legs[..n_elig] {
               if evaluate_score_market(leg_mkt, leg_side, h, a)? == BetResult::Lost {
                  alive = false;
                  break;
               }
            }
            if alive {
               cells[idx] = cells[idx]
                  .checked_add(gross)
                  .ok_or(ProgramError::ArithmeticOverflow)?;
            }
         }
      }
   }

   let mut peak = cancel_total;
   for &v in &cells {
      if v > peak {
         peak = v;
      }
   }
   peak
      .checked_add(other_extra)
      .ok_or(ProgramError::ArithmeticOverflow)
}

#[inline(always)]
fn try_insert_cut(cuts: &mut [i16; MAX_LEAF_STAIRCASE_CUTS], len: &mut usize, cut: i16) -> bool {
   match find_cut(cuts, *len, cut) {
      Ok(_) => true,
      Err(pos) => {
         if *len >= MAX_LEAF_STAIRCASE_CUTS {
            return false;
         }
         let mut i = *len;
         while i > pos {
            cuts[i] = cuts[i - 1];
            i -= 1;
         }
         cuts[pos] = cut;
         *len += 1;
         true
      }
   }
}

/// Evaluate `LeafEventStaircase` on a stack-local 2D Margin x Total staircase (up to 12x12 cuts = 169 cells)
/// for `(operator_idx, event_id, period)`. Nets spreads, ML, 1X2, totals, and SGPs across lines in 1 op.
#[inline(never)]
pub fn eval_leaf_event_staircase<FR, FL>(
   cur: &StackFrame,
   island_len: usize,
   target_op_idx: u8,
   target_event: &EventId,
   target_period: u8,
   session_ts: u64,
   mut get_row: FR,
   mut get_leg: FL,
) -> Result<u64, ProgramError>
where
   FR: FnMut(usize) -> Result<BookRow, ProgramError>,
   FL: FnMut(u32) -> Result<BookLeg, ProgramError>,
{
   let mut m_cuts = [0i16; MAX_LEAF_STAIRCASE_CUTS];
   let mut m_len = 0usize;
   let mut t_cuts = [0i16; MAX_LEAF_STAIRCASE_CUTS];
   let mut t_len = 0usize;
   // Compact (mkt, side) of the row's staircase-eligible legs on the target event: keeps this
   // frame under the SBF 4 KB cap, and only these legs are evaluated per cell.
   let mut elig_legs = [(0u16, 0u8); MAX_RFQ_PARLAY_LEGS];

   // Pass 1: collect unique sorted margin & total cutpoints for eligible `full_mask` rows.
   for local_i in 0..island_len {
      if !mask_get(&cur.full_mask, local_i) {
         continue;
      }
      let row = get_row(local_i)?;
      let n_legs = row.num_legs as usize;
      if unlikely(n_legs == 0 || n_legs > MAX_RFQ_PARLAY_LEGS) {
         return Err(ProgramError::InvalidAccountData);
      }
      let mut has_live_multi_risk = false;
      let mut tmp_m = m_cuts;
      let mut tmp_m_len = m_len;
      let mut tmp_t = t_cuts;
      let mut tmp_t_len = t_len;
      let mut fits = true;
      let mut any_eligible = false;

      for l in 0..n_legs {
         let leg = get_leg(row.leg_start + l as u32)?;
         if leg.operator_idx == target_op_idx
            && leg.event_id.eq(target_event)
            && leg.period == target_period
         {
            if n_legs > 1 && leg_is_rollbackable(&leg, session_ts) {
               has_live_multi_risk = true;
            }
            if let Some(cuts) =
               staircase_cuts_for_market(leg.event_id.sport, leg.period, leg.player, leg.mkt)
            {
               any_eligible = true;
               for ci in 0..cuts.margin_len {
                  if !try_insert_cut(&mut tmp_m, &mut tmp_m_len, cuts.margin[ci]) {
                     fits = false;
                  }
               }
               for ci in 0..cuts.total_len {
                  if !try_insert_cut(&mut tmp_t, &mut tmp_t_len, cuts.total[ci]) {
                     fits = false;
                  }
               }
            }
         }
      }
      if any_eligible && !has_live_multi_risk && fits {
         m_cuts = tmp_m;
         m_len = tmp_m_len;
         t_cuts = tmp_t;
         t_len = tmp_t_len;
      }
   }

   let m_bands = m_len + 1;
   let t_bands = t_len + 1;
   let mut cells = [0u64; MAX_LEAF_STAIRCASE_CELLS];
   let mut cancel_total = 0u64;
   let mut other_extra = 0u64;

   // Pass 2: accumulate every alive row into the staircase cells, `cancel_total`, or `other_extra`.
   for local_i in 0..island_len {
      let in_full = mask_get(&cur.full_mask, local_i);
      let in_mod = mask_get(&cur.mod_mask, local_i);
      let in_stake_only = mask_get(&cur.stake_only_mask, local_i);
      if !in_full && !in_mod && !in_stake_only {
         continue;
      }
      let row = get_row(local_i)?;
      if !in_full {
         let payout = non_full_row_payout(cur, &row, in_stake_only, session_ts, &mut get_leg)?;
         other_extra = other_extra
            .checked_add(payout)
            .ok_or(ProgramError::ArithmeticOverflow)?;
         continue;
      }

      let n_legs = row.num_legs as usize;
      let mut has_live_multi_risk = false;
      let mut any_eligible = false;
      let mut all_legs_share_target_pda = true;
      let mut cuts_present = true;
      let mut n_elig = 0usize;
      let mut single_is_rb = false;
      for l in 0..n_legs {
         let leg = get_leg(row.leg_start + l as u32)?;
         if l == 0 {
            single_is_rb = leg_is_rollbackable(&leg, session_ts);
         }
         if leg.operator_idx == target_op_idx
            && leg.event_id.eq(target_event)
            && leg.period == target_period
         {
            if n_legs > 1 && leg_is_rollbackable(&leg, session_ts) {
               has_live_multi_risk = true;
            }
            if !market_uses_event_result_parts(leg.event_id.sport, leg.period, leg.player, leg.mkt)
            {
               all_legs_share_target_pda = false;
            }
            if let Some(cuts) =
               staircase_cuts_for_market(leg.event_id.sport, leg.period, leg.player, leg.mkt)
            {
               any_eligible = true;
               elig_legs[n_elig] = (leg.mkt, leg.side);
               n_elig += 1;
               for ci in 0..cuts.margin_len {
                  if find_cut(&m_cuts, m_len, cuts.margin[ci]).is_err() {
                     cuts_present = false;
                  }
               }
               for ci in 0..cuts.total_len {
                  if find_cut(&t_cuts, t_len, cuts.total[ci]).is_err() {
                     cuts_present = false;
                  }
               }
            }
         } else {
            all_legs_share_target_pda = false;
         }
      }

      let gross = row
         .stake
         .checked_add(row.reserved_profit)
         .ok_or(ProgramError::ArithmeticOverflow)?;

      if !any_eligible || has_live_multi_risk || !cuts_present {
         other_extra = other_extra
            .checked_add(gross)
            .ok_or(ProgramError::ArithmeticOverflow)?;
         continue;
      }

      let cancel_contrib = row_cancel_contrib(&row, all_legs_share_target_pda)?;
      cancel_total = cancel_total
         .checked_add(cancel_contrib)
         .ok_or(ProgramError::ArithmeticOverflow)?;

      if n_legs == 1 {
         let (leg_mkt, leg_side) = elig_legs[0];
         let is_rb = single_is_rb;
         for mi in 0..m_bands {
            let (m_lo, m_hi) = band_bounds(&m_cuts, m_len, mi, false);
            let m_rep = band_rep(m_lo, m_hi);
            for ti in 0..t_bands {
               let (t_lo, t_hi) = band_bounds(&t_cuts, t_len, ti, true);
               if is_impossible_2d_box(m_lo, m_hi, t_lo, t_hi) {
                  continue;
               }
               let t_rep = band_rep(t_lo, t_hi);
               let res = evaluate_margin_total_market(leg_mkt, leg_side, m_rep, t_rep)?;
               let contrib =
                  single_payout_for_result_ceil(res, row.stake, row.reserved_profit, is_rb);
               let c_idx = mi * t_bands + ti;
               cells[c_idx] = cells[c_idx]
                  .checked_add(contrib)
                  .ok_or(ProgramError::ArithmeticOverflow)?;
            }
         }
      } else {
         for mi in 0..m_bands {
            let (m_lo, m_hi) = band_bounds(&m_cuts, m_len, mi, false);
            let m_rep = band_rep(m_lo, m_hi);
            for ti in 0..t_bands {
               let (t_lo, t_hi) = band_bounds(&t_cuts, t_len, ti, true);
               if is_impossible_2d_box(m_lo, m_hi, t_lo, t_hi) {
                  continue;
               }
               let t_rep = band_rep(t_lo, t_hi);
               let mut alive = true;
               for &(leg_mkt, leg_side) in &elig_legs[..n_elig] {
                  if evaluate_margin_total_market(leg_mkt, leg_side, m_rep, t_rep)?
                     == BetResult::Lost
                  {
                     alive = false;
                     break;
                  }
               }
               if alive {
                  let c_idx = mi * t_bands + ti;
                  cells[c_idx] = cells[c_idx]
                     .checked_add(gross)
                     .ok_or(ProgramError::ArithmeticOverflow)?;
               }
            }
         }
      }
   }

   let mut peak = cancel_total;
   let num_cells = m_bands * t_bands;
   for &v in &cells[..num_cells] {
      if v > peak {
         peak = v;
      }
   }
   peak
      .checked_add(other_extra)
      .ok_or(ProgramError::ArithmeticOverflow)
}

/// Evaluate `LeafFightGrid` on a stack-local Combat grid (95 cells MMA / 164 cells Boxing)
/// for `(operator_idx, event_id, period)`. Nets ML, 3-way, DC, Goes Distance, Method, Fighter+Method,
/// Winning Round, Fighter+Round, Total Rounds O/U, and SGPs in 1 op.
#[inline(never)]
pub fn eval_leaf_fight_grid<FR, FL>(
   cur: &StackFrame,
   island_len: usize,
   target_op_idx: u8,
   target_event: &EventId,
   target_period: u8,
   session_ts: u64,
   mut get_row: FR,
   mut get_leg: FL,
) -> Result<u64, ProgramError>
where
   FR: FnMut(usize) -> Result<BookRow, ProgramError>,
   FL: FnMut(u32) -> Result<BookLeg, ProgramError>,
{
   let sport = target_event.sport;
   let n_cells = fight_grid_cell_count(sport);
   if unlikely(sport_family(sport, target_period) != SportFamily::Combat || n_cells == 0) {
      return Err(SpammError::MarketNotSplittable.into());
   }
   let mut cells = [0u64; MAX_FIGHT_GRID_CELLS];
   let mut cancel_total = 0u64;
   let mut other_extra = 0u64;
   let mut elig_legs = [(0u16, 0u8); MAX_RFQ_PARLAY_LEGS];

   for local_i in 0..island_len {
      let in_full = mask_get(&cur.full_mask, local_i);
      let in_mod = mask_get(&cur.mod_mask, local_i);
      let in_stake_only = mask_get(&cur.stake_only_mask, local_i);
      if !in_full && !in_mod && !in_stake_only {
         continue;
      }
      let row = get_row(local_i)?;
      if !in_full {
         let payout = non_full_row_payout(cur, &row, in_stake_only, session_ts, &mut get_leg)?;
         other_extra = other_extra
            .checked_add(payout)
            .ok_or(ProgramError::ArithmeticOverflow)?;
         continue;
      }

      let n_legs = row.num_legs as usize;
      if unlikely(n_legs == 0 || n_legs > MAX_RFQ_PARLAY_LEGS) {
         return Err(ProgramError::InvalidAccountData);
      }
      let mut has_live_multi_risk = false;
      let mut all_legs_share_target_pda = true;
      let mut n_elig = 0usize;
      let mut single_is_rb = false;
      for l in 0..n_legs {
         let leg = get_leg(row.leg_start + l as u32)?;
         if l == 0 {
            single_is_rb = leg_is_rollbackable(&leg, session_ts);
         }
         if leg.operator_idx == target_op_idx
            && leg.event_id.eq(target_event)
            && leg.period == target_period
         {
            if n_legs > 1 && leg_is_rollbackable(&leg, session_ts) {
               has_live_multi_risk = true;
            }
            if !market_uses_event_result_parts(leg.event_id.sport, leg.period, leg.player, leg.mkt)
            {
               all_legs_share_target_pda = false;
            }
            if fight_grid_market_eligible(
               leg.event_id.sport,
               leg.period,
               leg.player,
               leg.mkt,
               leg.side,
            ) {
               elig_legs[n_elig] = (leg.mkt, leg.side);
               n_elig += 1;
            }
         } else {
            all_legs_share_target_pda = false;
         }
      }

      let gross = row
         .stake
         .checked_add(row.reserved_profit)
         .ok_or(ProgramError::ArithmeticOverflow)?;

      if n_elig == 0 || has_live_multi_risk {
         other_extra = other_extra
            .checked_add(gross)
            .ok_or(ProgramError::ArithmeticOverflow)?;
         continue;
      }

      let cancel_contrib = row_cancel_contrib(&row, all_legs_share_target_pda)?;
      cancel_total = cancel_total
         .checked_add(cancel_contrib)
         .ok_or(ProgramError::ArithmeticOverflow)?;

      if n_legs == 1 {
         let (leg_mkt, leg_side) = elig_legs[0];
         for idx in 0..n_cells {
            let outcome = fight_grid_rep_outcome(sport, idx);
            let res = evaluate_fight_market(leg_mkt, leg_side, outcome)?;
            let contrib =
               single_payout_for_result_ceil(res, row.stake, row.reserved_profit, single_is_rb);
            cells[idx] = cells[idx]
               .checked_add(contrib)
               .ok_or(ProgramError::ArithmeticOverflow)?;
         }
      } else {
         for idx in 0..n_cells {
            let outcome = fight_grid_rep_outcome(sport, idx);
            let mut alive = true;
            for &(leg_mkt, leg_side) in &elig_legs[..n_elig] {
               if evaluate_fight_market(leg_mkt, leg_side, outcome)? == BetResult::Lost {
                  alive = false;
                  break;
               }
            }
            if alive {
               cells[idx] = cells[idx]
                  .checked_add(gross)
                  .ok_or(ProgramError::ArithmeticOverflow)?;
            }
         }
      }
   }

   let mut peak = cancel_total;
   for &v in &cells[..n_cells] {
      if v > peak {
         peak = v;
      }
   }
   peak
      .checked_add(other_extra)
      .ok_or(ProgramError::ArithmeticOverflow)
}

/// Evaluate `LeafCliques`: verify partition coverage + pairwise strict conflicts and return total payout.
///
/// Clique cost depends on whether conflicting pairs share a Result PDA:
/// - Shared Result PDA (Correct Score, 1X2, Combat rounds): outcomes either resolve (at most 1 winner)
///   or cancel together => `max(max_full, sum_cancel)`.
/// - Independent Result PDAs (e.g. distinct-player Nth Scorer `11100..=11199`): one player can win
///   while others are DNP/Cancelled => `sum_cancel + max(full - cancel)`.
#[inline(never)]
pub fn eval_leaf_cliques<FR, FL, FO>(
   cur: &StackFrame,
   island_len: usize,
   num_groups: usize,
   group_masks: &[[u64; ISLAND_MASK_WORDS]; MAX_CLIQUE_GROUPS],
   session_ts: u64,
   mut get_row: FR,
   mut get_leg: FL,
   mut is_op_approved: FO,
) -> Result<u64, ProgramError>
where
   FR: FnMut(usize) -> Result<BookRow, ProgramError>,
   FL: FnMut(u32) -> Result<BookLeg, ProgramError>,
   FO: FnMut(u8) -> Result<bool, ProgramError>,
{
   if unlikely(num_groups == 0 || num_groups > MAX_CLIQUE_GROUPS) {
      return Err(ProgramError::InvalidInstructionData);
   }

   let mut union = [0u64; 4];
   for g in 0..num_groups {
      for w in 0..4 {
         union[w] |= group_masks[g][w];
      }
   }
   for w in 0..4 {
      let alive = cur.full_mask[w] | cur.mod_mask[w];
      if unlikely((alive & !union[w]) != 0) {
         log!("eval_leaf_cliques: alive row omitted from clique groups");
         return Err(SpammError::ProofCoverageIncomplete.into());
      }
      if unlikely((union[w] & !alive) != 0) {
         log!("eval_leaf_cliques: group mask contains non-alive bit");
         return Err(ProgramError::InvalidInstructionData);
      }
   }

   let mut total = 0u64;
   for local_i in 0..island_len {
      if mask_get(&cur.stake_only_mask, local_i) {
         let row = get_row(local_i)?;
         total = total
            .checked_add(row.stake)
            .ok_or(ProgramError::ArithmeticOverflow)?;
      }
   }

   let mut members = [0u16; MAX_ISLAND_ROWS];
   for g in 0..num_groups {
      let mut m_len = 0usize;
      for local_i in 0..island_len {
         if mask_get(&group_masks[g], local_i) {
            members[m_len] = local_i as u16;
            m_len += 1;
         }
      }
      if m_len == 0 {
         continue;
      }
      if m_len == 1 {
         let idx = members[0] as usize;
         let row = get_row(idx)?;
         let cost = if mask_get(&cur.full_mask, idx) {
            row.stake
               .checked_add(row.reserved_profit)
               .ok_or(ProgramError::ArithmeticOverflow)?
         } else {
            let mod_p = eval_mod_row_profit(cur, &row, session_ts, &mut get_leg)?;
            row.stake
               .checked_add(mod_p)
               .ok_or(ProgramError::ArithmeticOverflow)?
         };
         total = total.checked_add(cost).ok_or(ProgramError::ArithmeticOverflow)?;
         continue;
      }

      let mut max_full = 0u64;
      let mut sum_cancel = 0u64;
      let mut max_profit_above_cancel = 0u64;
      let mut any_independent_cancel = false;
      for a_pos in 0..m_len {
         let a_idx = members[a_pos] as usize;
         if unlikely(!mask_get(&cur.full_mask, a_idx)) {
            log!("eval_leaf_cliques: mod_mask row cannot join multi-row clique");
            return Err(ProgramError::InvalidInstructionData);
         }
         let row_a = get_row(a_idx)?;
         let full_a = row_a
            .stake
            .checked_add(row_a.reserved_profit)
            .ok_or(ProgramError::ArithmeticOverflow)?;
         if full_a > max_full {
            max_full = full_a;
         }
         let cancel_a = if row_a.num_legs > 1 {
            row_a
               .stake
               .checked_add(row_a.modified_win_max_profit)
               .ok_or(ProgramError::ArithmeticOverflow)?
         } else {
            row_a.stake
         };
         let profit_above_cancel = full_a.saturating_sub(cancel_a);
         if profit_above_cancel > max_profit_above_cancel {
            max_profit_above_cancel = profit_above_cancel;
         }
         sum_cancel = sum_cancel
            .checked_add(cancel_a)
            .ok_or(ProgramError::ArithmeticOverflow)?;

         for b_pos in (a_pos + 1)..m_len {
            let b_idx = members[b_pos] as usize;
            let row_b = get_row(b_idx)?;
            let mut conflicts = false;
            let mut shared_pda_conflict = false;
            'pair: for la_i in 0..(row_a.num_legs as u32) {
               let la = get_leg(row_a.leg_start + la_i)?;
               if leg_is_rollbackable(&la, session_ts) || !is_op_approved(la.operator_idx)? {
                  continue;
               }
               for lb_i in 0..(row_b.num_legs as u32) {
                  let lb = get_leg(row_b.leg_start + lb_i)?;
                  if legs_strictly_conflict(&la, &lb, session_ts) {
                     conflicts = true;
                     if leg_shares_result_pda(&la, &lb) {
                        shared_pda_conflict = true;
                        break 'pair;
                     }
                  }
               }
            }
            if unlikely(!conflicts) {
               log!("eval_leaf_cliques: clique pair does not strictly conflict");
               return Err(SpammError::MarketNotSplittable.into());
            }
            if !shared_pda_conflict {
               any_independent_cancel = true;
            }
         }
      }
      let group_cost = if any_independent_cancel {
         sum_cancel
            .checked_add(max_profit_above_cancel)
            .ok_or(ProgramError::ArithmeticOverflow)?
      } else {
         core::cmp::max(max_full, sum_cancel)
      };
      total = total
         .checked_add(group_cost)
         .ok_or(ProgramError::ArithmeticOverflow)?;
   }

   Ok(total)
}
