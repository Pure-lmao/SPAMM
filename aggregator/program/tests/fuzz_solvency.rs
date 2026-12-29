//! Property-based solvency fuzzing harnesses (`proptest`) against the real on-chain grading,
//! Mode 0 grid/staircase, and Mode 1 DFS verifier modules, all in total-payout terms
//! (MM-vault stake pooling: every reserve and payout is `stake + profit`).

use proptest::prelude::*;
use spamm_aggregator::{
   constants::ODDS_SCALE,
   state::{
      BOOK_ROW_FLAG_IS_MULTI_EVENT, BOOK_ROW_FLAG_IS_NEGATED, BOOK_ROW_FLAG_IS_PARLAY, BookLeg, BookRow, EventId,
      FIXED_GRID_CELLS, GridLegSpec, MAX_1D_CELLS, MAX_1D_CUTS, MAX_2D_CELLS, MAX_2D_MARGIN_CUTS,
      MAX_2D_TOTAL_CUTS, MAX_FIGHT_GRID_CELLS, StackFrame,
      account_bet::BetResult,
      account_result::{
         FIGHT_METHOD_DECISION, FIGHT_METHOD_DQ_TECH, FIGHT_METHOD_KO_TKO, FIGHT_METHOD_SUB,
         FIGHT_WINNER_A, FIGHT_WINNER_B, FIGHT_WINNER_DRAW, FightOutcome, evaluate_fight_market,
         evaluate_score_market,
      },
      band_bounds, build_split_children, compute_book_row_mod_max_profit, dyn2d_apply_sgp,
      dyn2d_apply_single, dyn2d_insert_margin_cut, dyn2d_insert_total_cut, eval_leaf_cliques, eval_leaf_event_grid,
      eval_leaf_event_staircase, eval_leaf_fight_grid, eval_leaf_sum, evaluate_margin_total_market,
      fight_grid_apply_sgp, fight_grid_apply_single, fight_grid_cell_count,
      fight_grid_cell_for_outcome, fight_grid_market_eligible, fight_grid_max_rounds,
      fixed_grid_apply_sgp, fixed_grid_apply_single, fixed_grid_cell_for_score,
      fixed_grid_market_eligible,
      ids::{BOXING, MMA, SOCCER, num_sides_for_mkt},
      is_impossible_2d_box, mask_set, sep1d_apply_single, sep1d_insert_cut,
      sgp_live_rollback_mod_profit, split_market_info, staircase_cuts_for_market,
   },
};

const BASKETBALL: u8 = 4;
/// Bucketed live rollback deadline used for every fuzzed live leg.
const LIVE_DEADLINE: u64 = 1_000;
/// Proof session timestamp inside the live rollback window.
const SESSION_IN_WINDOW: u64 = 0;
/// Proof session timestamp after every bucketed deadline has passed.
const SESSION_EXPIRED: u64 = 2_000;

/// Total payout of a single bet for a graded result (Option B pooling).
fn single_payout(res: BetResult, stake: u64, profit: u64) -> u64 {
   match res {
      BetResult::Won => stake + profit,
      BetResult::HalfWon => stake + profit / 2,
      BetResult::HalfLost => stake / 2,
      BetResult::Lost => 0,
      _ => stake,
   }
}

/// Worst case of a single over "graded" and "rolled back" (refund) when it is live-rollbackable.
fn single_payout_worst(res: BetResult, stake: u64, profit: u64, rollbackable: bool) -> u64 {
   let p = single_payout(res, stake, profit);
   if rollbackable { p.max(stake) } else { p }
}

/// Exact SGP total payout on scoreline `(h, a)` with live legs in `rolled_back_mask` rolled back.
fn sgp_actual_payout(
   stake: u64,
   gross_profit: u64,
   legs: &[GridLegSpec],
   h: u16,
   a: u16,
   rolled_back_mask: u32,
) -> u64 {
   let mut priced_prod: u128 = ODDS_SCALE;
   let mut any_non_void = false;
   let mut any_void = false;
   for (i, leg) in legs.iter().enumerate() {
      let is_rb = ((rolled_back_mask >> i) & 1) == 1 && !leg.is_pregame;
      if is_rb {
         any_void = true;
         continue;
      }
      let res = evaluate_score_market(leg.mkt, leg.side, h, a).unwrap();
      match res {
         BetResult::Lost => return 0,
         BetResult::Won => {
            any_non_void = true;
            if leg.odds_scaled > 0 {
               priced_prod = priced_prod * (leg.odds_scaled as u128) / ODDS_SCALE;
            }
         }
         BetResult::HalfWon => {
            any_non_void = true;
            if leg.odds_scaled > 0 {
               let eff = (leg.odds_scaled as u128 + ODDS_SCALE) / 2;
               priced_prod = priced_prod * eff / ODDS_SCALE;
            }
         }
         BetResult::HalfLost => {
            any_non_void = true;
            if leg.odds_scaled > 0 {
               priced_prod /= 2;
            }
         }
         BetResult::Push | BetResult::Cancelled | BetResult::RolledBack => {
            any_void = true;
         }
         _ => {}
      }
   }
   if !any_non_void {
      return stake;
   }
   if !any_void {
      return stake + gross_profit;
   }
   // A rolled-back @0 companion leg voids the whole event group -> stake refund.
   for (i, leg) in legs.iter().enumerate() {
      if ((rolled_back_mask >> i) & 1) == 1 && !leg.is_pregame && leg.odds_scaled == 0 {
         return stake;
      }
   }
   let mod_payout = ((stake as u128) * priced_prod / ODDS_SCALE) as u64;
   mod_payout.min(stake + gross_profit)
}

/// Mode 0 SGP reservation split, mirroring `prepare_parlay_mode0_netting`:
/// returns `(unnetted, grid_payout, cancel_payout)`.
fn mode0_sgp_split(stake: u64, gross_profit: u64, legs: &[GridLegSpec]) -> (u64, u64, u64) {
   if legs.iter().all(|l| l.is_pregame) {
      (0, stake + gross_profit, stake)
   } else {
      let p_mod = sgp_live_rollback_mod_profit(stake, gross_profit, legs).unwrap();
      (stake + p_mod, gross_profit - p_mod, 0)
   }
}

// ============================================================================
// 1. Result Evaluator Property Tests
// ============================================================================

fn score_mkt_strategy() -> impl Strategy<Value = u16> {
   prop_oneof![
      Just(0u16),
      Just(1u16),
      Just(4u16),
      Just(5u16),
      Just(6u16),
      51u16..=99u16,
      100u16..=299u16,
      300u16..=499u16,
      1000u16..=1300u16,
      2000u16..=2150u16,
      3000u16..=3150u16,
      4000u16..=4050u16,
      5000u16..=5050u16,
      (0u16..=9u16, 0u16..=9u16).prop_map(|(h, a)| 10000 + h * 100 + a),
   ]
}

proptest! {
   #![proptest_config(ProptestConfig::with_cases(5000))]

   #[test]
   fn fuzz_result_evaluator_exclusivity_and_symmetry(
      mkt in score_mkt_strategy(),
      h in 0u16..=150u16,
      a in 0u16..=150u16,
   ) {
      let n_sides = num_sides_for_mkt(mkt).expect("valid score market");
      let mut results = Vec::with_capacity(n_sides as usize);
      for side in 0..n_sides {
         results.push(evaluate_score_market(mkt, side, h, a).expect("evaluates"));
      }

      match mkt {
         // 1X2: exactly one winner.
         1 => {
            let wins = results.iter().filter(|&&r| r == BetResult::Won).count();
            prop_assert_eq!(wins, 1);
         }
         // Double Chance: exactly 2 winners (not home / not away / not draw).
         5 => {
            let wins = results.iter().filter(|&&r| r == BetResult::Won).count();
            prop_assert_eq!(wins, 2);
            prop_assert_eq!(results[0] == BetResult::Won, h <= a);
            prop_assert_eq!(results[1] == BetResult::Won, h >= a);
            prop_assert_eq!(results[2] == BetResult::Won, h != a);
         }
         // Exact Correct Score (1 side).
         10000..=10909 => {
            let eh = (mkt - 10000) / 100;
            let ea = (mkt - 10000) % 100;
            let expected = if h == eh && a == ea { BetResult::Won } else { BetResult::Lost };
            prop_assert_eq!(results[0] as u8, expected as u8);
         }
         // 2-way markets: exact symmetry.
         0 | 4 | 51..=99 | 100..=499 | 1000..=3999 => {
            let r0 = results[0];
            let r1 = results[1];
            match (r0, r1) {
               (BetResult::Won, BetResult::Lost)
               | (BetResult::Lost, BetResult::Won)
               | (BetResult::HalfWon, BetResult::HalfLost)
               | (BetResult::HalfLost, BetResult::HalfWon)
               | (BetResult::Push, BetResult::Push) => {}
               (a_res, b_res) => prop_assert!(
                  false,
                  "invalid 2-way symmetry for mkt={} ({}-{}): ({}, {})",
                  mkt, h, a, a_res as u8, b_res as u8
               ),
            }
         }
         // FT+BTTS (6-way): exactly 1 winner.
         6 => {
            let wins = results.iter().filter(|&&r| r == BetResult::Won).count();
            prop_assert_eq!(wins, 1);
         }
         // Combo BTTS+OU (4000..=4999) and FT+OU (5000..=5999):
         // Non-total lost => Lost; non-total matched + total pushed => Push.
         4000..=4999 => {
            let btts_yes = h > 0 && a > 0;
            let total_diff = 2 * ((h as i32) + (a as i32)) - ((mkt - 4000) as i32);
            for side in 0..4u8 {
               let wants_yes = side < 2;
               let wants_over = (side & 1) == 0;
               let expected = if btts_yes != wants_yes {
                  BetResult::Lost
               } else if total_diff == 0 {
                  BetResult::Push
               } else if (total_diff > 0) == wants_over {
                  BetResult::Won
               } else {
                  BetResult::Lost
               };
               prop_assert_eq!(results[side as usize] as u8, expected as u8);
            }
         }
         5000..=5999 => {
            let actual_1x2 = if h > a { 0u8 } else if a > h { 1 } else { 2 };
            let total_diff = 2 * ((h as i32) + (a as i32)) - ((mkt - 5000) as i32);
            for side in 0..6u8 {
               let wants_1x2 = side % 3;
               let wants_over = side < 3;
               let expected = if actual_1x2 != wants_1x2 {
                  BetResult::Lost
               } else if total_diff == 0 {
                  BetResult::Push
               } else if (total_diff > 0) == wants_over {
                  BetResult::Won
               } else {
                  BetResult::Lost
               };
               prop_assert_eq!(results[side as usize] as u8, expected as u8);
            }
         }
         _ => {}
      }

      // Consistency with evaluate_margin_total_market on all staircase-eligible markets.
      if staircase_cuts_for_market(BASKETBALL, 0, 0, mkt).is_some() {
         let margin = (h as i32) - (a as i32);
         let total = (h as i32) + (a as i32);
         for side in 0..n_sides {
            let mt_res = evaluate_margin_total_market(mkt, side, margin, total).expect("mt eval");
            prop_assert_eq!(mt_res as u8, results[side as usize] as u8);
         }
      }
   }
}


// ============================================================================
// 2. Mode 0 FixedScorelineGrid, Dynamic2DStaircase & Separate1DStaircases Fuzzing
// ============================================================================

fn fixed_grid_mkt_side_strategy() -> impl Strategy<Value = (u16, u8)> {
   prop_oneof![
      (Just(1u16), 0u8..=2u8),
      (Just(4u16), 0u8..=1u8),
      (Just(5u16), 0u8..=2u8),
      (Just(6u16), 0u8..=5u8),
      (51u16..=80u16, 0u8..=1u8),
      (193u16..=207u16, 0u8..=1u8),
      (386u16..=414u16, 0u8..=1u8),
      (1000u16..=1015u16, 0u8..=1u8),
      (2000u16..=2009u16, 0u8..=1u8),
      (3000u16..=3009u16, 0u8..=1u8),
      (4000u16..=4015u16, 0u8..=3u8),
      (5000u16..=5015u16, 0u8..=5u8),
      (0u16..=7u16, 0u16..=7u16).prop_map(|(h, a)| (10000 + h * 100 + a, 0u8)),
   ]
}

fn dyn2d_mkt_side_strategy() -> impl Strategy<Value = (u16, u8)> {
   prop_oneof![
      (Just(0u16), 0u8..=1u8),
      (Just(1u16), 0u8..=2u8),
      (Just(5u16), 0u8..=2u8),
      (185u16..=215u16, 0u8..=1u8),
      (376u16..=424u16, 0u8..=1u8),
      (1010u16..=1060u16, 0u8..=1u8),
      (5004u16..=5020u16, 0u8..=5u8),
   ]
}

proptest! {
   #![proptest_config(ProptestConfig::with_cases(500))]

   /// Fixed grid: `max(grid_peak, event_cancelled_payout) + unnetted` covers every scoreline,
   /// every live-rollback subset, and the event-cancel world; unwinding returns to all-zeros.
   #[test]
   fn fuzz_mode0_fixed_scoreline_grid_solvency_and_unwind(
      singles in prop::collection::vec(
         (fixed_grid_mkt_side_strategy(), 100u64..=10_000u64, 100u64..=10_000u64, any::<bool>()),
         1..=14,
      ),
      sgp_legs in prop::collection::vec((fixed_grid_mkt_side_strategy(), any::<bool>(), 12_000u32..=35_000u32), 2..=3),
      sgp_stake in 50u64..=2_000u64,
   ) {
      let mut cells = [0u64; FIXED_GRID_CELLS];
      let mut cancel = 0u64;

      for &((mkt, side), stake, profit, is_live) in &singles {
         prop_assert!(fixed_grid_market_eligible(SOCCER, 1, 0, mkt));
         fixed_grid_apply_single(&mut cells, SOCCER, 1, 0, mkt, side, stake, profit, is_live, true)
            .expect("apply single");
         cancel += stake;
      }

      let mut total_odds: u128 = ODDS_SCALE;
      let mut legs_spec = Vec::new();
      for &((mkt, side), is_pregame, odds) in &sgp_legs {
         total_odds = total_odds * (odds as u128) / ODDS_SCALE;
         legs_spec.push(GridLegSpec { sport: SOCCER, period: 1, player: 0, mkt, side, is_pregame, odds_scaled: odds });
      }
      let sgp_gross = ((sgp_stake as u128) * total_odds / ODDS_SCALE)
         .saturating_sub(sgp_stake as u128) as u64;
      let (sgp_unnetted, sgp_grid, sgp_cancel) = mode0_sgp_split(sgp_stake, sgp_gross, &legs_spec);
      let (_, grid_peak) = fixed_grid_apply_sgp(&mut cells, &legs_spec, sgp_grid, true).unwrap();
      cancel += sgp_cancel;
      let total_reserved = grid_peak.max(cancel) + sgp_unnetted;

      // Event-cancel world: every stake is refunded.
      let all_stakes: u64 = singles.iter().map(|s| s.1).sum::<u64>() + sgp_stake;
      prop_assert!(total_reserved >= all_stakes, "cancel world underfunded");

      for h in 0u16..=14u16 {
         for a in 0u16..=14u16 {
            let mut single_sum = 0u64;
            for &((mkt, side), stake, profit, is_live) in &singles {
               let res = evaluate_score_market(mkt, side, h, a).unwrap();
               single_sum += single_payout_worst(res, stake, profit, is_live);
            }
            let cell_idx = fixed_grid_cell_for_score(h, a);
            for rb_mask in 0u32..(1u32 << legs_spec.len()) {
               let sgp_pay = sgp_actual_payout(sgp_stake, sgp_gross, &legs_spec, h, a, rb_mask);
               let actual_total = single_sum + sgp_pay;
               prop_assert!(
                  total_reserved >= actual_total,
                  "FixedGrid underfunded at ({}-{}), rb_mask={}: reserved={} < actual={}",
                  h, a, rb_mask, total_reserved, actual_total
               );
               if rb_mask == 0 {
                  prop_assert!(cells[cell_idx] + sgp_unnetted >= actual_total);
               }
            }
         }
      }

      let (_, mut peak) = fixed_grid_apply_sgp(&mut cells, &legs_spec, sgp_grid, false).unwrap();
      for &((mkt, side), stake, profit, is_live) in singles.iter().rev() {
         let (_, next_peak) = fixed_grid_apply_single(
            &mut cells, SOCCER, 1, 0, mkt, side, stake, profit, is_live, false,
         ).expect("unwind single");
         peak = next_peak;
      }
      prop_assert_eq!(peak, 0);
      prop_assert_eq!(cells, [0u64; FIXED_GRID_CELLS]);
   }

   #[test]
   fn fuzz_mode0_dyn2d_moving_lines_equivalence_and_unwind(
      bets in prop::collection::vec(
         (dyn2d_mkt_side_strategy(), 100u64..=5_000u64, 100u64..=5_000u64, any::<bool>()),
         1..=6,
      ),
   ) {
      let mut m_cuts = [0i16; MAX_2D_MARGIN_CUTS];
      let mut t_cuts = [0i16; MAX_2D_TOTAL_CUTS];
      let mut num_m = 0usize;
      let mut num_t = 0usize;
      let mut cells = [0u64; MAX_2D_CELLS];
      let mut peak = 0u64;
      let mut accepted: Vec<(u16, u8, u64, u64, bool)> = Vec::new();

      for &((mkt, side), stake, profit, is_live) in &bets {
         let Some(axis) = staircase_cuts_for_market(BASKETBALL, 0, 0, mkt) else {
            continue;
         };
         let mut sim_m = m_cuts;
         let mut sim_nm = num_m;
         let mut sim_t = t_cuts;
         let mut sim_nt = num_t;
         let mut ok = true;
         for i in 0..axis.margin_len {
            let c = axis.margin[i];
            if !sim_m[..sim_nm].contains(&c) {
               if sim_nm >= MAX_2D_MARGIN_CUTS { ok = false; break; }
               sim_m[sim_nm] = c;
               sim_nm += 1;
            }
         }
         for i in 0..axis.total_len {
            let c = axis.total[i];
            if !sim_t[..sim_nt].contains(&c) {
               if sim_nt >= MAX_2D_TOTAL_CUTS { ok = false; break; }
               sim_t[sim_nt] = c;
               sim_nt += 1;
            }
         }
         if !ok { continue; }

         for i in 0..axis.margin_len {
            dyn2d_insert_margin_cut(&mut m_cuts, &mut num_m, num_t, &mut cells, axis.margin[i]).unwrap();
         }
         for i in 0..axis.total_len {
            dyn2d_insert_total_cut(&mut t_cuts, num_m, &mut num_t, &mut cells, axis.total[i]).unwrap();
         }
         peak = dyn2d_apply_single(
            &m_cuts, num_m, &t_cuts, num_t, &mut cells, mkt, side, stake, profit, is_live, true,
         ).unwrap();
         accepted.push((mkt, side, stake, profit, is_live));
      }

      // A fresh grid with all final cuts up front must match bit-for-bit.
      let mut fresh_cells = [0u64; MAX_2D_CELLS];
      let mut fresh_peak = 0u64;
      for &(mkt, side, stake, profit, is_live) in &accepted {
         fresh_peak = dyn2d_apply_single(
            &m_cuts, num_m, &t_cuts, num_t, &mut fresh_cells, mkt, side, stake, profit, is_live, true,
         ).unwrap();
      }
      let active_len = (num_m + 1) * (num_t + 1);
      prop_assert_eq!(peak, fresh_peak);
      prop_assert_eq!(&cells[..active_len], &fresh_cells[..active_len]);

      for h in 0u16..=35u16 {
         for a in 0u16..=35u16 {
            let mut oracle = 0u64;
            for &(mkt, side, stake, profit, is_live) in &accepted {
               let res = evaluate_score_market(mkt, side, h, a).unwrap();
               oracle += single_payout_worst(res, stake, profit, is_live);
            }
            prop_assert!(
               peak >= oracle,
               "Dyn2D underfunded at ({}-{}): peak={} < oracle={}",
               h, a, peak, oracle
            );
         }
      }

      // `is_impossible_2d_box` never skips a box containing a real (h, a).
      let cols = num_m + 1;
      let rows = num_t + 1;
      for h in 0i32..=35 {
         for a in 0i32..=35 {
            let m = h - a;
            let t = h + a;
            let mut found_c = cols - 1;
            for c in 0..num_m {
               if m <= m_cuts[c] as i32 { found_c = c; break; }
            }
            let mut found_r = rows - 1;
            for r in 0..num_t {
               if t <= t_cuts[r] as i32 { found_r = r; break; }
            }
            let (m_lo, m_hi) = band_bounds(&m_cuts, num_m, found_c, false);
            let (t_lo, t_hi) = band_bounds(&t_cuts, num_t, found_r, true);
            prop_assert!(!is_impossible_2d_box(m_lo, m_hi, t_lo, t_hi));
         }
      }

      for &(mkt, side, stake, profit, is_live) in accepted.iter().rev() {
         peak = dyn2d_apply_single(
            &m_cuts, num_m, &t_cuts, num_t, &mut cells, mkt, side, stake, profit, is_live, false,
         ).unwrap();
      }
      prop_assert_eq!(peak, 0);
      prop_assert!(cells[..active_len].iter().all(|&v| v == 0));
   }

   #[test]
   fn fuzz_mode0_dyn2d_sgp_and_sep1d_solvency(
      m_mkt in 190u16..=210u16,
      m_side in 0u8..=1u8,
      t_mkt in 1010u16..=1040u16,
      t_side in 0u8..=1u8,
      s_m in 100u64..=3000u64,
      p_m in 100u64..=3000u64,
      s_t in 100u64..=3000u64,
      p_t in 100u64..=3000u64,
      sgp_stake in 100u64..=3000u64,
      sgp_odds_m in 13_000u32..=30_000u32,
      sgp_odds_t in 13_000u32..=30_000u32,
   ) {
      let mut m_cuts = [0i16; MAX_2D_MARGIN_CUTS];
      let mut t_cuts = [0i16; MAX_2D_TOTAL_CUTS];
      let mut num_m = 0usize;
      let mut num_t = 0usize;
      let mut cells = [0u64; MAX_2D_CELLS];

      let am = staircase_cuts_for_market(BASKETBALL, 0, 0, m_mkt).unwrap();
      let at = staircase_cuts_for_market(BASKETBALL, 0, 0, t_mkt).unwrap();
      for i in 0..am.margin_len {
         dyn2d_insert_margin_cut(&mut m_cuts, &mut num_m, num_t, &mut cells, am.margin[i]).unwrap();
      }
      for i in 0..at.total_len {
         dyn2d_insert_total_cut(&mut t_cuts, num_m, &mut num_t, &mut cells, at.total[i]).unwrap();
      }
      dyn2d_apply_single(&m_cuts, num_m, &t_cuts, num_t, &mut cells, m_mkt, m_side, s_m, p_m, false, true).unwrap();
      dyn2d_apply_single(&m_cuts, num_m, &t_cuts, num_t, &mut cells, t_mkt, t_side, s_t, p_t, false, true).unwrap();
      let legs = [
         GridLegSpec { sport: BASKETBALL, period: 0, player: 0, mkt: m_mkt, side: m_side, is_pregame: true, odds_scaled: sgp_odds_m },
         GridLegSpec { sport: BASKETBALL, period: 0, player: 0, mkt: t_mkt, side: t_side, is_pregame: true, odds_scaled: sgp_odds_t },
      ];
      let prod = (ODDS_SCALE * sgp_odds_m as u128 / ODDS_SCALE) * sgp_odds_t as u128 / ODDS_SCALE;
      let sgp_gross = ((sgp_stake as u128) * prod / ODDS_SCALE).saturating_sub(sgp_stake as u128) as u64;
      let (_, sgp_grid, sgp_cancel) = mode0_sgp_split(sgp_stake, sgp_gross, &legs);
      let peak_2d = dyn2d_apply_sgp(&m_cuts, num_m, &t_cuts, num_t, &mut cells, &legs, sgp_grid, true).unwrap();
      let cancel_2d = s_m + s_t + sgp_cancel;
      let reserved_2d = peak_2d.max(cancel_2d);

      let mut s_m_cuts = [0i16; MAX_1D_CUTS];
      let mut s_t_cuts = [0i16; MAX_1D_CUTS];
      let mut s_nm = 0usize;
      let mut s_nt = 0usize;
      let mut s_m_cells = [0u64; MAX_1D_CELLS];
      let mut s_t_cells = [0u64; MAX_1D_CELLS];
      for i in 0..am.margin_len {
         sep1d_insert_cut(&mut s_m_cuts, &mut s_nm, &mut s_m_cells, am.margin[i]).unwrap();
      }
      for i in 0..at.total_len {
         sep1d_insert_cut(&mut s_t_cuts, &mut s_nt, &mut s_t_cells, at.total[i]).unwrap();
      }
      let m_peak = sep1d_apply_single(&s_m_cuts, s_nm, &mut s_m_cells, false, m_mkt, m_side, s_m, p_m, false, true).unwrap();
      let t_peak = sep1d_apply_single(&s_t_cuts, s_nt, &mut s_t_cells, true, t_mkt, t_side, s_t, p_t, false, true).unwrap();
      let reserved_1d = (m_peak + t_peak).max(s_m + s_t);

      prop_assert!(reserved_2d >= s_m + s_t + sgp_stake, "2D cancel world underfunded");
      for h in 0u16..=30u16 {
         for a in 0u16..=30u16 {
            let rm = evaluate_score_market(m_mkt, m_side, h, a).unwrap();
            let rt = evaluate_score_market(t_mkt, t_side, h, a).unwrap();
            let sgp_pay = sgp_actual_payout(sgp_stake, sgp_gross, &legs, h, a, 0);
            let singles_pay = single_payout(rm, s_m, p_m) + single_payout(rt, s_t, p_t);
            prop_assert!(reserved_2d >= singles_pay + sgp_pay, "Dyn2D+SGP underfunded at ({}-{})", h, a);
            prop_assert!(reserved_1d >= singles_pay, "Sep1D underfunded at ({}-{})", h, a);
         }
      }
   }
}

// ============================================================================
// 3. Mode 1 DFS Verifier, Async Catch-Up, Settlement-Order & Late-Rollback Fuzzing
// ============================================================================

#[derive(Clone)]
struct FuzzTicket {
   stake: u64,
   reserved_profit: u64,
   legs: Vec<BookLeg>,
   /// Set once an Option 2 late rollback was accepted: legs re-keyed to `u64::MAX` are RolledBack.
   late_rolled_back: bool,
}

impl core::fmt::Debug for FuzzTicket {
   fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
      f.debug_struct("FuzzTicket")
         .field("stake", &self.stake)
         .field("reserved_profit", &self.reserved_profit)
         .field("num_legs", &self.legs.len())
         .finish()
   }
}

fn leg_rollbackable(leg: &BookLeg, session_ts: u64) -> bool {
   leg.rollback_deadline != 0 && session_ts <= leg.rollback_deadline
}

fn build_rows(tickets: &[FuzzTicket]) -> (Vec<BookRow>, Vec<BookLeg>) {
   let mut rows = Vec::with_capacity(tickets.len());
   let mut all_legs = Vec::new();
   for t in tickets {
      let leg_start = all_legs.len() as u32;
      all_legs.extend_from_slice(&t.legs);
      let (mod_max, is_multi_event) =
         compute_book_row_mod_max_profit(
            t.stake,
            t.reserved_profit,
            false,
            &t.legs,
         ).unwrap();
      let mut flags = 0u8;
      if t.legs.len() > 1 {
         flags |= BOOK_ROW_FLAG_IS_PARLAY;
      }
      if is_multi_event {
         flags |= BOOK_ROW_FLAG_IS_MULTI_EVENT;
      }
      rows.push(BookRow {
         ticket_type_hash: [0u8; 32],
         stake: t.stake,
         reserved_profit: t.reserved_profit,
         modified_win_max_profit: mod_max,
         leg_start,
         num_legs: t.legs.len() as u8,
         flags,
         island_id: u16::MAX,
      });
   }
   (rows, all_legs)
}

fn root_frame(n: usize) -> StackFrame {
   let mut root = StackFrame::default();
   for i in 0..n {
      mask_set(&mut root.full_mask, i);
   }
   root
}

/// Exact Mode 1 verifier DFS cap: real `build_split_children` on each target, real `eval_leaf_sum`
/// (full + mod + `stake_only_mask` rows, total-payout terms) at the leaves.
fn compute_verifier_dfs_cap(
   rows: &[BookRow],
   legs: &[BookLeg],
   frame: &StackFrame,
   split_targets: &[usize],
   depth: usize,
   session_ts: u64,
) -> u64 {
   if depth == split_targets.len() {
      return eval_leaf_sum(frame, rows.len(), session_ts, |li| Ok(rows[li]), |i| Ok(legs[i as usize]))
         .unwrap();
   }
   let target_global_leg = split_targets[depth] as u32;
   let target_leg = legs[target_global_leg as usize];
   let info = split_market_info(target_leg.event_id.sport, target_leg.player, target_leg.mkt)
      .expect("splittable target");
   let mut children = [StackFrame::default(); 12];
   let n = build_split_children(
      frame,
      rows.len(),
      &target_leg,
      target_global_leg,
      info,
      session_ts,
      |li| Ok(rows[li]),
      |i| Ok(legs[i as usize]),
      &mut children,
   )
   .expect("build_split_children");
   let mut worst = 0u64;
   for c in 0..n {
      worst = worst.max(compute_verifier_dfs_cap(rows, legs, &children[c], split_targets, depth + 1, session_ts));
   }
   worst
}

/// First leg index per event (soccer book events 0..=2) to use as `SplitMarket` targets.
fn split_targets_for(legs: &[BookLeg]) -> Vec<usize> {
   let mut first: [Option<usize>; 3] = [None; 3];
   for (i, leg) in legs.iter().enumerate() {
      let ev = leg.event_id.event as usize;
      if first[ev].is_none() {
         first[ev] = Some(i);
      }
   }
   first.into_iter().flatten().collect()
}

/// Exact total payout of one ticket under a world: `outcomes[ev]` is `None` (event Cancelled) or
/// `Some(side)` (`2` = Push / quarter-ball half). `rb_mask` bit `ev` rolls back live legs on `ev`
/// while they are still rollbackable at `session_ts`; late-rolled-back legs are always RolledBack.
fn eval_world_ticket_payout(
   ticket: &FuzzTicket,
   outcomes: &[Option<u8>],
   rb_mask: u8,
   session_ts: u64,
) -> u64 {
   let mut prod: u128 = ODDS_SCALE;
   let mut any_non_void = false;
   let mut any_void = false;
   let mut all_won = true;
   let mut single_res = BetResult::Pending;

   for leg in &ticket.legs {
      let ev = leg.event_id.event as usize;
      let is_rb = if ticket.late_rolled_back && leg.rollback_deadline == u64::MAX {
         true
      } else {
         leg_rollbackable(leg, session_ts) && ((rb_mask >> ev) & 1) == 1
      };
      let res = if is_rb {
         BetResult::RolledBack
      } else {
         match outcomes[ev] {
            None => BetResult::Cancelled,
            Some(2) => {
               if leg.mkt == 401 {
                  if leg.side == 0 { BetResult::HalfWon } else { BetResult::HalfLost }
               } else {
                  BetResult::Push
               }
            }
            Some(win_side) => {
               if leg.side == win_side { BetResult::Won } else { BetResult::Lost }
            }
         }
      };
      single_res = res;
      match res {
         BetResult::Lost => return 0,
         BetResult::Won => {
            any_non_void = true;
            if leg.odds_scaled > 0 {
               prod = prod * (leg.odds_scaled as u128) / ODDS_SCALE;
            }
         }
         BetResult::HalfWon => {
            any_non_void = true;
            all_won = false;
            if leg.odds_scaled > 0 {
               let eff = (leg.odds_scaled as u128 + ODDS_SCALE) / 2;
               prod = prod * eff / ODDS_SCALE;
            }
         }
         BetResult::HalfLost => {
            any_non_void = true;
            all_won = false;
            if leg.odds_scaled > 0 {
               prod /= 2;
            }
         }
         _ => {
            any_void = true;
            all_won = false;
         }
      }
   }

   if ticket.legs.len() == 1 {
      return single_payout(single_res, ticket.stake, ticket.reserved_profit);
   }
   if !any_non_void {
      return ticket.stake;
   }
   if all_won && !any_void {
      return ticket.stake + ticket.reserved_profit;
   }
   let mod_payout = ((ticket.stake as u128) * prod / ODDS_SCALE) as u64;
   mod_payout.min(ticket.stake + ticket.reserved_profit)
}

fn fuzz_book_strategy() -> impl Strategy<Value = Vec<FuzzTicket>> {
   // 3 events:
   //   ev 0: mkt 201 (spread -0.5, binary no push)
   //   ev 1: mkt 200 (spread 0.0, binary with integer Push)
   //   ev 2: mkt 401 (AH +0.25, quarter-ball HalfWon/HalfLost)
   let leg_strat = (0u64..=2u64, 0u8..=1u8, any::<bool>(), 13_000u32..=32_000u32);
   let ticket_strat = (100u64..=2_000u64, prop::collection::vec(leg_strat, 1..=3)).prop_map(
      |(stake, raw_legs)| {
         let mut used_ev = [false; 3];
         let mut legs = Vec::new();
         let mut total_odds: u128 = ODDS_SCALE;
         for (ev, side, is_live, odds) in raw_legs {
            if used_ev[ev as usize] {
               continue;
            }
            used_ev[ev as usize] = true;
            let mkt = match ev {
               0 => 201u16,
               1 => 200u16,
               _ => 401u16,
            };
            total_odds = total_odds * (odds as u128) / ODDS_SCALE;
            legs.push(BookLeg {
               event_id: EventId { event: ev, league: 1, sport: SOCCER },
               player: 0,
               mkt,
               period: 1,
               operator_idx: 0,
               side,
               rollback_deadline: if is_live { LIVE_DEADLINE } else { 0 },
               odds_scaled: odds,
            });
         }
         let payout = (stake as u128) * total_odds / ODDS_SCALE;
         let reserved_profit = payout.saturating_sub(stake as u128) as u64;
         FuzzTicket { stake, reserved_profit, legs, late_rolled_back: false }
      },
   );
   prop::collection::vec(ticket_strat, 2..=12)
}

const EV0_OPTS: [Option<u8>; 3] = [None, Some(0), Some(1)];
const EV12_OPTS: [Option<u8>; 4] = [None, Some(0), Some(1), Some(2)];

/// Worst total payout over every world outcome and every live-rollback mask.
fn brute_force_worst(tickets: &[FuzzTicket], session_ts: u64) -> u64 {
   let mut worst = 0u64;
   for &o0 in &EV0_OPTS {
      for &o1 in &EV12_OPTS {
         for &o2 in &EV12_OPTS {
            let outcomes = [o0, o1, o2];
            for rb_mask in 0u8..8u8 {
               let total: u64 =
                  tickets.iter().map(|t| eval_world_ticket_payout(t, &outcomes, rb_mask, session_ts)).sum();
               worst = worst.max(total);
            }
         }
      }
   }
   worst
}

/// Option 2 late-rollback encumbrance bump, mirroring `rollback_bet`: singles bump by stake;
/// parlays bump by stake when every leg is rolled back, else by `stake + mod_max` (or the full payout
/// when `mod_max == 0`) computed on the re-keyed legs.
fn late_rollback_bump(t: &FuzzTicket, rekeyed: &[BookLeg]) -> u64 {
   if t.legs.len() == 1 || rekeyed.iter().all(|l| l.rollback_deadline == u64::MAX) {
      return t.stake;
   }
   let (mod_max, _) = compute_book_row_mod_max_profit(
      t.stake,
      t.reserved_profit,
      false,
      rekeyed,
   ).unwrap();
   if mod_max > 0 { t.stake + mod_max } else { t.stake + t.reserved_profit }
}

/// Basketball book for staircase / margin-total implication fuzzing.
fn bball_event() -> EventId {
   EventId { event: 9, league: 1, sport: BASKETBALL }
}

fn bball_single_mkt_strategy() -> impl Strategy<Value = (u16, u8)> {
   prop_oneof![
      (Just(0u16), 0u8..=1u8),
      (185u16..=215u16, 0u8..=1u8),
      (1010u16..=1060u16, 0u8..=1u8),
   ]
}

/// Half-point spread / total legs (no push) for staircase SGPs.
fn bball_sgp_strategy() -> impl Strategy<Value = ((u16, u8, u32), (u16, u8, u32), u64)> {
   (
      (92u16..=107u16, 0u8..=1u8, 14_000u32..=26_000u32).prop_map(|(k, s, o)| (2 * k + 1, s, o)),
      (505u16..=529u16, 0u8..=1u8, 14_000u32..=26_000u32).prop_map(|(k, s, o)| (2 * k + 1, s, o)),
      100u64..=2_000u64,
   )
}

fn bball_leg(mkt: u16, side: u8, odds: u32, live: bool) -> BookLeg {
   BookLeg {
      event_id: bball_event(),
      player: 0,
      mkt,
      period: 0,
      operator_idx: 0,
      side,
      rollback_deadline: if live { LIVE_DEADLINE } else { 0 },
      odds_scaled: odds,
   }
}

/// Build basketball tickets: singles (optionally live) + pregame 2-leg spread x total SGPs.
fn bball_tickets(
   singles: &[((u16, u8), u64, u64, bool)],
   sgps: &[((u16, u8, u32), (u16, u8, u32), u64)],
) -> Vec<FuzzTicket> {
   let mut out = Vec::new();
   for &((mkt, side), stake, profit, live) in singles {
      out.push(FuzzTicket {
         stake,
         reserved_profit: profit,
         legs: vec![bball_leg(mkt, side, 0, live)],
         late_rolled_back: false,
      });
   }
   for &((m1, s1, o1), (m2, s2, o2), stake) in sgps {
      let prod = (ODDS_SCALE * o1 as u128 / ODDS_SCALE) * o2 as u128 / ODDS_SCALE;
      let profit = ((stake as u128) * prod / ODDS_SCALE).saturating_sub(stake as u128) as u64;
      out.push(FuzzTicket {
         stake,
         reserved_profit: profit,
         legs: vec![bball_leg(m1, s1, o1, false), bball_leg(m2, s2, o2, false)],
         late_rolled_back: false,
      });
   }
   out
}

/// Worst basketball payout over FT scores (live singles may be rolled back while rollbackable)
/// and the event-cancel world.
fn bball_brute_force_worst(tickets: &[FuzzTicket], session_ts: u64) -> u64 {
   let mut worst: u64 = tickets.iter().map(|t| t.stake).sum();
   for h in 0u16..=45 {
      for a in 0u16..=45 {
         let mut tot = 0u64;
         for t in tickets {
            if t.legs.len() == 1 {
               let leg = &t.legs[0];
               let res = evaluate_score_market(leg.mkt, leg.side, h, a).unwrap();
               tot += single_payout_worst(res, t.stake, t.reserved_profit, leg_rollbackable(leg, session_ts));
            } else if t
               .legs
               .iter()
               .all(|l| evaluate_score_market(l.mkt, l.side, h, a).unwrap() == BetResult::Won)
            {
               tot += t.stake + t.reserved_profit;
            }
         }
         worst = worst.max(tot);
      }
   }
   worst
}

proptest! {
   #![proptest_config(ProptestConfig::with_cases(300))]

   /// DFS (SplitMarket + LeafSum with full/mod/stake-only rows) covers every world and every
   /// live-rollback mask, both inside the rollback window and after bucketed expiry.
   #[test]
   fn fuzz_mode1_dfs_full_mod_stake_only_soundness(
      tickets in fuzz_book_strategy(),
      expired in any::<bool>(),
   ) {
      let session_ts = if expired { SESSION_EXPIRED } else { SESSION_IN_WINDOW };
      let (rows, all_legs) = build_rows(&tickets);
      let root = root_frame(rows.len());
      let targets = split_targets_for(&all_legs);
      let proven_cap = compute_verifier_dfs_cap(&rows, &all_legs, &root, &targets, 0, session_ts);
      let worst = brute_force_worst(&tickets, session_ts);
      prop_assert!(
         proven_cap >= worst,
         "Mode 1 DFS UNDERFUNDED! cap={} < worst={} (session_ts={})",
         proven_cap, worst, session_ts
      );
      // Expiry can only lower the requirement.
      if expired {
         let in_window = compute_verifier_dfs_cap(&rows, &all_legs, &root, &targets, 0, SESSION_IN_WINDOW);
         prop_assert!(in_window >= proven_cap);
      }
   }

   /// `LeafEventGrid`: `max(grid_peak, cancel_total)` covers every scoreline (live singles kept at
   /// stake while rollbackable) and the event-cancel world.
   #[test]
   fn fuzz_mode1_leaf_event_grid_solvency(
      singles in prop::collection::vec(
         (fixed_grid_mkt_side_strategy(), 100u64..=5_000u64, 100u64..=5_000u64, any::<bool>()),
         1..=10,
      ),
      expired in any::<bool>(),
   ) {
      let session_ts = if expired { SESSION_EXPIRED } else { SESSION_IN_WINDOW };
      let eid = EventId { event: 42, league: 1, sport: SOCCER };
      let mut rows = Vec::with_capacity(singles.len());
      let mut legs = Vec::with_capacity(singles.len());
      for &((mkt, side), stake, profit, live) in &singles {
         let leg_start = legs.len() as u32;
         legs.push(BookLeg {
            event_id: eid,
            player: 0,
            mkt,
            period: 1,
            operator_idx: 0,
            side,
            rollback_deadline: if live { LIVE_DEADLINE } else { 0 },
            odds_scaled: 0,
         });
         rows.push(BookRow {
            ticket_type_hash: [0u8; 32],
            stake,
            reserved_profit: profit,
            modified_win_max_profit: 0,
            leg_start,
            num_legs: 1,
            flags: 0,
            island_id: u16::MAX,
         });
      }
      let root = root_frame(rows.len());
      let grid_cap = eval_leaf_event_grid(
         &root, rows.len(), 0, &eid, 1, session_ts, |li| Ok(rows[li]), |i| Ok(legs[i as usize]),
      ).unwrap();

      let cancel: u64 = singles.iter().map(|s| s.1).sum();
      prop_assert!(grid_cap >= cancel, "LeafEventGrid cancel world underfunded");
      for h in 0u16..=14u16 {
         for a in 0u16..=14u16 {
            let mut oracle = 0u64;
            for (i, &((mkt, side), stake, profit, _)) in singles.iter().enumerate() {
               let res = evaluate_score_market(mkt, side, h, a).unwrap();
               oracle += single_payout_worst(res, stake, profit, leg_rollbackable(&legs[i], session_ts));
            }
            prop_assert!(
               grid_cap >= oracle,
               "LeafEventGrid underfunded at ({}-{}): cap={} < oracle={}",
               h, a, grid_cap, oracle
            );
         }
      }
   }

   /// `LeafEventStaircase`: ML + integer/half spreads + totals + spread x total SGPs on one
   /// basketball event net soundly in one op (scorelines + cancel world + live rollbacks).
   #[test]
   fn fuzz_mode1_leaf_event_staircase_solvency(
      singles in prop::collection::vec(
         (bball_single_mkt_strategy(), 100u64..=5_000u64, 100u64..=5_000u64, any::<bool>()),
         1..=5,
      ),
      sgps in prop::collection::vec(bball_sgp_strategy(), 0..=2),
      expired in any::<bool>(),
   ) {
      let session_ts = if expired { SESSION_EXPIRED } else { SESSION_IN_WINDOW };
      let tickets = bball_tickets(&singles, &sgps);
      let (rows, legs) = build_rows(&tickets);
      let root = root_frame(rows.len());
      let eid = bball_event();
      let cap = eval_leaf_event_staircase(
         &root, rows.len(), 0, &eid, 0, session_ts, |li| Ok(rows[li]), |i| Ok(legs[i as usize]),
      );
      prop_assume!(cap.is_ok(), "staircase cut budget exceeded");
      let cap = cap.unwrap();
      let worst = bball_brute_force_worst(&tickets, session_ts);
      prop_assert!(cap >= worst, "LeafEventStaircase underfunded: cap={} < worst={}", cap, worst);
   }

   /// `SplitMarket` margin/total implications: splitting on a spread leg then a total leg (with
   /// implied wins/losses propagated to the other lines) never under-reserves.
   #[test]
   fn fuzz_mode1_split_market_margin_total_implications(
      singles in prop::collection::vec(
         (bball_single_mkt_strategy(), 100u64..=5_000u64, 100u64..=5_000u64, any::<bool>()),
         1..=6,
      ),
      sgps in prop::collection::vec(bball_sgp_strategy(), 0..=2),
      expired in any::<bool>(),
   ) {
      let session_ts = if expired { SESSION_EXPIRED } else { SESSION_IN_WINDOW };
      let tickets = bball_tickets(&singles, &sgps);
      let (rows, legs) = build_rows(&tickets);
      let root = root_frame(rows.len());
      let mut targets = Vec::new();
      if let Some(i) = legs.iter().position(|l| (100..=299).contains(&l.mkt) || l.mkt == 0) {
         targets.push(i);
      }
      if let Some(i) = legs.iter().position(|l| (1000..=1999).contains(&l.mkt)) {
         targets.push(i);
      }
      let cap = compute_verifier_dfs_cap(&rows, &legs, &root, &targets, 0, session_ts);
      let worst = bball_brute_force_worst(&tickets, session_ts);
      prop_assert!(cap >= worst, "SplitMarket implications underfunded: cap={} < worst={}", cap, worst);
   }

   /// Async catch-up (`c_snap + added_since - paid_since`) followed by an adversarial MM that
   /// withdraws every free unit after each settle: winners-first settlement stays solvent.
   #[test]
   fn fuzz_mode1_async_catchup_and_settlement_order_solvency(
      tickets in fuzz_book_strategy(),
      mid_fills in prop::collection::vec((0u8..=1u8, 100u64..=2_000u64, 100u64..=2_000u64), 0..=4),
      o0 in prop_oneof![Just(None), Just(Some(0u8)), Just(Some(1u8))],
      o1 in prop_oneof![Just(None), Just(Some(0u8)), Just(Some(1u8)), Just(Some(2u8))],
      o2 in prop_oneof![Just(None), Just(Some(0u8)), Just(Some(1u8)), Just(Some(2u8))],
      rb_mask in 0u8..8u8,
      settle_mid_count in 0usize..=4usize,
      losers_first in any::<bool>(),
   ) {
      let outcomes = [o0, o1, o2];
      let session_ts = SESSION_IN_WINDOW;
      let (rows, all_legs) = build_rows(&tickets);
      let root = root_frame(rows.len());
      let c_snap = compute_verifier_dfs_cap(&rows, &all_legs, &root, &split_targets_for(&all_legs), 0, session_ts);

      // Fill-time reservation is the full payout of every ticket.
      let gross_open: u64 = tickets.iter().map(|t| t.stake + t.reserved_profit).sum();
      let mut enc = gross_open;
      let mut vault_bal = gross_open;
      let mut open_reserved = gross_open;
      let mut cum_added = gross_open;
      let mut cum_paid = 0u64;
      let snap_added = cum_added;
      let snap_paid = cum_paid;

      // (reserved total payout, actual payout)
      let mut remaining: Vec<(u64, u64)> = tickets
         .iter()
         .map(|t| (t.stake + t.reserved_profit, eval_world_ticket_payout(t, &outcomes, rb_mask, session_ts)))
         .collect();

      // Mid-proof pregame singles on ev 0 (mkt 201): stake pooled + payout reserved.
      for &(side, stake, prof) in &mid_fills {
         let total = stake + prof;
         enc += total;
         vault_bal += total;
         open_reserved += total;
         cum_added = cum_added.wrapping_add(total);
         let paid = match o0 {
            None => stake,
            Some(s) if s == side => total,
            _ => 0,
         };
         remaining.push((total, paid));
      }

      if losers_first {
         remaining.sort_by_key(|&(_, paid)| paid);
      } else {
         remaining.sort_by(|a, b| b.1.cmp(&a.1));
      }
      let mid_n = core::cmp::min(settle_mid_count, remaining.len());
      for (res_p, paid) in remaining.drain(..mid_n) {
         prop_assert!(vault_bal >= paid);
         vault_bal -= paid;
         open_reserved -= res_p;
         enc = if open_reserved == 0 { 0 } else { enc.saturating_sub(paid) };
         cum_paid = cum_paid.wrapping_add(paid);
      }

      let added_since = cum_added.wrapping_sub(snap_added);
      let paid_since = cum_paid.wrapping_sub(snap_paid);
      let candidate = c_snap.checked_add(added_since).unwrap().saturating_sub(paid_since);
      enc = core::cmp::min(enc, candidate);
      vault_bal = vault_bal.min(enc);

      remaining.sort_by(|a, b| b.1.cmp(&a.1));
      for (res_p, paid) in remaining {
         prop_assert!(
            vault_bal >= paid,
            "INSOLVENT after async catch-up + withdrawal! vault_bal={} < paid={}",
            vault_bal, paid
         );
         vault_bal -= paid;
         open_reserved -= res_p;
         enc = if open_reserved == 0 { 0 } else { enc.saturating_sub(paid) };
         vault_bal = vault_bal.min(enc);
      }
      prop_assert_eq!(open_reserved, 0);
      prop_assert_eq!(enc, 0);
   }

   /// Option 2 late rollback: after bucketed expiry the proof drops rollback reserves; a late
   /// rollback always executes (recording a temporary deficit when `liability < enc + bump`
   /// until collateral shortfall is pulled), re-keys the legs to `u64::MAX`, and settlement stays
   /// solvent once the shortfall is funded.
   #[test]
   fn fuzz_mode1_option2_late_rollback_solvency(
      tickets in fuzz_book_strategy(),
      lr_mask in any::<u16>(),
      buffer in 0u64..=6_000u64,
      o0 in prop_oneof![Just(None), Just(Some(0u8)), Just(Some(1u8))],
      o1 in prop_oneof![Just(None), Just(Some(0u8)), Just(Some(1u8)), Just(Some(2u8))],
      o2 in prop_oneof![Just(None), Just(Some(0u8)), Just(Some(1u8)), Just(Some(2u8))],
   ) {
      let mut tickets = tickets;
      let outcomes = [o0, o1, o2];
      let (rows, all_legs) = build_rows(&tickets);
      let root = root_frame(rows.len());
      let c_exp = compute_verifier_dfs_cap(&rows, &all_legs, &root, &split_targets_for(&all_legs), 0, SESSION_EXPIRED);

      let mut enc = c_exp;
      let mut vault_bal = c_exp + buffer;
      let mut deficit_recorded = false;
      let mut accepted = 0usize;
      for (i, t) in tickets.iter_mut().enumerate() {
         if (lr_mask >> i) & 1 == 0 || !t.legs.iter().any(|l| l.rollback_deadline == LIVE_DEADLINE) {
            continue;
         }
         let mut rekeyed = t.legs.clone();
         for l in rekeyed.iter_mut() {
            if l.rollback_deadline == LIVE_DEADLINE {
               l.rollback_deadline = u64::MAX;
            }
         }
         let bump = late_rollback_bump(t, &rekeyed);
         let new_enc = enc + bump;
         if vault_bal < new_enc {
            // Deferred shortfall pull: rollback proceeds, recording a temporary deficit.
            deficit_recorded = true;
         }
         enc = new_enc;
         t.legs = rekeyed;
         t.late_rolled_back = true;
         accepted += 1;
      }

      // The next proof sees re-keyed (always rollbackable) legs and still covers reality.
      if accepted > 0 {
         let (rows2, legs2) = build_rows(&tickets);
         let c_next = compute_verifier_dfs_cap(&rows2, &legs2, &root_frame(rows2.len()), &split_targets_for(&legs2), 0, SESSION_EXPIRED);
         let actual_now: u64 = tickets.iter().map(|t| eval_world_ticket_payout(t, &outcomes, 0, SESSION_EXPIRED)).sum();
         prop_assert!(c_next >= actual_now, "post-rollback proof underfunded: {} < {}", c_next, actual_now);
      }

      // If a temporary deficit occurred, the next proof finalize pulls the shortfall from collateral.
      if deficit_recorded {
         vault_bal = vault_bal.max(enc);
      }

      let mut payouts: Vec<(u64, u64)> = tickets
         .iter()
         .map(|t| (t.stake + t.reserved_profit, eval_world_ticket_payout(t, &outcomes, 0, SESSION_EXPIRED)))
         .collect();
      payouts.sort_by(|a, b| b.1.cmp(&a.1));
      let mut open_reserved: u64 = payouts.iter().map(|p| p.0).sum();
      vault_bal = vault_bal.min(enc);
      for (res_p, paid) in payouts {
         prop_assert!(
            vault_bal >= paid,
            "INSOLVENT after late rollback! vault_bal={} < paid={} (accepted={})",
            vault_bal, paid, accepted
         );
         vault_bal -= paid;
         open_reserved -= res_p;
         enc = if open_reserved == 0 { 0 } else { enc.saturating_sub(paid) };
         vault_bal = vault_bal.min(enc);
      }
      prop_assert_eq!(enc, 0);
   }
}

// ============================================================================
// 4. Combat (MMA / Boxing) FightGrid & LeafFightGrid Solvency Fuzzing
// ============================================================================

fn fight_mkt_side_strategy(sport: u8) -> impl Strategy<Value = (u16, u8)> {
   let max_r = fight_grid_max_rounds(sport);
   let max_ou_mkt = 1000u16 + 2 * (max_r as u16);
   prop_oneof![
      (Just(0u16), 0u8..=1u8),
      (Just(1u16), 0u8..=2u8),
      (Just(5u16), 0u8..=2u8),
      (Just(600u16), 0u8..=1u8),
      (Just(601u16), 0u8..=3u8),
      (Just(602u16), 0u8..=8u8),
      (Just(603u16), prop_oneof![0u8..max_r, Just(12u8)]),
      (
         Just(604u16),
         prop_oneof![0u8..max_r, 12u8..(12u8 + max_r), 24u8..=26u8],
      ),
      (1000u16..=max_ou_mkt, 0u8..=1u8),
   ]
}

fn all_valid_fight_outcomes(sport: u8) -> Vec<FightOutcome> {
   let max_r = fight_grid_max_rounds(sport);
   let mut out = Vec::new();
   for r in 1u8..=(max_r + 3) {
      for w in [FIGHT_WINNER_A, FIGHT_WINNER_B] {
         for m in [FIGHT_METHOD_KO_TKO, FIGHT_METHOD_SUB, FIGHT_METHOD_DQ_TECH] {
            if sport == BOXING && m == FIGHT_METHOD_SUB {
               continue;
            }
            for half in 0u8..=1u8 {
               out.push(FightOutcome {
                  winner: w,
                  method: m,
                  round: r,
                  half,
               });
            }
         }
      }
      for half in 0u8..=1u8 {
         out.push(FightOutcome {
            winner: FIGHT_WINNER_DRAW,
            method: FIGHT_METHOD_DQ_TECH,
            round: r,
            half,
         });
      }
      for w in [FIGHT_WINNER_A, FIGHT_WINNER_B, FIGHT_WINNER_DRAW] {
         out.push(FightOutcome {
            winner: w,
            method: FIGHT_METHOD_DECISION,
            round: r,
            half: 0,
         });
      }
   }
   out
}

fn fight_sgp_actual_payout(
   stake: u64,
   gross_profit: u64,
   legs: &[GridLegSpec],
   outcome: FightOutcome,
   rollback_mask: u32,
) -> u64 {
   let mut any_rb = false;
   let mut eff_odds: u128 = ODDS_SCALE;
   for (i, leg) in legs.iter().enumerate() {
      let rb = !leg.is_pregame && ((rollback_mask >> i) & 1) != 0;
      if rb {
         any_rb = true;
         continue;
      }
      let res = evaluate_fight_market(leg.mkt, leg.side, outcome).unwrap();
      match res {
         BetResult::Lost => return 0,
         BetResult::Push | BetResult::Cancelled => {
            any_rb = true;
         }
         BetResult::Won => {
            if leg.odds_scaled > 0 {
               eff_odds = eff_odds * (leg.odds_scaled as u128) / ODDS_SCALE;
            }
         }
         _ => {}
      }
   }
   if !any_rb {
      return stake + gross_profit;
   }
   let mod_p = ((stake as u128) * eff_odds / ODDS_SCALE).saturating_sub(stake as u128) as u64;
   stake + mod_p.min(gross_profit)
}

proptest! {
   #![proptest_config(ProptestConfig::with_cases(300))]

   #[test]
   fn fuzz_mode0_fight_grid_solvency_and_unwind(
      is_boxing in any::<bool>(),
      singles in prop::collection::vec(
         (
            prop::bool::ANY,
            fight_mkt_side_strategy(MMA),
            fight_mkt_side_strategy(BOXING),
            100u64..=8_000u64,
            100u64..=8_000u64,
         ),
         1..=12,
      ),
      sgp_legs_raw in prop::collection::vec(
         (fight_mkt_side_strategy(MMA), fight_mkt_side_strategy(BOXING), any::<bool>(), 12_000u32..=35_000u32),
         2..=3,
      ),
      sgp_stake in 50u64..=2_000u64,
   ) {
      let sport = if is_boxing { BOXING } else { MMA };
      let n_cells = fight_grid_cell_count(sport);
      let mut cells = [0u64; MAX_FIGHT_GRID_CELLS];
      let mut cancel = 0u64;

      let chosen_singles: Vec<((u16, u8), u64, u64, bool)> = singles
         .iter()
         .map(|&(is_live, mma_ms, box_ms, stake, profit)| {
            (if is_boxing { box_ms } else { mma_ms }, stake, profit, is_live)
         })
         .collect();

      for &((mkt, side), stake, profit, is_live) in &chosen_singles {
         prop_assert!(fight_grid_market_eligible(sport, 0, 0, mkt, side));
         fight_grid_apply_single(
            &mut cells[..n_cells],
            sport,
            0,
            0,
            mkt,
            side,
            stake,
            profit,
            is_live,
            true,
         )
         .expect("apply single");
         cancel += stake;
      }

      let mut total_odds: u128 = ODDS_SCALE;
      let mut legs_spec = Vec::new();
      for &(mma_ms, box_ms, is_pregame, odds) in &sgp_legs_raw {
         let (mkt, side) = if is_boxing { box_ms } else { mma_ms };
         total_odds = total_odds * (odds as u128) / ODDS_SCALE;
         legs_spec.push(GridLegSpec {
            sport,
            period: 0,
            player: 0,
            mkt,
            side,
            is_pregame,
            odds_scaled: odds,
         });
      }
      let sgp_gross = ((sgp_stake as u128) * total_odds / ODDS_SCALE)
         .saturating_sub(sgp_stake as u128) as u64;
      let (sgp_unnetted, sgp_grid, sgp_cancel) = mode0_sgp_split(sgp_stake, sgp_gross, &legs_spec);
      let (_, grid_peak) =
         fight_grid_apply_sgp(&mut cells[..n_cells], sport, &legs_spec, sgp_grid, true).unwrap();
      cancel += sgp_cancel;
      let total_reserved = grid_peak.max(cancel) + sgp_unnetted;

      let all_stakes: u64 = chosen_singles.iter().map(|s| s.1).sum::<u64>() + sgp_stake;
      prop_assert!(total_reserved >= all_stakes);

      for outcome in all_valid_fight_outcomes(sport) {
         let mut single_sum = 0u64;
         for &((mkt, side), stake, profit, is_live) in &chosen_singles {
            let res = evaluate_fight_market(mkt, side, outcome).unwrap();
            single_sum += single_payout_worst(res, stake, profit, is_live);
         }
         let cell_idx = fight_grid_cell_for_outcome(sport, outcome).unwrap();
         for rb_mask in 0u32..(1u32 << legs_spec.len()) {
            let sgp_pay = fight_sgp_actual_payout(sgp_stake, sgp_gross, &legs_spec, outcome, rb_mask);
            let actual_total = single_sum + sgp_pay;
            prop_assert!(
               total_reserved >= actual_total,
               "FightGrid underfunded sport={} outcome={:?} rb={}: reserved={} < actual={}",
               sport, outcome, rb_mask, total_reserved, actual_total
            );
            if rb_mask == 0 {
               prop_assert!(cells[cell_idx] + sgp_unnetted >= actual_total);
            }
         }
      }

      // Unwind all bets cleanly back to 0.
      fight_grid_apply_sgp(&mut cells[..n_cells], sport, &legs_spec, sgp_grid, false).unwrap();
      for &((mkt, side), stake, profit, is_live) in chosen_singles.iter().rev() {
         fight_grid_apply_single(
            &mut cells[..n_cells],
            sport,
            0,
            0,
            mkt,
            side,
            stake,
            profit,
            is_live,
            false,
         )
         .unwrap();
      }
      prop_assert!(cells[..n_cells].iter().all(|&v| v == 0));
   }

   #[test]
   fn fuzz_mode1_leaf_fight_grid_solvency(
      is_boxing in any::<bool>(),
      singles in prop::collection::vec(
         (fight_mkt_side_strategy(MMA), fight_mkt_side_strategy(BOXING), 100u64..=5_000u64, 100u64..=5_000u64, any::<bool>()),
         1..=10,
      ),
      expired in any::<bool>(),
   ) {
      let sport = if is_boxing { BOXING } else { MMA };
      let session_ts = if expired { SESSION_EXPIRED } else { SESSION_IN_WINDOW };
      let eid = EventId { event: 99, league: 1, sport };
      let mut rows = Vec::with_capacity(singles.len());
      let mut legs = Vec::with_capacity(singles.len());
      let chosen: Vec<((u16, u8), u64, u64, bool)> = singles
         .iter()
         .map(|&(mma_ms, box_ms, stake, profit, live)| {
            (if is_boxing { box_ms } else { mma_ms }, stake, profit, live)
         })
         .collect();

      for &((mkt, side), stake, profit, live) in &chosen {
         let leg_start = legs.len() as u32;
         legs.push(BookLeg {
            event_id: eid,
            player: 0,
            mkt,
            period: 0,
            operator_idx: 0,
            side,
            rollback_deadline: if live { LIVE_DEADLINE } else { 0 },
            odds_scaled: 0,
         });
         rows.push(BookRow {
            ticket_type_hash: [0u8; 32],
            stake,
            reserved_profit: profit,
            modified_win_max_profit: 0,
            leg_start,
            num_legs: 1,
            flags: 0,
            island_id: u16::MAX,
         });
      }

      let root = root_frame(rows.len());
      let grid_cap = eval_leaf_fight_grid(
         &root,
         rows.len(),
         0,
         &eid,
         0,
         session_ts,
         |li| Ok(rows[li]),
         |i| Ok(legs[i as usize]),
      )
      .unwrap();

      let cancel: u64 = chosen.iter().map(|s| s.1).sum();
      prop_assert!(grid_cap >= cancel, "LeafFightGrid cancel world underfunded");
      for outcome in all_valid_fight_outcomes(sport) {
         let mut oracle = 0u64;
         for (i, &((mkt, side), stake, profit, _)) in chosen.iter().enumerate() {
            let res = evaluate_fight_market(mkt, side, outcome).unwrap();
            oracle += single_payout_worst(res, stake, profit, leg_rollbackable(&legs[i], session_ts));
         }
         prop_assert!(
            grid_cap >= oracle,
            "LeafFightGrid underfunded sport={} outcome={:?}: cap={} < oracle={}",
            sport, outcome, grid_cap, oracle
         );
      }
   }
}

#[test]
fn mode1_zero_odds_quarter_ball_half_lost_mod_max_profit_solvency() {
   let g1 = EventId { event: 701, league: 1, sport: SOCCER };
   let g2 = EventId { event: 702, league: 1, sport: SOCCER };

   // Case A: single-event SGP with 2 priced non-pushable legs + @0 quarter-ball leg (AH -0.25 Home).
   let sgp_a_legs = [
      BookLeg {
         event_id: g1,
         player: 0,
         mkt: 4,
         period: 1,
         operator_idx: 0,
         side: 0,
         rollback_deadline: 0,
         odds_scaled: 20_000,
      },
      BookLeg {
         event_id: g1,
         player: 0,
         mkt: 1005,
         period: 1,
         operator_idx: 0,
         side: 0,
         rollback_deadline: 0,
         odds_scaled: 50_000,
      },
      BookLeg {
         event_id: g1,
         player: 0,
         mkt: 399,
         period: 1,
         operator_idx: 0,
         side: 0,
         rollback_deadline: 0,
         odds_scaled: 0,
      },
   ];
   let sgp_b_legs = [
      BookLeg {
         event_id: g1,
         player: 0,
         mkt: 1005,
         period: 1,
         operator_idx: 0,
         side: 0,
         rollback_deadline: 0,
         odds_scaled: 100_000,
      },
      BookLeg {
         event_id: g1,
         player: 0,
         mkt: 399,
         period: 1,
         operator_idx: 0,
         side: 1,
         rollback_deadline: 0,
         odds_scaled: 10_100,
      },
   ];

   let (mod_a, multi_a) = compute_book_row_mod_max_profit(
      100,
      900,
      false,
      &sgp_a_legs,
   ).unwrap();
   assert!(!multi_a);
   assert_eq!(mod_a, 400);

   let (mod_b, multi_b) = compute_book_row_mod_max_profit(
      100,
      910,
      false,
      &sgp_b_legs,
   ).unwrap();
   assert!(!multi_b);
   assert_eq!(mod_b, 900);

   let rows = [
      BookRow {
         ticket_type_hash: [0u8; 32],
         stake: 100,
         reserved_profit: 900,
         modified_win_max_profit: mod_a,
         leg_start: 0,
         num_legs: 3,
         flags: 1,
         island_id: u16::MAX,
      },
      BookRow {
         ticket_type_hash: [1u8; 32],
         stake: 100,
         reserved_profit: 910,
         modified_win_max_profit: mod_b,
         leg_start: 3,
         num_legs: 2,
         flags: 1,
         island_id: u16::MAX,
      },
   ];
   let mut all_legs = Vec::new();
   all_legs.extend_from_slice(&sgp_a_legs);
   all_legs.extend_from_slice(&sgp_b_legs);

   let root = root_frame(2);
   let info = split_market_info(SOCCER, 0, 399).unwrap();
   let mut children = [StackFrame::default(); 12];
   let n_children = build_split_children(
      &root,
      2,
      &all_legs[2],
      2,
      info,
      0,
      |li| Ok(rows[li]),
      |i| Ok(all_legs[i as usize]),
      &mut children,
   )
   .unwrap();
   let max_child_sum = (0..n_children)
      .map(|c| {
         eval_leaf_sum(
            &children[c],
            2,
            0,
            |li| Ok(rows[li]),
            |i| Ok(all_legs[i as usize]),
         )
         .unwrap()
      })
      .max()
      .unwrap();
   // On 2-2 draw: SGP A pays 500, SGP B pays 1,005 => 1,505 actual payout.
   assert_eq!(max_child_sum, 1_510);

   // Case B: cross-game parlay with min_priced_odds > 2.0x + @0 quarter-ball leg.
   let cross_legs = [
      BookLeg {
         event_id: g1,
         player: 0,
         mkt: 4,
         period: 1,
         operator_idx: 0,
         side: 0,
         rollback_deadline: 0,
         odds_scaled: 30_000,
      },
      BookLeg {
         event_id: g1,
         player: 0,
         mkt: 399,
         period: 1,
         operator_idx: 0,
         side: 0,
         rollback_deadline: 0,
         odds_scaled: 0,
      },
      BookLeg {
         event_id: g2,
         player: 0,
         mkt: 1,
         period: 1,
         operator_idx: 0,
         side: 0,
         rollback_deadline: 0,
         odds_scaled: 40_000,
      },
   ];
   let (mod_c, multi_c) = compute_book_row_mod_max_profit(
      100,
      1_100,
      false,
      &cross_legs,
   ).unwrap();
   assert!(multi_c);
   assert_eq!(mod_c, 500);

   let cross_rows = [BookRow {
      ticket_type_hash: [2u8; 32],
      stake: 100,
      reserved_profit: 1_100,
      modified_win_max_profit: mod_c,
      leg_start: 0,
      num_legs: 3,
      flags: 3,
      island_id: u16::MAX,
   }];
   let root_c = root_frame(1);
   let n_c = build_split_children(
      &root_c,
      1,
      &cross_legs[1],
      1,
      info,
      0,
      |li| Ok(cross_rows[li]),
      |i| Ok(cross_legs[i as usize]),
      &mut children,
   )
   .unwrap();
   assert_eq!(n_c, 4);
   // LIFO stack order: [side 1, side 0, half_frame, cancel_frame]
   // children[3] = cancel_frame (Game 1 cancelled -> Game 2 4x => 400);
   // children[2] = half_frame (AH -0.25 @0 HalfLost -> 12x / 2 = 6x => 600).
   let cancel_sum = eval_leaf_sum(
      &children[3],
      1,
      0,
      |li| Ok(cross_rows[li]),
      |i| Ok(cross_legs[i as usize]),
   )
   .unwrap();
   let half_sum = eval_leaf_sum(
      &children[2],
      1,
      0,
      |li| Ok(cross_rows[li]),
      |i| Ok(cross_legs[i as usize]),
   )
   .unwrap();
   assert_eq!(cancel_sum, 400);
   assert_eq!(half_sum, 600);
}

#[test]
fn mode1_single_half_grade_uses_div_ceil() {
   let g1 = EventId { event: 703, league: 1, sport: SOCCER };
   // Split (stake=100, profit=100) across 100 odd rows (stake=1, profit=1) on AH +0.25 Home (mkt 401).
   // On draw (HalfWon): actual single pays 100 + 50 = 150. Floor division would reserve 100 + 0 = 100;
   // div_ceil reserves 100 + 100 = 200 >= 150.
   let mut rows = Vec::new();
   let mut legs = Vec::new();
   for i in 0..100u32 {
      legs.push(BookLeg {
         event_id: g1,
         player: 0,
         mkt: 401,
         period: 1,
         operator_idx: 0,
         side: 0,
         rollback_deadline: 0,
         odds_scaled: 0,
      });
      rows.push(BookRow {
         ticket_type_hash: [0u8; 32],
         stake: 1,
         reserved_profit: 1,
         modified_win_max_profit: 0,
         leg_start: i,
         num_legs: 1,
         flags: 0,
         island_id: u16::MAX,
      });
   }
   let root = root_frame(rows.len());
   let cap = eval_leaf_event_grid(
      &root,
      rows.len(),
      0,
      &g1,
      1,
      0,
      |li| Ok(rows[li]),
      |i| Ok(legs[i as usize]),
   )
   .unwrap();
   assert!(cap >= 200);
}

// ============================================================================
// Mode 2 Bidirectional Migration + #2A + In-Flight Snapshot Solvency Fuzz
// ============================================================================

#[derive(Clone, Debug)]
struct MigTicket {
   /// Binary outcome bit (0..3) on which this ticket wins.
   win_outcome: u8,
   payout: u64,
   /// `0` = Mode 0, `1` = Mode 1.
   mode: u8,
   /// Mode 1 fill sequence (`0` if Mode 0).
   fill_seq: u64,
   open: bool,
}

fn worst_case_payout(tickets: &[MigTicket], mode: u8) -> u64 {
   let mut best = 0u64;
   for outcome in 0..4u8 {
      let sum: u64 = tickets
         .iter()
         .filter(|t| t.open && t.mode == mode && t.win_outcome == outcome)
         .map(|t| t.payout)
         .sum();
      best = best.max(sum);
   }
   best
}

#[derive(Clone, Debug)]
enum MigOp {
   FillM0(u8, u64),
   FillM1(u8, u64),
   Snapshot,
   Finalize,
   Migrate0To1(usize),
   Migrate1To0(usize),
   Settle(usize),
}

fn mig_op_strategy() -> impl Strategy<Value = MigOp> {
   prop_oneof![
      (0..4u8, 1..1_000u64).prop_map(|(o, p)| MigOp::FillM0(o, p)),
      (0..4u8, 1..1_000u64).prop_map(|(o, p)| MigOp::FillM1(o, p)),
      Just(MigOp::Snapshot),
      Just(MigOp::Finalize),
      (0..16usize).prop_map(MigOp::Migrate0To1),
      (0..16usize).prop_map(MigOp::Migrate1To0),
      (0..16usize).prop_map(MigOp::Settle),
   ]
}

proptest! {
   #![proptest_config(ProptestConfig::with_cases(500))]
   #[test]
   fn fuzz_mode2_migration_solvency(
      realized_outcome in 0..4u8,
      ops in prop::collection::vec(mig_op_strategy(), 1..60),
   ) {
      let mut tickets: Vec<MigTicket> = Vec::new();
      let mut enc_m0: u64 = 0;
      let mut enc_m1: u64 = 0;
      let mut open_m1: u64 = 0;
      let mut seq: u64 = 0;
      let mut verified_seq: u64 = 0;
      let mut snap_seq: u64 = 0;
      let mut cum_added: u64 = 0;
      let mut cum_paid: u64 = 0;
      let mut snap_cum_added: u64 = 0;
      let mut snap_cum_paid: u64 = 0;
      let mut post_snap_rel: u64 = 0;
      let mut snap_active = false;
      let mut snap_m1_c: u64 = 0;

      for op in ops {
         match op {
            MigOp::FillM0(o, p) => {
               let old_w = worst_case_payout(&tickets, 0);
               tickets.push(MigTicket { win_outcome: o, payout: p, mode: 0, fill_seq: 0, open: true });
               let new_w = worst_case_payout(&tickets, 0);
               enc_m0 += new_w.saturating_sub(old_w);
            }
            MigOp::FillM1(o, p) => {
               seq += 1;
               tickets.push(MigTicket { win_outcome: o, payout: p, mode: 1, fill_seq: seq, open: true });
               open_m1 += p;
               enc_m1 += p;
               cum_added += p;
            }
            MigOp::Snapshot => {
               snap_seq = seq;
               snap_cum_added = cum_added;
               snap_cum_paid = cum_paid;
               post_snap_rel = 0;
               snap_m1_c = worst_case_payout(&tickets, 1);
               snap_active = true;
            }
            MigOp::Finalize => {
               if snap_active {
                  let added_since = cum_added.wrapping_sub(snap_cum_added);
                  let paid_since = cum_paid.wrapping_sub(snap_cum_paid);
                  let candidate = snap_m1_c
                     .saturating_add(added_since)
                     .saturating_sub(paid_since)
                     .saturating_sub(post_snap_rel);
                  enc_m1 = enc_m1.min(candidate).min(open_m1);
                  post_snap_rel = 0;
                  if snap_seq > verified_seq {
                     verified_seq = snap_seq;
                  }
                  snap_active = false;
               }
            }
            MigOp::Migrate0To1(idx) => {
               if let Some(t) = tickets.get(idx) {
                  if t.open && t.mode == 0 {
                     let p = t.payout;
                     let old_w = worst_case_payout(&tickets, 0);
                     tickets[idx].mode = 1;
                     let new_w = worst_case_payout(&tickets, 0);
                     let drop = old_w.saturating_sub(new_w);
                     enc_m0 = enc_m0.saturating_sub(drop);
                     seq += 1;
                     tickets[idx].fill_seq = seq;
                     open_m1 += p;
                     enc_m1 += p;
                     cum_added += p;
                  }
               }
            }
            MigOp::Migrate1To0(idx) => {
               if let Some(t) = tickets.get(idx) {
                  if t.open && t.mode == 1 {
                     let p = t.payout;
                     let fseq = t.fill_seq;
                     let old_w = worst_case_payout(&tickets, 0);
                     tickets[idx].mode = 0;
                     tickets[idx].fill_seq = 0;
                     let new_w = worst_case_payout(&tickets, 0);
                     enc_m0 += new_w.saturating_sub(old_w);
                     // record_mode1_settle(..., actual_payout_paid_out = 0, fseq)
                     open_m1 -= p;
                     let drop = if fseq != 0 && fseq > verified_seq { p } else { 0 };
                     if fseq != 0 && fseq > snap_seq {
                        post_snap_rel += p;
                     }
                     if open_m1 == 0 {
                        enc_m1 = 0;
                        post_snap_rel = 0;
                        verified_seq = seq + 1;
                     } else {
                        enc_m1 = enc_m1.saturating_sub(drop).min(open_m1);
                     }
                     seq += 1;
                  }
               }
            }
            MigOp::Settle(idx) => {
               if let Some(t) = tickets.get(idx) {
                  if t.open {
                     let p = t.payout;
                     let mode = t.mode;
                     let fseq = t.fill_seq;
                     let won = t.win_outcome == realized_outcome;
                     let paid = if won { p } else { 0 };
                     if mode == 0 {
                        let old_w = worst_case_payout(&tickets, 0);
                        tickets[idx].open = false;
                        let new_w = worst_case_payout(&tickets, 0);
                        let drop = old_w.saturating_sub(new_w);
                        enc_m0 = enc_m0.saturating_sub(drop);
                     } else {
                        tickets[idx].open = false;
                        open_m1 -= p;
                        cum_paid += paid;
                        let drop = if fseq != 0 && fseq > verified_seq { p } else { paid };
                        if fseq != 0 && fseq > snap_seq {
                           post_snap_rel += p.saturating_sub(paid);
                        }
                        if open_m1 == 0 {
                           enc_m1 = 0;
                           post_snap_rel = 0;
                           verified_seq = seq + 1;
                        } else {
                           enc_m1 = enc_m1.saturating_sub(drop).min(open_m1);
                        }
                        seq += 1;
                     }
                  }
               }
            }
         }

         let owed_m0: u64 = tickets
            .iter()
            .filter(|t| t.open && t.mode == 0 && t.win_outcome == realized_outcome)
            .map(|t| t.payout)
            .sum();
         let owed_m1: u64 = tickets
            .iter()
            .filter(|t| t.open && t.mode == 1 && t.win_outcome == realized_outcome)
            .map(|t| t.payout)
            .sum();
         prop_assert!(enc_m0 >= owed_m0, "Mode 0 under-collateralized: enc_m0={} < owed_m0={}", enc_m0, owed_m0);
         prop_assert!(enc_m1 >= owed_m1, "Mode 1 under-collateralized: enc_m1={} < owed_m1={}", enc_m1, owed_m1);
         prop_assert!(enc_m0 + enc_m1 >= owed_m0 + owed_m1);
         prop_assert!(enc_m1 <= open_m1, "Mode 1 over open: enc_m1={} > open_m1={}", enc_m1, open_m1);
         if open_m1 == 0 {
            prop_assert_eq!(enc_m1, 0);
            prop_assert_eq!(post_snap_rel, 0);
         }
      }
   }
}

// ============================================================================
// 5. Negated Parlay ("NO" / Lay) Solvency Fuzzing (Precedence 2)
// ============================================================================

fn eval_world_negated_parlay_payout(
   stake: u64,
   reserved_profit: u64,
   legs: &[BookLeg],
   outcomes: &[Option<u8>],
   rb_mask: u8,
   session_ts: u64,
) -> u64 {
   let mut any_void = false;
   let mut any_lost = false;
   for leg in legs {
      let ev = leg.event_id.event as usize;
      let is_rb = leg_rollbackable(leg, session_ts) && ((rb_mask >> ev) & 1) == 1;
      let res = if is_rb {
         BetResult::RolledBack
      } else {
         match outcomes[ev] {
            None => BetResult::Cancelled,
            Some(2) => {
               if leg.mkt == 401 {
                  if leg.side == 0 { BetResult::HalfWon } else { BetResult::HalfLost }
               } else {
                  BetResult::Push
               }
            }
            Some(win_side) => {
               if leg.side == win_side { BetResult::Won } else { BetResult::Lost }
            }
         }
      };
      match res {
         BetResult::Push
         | BetResult::Cancelled
         | BetResult::HalfWon
         | BetResult::HalfLost
         | BetResult::RolledBack => any_void = true,
         BetResult::Lost => any_lost = true,
         BetResult::Won => {}
         _ => {}
      }
   }
   if any_void {
      stake
   } else if any_lost {
      stake + reserved_profit
   } else {
      0
   }
}

fn build_rows_with_neg(tickets: &[(FuzzTicket, bool)]) -> (Vec<BookRow>, Vec<BookLeg>) {
   let mut rows = Vec::with_capacity(tickets.len());
   let mut all_legs = Vec::new();
   for (t, is_neg) in tickets {
      let leg_start = all_legs.len() as u32;
      all_legs.extend_from_slice(&t.legs);
      let (mod_max, is_multi_event) =
         compute_book_row_mod_max_profit(
            t.stake,
            t.reserved_profit,
            *is_neg,
            &t.legs,
         ).unwrap();
      if *is_neg {
         assert_eq!(mod_max, 0);
      }
      let mut flags = 0u8;
      if t.legs.len() > 1 {
         flags |= BOOK_ROW_FLAG_IS_PARLAY;
      }
      if *is_neg {
         flags |= BOOK_ROW_FLAG_IS_NEGATED;
      }
      if is_multi_event {
         flags |= BOOK_ROW_FLAG_IS_MULTI_EVENT;
      }
      rows.push(BookRow {
         ticket_type_hash: [0u8; 32],
         stake: t.stake,
         reserved_profit: t.reserved_profit,
         modified_win_max_profit: mod_max,
         leg_start,
         num_legs: t.legs.len() as u8,
         flags,
         island_id: u16::MAX,
      });
   }
   (rows, all_legs)
}

fn make_neg_book_leg(ev: u64, side: u8, is_live: bool, odds_scaled: u32) -> BookLeg {
   let mkt = match ev {
      0 => 201u16,
      1 => 200u16,
      _ => 401u16,
   };
   BookLeg {
      event_id: EventId { event: ev, league: 1, sport: SOCCER },
      mkt,
      period: 1,
      player: 0,
      operator_idx: 0,
      side,
      rollback_deadline: if is_live { LIVE_DEADLINE } else { 0 },
      odds_scaled,
   }
}

proptest! {
   #![proptest_config(ProptestConfig::with_cases(400))]

   #[test]
   fn negated_parlay_split_market_soundness(
      use_expired in any::<bool>(),
      single_sides in prop::collection::vec((0u64..=2u64, 0u8..=1u8, 100u64..=500u64, 50u64..=500u64, any::<bool>()), 1..=3),
      neg_stake in 100u64..=500u64,
      neg_profit in 50u64..=500u64,
      neg_leg_specs in prop::collection::vec((0u64..=2u64, 0u8..=1u8, any::<bool>()), 2..=3),
   ) {
      let session_ts = if use_expired { SESSION_EXPIRED } else { SESSION_IN_WINDOW };
      let mut tickets: Vec<(FuzzTicket, bool)> = Vec::new();
      for (ev, side, stake, profit, is_live) in single_sides {
         tickets.push((
            FuzzTicket {
               stake,
               reserved_profit: profit,
               legs: vec![make_neg_book_leg(ev, side, is_live, 0)],
               late_rolled_back: false,
            },
            false,
         ));
      }
      let neg_legs: Vec<BookLeg> = neg_leg_specs
         .into_iter()
         .map(|(ev, side, is_live)| make_neg_book_leg(ev, side, is_live, 0))
         .collect();
      let neg_ticket = FuzzTicket {
         stake: neg_stake,
         reserved_profit: neg_profit,
         legs: neg_legs,
         late_rolled_back: false,
      };
      tickets.push((neg_ticket, true));

      let (rows, legs) = build_rows_with_neg(&tickets);
      let targets = split_targets_for(&legs);
      let cap = compute_verifier_dfs_cap(&rows, &legs, &root_frame(rows.len()), &targets, 0, session_ts);

      let ev_opts: [Option<u8>; 4] = [None, Some(0), Some(1), Some(2)];
      for o0 in ev_opts {
         for o1 in ev_opts {
            for o2 in ev_opts {
               let outcomes = [o0, o1, o2];
               for rb_mask in 0u8..8u8 {
                  let mut world_pay = 0u64;
                  for (t, is_neg) in &tickets {
                     world_pay += if *is_neg {
                        eval_world_negated_parlay_payout(
                           t.stake,
                           t.reserved_profit,
                           &t.legs,
                           &outcomes,
                           rb_mask,
                           session_ts,
                        )
                     } else {
                        eval_world_ticket_payout(t, &outcomes, rb_mask, session_ts)
                     };
                  }
                  prop_assert!(
                     cap >= world_pay,
                     "Negated SplitMarket underfunded: cap={} < world_pay={} outcomes={:?} rb={}",
                     cap,
                     world_pay,
                     outcomes,
                     rb_mask,
                  );
               }
            }
         }
      }
   }

   #[test]
   fn negated_parlay_leaf_cliques_yes_superset_vs_no_subset(
      y_stake in 100u64..=500u64,
      y_profit in 50u64..=500u64,
      n_stake in 100u64..=500u64,
      n_profit in 50u64..=500u64,
      side0 in 0u8..=1u8,
      side1 in 0u8..=1u8,
      side2 in 0u8..=1u8,
      extra_leg in any::<bool>(),
   ) {
      let mut y_legs = vec![
         make_neg_book_leg(0, side0, false, 20_000),
         make_neg_book_leg(1, side1, false, 20_000),
      ];
      if extra_leg {
         y_legs.push(make_neg_book_leg(2, side2, false, 20_000));
      }
      let n_legs = vec![
         make_neg_book_leg(0, side0, false, 0),
         make_neg_book_leg(1, side1, false, 0),
      ];
      let tickets = vec![
         (FuzzTicket { stake: y_stake, reserved_profit: y_profit, legs: y_legs, late_rolled_back: false }, false),
         (FuzzTicket { stake: n_stake, reserved_profit: n_profit, legs: n_legs, late_rolled_back: false }, true),
      ];
      let (rows, legs) = build_rows_with_neg(&tickets);
      let mut groups = [[0u64; spamm_aggregator::state::ISLAND_MASK_WORDS]; spamm_aggregator::state::MAX_CLIQUE_GROUPS];
      mask_set(&mut groups[0], 0);
      mask_set(&mut groups[0], 1);
      let cap = eval_leaf_cliques(
         &root_frame(2),
         2,
         1,
         &groups,
         SESSION_IN_WINDOW,
         |li| Ok(rows[li]),
         |i| Ok(legs[i as usize]),
         |_| Ok(true),
      )
      .unwrap();

      let ev_opts: [Option<u8>; 4] = [None, Some(0), Some(1), Some(2)];
      for o0 in ev_opts {
         for o1 in ev_opts {
            for o2 in ev_opts {
               let outcomes = [o0, o1, o2];
               let y_pay = eval_world_ticket_payout(&tickets[0].0, &outcomes, 0, SESSION_IN_WINDOW);
               let n_pay = eval_world_negated_parlay_payout(
                  tickets[1].0.stake,
                  tickets[1].0.reserved_profit,
                  &tickets[1].0.legs,
                  &outcomes,
                  0,
                  SESSION_IN_WINDOW,
               );
               prop_assert!(
                  cap >= y_pay + n_pay,
                  "Negated LeafCliques underfunded: cap={} < {} ({}+{}) outcomes={:?}",
                  cap,
                  y_pay + n_pay,
                  y_pay,
                  n_pay,
                  outcomes,
               );
            }
         }
      }
   }
}

#[test]
fn negated_parlay_drop_cap_saturation_17_legs_is_safe_and_solvent() {
   let legs: Vec<BookLeg> = (0u64..17u64)
      .map(|ev| BookLeg {
         event_id: EventId { event: ev, league: 1, sport: SOCCER },
         mkt: 201,
         period: 1,
         player: 0,
         operator_idx: 0,
         side: 0,
         rollback_deadline: 0,
         odds_scaled: 0,
      })
      .collect();
   let ticket = FuzzTicket {
      stake: 1_000,
      reserved_profit: 500,
      legs,
      late_rolled_back: false,
   };
   let (rows, all_legs) = build_rows_with_neg(&[(ticket, true)]);
   let mut cur = root_frame(1);
   let mut children = [StackFrame::default(); 12];
   // Walk the Cancel branch through all 17 splits: drop #17 hits MAX_FRAME_DROPS=16 and must no-op safely.
   for i in 0..17usize {
      let target_leg = all_legs[i];
      let info = split_market_info(target_leg.event_id.sport, target_leg.player, target_leg.mkt)
         .expect("splittable target");
      let n = build_split_children(
         &cur,
         rows.len(),
         &target_leg,
         i as u32,
         info,
         SESSION_IN_WINDOW,
         |li| Ok(rows[li]),
         |idx| Ok(all_legs[idx as usize]),
         &mut children,
      )
      .expect("build_split_children must not panic or overflow past MAX_FRAME_DROPS");
      assert!(n >= 2);
      // LIFO order puts the cancel branch last (`children[n - 1]`), moving row 0 to `stake_only_mask`
      // on the first split while pushing `DROP_KIND_EVENT_CANCEL` until `MAX_FRAME_DROPS = 16`.
      let cancel_child = &children[n - 1];
      assert!(
         spamm_aggregator::state::mask_get(&cancel_child.full_mask, 0)
            || spamm_aggregator::state::mask_get(&cancel_child.stake_only_mask, 0),
         "row 0 must remain covered on cancel branch"
      );
      cur = *cancel_child;
   }
   let cap = eval_leaf_sum(
      &cur,
      rows.len(),
      SESSION_IN_WINDOW,
      |li| Ok(rows[li]),
      |idx| Ok(all_legs[idx as usize]),
   )
   .unwrap();
   assert!(cap >= 1_000, "stake must always remain covered after drop-cap saturation");
}

#[test]
fn negated_sgp_grid_staircase_fight_gross_fallback() {
   let soccer_ev = EventId { event: 10, league: 1, sport: SOCCER };
   let bball_ev = EventId { event: 11, league: 1, sport: BASKETBALL };
   let mma_ev = EventId { event: 12, league: 1, sport: MMA };
   let neg_cases = [
      (soccer_ev, 1u16, 1u8, 0u8),
      (bball_ev, 200u16, 1u8, 1u8),
      (mma_ev, 50u16, 0u8, 2u8),
   ];
   for (ev, mkt, period, kind) in neg_cases {
      let legs = [
         BookLeg {
            event_id: ev,
            mkt,
            period,
            player: 0,
            operator_idx: 0,
            side: 0,
            rollback_deadline: 0,
            odds_scaled: 0,
         },
         BookLeg {
            event_id: ev,
            mkt: mkt + 1,
            period,
            player: 0,
            operator_idx: 0,
            side: 0,
            rollback_deadline: 0,
            odds_scaled: 0,
         },
      ];
      let row = BookRow {
         ticket_type_hash: [0u8; 32],
         stake: 1_000,
         reserved_profit: 750,
         modified_win_max_profit: 0,
         leg_start: 0,
         num_legs: 2,
         flags: BOOK_ROW_FLAG_IS_PARLAY | BOOK_ROW_FLAG_IS_NEGATED,
         island_id: u16::MAX,
      };
      let root = root_frame(1);
      let cap = match kind {
         0 => eval_leaf_event_grid(&root, 1, 0, &ev, period, SESSION_IN_WINDOW, |_| Ok(row), |i| Ok(legs[i as usize])).unwrap(),
         1 => eval_leaf_event_staircase(&root, 1, 0, &ev, period, SESSION_IN_WINDOW, |_| Ok(row), |i| Ok(legs[i as usize])).unwrap(),
         _ => eval_leaf_fight_grid(&root, 1, 0, &ev, period, SESSION_IN_WINDOW, |_| Ok(row), |i| Ok(legs[i as usize])).unwrap(),
      };
      assert_eq!(cap, 1_750, "negated SGP row must reserve full gross payout in kind {}", kind);
   }
}

/// Mirror of `account_netting::single_contrib_2x` and `ceil_half_atoms`.
fn mirror_single_contrib_2x(
   res: BetResult,
   stake: u64,
   profit: u64,
   is_live: bool,
) -> u64 {
   let stake_2x = stake.saturating_mul(2);
   let pay_2x = match res {
      BetResult::Won => stake.saturating_add(profit).saturating_mul(2),
      BetResult::HalfWon => stake_2x.saturating_add(profit),
      BetResult::HalfLost => stake,
      BetResult::Lost => 0,
      _ => stake_2x,
   };
   if is_live { pay_2x.max(stake_2x) } else { pay_2x }
}

fn mirror_ceil_half_atoms(v_2x: u64) -> u64 {
   (v_2x / 2).saturating_add(v_2x & 1)
}

proptest! {
   #![proptest_config(ProptestConfig::with_cases(2000))]

   #[test]
   fn fuzz_mode0_2x_half_atom_ceiling_solvency(
      singles in prop::collection::vec(
         (fixed_grid_mkt_side_strategy(), 1u64..=10_001u64, 1u64..=10_001u64, any::<bool>()),
         1..=20,
      ),
      h in 0u16..=10u16,
      a in 0u16..=10u16,
   ) {
      let mut cell_2x = 0u64;
      let mut cancel_1x = 0u64;
      let mut actual_floored_sum = 0u64;
      for &((mkt, side), stake, profit, is_live) in &singles {
         let res = evaluate_score_market(mkt, side, h, a).unwrap();
         cell_2x = cell_2x.checked_add(mirror_single_contrib_2x(res, stake, profit, is_live)).unwrap();
         cancel_1x = cancel_1x.checked_add(stake).unwrap();
         actual_floored_sum = actual_floored_sum.checked_add(single_payout_worst(res, stake, profit, is_live)).unwrap();
      }
      let peak_1x = mirror_ceil_half_atoms(cell_2x).max(cancel_1x);
      prop_assert!(
         peak_1x >= actual_floored_sum,
         "2x half-atom ceiling underfunded: peak_1x={peak_1x} < actual={actual_floored_sum}"
      );
      prop_assert!(
         peak_1x >= cancel_1x,
         "2x cancel floor violated: peak_1x={peak_1x} < cancel={cancel_1x}"
      );
      // Unwind returns to zero cleanly.
      let mut unwind = cell_2x;
      for &((mkt, side), stake, profit, is_live) in singles.iter().rev() {
         let res = evaluate_score_market(mkt, side, h, a).unwrap();
         unwind = unwind.checked_sub(mirror_single_contrib_2x(res, stake, profit, is_live)).unwrap();
      }
      prop_assert_eq!(unwind, 0);
   }
}
