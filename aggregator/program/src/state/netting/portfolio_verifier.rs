//! Pure Mode 1 DFS proof verifier math (shared between `step_verify_tree` and native fuzzing).

use pinocchio::{error::ProgramError, hint::unlikely};
use pinocchio_log::log;

use crate::{
   constants::{MAX_RFQ_PARLAY_LEGS, ODDS_SCALE},
   errors::SpammError,
   state::{
      grading::account_result::{
         FightOutcome, evaluate_fight_market, evaluate_score_market, market_uses_event_result_parts,
      },
      ids::{EventId, SOCCER, SportFamily, sport_family},
      netting::{
         account_portfolio::{
            BOOK_ROW_FLAG_IS_NEGATED, BookLeg, BookRow, DROP_KIND_EVENT_CANCEL,
            DROP_KIND_LIVE_ROLLBACK, DROP_KIND_MARKET_HALF_LOST, DROP_KIND_MARKET_PUSH,
            DROP_KIND_MARKET_WIN, ISLAND_MASK_WORDS, MAX_CLIQUE_GROUPS, MAX_FRAME_DROPS,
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

/// Max cutpoints per axis in Mode 1 `LeafEventStaircase` (17 x 17 = 289 stack cells).
pub const MAX_LEAF_STAIRCASE_CUTS: usize = 16;
pub const MAX_LEAF_STAIRCASE_BANDS: usize = MAX_LEAF_STAIRCASE_CUTS + 1;
pub const MAX_LEAF_STAIRCASE_CELLS: usize = MAX_LEAF_STAIRCASE_BANDS * MAX_LEAF_STAIRCASE_BANDS;
/// Max cells evaluated in a single `LeafGridChunk` op (keeps stack buffer at 512 bytes).
pub const MAX_LEAF_CHUNK_CELLS: usize = 64;

const STAIRCASE_AXIS_BOTH: u8 = 0;
const STAIRCASE_AXIS_MARGIN: u8 = 1;
const STAIRCASE_AXIS_TOTAL: u8 = 2;

/// Which `(margin, total)` axis a staircase-eligible market outcome depends on.
#[inline(always)]
fn staircase_market_axis(mkt: u16) -> u8 {
   match mkt {
      0 | 1 | 5 | 100..=499 => STAIRCASE_AXIS_MARGIN,
      51..=99 | 1000..=1999 => STAIRCASE_AXIS_TOTAL,
      _ => STAIRCASE_AXIS_BOTH,
   }
}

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
   // Require `uses_event` for 2-sided markets (conservatively exclude 2-sided `MarketResultPda` markets).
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
   is_negated: bool,
   legs: &[BookLeg],
) -> Result<(u64, bool), ProgramError> {
   if is_negated {
      let mut is_multi_event = false;
      if legs.len() > 1 {
         let first_event = legs[0].event_id;
         for leg in &legs[1..] {
            if !leg.event_id.eq(&first_event) {
               is_multi_event = true;
               break;
            }
         }
      }
      return Ok((0, is_multi_event));
   }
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
            .checked_mul(core::cmp::max(leg.odds_scaled as u128, ODDS_SCALE))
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
         .checked_mul(core::cmp::max(leg.odds_scaled as u128, ODDS_SCALE))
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

/// True if `leg` strictly evaluates to `Won` for every integer margin in `[m_lo, m_hi]`.
#[inline(always)]
fn leg_wins_on_margin_bounds(leg: &BookLeg, m_lo: Option<i32>, m_hi: Option<i32>) -> bool {
   if leg.player != 0 {
      return false;
   }
   match leg.mkt {
      0 if leg.event_id.sport != SOCCER => match leg.side {
         0 => m_lo.is_some_and(|l| l >= 1),
         1 => m_hi.is_some_and(|h| h <= -1),
         _ => false,
      },
      1 => match leg.side {
         0 => m_lo.is_some_and(|l| l >= 1),
         1 => m_hi.is_some_and(|h| h <= -1),
         2 => m_lo == Some(0) && m_hi == Some(0),
         _ => false,
      },
      5 => match leg.side {
         0 => m_hi.is_some_and(|h| h <= 0),
         1 => m_lo.is_some_and(|l| l >= 0),
         2 => m_lo.is_some_and(|l| l >= 1) || m_hi.is_some_and(|h| h <= -1),
         _ => false,
      },
      100..=299 => {
         let leg_lh = (leg.mkt as i32) - 200;
         match leg.side {
            0 => m_lo.is_some_and(|l| 2 * l + leg_lh > 0),
            1 => m_hi.is_some_and(|h| 2 * h + leg_lh < 0),
            _ => false,
         }
      }
      _ => false,
   }
}

/// True if `leg` strictly evaluates to `Won` for every integer total in `[t_lo, t_hi]`.
#[inline(always)]
fn leg_wins_on_total_bounds(leg: &BookLeg, t_lo: Option<i32>, t_hi: Option<i32>) -> bool {
   if leg.player != 0 || !(1000..=1999).contains(&leg.mkt) {
      return false;
   }
   let leg_lh = (leg.mkt - 1000) as i32;
   match leg.side {
      0 => t_lo.is_some_and(|l| 2 * l > leg_lh),
      1 => t_hi.is_some_and(|h| 2 * h < leg_lh),
      _ => false,
   }
}

#[inline(always)]
pub fn leg_wins_on_split(leg: &BookLeg, target: &BookLeg, win_side: u8) -> bool {
   if same_market_key(leg, target) {
      return leg.side == win_side;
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
      if leg_wins_on_margin_bounds(leg, m_lo, m_hi) {
         return true;
      }
   }
   if let Some((t_lo, t_hi)) = target_total_bounds(target, win_side) {
      if leg_wins_on_total_bounds(leg, t_lo, t_hi) {
         return true;
      }
   }
   false
}

/// Check if `leg` is already strictly won by an ancestor `DROP_KIND_MARKET_WIN` entry in `cur`.
#[inline(always)]
fn leg_won_in_drops(
   cur: &StackFrame,
   win_drop_legs: &[BookLeg; MAX_FRAME_DROPS],
   win_drop_sides: &[u8; MAX_FRAME_DROPS],
   win_count: usize,
   leg: &BookLeg,
) -> bool {
   let _ = cur;
   for d in 0..win_count {
      if leg_wins_on_split(leg, &win_drop_legs[d], win_drop_sides[d]) {
         return true;
      }
   }
   false
}

#[inline(always)]
fn load_frame_win_drops<FL>(
   cur: &StackFrame,
   get_leg: &mut FL,
   win_drop_legs: &mut [BookLeg; MAX_FRAME_DROPS],
   win_drop_sides: &mut [u8; MAX_FRAME_DROPS],
) -> Result<usize, ProgramError>
where
   FL: FnMut(u32) -> Result<BookLeg, ProgramError>,
{
   let n_drops = cur.num_drops as usize;
   let mut wc = 0usize;
   for d in 0..n_drops {
      let meta = cur.drop_meta[d];
      if unpack_drop_kind(meta) == DROP_KIND_MARKET_WIN {
         win_drop_legs[wc] = get_leg(cur.drop_legs[d])?;
         win_drop_sides[wc] = unpack_drop_win_side(meta);
         wc += 1;
      }
   }
   Ok(wc)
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
            .checked_mul(core::cmp::max(leg.odds_scaled as u128, ODDS_SCALE))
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
   for w in 0..ISLAND_MASK_WORDS {
      let base = w << 6;
      if base >= island_len {
         break;
      }
      let full_w = cur.full_mask[w];
      let mod_w = cur.mod_mask[w];
      let stake_w = cur.stake_only_mask[w];
      let mut bits = full_w | mod_w | stake_w;
      while bits != 0 {
         let tz = bits.trailing_zeros() as usize;
         bits &= bits - 1;
         let li = base + tz;
         if li >= island_len {
            break;
         }
         let bit = 1u64 << tz;
         let row = get_row(li)?;
         let add = if (full_w & bit) != 0 {
            row.stake
               .checked_add(row.reserved_profit)
               .ok_or(ProgramError::ArithmeticOverflow)?
         } else if (mod_w & bit) != 0 {
            let mod_p = eval_mod_row_profit(cur, &row, session_ts, &mut get_leg)?;
            row.stake
               .checked_add(mod_p)
               .ok_or(ProgramError::ArithmeticOverflow)?
         } else {
            row.stake
         };
         sum = sum.checked_add(add).ok_or(ProgramError::ArithmeticOverflow)?;
      }
   }
   Ok(sum)
}

/// Evaluate `SplitMarket` children for `cur` on `target`, pushing onto `out_children[..*out_len]`
/// in LIFO stack order (extra children pushed first so side `0` pops first).
/// Single-pass over `(row, leg)` updates all outcome, half, push, and cancel child frames in place.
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
   let num_sides = info.num_sides as usize;
   let has_half = info.quarter_half_win_side.is_some();
   let half_slot = num_sides;
   let push_slot = half_slot + usize::from(has_half);
   let cancel_slot = push_slot + usize::from(info.has_push);

   for slot in 0..=cancel_slot {
      out_children[slot] = *cur;
   }

   let target_is_scoreline = matches!(
      sport_family(target.event_id.sport, target.period),
      SportFamily::ScorelineLow | SportFamily::ScorelineHigh
   );
   let all_sides_mask = (1u16 << num_sides) - 1;
   let mut any_live_downgraded = [false; 9];
   let mut any_neg_progressed = [false; 9];
   let mut touching_result_rows = 0usize;
   let mut has_other_market_on_result = false;
   let mut win_drop_legs = [BookLeg::ZERO; MAX_FRAME_DROPS];
   let mut win_drop_sides = [0u8; MAX_FRAME_DROPS];
   let mut win_drops_loaded = false;
   let mut win_drop_count = 0usize;

   for w in 0..ISLAND_MASK_WORDS {
      let base = w << 6;
      if base >= island_len {
         break;
      }
      let mut bits = cur.full_mask[w] | cur.mod_mask[w];
      while bits != 0 {
         let tz = bits.trailing_zeros() as usize;
         bits &= bits - 1;
         let local_i = base + tz;
         if local_i >= island_len {
            break;
         }
         let row = get_row(local_i)?;
      if (row.flags & BOOK_ROW_FLAG_IS_NEGATED) != 0 {
         if !mask_get(&cur.full_mask, local_i) {
            continue;
         }
         if !win_drops_loaded {
            win_drop_count = load_frame_win_drops(
               cur,
               &mut get_leg,
               &mut win_drop_legs,
               &mut win_drop_sides,
            )?;
            win_drops_loaded = true;
         }
         let mut neg_touches_result = false;
         let mut neg_touches_mkt = false;
         let mut neg_loses_mask = 0u16;
         let mut neg_wins_mask = 0u16;
         let mut row_any_rb = false;

         for l in 0..(row.num_legs as u32) {
            let leg = get_leg(row.leg_start + l)?;
            if leg_is_rollbackable(&leg, session_ts) {
               row_any_rb = true;
            }
            if leg.operator_idx != target.operator_idx
               || !leg.event_id.eq(&target.event_id)
               || leg.period != target.period
            {
               continue;
            }
            let same_mkt = leg.player == target.player && leg.mkt == target.mkt;
            if leg_shares_result_pda(&leg, target) {
               neg_touches_result = true;
               if !same_mkt {
                  has_other_market_on_result = true;
               }
            }
            if same_mkt {
               neg_touches_mkt = true;
               let win_bit = if (leg.side as usize) < num_sides {
                  1u16 << (leg.side as usize)
               } else {
                  0
               };
               neg_wins_mask |= win_bit;
               neg_loses_mask |= all_sides_mask & !win_bit;
            } else if target_is_scoreline {
               for s in 0..num_sides {
                  let bit = 1u16 << s;
                  if leg_loses_on_split(&leg, target, s as u8) {
                     neg_loses_mask |= bit;
                  } else if leg_wins_on_split(&leg, target, s as u8) {
                     neg_wins_mask |= bit;
                  }
               }
            }
         }

         if neg_touches_result {
            touching_result_rows += 1;
            mask_clear(&mut out_children[cancel_slot].full_mask, local_i);
            mask_clear(&mut out_children[cancel_slot].mod_mask, local_i);
            mask_set(&mut out_children[cancel_slot].stake_only_mask, local_i);
         }
         if has_half && neg_touches_mkt {
            mask_clear(&mut out_children[half_slot].full_mask, local_i);
            mask_clear(&mut out_children[half_slot].mod_mask, local_i);
            mask_set(&mut out_children[half_slot].stake_only_mask, local_i);
         }
         if info.has_push && neg_touches_mkt {
            mask_clear(&mut out_children[push_slot].full_mask, local_i);
            mask_clear(&mut out_children[push_slot].mod_mask, local_i);
            mask_set(&mut out_children[push_slot].stake_only_mask, local_i);
         }

         for s in 0..num_sides {
            let bit = 1u16 << s;
            let slot = num_sides - 1 - s;
            if (neg_loses_mask & bit) != 0 {
               // At least one leg lost on side s => negated parlay wins (stays in full_mask).
               continue;
            }
            if (neg_wins_mask & bit) != 0 {
               let mut all_legs_won = true;
               for l in 0..(row.num_legs as u32) {
                  let leg = get_leg(row.leg_start + l)?;
                  if !leg_wins_on_split(&leg, target, s as u8)
                     && !leg_won_in_drops(cur, &win_drop_legs, &win_drop_sides, win_drop_count, &leg)
                  {
                     all_legs_won = false;
                     break;
                  }
               }
               if all_legs_won {
                  if !row_any_rb {
                     mask_clear(&mut out_children[slot].full_mask, local_i);
                     mask_clear(&mut out_children[slot].mod_mask, local_i);
                     mask_clear(&mut out_children[slot].stake_only_mask, local_i);
                  } else {
                     mask_clear(&mut out_children[slot].full_mask, local_i);
                     mask_clear(&mut out_children[slot].mod_mask, local_i);
                     mask_set(&mut out_children[slot].stake_only_mask, local_i);
                  }
               } else {
                  any_neg_progressed[s] = true;
               }
            }
         }
         continue;
      }
      let mut killed_firm_mask = 0u16;
      let mut killed_rb_mask = 0u16;
      let mut touches_result = false;
      let mut all_legs_share_result = true;
      let mut touches_mkt = false;
      let mut has_hl_side = false;

      for l in 0..(row.num_legs as u32) {
         let leg = get_leg(row.leg_start + l)?;
         if leg.operator_idx != target.operator_idx
            || !leg.event_id.eq(&target.event_id)
            || leg.period != target.period
         {
            all_legs_share_result = false;
            continue;
         }

         let same_mkt = leg.player == target.player && leg.mkt == target.mkt;
         if leg_shares_result_pda(&leg, target) {
            touches_result = true;
            if !same_mkt {
               has_other_market_on_result = true;
            }
         } else {
            all_legs_share_result = false;
         }

         if same_mkt {
            touches_mkt = true;
            if let Some(hw_side) = info.quarter_half_win_side {
               if leg.side != hw_side {
                  has_hl_side = true;
               }
            }
            let lose_mask = if (leg.side as usize) < num_sides {
               all_sides_mask & !(1u16 << (leg.side as usize))
            } else {
               all_sides_mask
            };
            if !leg_is_rollbackable(&leg, session_ts) {
               killed_firm_mask |= lose_mask;
            } else {
               killed_rb_mask |= lose_mask;
            }
         } else if target_is_scoreline {
            let is_rb = leg_is_rollbackable(&leg, session_ts);
            for s in 0..num_sides {
               let bit = 1u16 << s;
               if (killed_firm_mask & bit) != 0 {
                  continue;
               }
               if leg_loses_on_split(&leg, target, s as u8) {
                  if !is_rb {
                     killed_firm_mask |= bit;
                  } else {
                     killed_rb_mask |= bit;
                  }
               }
            }
         }
      }

      if touches_result {
         touching_result_rows += 1;
      }

      let downgrade_to_stake_only = row.num_legs <= 1 || row.modified_win_max_profit == 0;
      for s in 0..num_sides {
         let bit = 1u16 << s;
         let slot = num_sides - 1 - s;
         if (killed_firm_mask & bit) != 0 {
            mask_clear(&mut out_children[slot].full_mask, local_i);
            mask_clear(&mut out_children[slot].mod_mask, local_i);
            mask_clear(&mut out_children[slot].stake_only_mask, local_i);
         } else if (killed_rb_mask & bit) != 0 {
            if downgrade_to_stake_only {
               mask_clear(&mut out_children[slot].full_mask, local_i);
               mask_clear(&mut out_children[slot].mod_mask, local_i);
               mask_set(&mut out_children[slot].stake_only_mask, local_i);
            } else {
               mask_clear(&mut out_children[slot].full_mask, local_i);
               mask_set(&mut out_children[slot].mod_mask, local_i);
               mask_clear(&mut out_children[slot].stake_only_mask, local_i);
               any_live_downgraded[s] = true;
            }
         }
      }

      if has_hl_side {
         if downgrade_to_stake_only {
            mask_clear(&mut out_children[half_slot].full_mask, local_i);
            mask_clear(&mut out_children[half_slot].mod_mask, local_i);
            mask_set(&mut out_children[half_slot].stake_only_mask, local_i);
         } else {
            mask_clear(&mut out_children[half_slot].full_mask, local_i);
            mask_set(&mut out_children[half_slot].mod_mask, local_i);
            mask_clear(&mut out_children[half_slot].stake_only_mask, local_i);
         }
      }

      if info.has_push && touches_mkt {
         if downgrade_to_stake_only {
            mask_clear(&mut out_children[push_slot].full_mask, local_i);
            mask_clear(&mut out_children[push_slot].mod_mask, local_i);
            mask_set(&mut out_children[push_slot].stake_only_mask, local_i);
         } else {
            mask_clear(&mut out_children[push_slot].full_mask, local_i);
            mask_set(&mut out_children[push_slot].mod_mask, local_i);
            mask_clear(&mut out_children[push_slot].stake_only_mask, local_i);
         }
      }

         if touches_result {
            if all_legs_share_result || row.modified_win_max_profit == 0 {
               mask_clear(&mut out_children[cancel_slot].full_mask, local_i);
               mask_clear(&mut out_children[cancel_slot].mod_mask, local_i);
               mask_set(&mut out_children[cancel_slot].stake_only_mask, local_i);
            } else {
               mask_clear(&mut out_children[cancel_slot].full_mask, local_i);
               mask_set(&mut out_children[cancel_slot].mod_mask, local_i);
               mask_clear(&mut out_children[cancel_slot].stake_only_mask, local_i);
            }
         }
      }
   }

   for s in 0..num_sides {
      if any_live_downgraded[s] {
         push_frame_drop(
            &mut out_children[num_sides - 1 - s],
            target_global_leg_idx,
            DROP_KIND_LIVE_ROLLBACK,
            s as u8,
         );
      }
      if any_neg_progressed[s] {
         push_frame_drop(
            &mut out_children[num_sides - 1 - s],
            target_global_leg_idx,
            DROP_KIND_MARKET_WIN,
            s as u8,
         );
      }
   }

   let mut out_len = num_sides;
   if let Some(hw_side) = info.quarter_half_win_side {
      push_frame_drop(
         &mut out_children[half_slot],
         target_global_leg_idx,
         DROP_KIND_MARKET_HALF_LOST,
         hw_side,
      );
      out_len += 1;
   }

   let emitted_cancel = touching_result_rows >= 1;
   if info.has_push && !(emitted_cancel && !has_other_market_on_result) {
      push_frame_drop(
         &mut out_children[push_slot],
         target_global_leg_idx,
         DROP_KIND_MARKET_PUSH,
         0,
      );
      out_len += 1;
   }

   if emitted_cancel {
      if cancel_slot != out_len {
         out_children[out_len] = out_children[cancel_slot];
      }
      push_frame_drop(
         &mut out_children[out_len],
         target_global_leg_idx,
         DROP_KIND_EVENT_CANCEL,
         0,
      );
      out_len += 1;
   }

   Ok(out_len)
}

#[inline(never)]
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

/// Shared `LeafEventGrid` evaluator over `[cell_start..cell_end)` using a stack buffer of `BUF` cells.
#[inline(never)]
fn eval_leaf_event_grid_range<const BUF: usize, FR, FL>(
   cur: &StackFrame,
   island_len: usize,
   target_op_idx: u8,
   target_event: &EventId,
   target_period: u8,
   session_ts: u64,
   cell_start: usize,
   cell_end: usize,
   mut get_row: FR,
   mut get_leg: FL,
) -> Result<(u64, u16), ProgramError>
where
   FR: FnMut(usize) -> Result<BookRow, ProgramError>,
   FL: FnMut(u32) -> Result<BookLeg, ProgramError>,
{
   let total_cells = FIXED_GRID_CELLS;
   if unlikely(
      cell_start >= cell_end
         || cell_end > total_cells
         || (cell_end - cell_start) > BUF,
   ) {
      return Err(ProgramError::InvalidInstructionData);
   }
   let chunk_len = cell_end - cell_start;
   let mut rep_scores = [(0u16, 0u16); BUF];
   for offset in 0..chunk_len {
      rep_scores[offset] = fixed_grid_rep_score(cell_start + offset);
   }
   let mut cells = [0u64; BUF];
   let mut cancel_total = 0u64;
   let mut other_extra = 0u64;
   let mut elig_legs = [(0u16, 0u8); MAX_RFQ_PARLAY_LEGS];

   for w in 0..ISLAND_MASK_WORDS {
      let base = w << 6;
      if base >= island_len {
         break;
      }
      let full_w = cur.full_mask[w];
      let mod_w = cur.mod_mask[w];
      let stake_w = cur.stake_only_mask[w];
      let mut bits = full_w | mod_w | stake_w;
      while bits != 0 {
         let tz = bits.trailing_zeros() as usize;
         bits &= bits - 1;
         let local_i = base + tz;
         if local_i >= island_len {
            break;
         }
         let bit = 1u64 << tz;
         let in_full = (full_w & bit) != 0;
         let in_stake_only = (stake_w & bit) != 0;
         let row = get_row(local_i)?;
      if !in_full {
         let payout = non_full_row_payout(cur, &row, in_stake_only, session_ts, &mut get_leg)?;
         other_extra = other_extra
            .checked_add(payout)
            .ok_or(ProgramError::ArithmeticOverflow)?;
         continue;
      }
      if (row.flags & BOOK_ROW_FLAG_IS_NEGATED) != 0 {
         let gross = row
            .stake
            .checked_add(row.reserved_profit)
            .ok_or(ProgramError::ArithmeticOverflow)?;
         other_extra = other_extra
            .checked_add(gross)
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
            if cell_start == 0
               && !market_uses_event_result_parts(leg.event_id.sport, leg.period, leg.player, leg.mkt)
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

      if cell_start == 0 {
         let cancel_contrib = row_cancel_contrib(&row, all_legs_share_target_pda)?;
         cancel_total = cancel_total
            .checked_add(cancel_contrib)
            .ok_or(ProgramError::ArithmeticOverflow)?;
      }

      if n_legs == 1 {
         let (leg_mkt, leg_side) = elig_legs[0];
         for offset in 0..chunk_len {
            let (h, a) = rep_scores[offset];
            let res = evaluate_score_market(leg_mkt, leg_side, h, a)?;
            let contrib =
               single_payout_for_result_ceil(res, row.stake, row.reserved_profit, single_is_rb);
            cells[offset] = cells[offset]
               .checked_add(contrib)
               .ok_or(ProgramError::ArithmeticOverflow)?;
         }
      } else {
         for offset in 0..chunk_len {
            let (h, a) = rep_scores[offset];
            let mut alive = true;
            for &(leg_mkt, leg_side) in &elig_legs[..n_elig] {
               if evaluate_score_market(leg_mkt, leg_side, h, a)? == BetResult::Lost {
                  alive = false;
                  break;
               }
            }
            if alive {
               cells[offset] = cells[offset]
                  .checked_add(gross)
                  .ok_or(ProgramError::ArithmeticOverflow)?;
            }
         }
      }
      }
   }

   let mut peak = if cell_start == 0 { cancel_total } else { 0 };
   for &v in &cells[..chunk_len] {
      if v > peak {
         peak = v;
      }
   }
   Ok((
      peak
         .checked_add(other_extra)
         .ok_or(ProgramError::ArithmeticOverflow)?,
      total_cells as u16,
   ))
}

/// Evaluate `LeafEventGrid` on a stack-local 83-cell `FixedScorelineGrid` for `(operator_idx, event_id, period)`.
/// Returns `max(grid_peak, cancel_total) + other_extra` under total-payout semantics.
#[inline(always)]
pub fn eval_leaf_event_grid<FR, FL>(
   cur: &StackFrame,
   island_len: usize,
   target_op_idx: u8,
   target_event: &EventId,
   target_period: u8,
   session_ts: u64,
   get_row: FR,
   get_leg: FL,
) -> Result<u64, ProgramError>
where
   FR: FnMut(usize) -> Result<BookRow, ProgramError>,
   FL: FnMut(u32) -> Result<BookLeg, ProgramError>,
{
   let (peak, _) = eval_leaf_event_grid_range::<FIXED_GRID_CELLS, _, _>(
      cur,
      island_len,
      target_op_idx,
      target_event,
      target_period,
      session_ts,
      0,
      FIXED_GRID_CELLS,
      get_row,
      get_leg,
   )?;
   Ok(peak)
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

/// Evaluate `LeafEventStaircase` on a stack-local 2D Margin x Total staircase (up to 16x16 cuts = 289 cells)
/// for `(operator_idx, event_id, period)`. Precomputes 1D axis representatives and valid-box bitmask once
/// before the row loop.
#[inline(never)]
fn collect_staircase_cuts<FR, FL>(
   cur: &StackFrame,
   island_len: usize,
   target_op_idx: u8,
   target_event: &EventId,
   target_period: u8,
   session_ts: u64,
   get_row: &mut FR,
   get_leg: &mut FL,
) -> Result<
   (
      [i16; MAX_LEAF_STAIRCASE_CUTS],
      usize,
      [i16; MAX_LEAF_STAIRCASE_CUTS],
      usize,
      bool,
   ),
   ProgramError,
>
where
   FR: FnMut(usize) -> Result<BookRow, ProgramError>,
   FL: FnMut(u32) -> Result<BookLeg, ProgramError>,
{
   let mut m_cuts = [0i16; MAX_LEAF_STAIRCASE_CUTS];
   let mut m_len = 0usize;
   let mut t_cuts = [0i16; MAX_LEAF_STAIRCASE_CUTS];
   let mut t_len = 0usize;
   let mut complete_no_overflow = true;

   for local_i in 0..island_len {
      if !mask_get(&cur.full_mask, local_i) {
         continue;
      }
      let row = get_row(local_i)?;
      if (row.flags & BOOK_ROW_FLAG_IS_NEGATED) != 0 {
         continue;
      }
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
      if any_eligible && !has_live_multi_risk {
         if fits {
            m_cuts = tmp_m;
            m_len = tmp_m_len;
            t_cuts = tmp_t;
            t_len = tmp_t_len;
            if m_len == MAX_LEAF_STAIRCASE_CUTS && t_len == MAX_LEAF_STAIRCASE_CUTS {
               complete_no_overflow = false;
               break;
            }
         } else {
            complete_no_overflow = false;
         }
      }
   }

   Ok((m_cuts, m_len, t_cuts, t_len, complete_no_overflow))
}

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
   let (m_cuts, m_len, t_cuts, t_len, _complete_no_overflow) = collect_staircase_cuts(
      cur,
      island_len,
      target_op_idx,
      target_event,
      target_period,
      session_ts,
      &mut get_row,
      &mut get_leg,
   )?;
   let mut elig_legs = [(0u16, 0u8); MAX_RFQ_PARLAY_LEGS];

   let m_bands = m_len + 1;
   let t_bands = t_len + 1;
   let mut m_reps = [0i32; MAX_LEAF_STAIRCASE_BANDS];
   let mut t_reps = [0i32; MAX_LEAF_STAIRCASE_BANDS];
   let mut cell_valid = [0u64; 5]; // 5 * 64 = 320 >= 289 cells
   for ti in 0..t_bands {
      let (t_lo, t_hi) = band_bounds(&t_cuts, t_len, ti, true);
      t_reps[ti] = band_rep(t_lo, t_hi);
   }
   for mi in 0..m_bands {
      let (m_lo, m_hi) = band_bounds(&m_cuts, m_len, mi, false);
      m_reps[mi] = band_rep(m_lo, m_hi);
      for ti in 0..t_bands {
         let (t_lo, t_hi) = band_bounds(&t_cuts, t_len, ti, true);
         if !is_impossible_2d_box(m_lo, m_hi, t_lo, t_hi) {
            let c_idx = mi * t_bands + ti;
            cell_valid[c_idx >> 6] |= 1u64 << (c_idx & 63);
         }
      }
   }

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
      if (row.flags & BOOK_ROW_FLAG_IS_NEGATED) != 0 {
         let gross = row
            .stake
            .checked_add(row.reserved_profit)
            .ok_or(ProgramError::ArithmeticOverflow)?;
         other_extra = other_extra
            .checked_add(gross)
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
            } else if !market_uses_event_result_parts(
               leg.event_id.sport,
               leg.period,
               leg.player,
               leg.mkt,
            ) {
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
         // Margin-only / total-only markets depend on just one axis; evaluate once per
         // band on that axis and reuse the payout across the other axis.
         let axis = staircase_market_axis(leg_mkt);
         if axis == STAIRCASE_AXIS_MARGIN {
            let t_rep = t_reps[0];
            for mi in 0..m_bands {
               let res = evaluate_margin_total_market(leg_mkt, leg_side, m_reps[mi], t_rep)?;
               let contrib =
                  single_payout_for_result_ceil(res, row.stake, row.reserved_profit, is_rb);
               if contrib == 0 {
                  continue;
               }
               let base = mi * t_bands;
               for ti in 0..t_bands {
                  let c_idx = base + ti;
                  if (cell_valid[c_idx >> 6] & (1u64 << (c_idx & 63))) == 0 {
                     continue;
                  }
                  cells[c_idx] = cells[c_idx]
                     .checked_add(contrib)
                     .ok_or(ProgramError::ArithmeticOverflow)?;
               }
            }
         } else if axis == STAIRCASE_AXIS_TOTAL {
            let m_rep = m_reps[0];
            for ti in 0..t_bands {
               let res = evaluate_margin_total_market(leg_mkt, leg_side, m_rep, t_reps[ti])?;
               let contrib =
                  single_payout_for_result_ceil(res, row.stake, row.reserved_profit, is_rb);
               if contrib == 0 {
                  continue;
               }
               for mi in 0..m_bands {
                  let c_idx = mi * t_bands + ti;
                  if (cell_valid[c_idx >> 6] & (1u64 << (c_idx & 63))) == 0 {
                     continue;
                  }
                  cells[c_idx] = cells[c_idx]
                     .checked_add(contrib)
                     .ok_or(ProgramError::ArithmeticOverflow)?;
               }
            }
         } else {
            for mi in 0..m_bands {
               let m_rep = m_reps[mi];
               let base = mi * t_bands;
               for ti in 0..t_bands {
                  let c_idx = base + ti;
                  if (cell_valid[c_idx >> 6] & (1u64 << (c_idx & 63))) == 0 {
                     continue;
                  }
                  let res = evaluate_margin_total_market(leg_mkt, leg_side, m_rep, t_reps[ti])?;
                  let contrib =
                     single_payout_for_result_ceil(res, row.stake, row.reserved_profit, is_rb);
                  cells[c_idx] = cells[c_idx]
                     .checked_add(contrib)
                     .ok_or(ProgramError::ArithmeticOverflow)?;
               }
            }
         }
      } else {
         for mi in 0..m_bands {
            let m_rep = m_reps[mi];
            let base = mi * t_bands;
            for ti in 0..t_bands {
               let c_idx = base + ti;
               if (cell_valid[c_idx >> 6] & (1u64 << (c_idx & 63))) == 0 {
                  continue;
               }
               let t_rep = t_reps[ti];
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

/// Shared `LeafFightGrid` evaluator over `[cell_start..cell_end)` using a stack buffer of `BUF` cells.
#[inline(never)]
fn eval_leaf_fight_grid_range<const BUF: usize, FR, FL>(
   cur: &StackFrame,
   island_len: usize,
   target_op_idx: u8,
   target_event: &EventId,
   target_period: u8,
   session_ts: u64,
   cell_start: usize,
   cell_end: usize,
   mut get_row: FR,
   mut get_leg: FL,
) -> Result<(u64, u16), ProgramError>
where
   FR: FnMut(usize) -> Result<BookRow, ProgramError>,
   FL: FnMut(u32) -> Result<BookLeg, ProgramError>,
{
   let sport = target_event.sport;
   let n_cells = fight_grid_cell_count(sport);
   if unlikely(sport_family(sport, target_period) != SportFamily::Combat || n_cells == 0) {
      return Err(SpammError::MarketNotSplittable.into());
   }
   if unlikely(
      cell_start >= cell_end
         || cell_end > n_cells
         || (cell_end - cell_start) > BUF,
   ) {
      return Err(ProgramError::InvalidInstructionData);
   }
   let chunk_len = cell_end - cell_start;
   let mut rep_outcomes = [FightOutcome {
      winner: 0,
      method: 0,
      round: 0,
      half: 0,
   }; BUF];
   for offset in 0..chunk_len {
      rep_outcomes[offset] = fight_grid_rep_outcome(sport, cell_start + offset);
   }
   let mut cells = [0u64; BUF];
   let mut cancel_total = 0u64;
   let mut other_extra = 0u64;
   let mut elig_legs = [(0u16, 0u8); MAX_RFQ_PARLAY_LEGS];

   for w in 0..ISLAND_MASK_WORDS {
      let base = w << 6;
      if base >= island_len {
         break;
      }
      let full_w = cur.full_mask[w];
      let mod_w = cur.mod_mask[w];
      let stake_w = cur.stake_only_mask[w];
      let mut bits = full_w | mod_w | stake_w;
      while bits != 0 {
         let tz = bits.trailing_zeros() as usize;
         bits &= bits - 1;
         let local_i = base + tz;
         if local_i >= island_len {
            break;
         }
         let bit = 1u64 << tz;
         let in_full = (full_w & bit) != 0;
         let in_stake_only = (stake_w & bit) != 0;
         let row = get_row(local_i)?;
      if !in_full {
         let payout = non_full_row_payout(cur, &row, in_stake_only, session_ts, &mut get_leg)?;
         other_extra = other_extra
            .checked_add(payout)
            .ok_or(ProgramError::ArithmeticOverflow)?;
         continue;
      }
      if (row.flags & BOOK_ROW_FLAG_IS_NEGATED) != 0 {
         let gross = row
            .stake
            .checked_add(row.reserved_profit)
            .ok_or(ProgramError::ArithmeticOverflow)?;
         other_extra = other_extra
            .checked_add(gross)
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
            if cell_start == 0
               && !market_uses_event_result_parts(leg.event_id.sport, leg.period, leg.player, leg.mkt)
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

      if cell_start == 0 {
         let cancel_contrib = row_cancel_contrib(&row, all_legs_share_target_pda)?;
         cancel_total = cancel_total
            .checked_add(cancel_contrib)
            .ok_or(ProgramError::ArithmeticOverflow)?;
      }

      if n_legs == 1 {
         let (leg_mkt, leg_side) = elig_legs[0];
         for offset in 0..chunk_len {
            let outcome = rep_outcomes[offset];
            let res = evaluate_fight_market(leg_mkt, leg_side, outcome)?;
            let contrib =
               single_payout_for_result_ceil(res, row.stake, row.reserved_profit, single_is_rb);
            cells[offset] = cells[offset]
               .checked_add(contrib)
               .ok_or(ProgramError::ArithmeticOverflow)?;
         }
      } else {
         for offset in 0..chunk_len {
            let outcome = rep_outcomes[offset];
            let mut alive = true;
            for &(leg_mkt, leg_side) in &elig_legs[..n_elig] {
               if evaluate_fight_market(leg_mkt, leg_side, outcome)? == BetResult::Lost {
                  alive = false;
                  break;
               }
            }
            if alive {
               cells[offset] = cells[offset]
                  .checked_add(gross)
                  .ok_or(ProgramError::ArithmeticOverflow)?;
            }
         }
      }
      }
   }

   let mut peak = if cell_start == 0 { cancel_total } else { 0 };
   for &v in &cells[..chunk_len] {
      if v > peak {
         peak = v;
      }
   }
   Ok((
      peak
         .checked_add(other_extra)
         .ok_or(ProgramError::ArithmeticOverflow)?,
      n_cells as u16,
   ))
}

/// Evaluate `LeafFightGrid` on a stack-local Combat grid (95 cells MMA / 164 cells Boxing)
/// for `(operator_idx, event_id, period)`. Nets ML, 3-way, DC, Goes Distance, Method, Fighter+Method,
/// Winning Round, Fighter+Round, Total Rounds O/U, and SGPs in 1 op.
#[inline(always)]
pub fn eval_leaf_fight_grid<FR, FL>(
   cur: &StackFrame,
   island_len: usize,
   target_op_idx: u8,
   target_event: &EventId,
   target_period: u8,
   session_ts: u64,
   get_row: FR,
   get_leg: FL,
) -> Result<u64, ProgramError>
where
   FR: FnMut(usize) -> Result<BookRow, ProgramError>,
   FL: FnMut(u32) -> Result<BookLeg, ProgramError>,
{
   let n_cells = fight_grid_cell_count(target_event.sport);
   let (peak, _) = eval_leaf_fight_grid_range::<MAX_FIGHT_GRID_CELLS, _, _>(
      cur,
      island_len,
      target_op_idx,
      target_event,
      target_period,
      session_ts,
      0,
      n_cells,
      get_row,
      get_leg,
   )?;
   Ok(peak)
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
   for w in 0..ISLAND_MASK_WORDS {
      let base = w << 6;
      if base >= island_len {
         break;
      }
      let mut bits = cur.stake_only_mask[w];
      while bits != 0 {
         let tz = bits.trailing_zeros() as usize;
         bits &= bits - 1;
         let local_i = base + tz;
         if local_i >= island_len {
            break;
         }
         let row = get_row(local_i)?;
         total = total
            .checked_add(row.stake)
            .ok_or(ProgramError::ArithmeticOverflow)?;
      }
   }

   let mut members = [0u16; MAX_ISLAND_ROWS];
   for g in 0..num_groups {
      let mut m_len = 0usize;
      for w in 0..ISLAND_MASK_WORDS {
         let base = w << 6;
         if base >= island_len {
            break;
         }
         let mut bits = group_masks[g][w];
         while bits != 0 {
            let tz = bits.trailing_zeros() as usize;
            bits &= bits - 1;
            let local_i = base + tz;
            if local_i >= island_len {
               break;
            }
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
            let a_neg = (row_a.flags & BOOK_ROW_FLAG_IS_NEGATED) != 0;
            let b_neg = (row_b.flags & BOOK_ROW_FLAG_IS_NEGATED) != 0;
            let mut conflicts = false;
            let mut shared_pda_conflict = false;
            if a_neg && b_neg {
               // Two negated parlays never strictly conflict (both win if a leg from each loses).
               conflicts = false;
            } else if a_neg || b_neg {
               // YES-superset vs NO-subset: every leg of N must match a leg of Y identically,
               // all legs of N must be approved, and both matched legs must be non-rollbackable.
               let (neg_row, yes_row) = if a_neg { (&row_a, &row_b) } else { (&row_b, &row_a) };
               let mut all_matched = true;
               for ln_i in 0..(neg_row.num_legs as u32) {
                  let ln = get_leg(neg_row.leg_start + ln_i)?;
                  if leg_is_rollbackable(&ln, session_ts) || !is_op_approved(ln.operator_idx)? {
                     all_matched = false;
                     break;
                  }
                  let mut found = false;
                  for ly_i in 0..(yes_row.num_legs as u32) {
                     let ly = get_leg(yes_row.leg_start + ly_i)?;
                     if same_market_key(&ln, &ly)
                        && ln.side == ly.side
                        && !leg_is_rollbackable(&ly, session_ts)
                     {
                        found = true;
                        break;
                     }
                  }
                  if !found {
                     all_matched = false;
                     break;
                  }
               }
               if all_matched {
                  conflicts = true;
                  shared_pda_conflict = false;
               }
            } else {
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

/// Chunked `LeafEventGrid` evaluator over `[cell_start..cell_end)` (`<= MAX_LEAF_CHUNK_CELLS` cells).
/// Returns `(chunk_peak_with_extra, FIXED_GRID_CELLS as u16)`.
#[inline(always)]
pub fn eval_leaf_event_grid_chunk<FR, FL>(
   cur: &StackFrame,
   island_len: usize,
   target_op_idx: u8,
   target_event: &EventId,
   target_period: u8,
   session_ts: u64,
   cell_start: usize,
   cell_end: usize,
   get_row: FR,
   get_leg: FL,
) -> Result<(u64, u16), ProgramError>
where
   FR: FnMut(usize) -> Result<BookRow, ProgramError>,
   FL: FnMut(u32) -> Result<BookLeg, ProgramError>,
{
   eval_leaf_event_grid_range::<MAX_LEAF_CHUNK_CELLS, _, _>(
      cur,
      island_len,
      target_op_idx,
      target_event,
      target_period,
      session_ts,
      cell_start,
      cell_end,
      get_row,
      get_leg,
   )
}

/// Chunked `LeafEventStaircase` evaluator over flattened cells `[cell_start..cell_end)`
/// (`<= MAX_LEAF_CHUNK_CELLS` cells). Returns `(chunk_peak_with_extra, total_cells as u16)`.
#[inline(never)]
pub fn eval_leaf_event_staircase_chunk<FR, FL>(
   cur: &StackFrame,
   island_len: usize,
   target_op_idx: u8,
   target_event: &EventId,
   target_period: u8,
   session_ts: u64,
   cell_start: usize,
   cell_end: usize,
   mut get_row: FR,
   mut get_leg: FL,
) -> Result<(u64, u16), ProgramError>
where
   FR: FnMut(usize) -> Result<BookRow, ProgramError>,
   FL: FnMut(u32) -> Result<BookLeg, ProgramError>,
{
   let (m_cuts, m_len, t_cuts, t_len, pass1_complete_no_overflow) = collect_staircase_cuts(
      cur,
      island_len,
      target_op_idx,
      target_event,
      target_period,
      session_ts,
      &mut get_row,
      &mut get_leg,
   )?;
   let mut elig_legs = [(0u16, 0u8, 0u8); MAX_RFQ_PARLAY_LEGS];

   let m_bands = m_len + 1;
   let t_bands = t_len + 1;
   let total_cells = m_bands * t_bands;
   if unlikely(
      cell_start >= cell_end
         || cell_end > total_cells
         || (cell_end - cell_start) > MAX_LEAF_CHUNK_CELLS,
   ) {
      return Err(ProgramError::InvalidInstructionData);
   }
   let chunk_len = cell_end - cell_start;

   let mut chunk_m = [0i32; MAX_LEAF_CHUNK_CELLS];
   let mut chunk_t = [0i32; MAX_LEAF_CHUNK_CELLS];
   let mut chunk_valid_mask = 0u64;

   // Precompute compact per-unique-mi and per-unique-ti bitmasks once for the chunk.
   let mut mi_band_to_slot = [u8::MAX; MAX_LEAF_STAIRCASE_BANDS];
   let mut mi_valid_mask = [0u64; MAX_LEAF_STAIRCASE_BANDS];
   let mut mi_rep_m = [0i32; MAX_LEAF_STAIRCASE_BANDS];
   let mut mi_rep_t = [0i32; MAX_LEAF_STAIRCASE_BANDS];
   let mut n_unique_mi = 0usize;

   let mut ti_band_to_slot = [u8::MAX; MAX_LEAF_STAIRCASE_BANDS];
   let mut ti_valid_mask = [0u64; MAX_LEAF_STAIRCASE_BANDS];
   let mut ti_rep_m = [0i32; MAX_LEAF_STAIRCASE_BANDS];
   let mut ti_rep_t = [0i32; MAX_LEAF_STAIRCASE_BANDS];
   let mut n_unique_ti = 0usize;

   for offset in 0..chunk_len {
      let c_idx = cell_start + offset;
      let mi = c_idx / t_bands;
      let ti = c_idx % t_bands;
      let (m_lo, m_hi) = band_bounds(&m_cuts, m_len, mi, false);
      let (t_lo, t_hi) = band_bounds(&t_cuts, t_len, ti, true);
      if !is_impossible_2d_box(m_lo, m_hi, t_lo, t_hi) {
         let rep_m = band_rep(m_lo, m_hi);
         let rep_t = band_rep(t_lo, t_hi);
         let bit = 1u64 << offset;
         chunk_m[offset] = rep_m;
         chunk_t[offset] = rep_t;
         chunk_valid_mask |= bit;

         let m_slot = if mi_band_to_slot[mi] == u8::MAX {
            let s = n_unique_mi;
            mi_band_to_slot[mi] = s as u8;
            mi_rep_m[s] = rep_m;
            mi_rep_t[s] = rep_t;
            n_unique_mi += 1;
            s
         } else {
            mi_band_to_slot[mi] as usize
         };
         mi_valid_mask[m_slot] |= bit;

         let t_slot = if ti_band_to_slot[ti] == u8::MAX {
            let s = n_unique_ti;
            ti_band_to_slot[ti] = s as u8;
            ti_rep_m[s] = rep_m;
            ti_rep_t[s] = rep_t;
            n_unique_ti += 1;
            s
         } else {
            ti_band_to_slot[ti] as usize
         };
         ti_valid_mask[t_slot] |= bit;
      }
   }

   let mut cells = [0u64; MAX_LEAF_CHUNK_CELLS];
   let mut cancel_total = 0u64;
   let mut other_extra = 0u64;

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
      if (row.flags & BOOK_ROW_FLAG_IS_NEGATED) != 0 {
         let gross = row
            .stake
            .checked_add(row.reserved_profit)
            .ok_or(ProgramError::ArithmeticOverflow)?;
         other_extra = other_extra
            .checked_add(gross)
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
            if !has_live_multi_risk {
               if let Some(cuts) =
                  staircase_cuts_for_market(leg.event_id.sport, leg.period, leg.player, leg.mkt)
               {
                  any_eligible = true;
                  elig_legs[n_elig] = (leg.mkt, leg.side, staircase_market_axis(leg.mkt));
                  n_elig += 1;
                  if !pass1_complete_no_overflow && cuts_present {
                     for ci in 0..cuts.margin_len {
                        if find_cut(&m_cuts, m_len, cuts.margin[ci]).is_err() {
                           cuts_present = false;
                           break;
                        }
                     }
                     if cuts_present {
                        for ci in 0..cuts.total_len {
                           if find_cut(&t_cuts, t_len, cuts.total[ci]).is_err() {
                              cuts_present = false;
                              break;
                           }
                        }
                     }
                  }
               } else if cell_start == 0
                  && !market_uses_event_result_parts(
                     leg.event_id.sport,
                     leg.period,
                     leg.player,
                     leg.mkt,
                  )
               {
                  all_legs_share_target_pda = false;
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

      if cell_start == 0 {
         let cancel_contrib = row_cancel_contrib(&row, all_legs_share_target_pda)?;
         cancel_total = cancel_total
            .checked_add(cancel_contrib)
            .ok_or(ProgramError::ArithmeticOverflow)?;
      }

      if n_legs == 1 {
         let (leg_mkt, leg_side, axis) = elig_legs[0];
         if axis == STAIRCASE_AXIS_MARGIN {
            for k in 0..n_unique_mi {
               let res = evaluate_margin_total_market(
                  leg_mkt,
                  leg_side,
                  mi_rep_m[k],
                  mi_rep_t[k],
               )?;
               let contrib =
                  single_payout_for_result_ceil(res, row.stake, row.reserved_profit, single_is_rb);
               if contrib != 0 {
                  let m_mask = mi_valid_mask[k];
                  for offset in 0..chunk_len {
                     if (m_mask & (1u64 << offset)) != 0 {
                        cells[offset] = cells[offset]
                           .checked_add(contrib)
                           .ok_or(ProgramError::ArithmeticOverflow)?;
                     }
                  }
               }
            }
         } else if axis == STAIRCASE_AXIS_TOTAL {
            for k in 0..n_unique_ti {
               let res = evaluate_margin_total_market(
                  leg_mkt,
                  leg_side,
                  ti_rep_m[k],
                  ti_rep_t[k],
               )?;
               let contrib =
                  single_payout_for_result_ceil(res, row.stake, row.reserved_profit, single_is_rb);
               if contrib != 0 {
                  let t_mask = ti_valid_mask[k];
                  for offset in 0..chunk_len {
                     if (t_mask & (1u64 << offset)) != 0 {
                        cells[offset] = cells[offset]
                           .checked_add(contrib)
                           .ok_or(ProgramError::ArithmeticOverflow)?;
                     }
                  }
               }
            }
         } else {
            for offset in 0..chunk_len {
               if (chunk_valid_mask & (1u64 << offset)) == 0 {
                  continue;
               }
               let res = evaluate_margin_total_market(
                  leg_mkt,
                  leg_side,
                  chunk_m[offset],
                  chunk_t[offset],
               )?;
               let contrib =
                  single_payout_for_result_ceil(res, row.stake, row.reserved_profit, single_is_rb);
               if contrib != 0 {
                  cells[offset] = cells[offset]
                     .checked_add(contrib)
                     .ok_or(ProgramError::ArithmeticOverflow)?;
               }
            }
         }
      } else {
         let mut alive_mask = chunk_valid_mask;
         // Pass A: margin-only legs first (1-2 evals per leg, kills entire mi bands at once).
         for &(leg_mkt, leg_side, axis) in &elig_legs[..n_elig] {
            if alive_mask == 0 {
               break;
            }
            if axis != STAIRCASE_AXIS_MARGIN {
               continue;
            }
            if (100..=299).contains(&leg_mkt) {
               if unlikely(leg_side > 1) {
                  return Err(ProgramError::InvalidAccountData);
               }
               let line_h = (leg_mkt as i32) - 200;
               for k in 0..n_unique_mi {
                  let m_mask = mi_valid_mask[k];
                  if (alive_mask & m_mask) == 0 {
                     continue;
                  }
                  let diff_h = 2 * mi_rep_m[k] + line_h;
                  let lost = if leg_side == 0 { diff_h < 0 } else { diff_h > 0 };
                  if lost {
                     alive_mask &= !m_mask;
                  }
               }
            } else {
               for k in 0..n_unique_mi {
                  let m_mask = mi_valid_mask[k];
                  if (alive_mask & m_mask) == 0 {
                     continue;
                  }
                  if evaluate_margin_total_market(leg_mkt, leg_side, mi_rep_m[k], mi_rep_t[k])?
                     == BetResult::Lost
                  {
                     alive_mask &= !m_mask;
                  }
               }
            }
         }
         // Pass B: total-only and combo legs only if any cells remain alive.
         if alive_mask != 0 {
            for &(leg_mkt, leg_side, axis) in &elig_legs[..n_elig] {
               if alive_mask == 0 {
                  break;
               }
               if axis == STAIRCASE_AXIS_MARGIN {
                  continue;
               }
               if axis == STAIRCASE_AXIS_TOTAL {
                  if (1000..=1999).contains(&leg_mkt) {
                     if unlikely(leg_side > 1) {
                        return Err(ProgramError::InvalidAccountData);
                     }
                     let line_h = (leg_mkt - 1000) as i32;
                     for k in 0..n_unique_ti {
                        let t_mask = ti_valid_mask[k];
                        if (alive_mask & t_mask) == 0 {
                           continue;
                        }
                        let diff_h = 2 * ti_rep_t[k] - line_h;
                        let lost = if leg_side == 0 { diff_h < 0 } else { diff_h > 0 };
                        if lost {
                           alive_mask &= !t_mask;
                        }
                     }
                  } else {
                     for k in 0..n_unique_ti {
                        let t_mask = ti_valid_mask[k];
                        if (alive_mask & t_mask) == 0 {
                           continue;
                        }
                        if evaluate_margin_total_market(
                           leg_mkt,
                           leg_side,
                           ti_rep_m[k],
                           ti_rep_t[k],
                        )? == BetResult::Lost
                        {
                           alive_mask &= !t_mask;
                        }
                     }
                  }
               } else {
                  for offset in 0..chunk_len {
                     let bit = 1u64 << offset;
                     if (alive_mask & bit) == 0 {
                        continue;
                     }
                     if evaluate_margin_total_market(
                        leg_mkt,
                        leg_side,
                        chunk_m[offset],
                        chunk_t[offset],
                     )? == BetResult::Lost
                     {
                        alive_mask ^= bit;
                     }
                  }
               }
            }
         }
         if alive_mask != 0 {
            for offset in 0..chunk_len {
               if (alive_mask & (1u64 << offset)) != 0 {
                  cells[offset] = cells[offset]
                     .checked_add(gross)
                     .ok_or(ProgramError::ArithmeticOverflow)?;
               }
            }
         }
      }
   }

   let mut peak = if cell_start == 0 { cancel_total } else { 0 };
   for &v in &cells[..chunk_len] {
      if v > peak {
         peak = v;
      }
   }
   Ok((
      peak
         .checked_add(other_extra)
         .ok_or(ProgramError::ArithmeticOverflow)?,
      total_cells as u16,
   ))
}

/// Chunked `LeafFightGrid` evaluator over `[cell_start..cell_end)` (`<= MAX_LEAF_CHUNK_CELLS` cells).
/// Returns `(chunk_peak_with_extra, n_cells as u16)`.
#[inline(always)]
pub fn eval_leaf_fight_grid_chunk<FR, FL>(
   cur: &StackFrame,
   island_len: usize,
   target_op_idx: u8,
   target_event: &EventId,
   target_period: u8,
   session_ts: u64,
   cell_start: usize,
   cell_end: usize,
   get_row: FR,
   get_leg: FL,
) -> Result<(u64, u16), ProgramError>
where
   FR: FnMut(usize) -> Result<BookRow, ProgramError>,
   FL: FnMut(u32) -> Result<BookLeg, ProgramError>,
{
   eval_leaf_fight_grid_range::<MAX_LEAF_CHUNK_CELLS, _, _>(
      cur,
      island_len,
      target_op_idx,
      target_event,
      target_period,
      session_ts,
      cell_start,
      cell_end,
      get_row,
      get_leg,
   )
}
