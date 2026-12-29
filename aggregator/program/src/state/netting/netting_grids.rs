//! Pure Mode 0 instant per-event netting math:
//! - Kind 1: `FixedScorelineGrid` (83-cell 2D Home x Away scoreline grid with 8+ overflow tail)
//! - Kind 2: `Dynamic2DStaircase` (lossless add-new-lines-on-first-bet Margin x Total grid)
//! - Kind 3: `Separate1DStaircases` (independent Margin 1D + Total 1D staircases)
//! - Kind 4: `FightGrid` (lossless MMA 95-cell / Boxing 164-cell Winner x Method x Round x Half grid)
//!
//! Kept free of Solana `AccountView` dependencies so it can be unit-tested, `proptest`-fuzzed,
//! and reused by Mode 1's leaf verifiers.

use pinocchio::{error::ProgramError, hint::unlikely};

use crate::{
   constants::ODDS_SCALE,
   state::{
      account_bet::BetResult,
      account_result::{
         FIGHT_METHOD_DECISION, FIGHT_METHOD_DQ_TECH, FIGHT_METHOD_KO_TKO, FIGHT_METHOD_SUB,
         FIGHT_WINNER_B, FIGHT_WINNER_DRAW, FightOutcome, evaluate_fight_market,
         evaluate_score_market,
      },
      ids::{BOXING, MMA, SOCCER, SportFamily, sport_family},
   },
};

#[repr(u8)]
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum NettingKind {
   FixedScorelineGrid = 1,
   Dynamic2DStaircase = 2,
   Separate1DStaircases = 3,
   FightGrid = 4,
}

impl NettingKind {
   #[inline(always)]
   pub fn from_u8(v: u8) -> Result<Self, ProgramError> {
      match v {
         1 => Ok(Self::FixedScorelineGrid),
         2 => Ok(Self::Dynamic2DStaircase),
         3 => Ok(Self::Separate1DStaircases),
         4 => Ok(Self::FightGrid),
         _ => Err(ProgramError::InvalidAccountData),
      }
   }

   #[inline(always)]
   pub fn allowed_for_family(self, family: SportFamily) -> bool {
      match (self, family) {
         (Self::FixedScorelineGrid, SportFamily::ScorelineLow) => true,
         (
            Self::Dynamic2DStaircase | Self::Separate1DStaircases,
            SportFamily::ScorelineLow | SportFamily::ScorelineHigh,
         ) => true,
         (Self::FightGrid, SportFamily::Combat) => true,
         _ => false,
      }
   }
}

/// 64 exact (0..=7 x 0..=7) + 5 (h>=8, a<=4) + 5 (a>=8, h<=4) + 9 (h>=5, a>=5, margin -4..=+4).
pub const FIXED_GRID_CELLS: usize = 83;

/// Combat FightGrid dimensions:
/// - MMA (max_rounds = 5, 3 stoppage methods): 2*3*5*2 + 2*3 + (5*2+1) + 3*(5+1) = 95 cells.
/// - Boxing (max_rounds = 12, 2 stoppage methods): 2*2*12*2 + 2*2 + (12*2+1) + 3*(12+1) = 164 cells.
pub const MMA_MAX_ROUNDS: u8 = 5;
pub const BOXING_MAX_ROUNDS: u8 = 12;
pub const MMA_FIGHT_GRID_CELLS: usize = 95;
pub const BOXING_FIGHT_GRID_CELLS: usize = 164;
pub const MAX_FIGHT_GRID_CELLS: usize = BOXING_FIGHT_GRID_CELLS;

/// Max cutpoints per axis in `Dynamic2DStaircase` (17 x 17 = 289 cells max).
pub const MAX_2D_MARGIN_CUTS: usize = 16;
pub const MAX_2D_TOTAL_CUTS: usize = 16;
pub const MAX_2D_CELLS: usize = (MAX_2D_MARGIN_CUTS + 1) * (MAX_2D_TOTAL_CUTS + 1);

/// Max cutpoints per axis in `Separate1DStaircases` (65 cells per axis).
pub const MAX_1D_CUTS: usize = 64;
pub const MAX_1D_CELLS: usize = MAX_1D_CUTS + 1;

/// Lightweight leg descriptor used for SGP Mode 0 grid/staircase netting.
#[derive(Copy, Clone, Debug)]
pub struct GridLegSpec {
   pub sport: u8,
   pub period: u8,
   pub player: u64,
   pub mkt: u16,
   pub side: u8,
   pub is_pregame: bool,
   pub odds_scaled: u32,
}

/// Map any non-negative integer scoreline `(h, a)` to its canonical cell index in `0..83`.
#[inline(always)]
pub fn fixed_grid_cell_for_score(h: u16, a: u16) -> usize {
   if h <= 7 && a <= 7 {
      return (h as usize) * 8 + (a as usize);
   }
   if h >= 8 && a <= 4 {
      return 64 + (a as usize);
   }
   if a >= 8 && h <= 4 {
      return 69 + (h as usize);
   }
   let margin = (h as i32) - (a as i32);
   let clamped = if margin < -4 {
      -4
   } else if margin > 4 {
      4
   } else {
      margin
   };
   74 + ((clamped + 4) as usize)
}

/// Representative scoreline `(h, a)` for cell `idx in 0..83`.
/// Every eligible market evaluates identically for all real scorelines in the cell.
#[inline(always)]
pub fn fixed_grid_rep_score(idx: usize) -> (u16, u16) {
   if idx < 64 {
      ((idx / 8) as u16, (idx % 8) as u16)
   } else if idx < 69 {
      (8, (idx - 64) as u16)
   } else if idx < 74 {
      ((idx - 69) as u16, 8)
   } else {
      let m = (idx - 74) as i32 - 4; // -4..=+4
      if m >= 0 {
         ((8 + m) as u16, 8)
      } else {
         (8, (8 - m) as u16)
      }
   }
}

/// True if `(sport, period, player, mkt)` is losslessly representable on `FixedScorelineGrid`.
#[inline(always)]
pub fn fixed_grid_market_eligible(sport: u8, period: u8, player: u64, mkt: u16) -> bool {
   if player != 0 || sport_family(sport, period) != SportFamily::ScorelineLow {
      return false;
   }
   match mkt {
      0 => sport != SOCCER,
      1 | 4 | 5 | 6 => true,
      51..=80 => true,
      193..=207 => true,
      386..=414 => true,
      1000..=1015 => true,
      2000..=2009 => true,
      3000..=3009 => true,
      4000..=4015 => true,
      5000..=5015 => true,
      10000..=10707 => (mkt - 10000) % 100 <= 7,
      _ => false,
   }
}

/// Single-bet total payout contribution on one scoreline (Option B MM-vault pooling):
/// `stake + profit` on `Won`, `stake + profit / 2` on `HalfWon`, `stake` on `Push`,
/// `stake / 2` on `HalfLost` (or `stake` if live-rollbackable), `0` on `Lost` (or `stake` if live-rollbackable).
#[inline(always)]
pub fn single_payout_for_result(
   res: BetResult,
   stake: u64,
   profit: u64,
   is_live_rollbackable: bool,
) -> u64 {
   match res {
      BetResult::Won => stake.saturating_add(profit),
      BetResult::HalfWon => stake.saturating_add(profit / 2),
      BetResult::Push | BetResult::Cancelled | BetResult::RolledBack => stake,
      BetResult::HalfLost => {
         if is_live_rollbackable {
            stake
         } else {
            stake / 2
         }
      }
      BetResult::Lost => {
         if is_live_rollbackable {
            stake
         } else {
            0
         }
      }
      _ => stake.saturating_add(profit),
   }
}

/// Ceiling-rounded variant of [`single_payout_for_result`] for Mode 1 `1x`-atom leaves so
/// splitting odd stakes/profits across duplicate rows never shaves 1 atom per row.
#[inline(always)]
pub fn single_payout_for_result_ceil(
   res: BetResult,
   stake: u64,
   profit: u64,
   is_live_rollbackable: bool,
) -> u64 {
   match res {
      BetResult::Won => stake.saturating_add(profit),
      BetResult::HalfWon => stake.saturating_add(profit.div_ceil(2)),
      BetResult::Push | BetResult::Cancelled | BetResult::RolledBack => stake,
      BetResult::HalfLost => {
         if is_live_rollbackable {
            stake
         } else {
            stake.div_ceil(2)
         }
      }
      BetResult::Lost => {
         if is_live_rollbackable {
            stake
         } else {
            0
         }
      }
      _ => stake.saturating_add(profit),
   }
}

/// Apply (+1) or unwind (-1) a single bet on `FixedScorelineGrid`. Returns `(old_peak, new_peak)`.
pub fn fixed_grid_apply_single(
   cells: &mut [u64; FIXED_GRID_CELLS],
   sport: u8,
   period: u8,
   player: u64,
   mkt: u16,
   side: u8,
   stake: u64,
   profit: u64,
   is_live_rollbackable: bool,
   is_add: bool,
) -> Result<(u64, u64), ProgramError> {
   if unlikely(!fixed_grid_market_eligible(sport, period, player, mkt)) {
      return Err(ProgramError::InvalidInstructionData);
   }
   let mut old_peak = 0u64;
   let mut new_peak = 0u64;
   for idx in 0..FIXED_GRID_CELLS {
      let cur = cells[idx];
      if cur > old_peak {
         old_peak = cur;
      }
      let (h, a) = fixed_grid_rep_score(idx);
      let res = evaluate_score_market(mkt, side, h, a)?;
      let contrib = single_payout_for_result(res, stake, profit, is_live_rollbackable);
      let next = if contrib == 0 {
         cur
      } else if is_add {
         cur.checked_add(contrib).ok_or(ProgramError::ArithmeticOverflow)?
      } else {
         cur.checked_sub(contrib).ok_or(ProgramError::ArithmeticOverflow)?
      };
      cells[idx] = next;
      if next > new_peak {
         new_peak = next;
      }
   }
   Ok((old_peak, new_peak))
}

/// Preview `new_peak - old_peak` for adding a single bet onto `FixedScorelineGrid` without mutating.
pub fn fixed_grid_preview_single(
   cells: &[u64; FIXED_GRID_CELLS],
   sport: u8,
   period: u8,
   player: u64,
   mkt: u16,
   side: u8,
   stake: u64,
   profit: u64,
   is_live_rollbackable: bool,
) -> Result<u64, ProgramError> {
   if unlikely(!fixed_grid_market_eligible(sport, period, player, mkt)) {
      return Err(ProgramError::InvalidInstructionData);
   }
   let mut old_peak = 0u64;
   let mut new_peak = 0u64;
   for idx in 0..FIXED_GRID_CELLS {
      let cur = cells[idx];
      if cur > old_peak {
         old_peak = cur;
      }
      let (h, a) = fixed_grid_rep_score(idx);
      let res = evaluate_score_market(mkt, side, h, a)?;
      let contrib = single_payout_for_result(res, stake, profit, is_live_rollbackable);
      let next = cur.checked_add(contrib).ok_or(ProgramError::ArithmeticOverflow)?;
      if next > new_peak {
         new_peak = next;
      }
   }
   new_peak.checked_sub(old_peak).ok_or(ProgramError::ArithmeticOverflow)
}

/// True if cell `idx` survives an SGP (no eligible leg evaluates to `Lost`).
fn fixed_grid_sgp_cell_alive(idx: usize, legs: &[GridLegSpec]) -> Result<bool, ProgramError> {
   let (h, a) = fixed_grid_rep_score(idx);
   for leg in legs {
      if !fixed_grid_market_eligible(leg.sport, leg.period, leg.player, leg.mkt) {
         // Non-score companion leg (e.g. player prop): conservatively assume it can win on any cell.
         continue;
      }
      let res = evaluate_score_market(leg.mkt, leg.side, h, a)?;
      if res == BetResult::Lost {
         return Ok(false);
      }
   }
   Ok(true)
}

/// Preview peak increase for adding an SGP's `grid_profit` onto `FixedScorelineGrid`.
pub fn fixed_grid_preview_sgp(
   cells: &[u64; FIXED_GRID_CELLS],
   legs: &[GridLegSpec],
   grid_profit: u64,
) -> Result<u64, ProgramError> {
   let mut old_peak = 0u64;
   let mut new_peak = 0u64;
   for idx in 0..FIXED_GRID_CELLS {
      let cur = cells[idx];
      if cur > old_peak {
         old_peak = cur;
      }
      let next = if fixed_grid_sgp_cell_alive(idx, legs)? {
         cur.checked_add(grid_profit).ok_or(ProgramError::ArithmeticOverflow)?
      } else {
         cur
      };
      if next > new_peak {
         new_peak = next;
      }
   }
   new_peak.checked_sub(old_peak).ok_or(ProgramError::ArithmeticOverflow)
}

/// Apply (+1) or unwind (-1) an SGP's `grid_profit` on `FixedScorelineGrid`. Returns `(old_peak, new_peak)`.
pub fn fixed_grid_apply_sgp(
   cells: &mut [u64; FIXED_GRID_CELLS],
   legs: &[GridLegSpec],
   grid_profit: u64,
   is_add: bool,
) -> Result<(u64, u64), ProgramError> {
   let mut old_peak = 0u64;
   let mut new_peak = 0u64;
   for idx in 0..FIXED_GRID_CELLS {
      let cur = cells[idx];
      if cur > old_peak {
         old_peak = cur;
      }
      let next = if fixed_grid_sgp_cell_alive(idx, legs)? {
         if is_add {
            cur.checked_add(grid_profit).ok_or(ProgramError::ArithmeticOverflow)?
         } else {
            cur.checked_sub(grid_profit).ok_or(ProgramError::ArithmeticOverflow)?
         }
      } else {
         cur
      };
      cells[idx] = next;
      if next > new_peak {
         new_peak = next;
      }
   }
   Ok((old_peak, new_peak))
}

// ============================================================================
// Combat (MMA / Boxing) FightGrid Math
// ============================================================================

#[inline(always)]
pub fn fight_grid_max_rounds(sport: u8) -> u8 {
   match sport {
      MMA => MMA_MAX_ROUNDS,
      BOXING => BOXING_MAX_ROUNDS,
      _ => 0,
   }
}

#[inline(always)]
pub fn fight_grid_cell_count(sport: u8) -> usize {
   match sport {
      MMA => MMA_FIGHT_GRID_CELLS,
      BOXING => BOXING_FIGHT_GRID_CELLS,
      _ => 0,
   }
}

#[inline(always)]
fn fight_stoppage_methods(sport: u8) -> usize {
   match sport {
      MMA => 3,    // KO/TKO (0), Sub (1), DQ/Tech (2 -> method 3)
      BOXING => 2, // KO/TKO (0), DQ/Tech (1 -> method 3)
      _ => 0,
   }
}

#[inline(always)]
fn stoppage_method_from_idx(sport: u8, m_idx: usize) -> u8 {
   if sport == MMA {
      match m_idx {
         0 => FIGHT_METHOD_KO_TKO,
         1 => FIGHT_METHOD_SUB,
         _ => FIGHT_METHOD_DQ_TECH,
      }
   } else if m_idx == 0 {
      FIGHT_METHOD_KO_TKO
   } else {
      FIGHT_METHOD_DQ_TECH
   }
}

#[inline(always)]
fn stoppage_method_to_idx(sport: u8, method: u8) -> Option<usize> {
   if sport == MMA {
      match method {
         FIGHT_METHOD_KO_TKO => Some(0),
         FIGHT_METHOD_SUB => Some(1),
         FIGHT_METHOD_DQ_TECH => Some(2),
         _ => None,
      }
   } else if sport == BOXING {
      match method {
         FIGHT_METHOD_KO_TKO => Some(0),
         FIGHT_METHOD_DQ_TECH => Some(1),
         _ => None,
      }
   } else {
      None
   }
}

/// Map any valid Combat outcome to its canonical `FightGrid` cell index.
pub fn fight_grid_cell_for_outcome(sport: u8, outcome: FightOutcome) -> Result<usize, ProgramError> {
   let max_r = fight_grid_max_rounds(sport) as usize;
   let n_meth = fight_stoppage_methods(sport);
   if unlikely(max_r == 0 || outcome.round == 0 || outcome.half > 1) {
      return Err(ProgramError::InvalidAccountData);
   }
   let stop_exact = 2 * n_meth * max_r * 2;
   let stop_ovf = 2 * n_meth;
   let tech_draw_cells = max_r * 2 + 1;
   let r = outcome.round as usize;

   if outcome.method == FIGHT_METHOD_DECISION {
      if unlikely(outcome.winner > FIGHT_WINNER_DRAW || outcome.half != 0) {
         return Err(ProgramError::InvalidAccountData);
      }
      let r_idx = if r <= max_r { r - 1 } else { max_r };
      return Ok(stop_exact + stop_ovf + tech_draw_cells + (outcome.winner as usize) * (max_r + 1) + r_idx);
   }

   if outcome.winner == FIGHT_WINNER_DRAW {
      if unlikely(outcome.method != FIGHT_METHOD_DQ_TECH) {
         return Err(ProgramError::InvalidAccountData);
      }
      let base = stop_exact + stop_ovf;
      if r <= max_r {
         return Ok(base + (r - 1) * 2 + (outcome.half as usize));
      }
      return Ok(base + max_r * 2);
   }

   if unlikely(outcome.winner > FIGHT_WINNER_B) {
      return Err(ProgramError::InvalidAccountData);
   }
   let m_idx = stoppage_method_to_idx(sport, outcome.method)
      .ok_or(ProgramError::InvalidAccountData)?;
   let wm = (outcome.winner as usize) * n_meth + m_idx;
   if r <= max_r {
      Ok(wm * (max_r * 2) + (r - 1) * 2 + (outcome.half as usize))
   } else {
      Ok(stop_exact + wm)
   }
}

/// Representative `FightOutcome` for cell `idx in 0..fight_grid_cell_count(sport)`.
#[inline(always)]
pub fn fight_grid_rep_outcome(sport: u8, idx: usize) -> FightOutcome {
   let max_r = fight_grid_max_rounds(sport) as usize;
   let n_meth = fight_stoppage_methods(sport);
   let stop_exact = 2 * n_meth * max_r * 2;
   let stop_ovf = 2 * n_meth;
   let tech_draw_cells = max_r * 2 + 1;

   if idx < stop_exact {
      let stride = max_r * 2;
      let wm = idx / stride;
      let rem = idx % stride;
      let winner = (wm / n_meth) as u8;
      let method = stoppage_method_from_idx(sport, wm % n_meth);
      let round = (rem / 2 + 1) as u8;
      let half = (rem % 2) as u8;
      return FightOutcome {
         winner,
         method,
         round,
         half,
      };
   }

   let idx = idx - stop_exact;
   if idx < stop_ovf {
      let winner = (idx / n_meth) as u8;
      let method = stoppage_method_from_idx(sport, idx % n_meth);
      return FightOutcome {
         winner,
         method,
         round: (max_r + 1) as u8,
         half: 1,
      };
   }

   let idx = idx - stop_ovf;
   if idx < tech_draw_cells {
      if idx < max_r * 2 {
         return FightOutcome {
            winner: FIGHT_WINNER_DRAW,
            method: FIGHT_METHOD_DQ_TECH,
            round: (idx / 2 + 1) as u8,
            half: (idx % 2) as u8,
         };
      }
      return FightOutcome {
         winner: FIGHT_WINNER_DRAW,
         method: FIGHT_METHOD_DQ_TECH,
         round: (max_r + 1) as u8,
         half: 1,
      };
   }

   let idx = idx - tech_draw_cells;
   let stride = max_r + 1;
   let winner = (idx / stride) as u8;
   let round = (idx % stride + 1) as u8;
   FightOutcome {
      winner,
      method: FIGHT_METHOD_DECISION,
      round,
      half: 0,
   }
}

/// True if `(sport, period, player, mkt, side)` is losslessly representable on `FightGrid`.
#[inline(always)]
pub fn fight_grid_market_eligible(
   sport: u8,
   period: u8,
   player: u64,
   mkt: u16,
   side: u8,
) -> bool {
   if player != 0 || sport_family(sport, period) != SportFamily::Combat {
      return false;
   }
   let max_r = fight_grid_max_rounds(sport);
   match mkt {
      0 | 600 => side < 2,
      1 | 5 => side < 3,
      601 => side < 4,
      602 => side < 9,
      603 => side < max_r || side == 12,
      604 => side < max_r || (side >= 12 && side < 12 + max_r) || (24..=26).contains(&side),
      1000..=1999 => side < 2 && (mkt - 1000) <= (2 * (max_r as u16)),
      _ => false,
   }
}

/// Apply (+1) or unwind (-1) a single bet on `FightGrid`. Returns `(old_peak, new_peak)`.
pub fn fight_grid_apply_single(
   cells: &mut [u64],
   sport: u8,
   period: u8,
   player: u64,
   mkt: u16,
   side: u8,
   stake: u64,
   profit: u64,
   is_live_rollbackable: bool,
   is_add: bool,
) -> Result<(u64, u64), ProgramError> {
   if unlikely(!fight_grid_market_eligible(sport, period, player, mkt, side)) {
      return Err(ProgramError::InvalidInstructionData);
   }
   let n_cells = fight_grid_cell_count(sport);
   if unlikely(cells.len() < n_cells) {
      return Err(ProgramError::InvalidAccountData);
   }
   let mut old_peak = 0u64;
   let mut new_peak = 0u64;
   for idx in 0..n_cells {
      let cur = cells[idx];
      if cur > old_peak {
         old_peak = cur;
      }
      let outcome = fight_grid_rep_outcome(sport, idx);
      let res = evaluate_fight_market(mkt, side, outcome)?;
      let contrib = single_payout_for_result(res, stake, profit, is_live_rollbackable);
      let next = if contrib == 0 {
         cur
      } else if is_add {
         cur.checked_add(contrib).ok_or(ProgramError::ArithmeticOverflow)?
      } else {
         cur.checked_sub(contrib).ok_or(ProgramError::ArithmeticOverflow)?
      };
      cells[idx] = next;
      if next > new_peak {
         new_peak = next;
      }
   }
   Ok((old_peak, new_peak))
}

fn fight_grid_sgp_cell_alive(
   sport: u8,
   idx: usize,
   legs: &[GridLegSpec],
) -> Result<bool, ProgramError> {
   let outcome = fight_grid_rep_outcome(sport, idx);
   for leg in legs {
      if !fight_grid_market_eligible(leg.sport, leg.period, leg.player, leg.mkt, leg.side) {
         continue;
      }
      if evaluate_fight_market(leg.mkt, leg.side, outcome)? == BetResult::Lost {
         return Ok(false);
      }
   }
   Ok(true)
}

/// Apply (+1) or unwind (-1) an SGP on `FightGrid`. Returns `(old_peak, new_peak)`.
pub fn fight_grid_apply_sgp(
   cells: &mut [u64],
   sport: u8,
   legs: &[GridLegSpec],
   grid_profit: u64,
   is_add: bool,
) -> Result<(u64, u64), ProgramError> {
   let n_cells = fight_grid_cell_count(sport);
   if unlikely(n_cells == 0 || cells.len() < n_cells) {
      return Err(ProgramError::InvalidAccountData);
   }
   let mut old_peak = 0u64;
   let mut new_peak = 0u64;
   for idx in 0..n_cells {
      let cur = cells[idx];
      if cur > old_peak {
         old_peak = cur;
      }
      let next = if fight_grid_sgp_cell_alive(sport, idx, legs)? {
         if is_add {
            cur.checked_add(grid_profit).ok_or(ProgramError::ArithmeticOverflow)?
         } else {
            cur.checked_sub(grid_profit).ok_or(ProgramError::ArithmeticOverflow)?
         }
      } else {
         cur
      };
      cells[idx] = next;
      if next > new_peak {
         new_peak = next;
      }
   }
   Ok((old_peak, new_peak))
}

// ============================================================================
// Dynamic 2D (Margin x Total) & Separate 1D Staircase Cutpoint Engine
// ============================================================================

/// Required cutpoints for a market along Margin and/or Total axes.
/// Each cut `k` represents the half-integer boundary `k + 0.5` separating `<= k` from `>= k + 1`.
#[derive(Copy, Clone, Debug, Default)]
pub struct AxisCuts {
   pub margin_len: usize,
   pub margin: [i16; 2],
   pub total_len: usize,
   pub total: [i16; 2],
}

#[inline(always)]
fn push_total_half_cuts(out: &mut AxisCuts, line_h: i32) {
   if (line_h & 1) != 0 {
      let c = ((line_h - 1) / 2) as i16;
      out.total[0] = c;
      out.total_len = 1;
   } else {
      let p = (line_h / 2) as i16;
      if p <= 0 {
         out.total[0] = 0;
         out.total_len = 1;
      } else {
         out.total[0] = p - 1;
         out.total[1] = p;
         out.total_len = 2;
      }
   }
}

#[inline(always)]
fn push_quarter_cuts(target_arr: &mut [i16; 2], len: &mut usize, q: i32, clamp_nonneg: bool) {
   // Boundary where `4*x == q` (or `|4*x - q| == 1`).
   let rem = q.rem_euclid(4);
   match rem {
      0 => {
         let p = (q / 4) as i16;
         if clamp_nonneg && p <= 0 {
            target_arr[0] = 0;
            *len = 1;
         } else {
            target_arr[0] = p - 1;
            target_arr[1] = p;
            *len = 2;
         }
      }
      2 => {
         let c = ((q - 2) / 4) as i16;
         target_arr[0] = c;
         *len = 1;
      }
      1 => {
         let m0 = ((q - 1) / 4) as i16;
         if clamp_nonneg && m0 <= 0 {
            target_arr[0] = 0;
            *len = 1;
         } else {
            target_arr[0] = m0 - 1;
            target_arr[1] = m0;
            *len = 2;
         }
      }
      _ => {
         // rem == 3: closest integer is (q + 1) / 4
         let m0 = ((q + 1) / 4) as i16;
         if clamp_nonneg && m0 <= 0 {
            target_arr[0] = 0;
            *len = 1;
         } else {
            target_arr[0] = m0 - 1;
            target_arr[1] = m0;
            *len = 2;
         }
      }
   }
}

/// Extract required Margin / Total cutpoints for a staircase-eligible market.
/// Returns `None` if the market depends on individual team scores or is outside ScorelineLow/High.
#[inline(always)]
pub fn staircase_cuts_for_market(sport: u8, period: u8, player: u64, mkt: u16) -> Option<AxisCuts> {
   if player != 0
      || !matches!(
         sport_family(sport, period),
         SportFamily::ScorelineLow | SportFamily::ScorelineHigh
      )
   {
      return None;
   }
   let mut out = AxisCuts::default();
   match mkt {
      0 => {
         if sport == SOCCER {
            return None;
         }
         out.margin = [-1, 0];
         out.margin_len = 2;
         Some(out)
      }
      1 | 5 => {
         out.margin = [-1, 0];
         out.margin_len = 2;
         Some(out)
      }
      51..=99 => {
         let line_q = (mkt - 50) as i32;
         push_quarter_cuts(&mut out.total, &mut out.total_len, line_q, true);
         Some(out)
      }
      100..=299 => {
         let line_h = (mkt as i32) - 200;
         let neg_line_h = -line_h;
         if (neg_line_h & 1) != 0 {
            let c = ((neg_line_h - 1) / 2) as i16;
            out.margin[0] = c;
            out.margin_len = 1;
         } else {
            let p = (neg_line_h / 2) as i16;
            out.margin[0] = p - 1;
            out.margin[1] = p;
            out.margin_len = 2;
         }
         Some(out)
      }
      300..=499 => {
         let line_q = (mkt as i32) - 400;
         push_quarter_cuts(&mut out.margin, &mut out.margin_len, -line_q, false);
         Some(out)
      }
      1000..=1999 => {
         let line_h = (mkt - 1000) as i32;
         push_total_half_cuts(&mut out, line_h);
         Some(out)
      }
      5000..=5999 => {
         out.margin = [-1, 0];
         out.margin_len = 2;
         let line_h = (mkt - 5000) as i32;
         push_total_half_cuts(&mut out, line_h);
         Some(out)
      }
      _ => None,
   }
}

/// Evaluate a staircase-eligible market from `(margin, total)` directly (no `h`/`a` parity required).
#[inline(always)]
pub fn evaluate_margin_total_market(
   mkt: u16,
   side: u8,
   margin: i32,
   total: i32,
) -> Result<BetResult, ProgramError> {
   match mkt {
      0 => {
         if margin == 0 {
            Ok(BetResult::Push)
         } else if (margin > 0 && side == 0) || (margin < 0 && side == 1) {
            Ok(BetResult::Won)
         } else {
            Ok(BetResult::Lost)
         }
      }
      1 => {
         let winner = if margin > 0 { 0 } else if margin < 0 { 1 } else { 2 };
         Ok(if side == winner { BetResult::Won } else { BetResult::Lost })
      }
      5 => {
         let won = match side {
            0 => margin <= 0,
            1 => margin >= 0,
            2 => margin != 0,
            _ => return Err(ProgramError::InvalidAccountData),
         };
         Ok(if won { BetResult::Won } else { BetResult::Lost })
      }
      51..=99 => {
         let diff_q = 4 * total - (mkt - 50) as i32;
         eval_q(diff_q, side)
      }
      100..=299 => {
         let diff_h = 2 * margin + ((mkt as i32) - 200);
         eval_h(diff_h, side)
      }
      300..=499 => {
         let diff_q = 4 * margin + ((mkt as i32) - 400);
         eval_q(diff_q, side)
      }
      1000..=1999 => {
         let diff_h = 2 * total - (mkt - 1000) as i32;
         eval_h(diff_h, side)
      }
      5000..=5999 => {
         let actual_1x2 = if margin > 0 { 0 } else if margin < 0 { 1 } else { 2 };
         let wants_1x2 = side % 3;
         if actual_1x2 != wants_1x2 {
            return Ok(BetResult::Lost);
         }
         let diff_h = 2 * total - (mkt - 5000) as i32;
         let wants_over = side < 3;
         if diff_h == 0 {
            Ok(BetResult::Push)
         } else if (diff_h > 0) == wants_over {
            Ok(BetResult::Won)
         } else {
            Ok(BetResult::Lost)
         }
      }
      _ => Err(ProgramError::InvalidAccountData),
   }
}

#[inline(always)]
fn eval_q(diff_q: i32, side: u8) -> Result<BetResult, ProgramError> {
   if unlikely(side > 1) {
      return Err(ProgramError::InvalidAccountData);
   }
   Ok(if diff_q >= 2 {
      if side == 0 { BetResult::Won } else { BetResult::Lost }
   } else if diff_q == 1 {
      if side == 0 { BetResult::HalfWon } else { BetResult::HalfLost }
   } else if diff_q == 0 {
      BetResult::Push
   } else if diff_q == -1 {
      if side == 0 { BetResult::HalfLost } else { BetResult::HalfWon }
   } else if side == 0 {
      BetResult::Lost
   } else {
      BetResult::Won
   })
}

#[inline(always)]
fn eval_h(diff_h: i32, side: u8) -> Result<BetResult, ProgramError> {
   if unlikely(side > 1) {
      return Err(ProgramError::InvalidAccountData);
   }
   Ok(if diff_h > 0 {
      if side == 0 { BetResult::Won } else { BetResult::Lost }
   } else if diff_h == 0 {
      BetResult::Push
   } else if side == 0 {
      BetResult::Lost
   } else {
      BetResult::Won
   })
}

/// Inclusive integer bounds `(lo, hi)` of band `idx` given sorted `cuts[..num_cuts]`.
/// `None` means unbounded (`-inf` for `lo`, `+inf` for `hi`).
#[inline(always)]
pub fn band_bounds(cuts: &[i16], num_cuts: usize, idx: usize, nonneg: bool) -> (Option<i32>, Option<i32>) {
   let lo = if idx == 0 {
      if nonneg { Some(0) } else { None }
   } else {
      Some((cuts[idx - 1] as i32) + 1)
   };
   let hi = if idx == num_cuts {
      None
   } else {
      Some(cuts[idx] as i32)
   };
   (lo, hi)
}

/// Pick any valid integer inside `(lo, hi)` for band evaluation.
#[inline(always)]
pub fn band_rep(lo: Option<i32>, hi: Option<i32>) -> i32 {
   match (lo, hi) {
      (Some(l), _) => l,
      (None, Some(h)) => h,
      (None, None) => 0,
   }
}

/// True if `(m_lo..=m_hi) x (t_lo..=t_hi)` contains zero reachable non-negative `(h, a)` scorelines.
#[inline(always)]
pub fn is_impossible_2d_box(
   m_lo: Option<i32>,
   m_hi: Option<i32>,
   t_lo: Option<i32>,
   t_hi: Option<i32>,
) -> bool {
   if let Some(th) = t_hi {
      if th < 0 {
         return true;
      }
      let min_abs_m = match (m_lo, m_hi) {
         (Some(ml), _) if ml > 0 => ml,
         (_, Some(mh)) if mh < 0 => -mh,
         _ => 0,
      };
      if min_abs_m > th {
         return true;
      }
   }
   if let (Some(ml), Some(mh), Some(tl), Some(th)) = (m_lo, m_hi, t_lo, t_hi) {
      if ml == mh && tl == th && ((ml + tl) & 1 != 0) {
         return true;
      }
   }
   false
}

/// Find `cut` in sorted `cuts[..len]`: `Ok(idx)` if present, `Err(insert_idx)` if absent.
#[inline(always)]
pub fn find_cut(cuts: &[i16], len: usize, cut: i16) -> Result<usize, usize> {
   let mut lo = 0usize;
   let mut hi = core::cmp::min(len, cuts.len());
   while lo < hi {
      let mid = (lo + hi) >> 1;
      // SAFETY: `lo <= mid < hi <= cuts.len()`.
      let v = unsafe { *cuts.get_unchecked(mid) };
      if v < cut {
         lo = mid + 1;
      } else if v > cut {
         hi = mid;
      } else {
         return Ok(mid);
      }
   }
   Err(lo)
}

/// Count how many cuts from `req[..req_len]` are missing in `cuts[..cur_len]`.
pub fn count_missing_cuts(cuts: &[i16], cur_len: usize, req: &[i16], req_len: usize) -> usize {
   let mut missing = 0usize;
   for i in 0..req_len {
      let c = req[i];
      if find_cut(cuts, cur_len, c).is_err() {
         let mut dup = false;
         for j in 0..i {
            if req[j] == c {
               dup = true;
               break;
            }
         }
         if !dup {
            missing += 1;
         }
      }
   }
   missing
}

/// Insert one margin cut `cut` into a 2D row-major grid, duplicating column `insert_idx` losslessly.
/// Caller guarantees `*num_m < MAX_2D_MARGIN_CUTS` and `cells.len() >= (num_t + 1) * (*num_m + 2)`.
pub fn dyn2d_insert_margin_cut(
   m_cuts: &mut [i16; MAX_2D_MARGIN_CUTS],
   num_m: &mut usize,
   num_t: usize,
   cells: &mut [u64],
   cut: i16,
) -> Result<(), ProgramError> {
   let Err(ins) = find_cut(m_cuts, *num_m, cut) else {
      return Ok(());
   };
   if unlikely(*num_m >= MAX_2D_MARGIN_CUTS) {
      return Err(ProgramError::InvalidAccountData);
   }
   let old_cols = *num_m + 1;
   let new_cols = old_cols + 1;
   let rows = num_t + 1;
   if unlikely(cells.len() < rows * new_cols) {
      return Err(ProgramError::AccountDataTooSmall);
   }

   // Shift rows in reverse so we never overwrite unread cells.
   for r in (0..rows).rev() {
      let old_base = r * old_cols;
      let new_base = r * new_cols;
      for c in (ins + 1..old_cols).rev() {
         cells[new_base + c + 1] = cells[old_base + c];
      }
      // Duplicate column `ins` into `ins` and `ins + 1`.
      let dup_val = cells[old_base + ins];
      cells[new_base + ins + 1] = dup_val;
      cells[new_base + ins] = dup_val;
      if r > 0 {
         for c in (0..ins).rev() {
            cells[new_base + c] = cells[old_base + c];
         }
      }
   }

   // Insert cut into sorted `m_cuts`.
   for i in (ins..*num_m).rev() {
      m_cuts[i + 1] = m_cuts[i];
   }
   m_cuts[ins] = cut;
   *num_m += 1;
   Ok(())
}

/// Insert one total cut `cut` into a 2D row-major grid, duplicating row `insert_idx` losslessly.
/// Caller guarantees `*num_t < MAX_2D_TOTAL_CUTS` and `cells.len() >= (*num_t + 2) * (num_m + 1)`.
pub fn dyn2d_insert_total_cut(
   t_cuts: &mut [i16; MAX_2D_TOTAL_CUTS],
   num_m: usize,
   num_t: &mut usize,
   cells: &mut [u64],
   cut: i16,
) -> Result<(), ProgramError> {
   let Err(ins) = find_cut(t_cuts, *num_t, cut) else {
      return Ok(());
   };
   if unlikely(*num_t >= MAX_2D_TOTAL_CUTS) {
      return Err(ProgramError::InvalidAccountData);
   }
   let cols = num_m + 1;
   let old_rows = *num_t + 1;
   let new_rows = old_rows + 1;
   if unlikely(cells.len() < new_rows * cols) {
      return Err(ProgramError::AccountDataTooSmall);
   }

   let old_tail_start = (ins + 1) * cols;
   let old_end = old_rows * cols;
   if old_tail_start < old_end {
      cells.copy_within(old_tail_start..old_end, (ins + 2) * cols);
   }
   let src_start = ins * cols;
   let dst_start = (ins + 1) * cols;
   cells.copy_within(src_start..src_start + cols, dst_start);

   for i in (ins..*num_t).rev() {
      t_cuts[i + 1] = t_cuts[i];
   }
   t_cuts[ins] = cut;
   *num_t += 1;
   Ok(())
}

/// Compute `current_peak` across all reachable cells of a `Dynamic2DStaircase`.
pub fn dyn2d_compute_peak(
   m_cuts: &[i16],
   num_m: usize,
   t_cuts: &[i16],
   num_t: usize,
   cells: &[u64],
) -> u64 {
   let cols = num_m + 1;
   let rows = num_t + 1;
   let mut peak = 0u64;
   for r in 0..rows {
      let (t_lo, t_hi) = band_bounds(t_cuts, num_t, r, true);
      for c in 0..cols {
         let (m_lo, m_hi) = band_bounds(m_cuts, num_m, c, false);
         if is_impossible_2d_box(m_lo, m_hi, t_lo, t_hi) {
            continue;
         }
         let v = cells[r * cols + c];
         if v > peak {
            peak = v;
         }
      }
   }
   peak
}

/// Apply (+1) or unwind (-1) a single bet on a `Dynamic2DStaircase` whose cuts already include
/// `staircase_cuts_for_market`. Returns `new_peak`.
pub fn dyn2d_apply_single(
   m_cuts: &[i16],
   num_m: usize,
   t_cuts: &[i16],
   num_t: usize,
   cells: &mut [u64],
   mkt: u16,
   side: u8,
   stake: u64,
   profit: u64,
   is_live_rollbackable: bool,
   is_add: bool,
) -> Result<u64, ProgramError> {
   let cols = num_m + 1;
   let rows = num_t + 1;
   let mut new_peak = 0u64;
   for r in 0..rows {
      let (t_lo, t_hi) = band_bounds(t_cuts, num_t, r, true);
      let t_rep = band_rep(t_lo, t_hi);
      for c in 0..cols {
         let (m_lo, m_hi) = band_bounds(m_cuts, num_m, c, false);
         let m_rep = band_rep(m_lo, m_hi);
         let res = evaluate_margin_total_market(mkt, side, m_rep, t_rep)?;
         let contrib = single_payout_for_result(res, stake, profit, is_live_rollbackable);
         let idx = r * cols + c;
         let cur = cells[idx];
         let next = if contrib == 0 {
            cur
         } else if is_add {
            cur.checked_add(contrib).ok_or(ProgramError::ArithmeticOverflow)?
         } else {
            cur.checked_sub(contrib).ok_or(ProgramError::ArithmeticOverflow)?
         };
         cells[idx] = next;
         if !is_impossible_2d_box(m_lo, m_hi, t_lo, t_hi) && next > new_peak {
            new_peak = next;
         }
      }
   }
   Ok(new_peak)
}

/// Apply (+1) or unwind (-1) an SGP on a `Dynamic2DStaircase` whose cuts already include all
/// eligible legs' cuts. Returns `new_peak`.
pub fn dyn2d_apply_sgp(
   m_cuts: &[i16],
   num_m: usize,
   t_cuts: &[i16],
   num_t: usize,
   cells: &mut [u64],
   legs: &[GridLegSpec],
   grid_profit: u64,
   is_add: bool,
) -> Result<u64, ProgramError> {
   let cols = num_m + 1;
   let rows = num_t + 1;
   let mut new_peak = 0u64;
   for r in 0..rows {
      let (t_lo, t_hi) = band_bounds(t_cuts, num_t, r, true);
      let t_rep = band_rep(t_lo, t_hi);
      for c in 0..cols {
         let (m_lo, m_hi) = band_bounds(m_cuts, num_m, c, false);
         let m_rep = band_rep(m_lo, m_hi);
         let mut alive = true;
         for leg in legs {
            if staircase_cuts_for_market(leg.sport, leg.period, leg.player, leg.mkt).is_none() {
               continue;
            }
            if evaluate_margin_total_market(leg.mkt, leg.side, m_rep, t_rep)? == BetResult::Lost {
               alive = false;
               break;
            }
         }
         let idx = r * cols + c;
         let cur = cells[idx];
         let next = if alive {
            if is_add {
               cur.checked_add(grid_profit).ok_or(ProgramError::ArithmeticOverflow)?
            } else {
               cur.checked_sub(grid_profit).ok_or(ProgramError::ArithmeticOverflow)?
            }
         } else {
            cur
         };
         cells[idx] = next;
         if !is_impossible_2d_box(m_lo, m_hi, t_lo, t_hi) && next > new_peak {
            new_peak = next;
         }
      }
   }
   Ok(new_peak)
}

/// Insert one cut into a 1D staircase array, duplicating cell `insert_idx` losslessly.
pub fn sep1d_insert_cut(
   cuts: &mut [i16; MAX_1D_CUTS],
   num_cuts: &mut usize,
   cells: &mut [u64; MAX_1D_CELLS],
   cut: i16,
) -> Result<(), ProgramError> {
   let Err(ins) = find_cut(cuts, *num_cuts, cut) else {
      return Ok(());
   };
   if unlikely(*num_cuts >= MAX_1D_CUTS) {
      return Err(ProgramError::InvalidAccountData);
   }
   let old_cells = *num_cuts + 1;
   for i in (ins + 1..old_cells).rev() {
      cells[i + 1] = cells[i];
   }
   cells[ins + 1] = cells[ins];
   for i in (ins..*num_cuts).rev() {
      cuts[i + 1] = cuts[i];
   }
   cuts[ins] = cut;
   *num_cuts += 1;
   Ok(())
}

/// Apply (+1) or unwind (-1) a single-axis bet on a 1D staircase. Returns `new_axis_peak`.
pub fn sep1d_apply_single(
   cuts: &[i16; MAX_1D_CUTS],
   num_cuts: usize,
   cells: &mut [u64; MAX_1D_CELLS],
   is_total_axis: bool,
   mkt: u16,
   side: u8,
   stake: u64,
   profit: u64,
   is_live_rollbackable: bool,
   is_add: bool,
) -> Result<u64, ProgramError> {
   let mut peak = 0u64;
   for idx in 0..=num_cuts {
      let (lo, hi) = band_bounds(cuts, num_cuts, idx, is_total_axis);
      let rep = band_rep(lo, hi);
      let (m_rep, t_rep) = if is_total_axis { (0, rep) } else { (rep, 0) };
      let res = evaluate_margin_total_market(mkt, side, m_rep, t_rep)?;
      let contrib = single_payout_for_result(res, stake, profit, is_live_rollbackable);
      let cur = cells[idx];
      let next = if contrib == 0 {
         cur
      } else if is_add {
         cur.checked_add(contrib).ok_or(ProgramError::ArithmeticOverflow)?
      } else {
         cur.checked_sub(contrib).ok_or(ProgramError::ArithmeticOverflow)?
      };
      cells[idx] = next;
      if next > peak {
         peak = next;
      }
   }
   Ok(peak)
}

/// Apply (+1) or unwind (-1) a single-axis SGP on a 1D staircase. Returns `new_axis_peak`.
pub fn sep1d_apply_sgp(
   cuts: &[i16; MAX_1D_CUTS],
   num_cuts: usize,
   cells: &mut [u64; MAX_1D_CELLS],
   is_total_axis: bool,
   legs: &[GridLegSpec],
   grid_profit: u64,
   is_add: bool,
) -> Result<u64, ProgramError> {
   let mut peak = 0u64;
   for idx in 0..=num_cuts {
      let (lo, hi) = band_bounds(cuts, num_cuts, idx, is_total_axis);
      let rep = band_rep(lo, hi);
      let (m_rep, t_rep) = if is_total_axis { (0, rep) } else { (rep, 0) };
      let mut alive = true;
      for leg in legs {
         let Some(axis) = staircase_cuts_for_market(leg.sport, leg.period, leg.player, leg.mkt) else {
            continue;
         };
         let matches_axis = if is_total_axis {
            axis.total_len > 0 && axis.margin_len == 0
         } else {
            axis.margin_len > 0 && axis.total_len == 0
         };
         if !matches_axis {
            continue;
         }
         if evaluate_margin_total_market(leg.mkt, leg.side, m_rep, t_rep)? == BetResult::Lost {
            alive = false;
            break;
         }
      }
      let cur = cells[idx];
      let next = if alive {
         if is_add {
            cur.checked_add(grid_profit).ok_or(ProgramError::ArithmeticOverflow)?
         } else {
            cur.checked_sub(grid_profit).ok_or(ProgramError::ArithmeticOverflow)?
         }
      } else {
         cur
      };
      cells[idx] = next;
      if next > peak {
         peak = next;
      }
   }
   Ok(peak)
}

/// Compute worst-case `ModifiedWin` fallback profit `p_mod` that must be reserved unnetted for a
/// Mode 0 same-game SGP when one or more priced legs are live (`!is_pregame`).
///
/// - If all priced legs are pregame: individual rollback is impossible and event-wide `Cancelled`
///   drops the whole SGP to `0` profit => returns `0`.
/// - If there is only 1 priced leg: rolling back that leg leaves `1.0x` (0 profit); rolling back a
///   `@0` companion drops the whole event group => returns `0`.
/// - If there are `>= 2` priced legs and at least one priced leg is live: rolling back the lowest-odds
///   live priced leg could leave the other priced legs winning => returns exact upper bound (+1 rounding).
pub fn sgp_live_rollback_mod_profit(
   stake: u64,
   gross_profit: u64,
   legs: &[GridLegSpec],
) -> Result<u64, ProgramError> {
   let mut priced_count = 0usize;
   let mut min_live_priced_odds = u32::MAX;
   let mut min_live_idx = usize::MAX;
   for (i, leg) in legs.iter().enumerate() {
      if leg.odds_scaled > 0 {
         priced_count += 1;
         if !leg.is_pregame && leg.odds_scaled < min_live_priced_odds {
            min_live_priced_odds = leg.odds_scaled;
            min_live_idx = i;
         }
      }
   }
   if priced_count < 2 || min_live_priced_odds == u32::MAX {
      return Ok(0);
   }
   let mut acc = ODDS_SCALE;
   for (i, leg) in legs.iter().enumerate() {
      if i == min_live_idx || leg.odds_scaled == 0 {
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
   let max_mod_payout = (stake as u128)
      .checked_mul(acc)
      .ok_or(ProgramError::ArithmeticOverflow)?
      .checked_add(ODDS_SCALE - 1)
      .ok_or(ProgramError::ArithmeticOverflow)?
      / ODDS_SCALE;
   let mod_profit = max_mod_payout.saturating_sub(stake as u128);
   let capped = core::cmp::min(mod_profit, gross_profit as u128);
   Ok(capped as u64)
}
