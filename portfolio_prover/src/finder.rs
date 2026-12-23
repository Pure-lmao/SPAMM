//! Off-chain Mode 1 Smart Finder: single-pass best-first (max-heap) proof tree builder over exact
//! on-chain verification primitives, paired with single-event + balanced-pivot + parallel greedy
//! island merging and CU-aware `step_verify_tree` chunking.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BinaryHeap, HashMap, HashSet};

use pinocchio::Address;
use spamm_aggregator::{
   instructions::portfolio::proof_session::{
      TREE_OP_LEAF_CLIQUES, TREE_OP_LEAF_EVENT_GRID, TREE_OP_LEAF_EVENT_STAIRCASE,
      TREE_OP_LEAF_FIGHT_GRID, TREE_OP_LEAF_SUM, TREE_OP_SPLIT_MARKET,
   },
   state::{
      BookLeg, BookRow, EventId, FRAC_WEIGHT_DENOM, ISLAND_MASK_BYTES, ISLAND_MASK_WORDS,
      MAX_CLIQUE_GROUPS, MAX_ISLAND_ROWS, MAX_STACK_DEPTH, StackFrame, build_split_children,
      eval_leaf_cliques, eval_leaf_event_grid, eval_leaf_event_staircase, eval_leaf_fight_grid,
      eval_leaf_sum, leg_is_rollbackable, legs_strictly_conflict, mask_get, mask_set,
      netting_grids::{
         fight_grid_market_eligible, fixed_grid_market_eligible, staircase_cuts_for_market,
      },
      same_market_key, scale_book_row_ceil, split_market_info,
   },
};

use crate::mirror::BookMirror;

#[inline(always)]
fn row_gross_payout(row: &BookRow) -> u64 {
   row.stake.saturating_add(row.reserved_profit)
}

/// Tuning parameters for the Smart Finder.
#[derive(Clone, Debug)]
pub struct FinderConfig {
   pub max_ops_per_island: usize,
   /// Retained for API compatibility; best-first builder computes exact cap in a single pass.
   pub rel_tolerance_bps: u16,
   /// Retained for API compatibility.
   pub max_rollouts: usize,
   /// Proof session timestamp (`<= on-chain started_at`) used to check live rollback expiry.
   pub session_ts: u64,
}

impl FinderConfig {
   pub fn exact(max_ops_per_island: usize) -> Self {
      Self {
         max_ops_per_island,
         rel_tolerance_bps: 0,
         max_rollouts: 128,
         session_ts: 0,
      }
   }

   pub fn production(max_ops_per_island: usize) -> Self {
      Self {
         max_ops_per_island,
         rel_tolerance_bps: 20,
         max_rollouts: 160,
         session_ts: 0,
      }
   }

   pub fn with_session_ts(mut self, session_ts: u64) -> Self {
      self.session_ts = session_ts;
      self
   }
}

#[derive(Clone, Debug)]
pub enum FinderTreeOp {
   SplitMarket {
      local_row: u16,
      leg_idx: u8,
   },
   LeafSum,
   LeafCliques {
      num_groups: u8,
      group_masks: [[u64; ISLAND_MASK_WORDS]; MAX_CLIQUE_GROUPS],
   },
   LeafEventGrid {
      local_row: u16,
      leg_idx: u8,
   },
   LeafEventStaircase {
      local_row: u16,
      leg_idx: u8,
   },
   LeafFightGrid {
      local_row: u16,
      leg_idx: u8,
   },
}

impl FinderTreeOp {
   pub fn encode(&self, out: &mut Vec<u8>) {
      match *self {
         Self::SplitMarket { local_row, leg_idx } => {
            out.push(TREE_OP_SPLIT_MARKET);
            out.extend_from_slice(&local_row.to_le_bytes());
            out.push(leg_idx);
         }
         Self::LeafSum => out.push(TREE_OP_LEAF_SUM),
         Self::LeafCliques {
            num_groups,
            group_masks,
         } => {
            out.push(TREE_OP_LEAF_CLIQUES);
            out.push(num_groups);
            for g in 0..(num_groups as usize) {
               for w in 0..ISLAND_MASK_WORDS {
                  out.extend_from_slice(&group_masks[g][w].to_le_bytes());
               }
            }
         }
         Self::LeafEventGrid { local_row, leg_idx } => {
            out.push(TREE_OP_LEAF_EVENT_GRID);
            out.extend_from_slice(&local_row.to_le_bytes());
            out.push(leg_idx);
         }
         Self::LeafEventStaircase { local_row, leg_idx } => {
            out.push(TREE_OP_LEAF_EVENT_STAIRCASE);
            out.extend_from_slice(&local_row.to_le_bytes());
            out.push(leg_idx);
         }
         Self::LeafFightGrid { local_row, leg_idx } => {
            out.push(TREE_OP_LEAF_FIGHT_GRID);
            out.extend_from_slice(&local_row.to_le_bytes());
            out.push(leg_idx);
         }
      }
   }

   pub fn encoded_len(&self) -> usize {
      match *self {
         Self::SplitMarket { .. }
         | Self::LeafEventGrid { .. }
         | Self::LeafEventStaircase { .. }
         | Self::LeafFightGrid { .. } => 4,
         Self::LeafSum => 1,
         Self::LeafCliques { num_groups, .. } => 2 + (num_groups as usize) * ISLAND_MASK_BYTES,
      }
   }
}

#[derive(Clone, Debug)]
pub struct IslandProof {
   pub global_rows: Vec<u16>,
   pub row_weights: Vec<u16>,
   pub cap_c: u64,
   pub ops: Vec<FinderTreeOp>,
}

impl IslandProof {
   /// Encode `start_island` ix payload. Automatically emits the compact unweighted format when
   /// all rows have full `FRAC_WEIGHT_DENOM` (`10_000` bps) weight, and the weighted format when
   /// any row is fractionally split.
   pub fn encode_start_island(&self) -> Vec<u8> {
      if self.row_weights.len() == self.global_rows.len()
         && self.row_weights.iter().any(|&w| w != FRAC_WEIGHT_DENOM)
      {
         return self.encode_start_island_weighted(&self.row_weights);
      }
      let mut out = Vec::with_capacity(10 + self.global_rows.len() * 2);
      out.extend_from_slice(&self.cap_c.to_le_bytes());
      out.extend_from_slice(&(self.global_rows.len() as u16).to_le_bytes());
      for &r in &self.global_rows {
         out.extend_from_slice(&r.to_le_bytes());
      }
      out
   }

   /// Encode fractional `start_island` ix payload with explicit per-row weights (`1..=10_000` bps).
   pub fn encode_start_island_weighted(&self, weights_bps: &[u16]) -> Vec<u8> {
      debug_assert_eq!(weights_bps.len(), self.global_rows.len());
      let mut out = Vec::with_capacity(10 + self.global_rows.len() * 4);
      out.extend_from_slice(&self.cap_c.to_le_bytes());
      out.extend_from_slice(&(self.global_rows.len() as u16).to_le_bytes());
      for &r in &self.global_rows {
         out.extend_from_slice(&r.to_le_bytes());
      }
      for &w in weights_bps {
         out.extend_from_slice(&w.to_le_bytes());
      }
      out
   }

   /// Chunk `ops` into `step_verify_tree` payloads by op weight (simple fixed-budget chunker).
   pub fn encode_step_chunks(&self, max_ops_per_tx: usize) -> Vec<Vec<u8>> {
      let mut chunks = Vec::new();
      let mut cur = Vec::new();
      let mut count = 0usize;
      for op in &self.ops {
         let weight = match op {
            FinderTreeOp::LeafEventGrid { .. }
            | FinderTreeOp::LeafEventStaircase { .. }
            | FinderTreeOp::LeafFightGrid { .. } => 6,
            FinderTreeOp::LeafCliques { .. } => 4,
            _ => 1,
         };
         if count > 0 && (count + weight > max_ops_per_tx || cur.len() + op.encoded_len() > 800) {
            chunks.push(cur);
            cur = Vec::new();
            count = 0;
         }
         op.encode(&mut cur);
         count += weight;
      }
      if !cur.is_empty() {
         chunks.push(cur);
      }
      chunks
   }

   /// Chunk `ops` into `(step_verify_tree_payload, estimated_cu)` tuples staying under
   /// `max_cu_per_tx` (e.g. `1_400_000`) and `max_bytes_per_tx` (e.g. `3_200` V1 or `680` legacy).
   pub fn encode_step_chunks_with_cu(
      &self,
      book: &BookMirror,
      max_cu_per_tx: u64,
      max_bytes_per_tx: usize,
   ) -> Vec<(Vec<u8>, u64)> {
      let total_legs: usize = self
         .global_rows
         .iter()
         .map(|&gi| book.rows[gi as usize].num_legs as usize)
         .sum();
      let n_rows = self.global_rows.len().max(1);
      let avg_legs = ((total_legs + n_rows - 1) / n_rows).max(1) as u64;
      let base_overhead: u64 = 6_000;

      let mut chunks = Vec::new();
      let mut cur = Vec::new();
      let mut cur_cu = base_overhead;

      for op in &self.ops {
         let est_cu = match op {
            FinderTreeOp::SplitMarket { .. } => 8_000 + (n_rows as u64) * avg_legs * 280,
            FinderTreeOp::LeafSum => 3_000 + (n_rows as u64) * 140,
            FinderTreeOp::LeafCliques { num_groups, .. } => {
               30_000 + (n_rows as u64) * (*num_groups as u64).max(1) * avg_legs * 350
            }
            FinderTreeOp::LeafEventGrid { .. } => 70_000 + (n_rows as u64) * avg_legs * 480,
            FinderTreeOp::LeafEventStaircase { .. } => 75_000 + (n_rows as u64) * avg_legs * 480,
            FinderTreeOp::LeafFightGrid { .. } => 80_000 + (n_rows as u64) * avg_legs * 520,
         };
         let op_len = op.encoded_len();
         if !cur.is_empty()
            && (cur_cu + est_cu > max_cu_per_tx || cur.len() + op_len > max_bytes_per_tx)
         {
            chunks.push((cur, cur_cu));
            cur = Vec::new();
            cur_cu = base_overhead;
         }
         op.encode(&mut cur);
         cur_cu += est_cu;
      }

      if !cur.is_empty() {
         chunks.push((cur, cur_cu));
      }
      chunks
   }

   /// Chunk `ops` into `step_verify_tree` payloads staying under `max_cu_per_tx` and
   /// `max_bytes_per_tx`.
   pub fn encode_step_chunks_for_cu(
      &self,
      book: &BookMirror,
      max_cu_per_tx: u64,
      max_bytes_per_tx: usize,
   ) -> Vec<Vec<u8>> {
      self
         .encode_step_chunks_with_cu(book, max_cu_per_tx, max_bytes_per_tx)
         .into_iter()
         .map(|(bytes, _)| bytes)
         .collect()
   }
}

#[derive(Clone, Debug)]
pub struct PortfolioProofPlan {
   pub total_c: u64,
   pub islands: Vec<IslandProof>,
}

/// Exact-mode entry point compatible with Mollusk tests.
pub fn find_portfolio_proof(
   book: &BookMirror,
   approved_operators: &HashSet<Address>,
   max_ops_per_island: usize,
) -> PortfolioProofPlan {
   find_portfolio_proof_with_config(
      book,
      approved_operators,
      &FinderConfig::exact(max_ops_per_island),
   )
}

/// Partition live rows into `<= MAX_ISLAND_ROWS` islands and find an on-chain verifiable proof
/// plan using a single-pass best-first tree builder + hybrid greedy island merging.
pub fn find_portfolio_proof_with_config(
   book: &BookMirror,
   approved_operators: &HashSet<Address>,
   config: &FinderConfig,
) -> PortfolioProofPlan {
   let live = book.live_row_indices();
   if live.is_empty() {
      return PortfolioProofPlan {
         total_c: 0,
         islands: Vec::new(),
      };
   }

   let op_approved: Vec<bool> = book
      .operators
      .iter()
      .map(|a| approved_operators.contains(a))
      .collect();

   // 1. Connected components over approved `(operator_idx, event_id_wire)`.
   let n = live.len();
   let mut parent: Vec<usize> = (0..n).collect();
   fn uf_find(p: &mut [usize], mut x: usize) -> usize {
      while p[x] != x {
         p[x] = p[p[x]];
         x = p[x];
      }
      x
   }
   fn uf_union(p: &mut [usize], a: usize, b: usize) {
      let ra = uf_find(p, a);
      let rb = uf_find(p, b);
      if ra != rb {
         p[ra] = rb;
      }
   }

   let mut by_event: HashMap<(u8, [u8; 11]), usize> = HashMap::new();
   for (pos, &gi) in live.iter().enumerate() {
      let row = book.rows[gi];
      let start = row.leg_start as usize;
      for l in 0..(row.num_legs as usize) {
         let leg = book.legs[start + l];
         if op_approved.get(leg.operator_idx as usize).copied().unwrap_or(false) {
            let key = (leg.operator_idx, leg.event_id.as_wire_bytes());
            if let Some(&first_pos) = by_event.get(&key) {
               uf_union(&mut parent, first_pos, pos);
            } else {
               by_event.insert(key, pos);
            }
         }
      }
   }

   let mut groups: BTreeMap<usize, Vec<u16>> = BTreeMap::new();
   for (pos, &gi) in live.iter().enumerate() {
      let root = uf_find(&mut parent, pos);
      groups.entry(root).or_default().push(gi as u16);
   }

   // 2. Decompose wide or oversized connected components in parallel.
   let comp_vec: Vec<Vec<u16>> = groups.into_values().collect();
   let comp_results: Vec<Vec<IslandProof>> = par_map(&comp_vec, |rows| {
      decompose_and_solve_component(book, &op_approved, rows.clone(), config)
   });
   let mut raw_islands = Vec::new();
   for part in comp_results {
      raw_islands.extend(part);
   }

   // 3. Coalesce trivial `LeafSum`-only islands into `<= MAX_ISLAND_ROWS` batches (without
   //    duplicating any global row inside a single island).
   let mut islands = Vec::with_capacity(raw_islands.len());
   let mut leaf_sum_rows: Vec<u16> = Vec::new();
   let mut leaf_sum_weights: Vec<u16> = Vec::new();
   let mut leaf_sum_seen: HashSet<u16> = HashSet::new();
   let mut leaf_sum_cap: u64 = 0;

   for proof in raw_islands {
      let is_trivial_leaf_sum =
         proof.ops.len() == 1 && matches!(proof.ops[0], FinderTreeOp::LeafSum);
      if is_trivial_leaf_sum {
         let has_dup = proof.global_rows.iter().any(|r| leaf_sum_seen.contains(r));
         if !leaf_sum_rows.is_empty()
            && (has_dup || leaf_sum_rows.len() + proof.global_rows.len() > MAX_ISLAND_ROWS)
         {
            islands.push(IslandProof {
               global_rows: std::mem::take(&mut leaf_sum_rows),
               row_weights: std::mem::take(&mut leaf_sum_weights),
               cap_c: leaf_sum_cap,
               ops: vec![FinderTreeOp::LeafSum],
            });
            leaf_sum_seen.clear();
            leaf_sum_cap = 0;
         }
         for &r in &proof.global_rows {
            leaf_sum_seen.insert(r);
         }
         leaf_sum_rows.extend_from_slice(&proof.global_rows);
         if proof.row_weights.len() == proof.global_rows.len() {
            leaf_sum_weights.extend_from_slice(&proof.row_weights);
         } else {
            leaf_sum_weights.resize(leaf_sum_rows.len(), FRAC_WEIGHT_DENOM);
         }
         leaf_sum_cap += proof.cap_c;
      } else {
         islands.push(proof);
      }
   }
   if !leaf_sum_rows.is_empty() {
      islands.push(IslandProof {
         global_rows: leaf_sum_rows,
         row_weights: leaf_sum_weights,
         cap_c: leaf_sum_cap,
         ops: vec![FinderTreeOp::LeafSum],
      });
   }

   let total_c: u64 = islands.iter().map(|isl| isl.cap_c).sum();
   PortfolioProofPlan { total_c, islands }
}

type ApprovedEventKey = (u8, [u8; 11]);
type PivotMarketKey = (u8, [u8; 11], u64, u16, u8);

fn row_approved_events(
   book: &BookMirror,
   op_approved: &[bool],
   gi: u16,
) -> Vec<ApprovedEventKey> {
   let row = book.rows[gi as usize];
   let start = row.leg_start as usize;
   let mut events: Vec<ApprovedEventKey> = Vec::with_capacity(row.num_legs as usize);
   for l in 0..(row.num_legs as usize) {
      let leg = book.legs[start + l];
      if op_approved.get(leg.operator_idx as usize).copied().unwrap_or(false) {
         let key = (leg.operator_idx, leg.event_id.as_wire_bytes());
         if !events.contains(&key) {
            events.push(key);
         }
      }
   }
   events.sort_unstable();
   events
}

fn collect_row_splittable_sides(
   book: &BookMirror,
   op_approved: &[bool],
   gi: u16,
) -> Vec<(PivotMarketKey, u8)> {
   let row = book.rows[gi as usize];
   let start = row.leg_start as usize;
   let mut out = Vec::new();
   for l in 0..(row.num_legs as usize) {
      let leg = book.legs[start + l];
      if !op_approved.get(leg.operator_idx as usize).copied().unwrap_or(false) {
         continue;
      }
      if split_market_info(leg.event_id.sport, leg.player, leg.mkt).is_none() {
         continue;
      }
      let key = (
         leg.operator_idx,
         leg.event_id.as_wire_bytes(),
         leg.player,
         leg.mkt,
         leg.period,
      );
      out.push((key, leg.side));
   }
   out
}

struct IslandCluster {
   proof: IslandProof,
   mkt_sides: HashMap<PivotMarketKey, u16>,
}

impl IslandCluster {
   fn build(
      book: &BookMirror,
      op_approved: &[bool],
      global_rows: Vec<u16>,
      config: &FinderConfig,
   ) -> Self {
      let row_weights = vec![FRAC_WEIGHT_DENOM; global_rows.len()];
      Self::build_weighted(book, op_approved, global_rows, row_weights, config)
   }

   fn build_weighted(
      book: &BookMirror,
      op_approved: &[bool],
      global_rows: Vec<u16>,
      row_weights: Vec<u16>,
      config: &FinderConfig,
   ) -> Self {
      let proof = solve_island_best_first(book, op_approved, global_rows, row_weights, config);
      let mut mkt_sides: HashMap<PivotMarketKey, u16> = HashMap::new();
      for &gi in &proof.global_rows {
         for (key, side) in collect_row_splittable_sides(book, op_approved, gi) {
            if side < 16 {
               *mkt_sides.entry(key).or_insert(0) |= 1u16 << side;
            }
         }
      }
      Self { proof, mkt_sides }
   }
}

/// Decompose a connected component into compact, high-leverage subadditive islands.
///
/// Small components (`<= 5` events and `<= MAX_ISLAND_ROWS` rows) solve directly as one island.
/// Wide components use:
/// 1. Single-event exact buckets (unlocking `LeafEventGrid` / `LeafEventStaircase`).
/// 2. Balanced-payout compact pivot seeds (`<= 24` rows) across remaining multi-event parlays
///    without abandoning leftover heavy-side rows.
/// 3. Multi-round parallel greedy island merging across opposing markets.
fn decompose_and_solve_component(
   book: &BookMirror,
   op_approved: &[bool],
   rows: Vec<u16>,
   config: &FinderConfig,
) -> Vec<IslandProof> {
   let mut comp_events: HashSet<ApprovedEventKey> = HashSet::new();
   let mut row_events: HashMap<u16, Vec<ApprovedEventKey>> = HashMap::with_capacity(rows.len());
   for &gi in &rows {
      let evs = row_approved_events(book, op_approved, gi);
      for &e in &evs {
         comp_events.insert(e);
      }
      row_events.insert(gi, evs);
   }

   if rows.len() <= MAX_ISLAND_ROWS && comp_events.len() <= 5 {
      let weights = vec![FRAC_WEIGHT_DENOM; rows.len()];
      return vec![solve_island_best_first(book, op_approved, rows, weights, config)];
   }

   let n = rows.len();
   let mut used = vec![false; n];
   let mut initial_groups: Vec<Vec<u16>> = Vec::new();

   // Step 1: Single-event exact buckets
   let mut single_ev: BTreeMap<ApprovedEventKey, Vec<usize>> = BTreeMap::new();
   for (pos, &gi) in rows.iter().enumerate() {
      let evs = &row_events[&gi];
      if evs.len() == 1 {
         single_ev.entry(evs[0]).or_default().push(pos);
      }
   }
   for (_ev, mut list) in single_ev {
      if list.len() >= 2 {
         list.sort_by(|&a, &b| {
            row_gross_payout(&book.rows[rows[b] as usize])
               .cmp(&row_gross_payout(&book.rows[rows[a] as usize]))
         });
         for chunk in list.chunks(MAX_ISLAND_ROWS) {
            let mut g = Vec::with_capacity(chunk.len());
            for &pos in chunk {
               used[pos] = true;
               g.push(rows[pos]);
            }
            initial_groups.push(g);
         }
      }
   }

   // Step 2: Balanced-payout compact pivot seeds (`<= 24` rows) on remaining rows
   let mut mkt_side_rows: HashMap<PivotMarketKey, HashMap<u8, Vec<usize>>> = HashMap::new();
   let row_payouts: Vec<u64> = rows
      .iter()
      .map(|&gi| row_gross_payout(&book.rows[gi as usize]))
      .collect();
   for (pos, &gi) in rows.iter().enumerate() {
      if used[pos] {
         continue;
      }
      let mut seen = HashSet::new();
      for (key, side) in collect_row_splittable_sides(book, op_approved, gi) {
         if seen.insert(key) {
            mkt_side_rows
               .entry(key)
               .or_default()
               .entry(side)
               .or_default()
               .push(pos);
         }
      }
   }
   for sides in mkt_side_rows.values_mut() {
      for list in sides.values_mut() {
         list.sort_by(|&a, &b| row_payouts[b].cmp(&row_payouts[a]));
      }
   }

   let seed_cap = MAX_ISLAND_ROWS.min(24);
   loop {
      let mut best_mkt: Option<PivotMarketKey> = None;
      let mut best_cancel: u64 = 0;

      for (&key, sides) in &mkt_side_rows {
         let mut tot = 0u64;
         let mut mx = 0u64;
         let mut active = 0usize;
         for list in sides.values() {
            let mut s_sum = 0u64;
            for &pos in list {
               if !used[pos] {
                  s_sum = s_sum.saturating_add(row_payouts[pos]);
               }
            }
            if s_sum > 0 {
               active += 1;
               tot = tot.saturating_add(s_sum);
               if s_sum > mx {
                  mx = s_sum;
               }
            }
         }
         if active >= 2 {
            let cancel = tot.saturating_sub(mx);
            if cancel > best_cancel {
               best_cancel = cancel;
               best_mkt = Some(key);
            }
         }
      }

      let Some(pivot) = best_mkt else {
         break;
      };
      let side_lists: Vec<Vec<usize>> = mkt_side_rows[&pivot]
         .values()
         .map(|list| list.iter().copied().filter(|&p| !used[p]).collect())
         .filter(|list: &Vec<usize>| !list.is_empty())
         .collect();
      if side_lists.len() < 2 {
         mkt_side_rows.remove(&pivot);
         continue;
      }

      let ns = side_lists.len();
      let mut cursors = vec![0usize; ns];
      let mut side_sums = vec![0u64; ns];
      let mut island: Vec<usize> = Vec::with_capacity(seed_cap);

      while island.len() < seed_cap {
         let mut pick_s: Option<usize> = None;
         let mut min_sum = u64::MAX;
         for s in 0..ns {
            while cursors[s] < side_lists[s].len() && used[side_lists[s][cursors[s]]] {
               cursors[s] += 1;
            }
            if cursors[s] < side_lists[s].len() && side_sums[s] < min_sum {
               min_sum = side_sums[s];
               pick_s = Some(s);
            }
         }
         let Some(s) = pick_s else {
            break;
         };
         let active_remaining = (0..ns)
            .filter(|&k| {
               let mut c = cursors[k];
               while c < side_lists[k].len() && used[side_lists[k][c]] {
                  c += 1;
               }
               c < side_lists[k].len()
            })
            .count();
         if active_remaining < 2 && side_sums[s] > 0 {
            let max_s = *side_sums.iter().max().unwrap_or(&0);
            if side_sums[s] >= max_s {
               break;
            }
         }
         let pos = side_lists[s][cursors[s]];
         cursors[s] += 1;
         used[pos] = true;
         side_sums[s] = side_sums[s].saturating_add(row_payouts[pos]);
         island.push(pos);
      }

      if island.len() >= 2 {
         initial_groups.push(island.into_iter().map(|p| rows[p]).collect());
      } else {
         if let Some(&pos) = island.first() {
            used[pos] = false;
         }
         mkt_side_rows.remove(&pivot);
      }
   }

   for (pos, &gi) in rows.iter().enumerate() {
      if !used[pos] {
         initial_groups.push(vec![gi]);
      }
   }

   // Solve initial clusters in parallel
   let mut clusters: Vec<IslandCluster> = par_map(&initial_groups, |g| {
      IslandCluster::build(book, op_approved, g.clone(), config)
   });

   // Step 3: Multi-round parallel greedy island merging
   let mut total_cap_est: u64 = clusters.iter().map(|c| c.proof.cap_c).sum();
   for _round in 0..60 {
      let nc = clusters.len();
      if nc < 2 {
         break;
      }

      let mut mkt_to_clusters: HashMap<PivotMarketKey, Vec<(usize, u16)>> = HashMap::new();
      for (ci, c) in clusters.iter().enumerate() {
         for (&mk, &sm) in &c.mkt_sides {
            mkt_to_clusters.entry(mk).or_default().push((ci, sm));
         }
      }

      let mut pair_opp_count: HashMap<(usize, usize), usize> = HashMap::new();
      for list in mkt_to_clusters.values() {
         if list.len() < 2 {
            continue;
         }
         let mut sorted = list.clone();
         sorted.sort_by(|a, b| clusters[b.0].proof.cap_c.cmp(&clusters[a.0].proof.cap_c));
         sorted.truncate(40);
         for a in 0..sorted.len() {
            let (ci, sm_i) = sorted[a];
            for b in (a + 1)..sorted.len() {
               let (cj, sm_j) = sorted[b];
               if (sm_i | sm_j).count_ones() >= 2 && (sm_i != sm_j || sm_i.count_ones() >= 2) {
                  if clusters[ci].proof.global_rows.len() + clusters[cj].proof.global_rows.len()
                     <= MAX_ISLAND_ROWS
                  {
                     let key = if ci < cj { (ci, cj) } else { (cj, ci) };
                     *pair_opp_count.entry(key).or_insert(0) += 1;
                  }
               }
            }
         }
      }

      if pair_opp_count.is_empty() {
         break;
      }

      let mut cand_pairs: Vec<(usize, usize, u64, usize)> = pair_opp_count
         .into_iter()
         .map(|((i, j), opp)| {
            (
               i,
               j,
               clusters[i].proof.cap_c.min(clusters[j].proof.cap_c),
               opp,
            )
         })
         .collect();
      cand_pairs.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| b.3.cmp(&a.3)));
      cand_pairs.truncate(256);

      let probes: Vec<Option<(usize, usize, IslandCluster, u64)>> =
         par_map(&cand_pairs, |&(i, j, _, _)| {
            let sum_cap = clusters[i]
               .proof
               .cap_c
               .saturating_add(clusters[j].proof.cap_c);
            let mut merged_rows = Vec::with_capacity(
               clusters[i].proof.global_rows.len() + clusters[j].proof.global_rows.len(),
            );
            merged_rows.extend_from_slice(&clusters[i].proof.global_rows);
            merged_rows.extend_from_slice(&clusters[j].proof.global_rows);
            let merged = IslandCluster::build(book, op_approved, merged_rows, config);
            if merged.proof.cap_c < sum_cap {
               let sav = sum_cap - merged.proof.cap_c;
               Some((i, j, merged, sav))
            } else {
               None
            }
         });

      let mut winners: Vec<(usize, usize, IslandCluster, u64)> =
         probes.into_iter().flatten().collect();
      if winners.is_empty() {
         break;
      }
      winners.sort_by(|a, b| b.3.cmp(&a.3));

      let mut merged_flag = vec![false; nc];
      let mut next_clusters: Vec<IslandCluster> = Vec::with_capacity(nc);
      let mut merges_done = 0usize;
      let mut round_saved = 0u64;
      for (i, j, merged_c, sav) in winners {
         if !merged_flag[i] && !merged_flag[j] {
            merged_flag[i] = true;
            merged_flag[j] = true;
            next_clusters.push(merged_c);
            merges_done += 1;
            round_saved = round_saved.saturating_add(sav);
         }
      }
      if merges_done == 0 {
         break;
      }
      for (ci, c) in clusters.into_iter().enumerate() {
         if !merged_flag[ci] {
            next_clusters.push(c);
         }
      }
      clusters = next_clusters;
      total_cap_est = total_cap_est.saturating_sub(round_saved);
      if round_saved.saturating_mul(2_000) < total_cap_est {
         break;
      }
   }

   // Step 4: Multi-round parallel fractional row-splitting across opposing islands.
   // Splits heavy rows across multiple islands (in bps, summing strictly to 10_000 bps per row)
   // so large singles or popular parlays can simultaneously offset opposing exposure in multiple
   // MAX_ISLAND_ROWS-bounded islands.
   for _frac_round in 0..12 {
      let nc = clusters.len();
      if nc < 2 {
         break;
      }

      let mut mkt_to_clusters: HashMap<PivotMarketKey, Vec<(usize, u16)>> = HashMap::new();
      for (ci, c) in clusters.iter().enumerate() {
         for (&mk, &sm) in &c.mkt_sides {
            mkt_to_clusters.entry(mk).or_default().push((ci, sm));
         }
      }
      for list in mkt_to_clusters.values_mut() {
         list.sort_by(|a, b| clusters[b.0].proof.cap_c.cmp(&clusters[a.0].proof.cap_c));
         list.truncate(24);
      }

      // Best (src_ci, local_idx, dst_cj) per ordered (src_ci, dst_cj) pair
      let mut best_pair: HashMap<(usize, usize), (usize, u64)> = HashMap::new();
      for (ci, c) in clusters.iter().enumerate() {
         for (li, (&gi, &w_orig)) in c
            .proof
            .global_rows
            .iter()
            .zip(c.proof.row_weights.iter())
            .enumerate()
         {
            if w_orig < 200 {
               continue;
            }
            let Ok(scaled) = scale_book_row_ceil(book.rows[gi as usize], w_orig) else {
               continue;
            };
            let row_gross = row_gross_payout(&scaled);
            if row_gross == 0 {
               continue;
            }
            for (mk, side) in collect_row_splittable_sides(book, op_approved, gi) {
               if side >= 16 {
                  continue;
               }
               let side_bit = 1u16 << side;
               let Some(dsts) = mkt_to_clusters.get(&mk) else {
                  continue;
               };
               for &(cj, sm_j) in dsts {
                  if cj == ci {
                     continue;
                  }
                  if (sm_j & !side_bit) == 0 {
                     continue;
                  }
                  if clusters[cj].proof.global_rows.len() >= MAX_ISLAND_ROWS {
                     continue;
                  }
                  if clusters[cj].proof.global_rows.contains(&gi) {
                     continue;
                  }
                  let est = row_gross.min(clusters[cj].proof.cap_c);
                  if est == 0 {
                     continue;
                  }
                  best_pair
                     .entry((ci, cj))
                     .and_modify(|e| {
                        if est > e.1 {
                           *e = (li, est);
                        }
                     })
                     .or_insert((li, est));
               }
            }
         }
      }

      if best_pair.is_empty() {
         break;
      }

      let mut cands: Vec<(usize, usize, usize, u64)> = best_pair
         .into_iter()
         .map(|((ci, cj), (li, est))| (ci, li, cj, est))
         .collect();
      cands.sort_by(|a, b| b.3.cmp(&a.3));
      cands.truncate(64);

      let probes: Vec<Option<(usize, usize, IslandCluster, IslandCluster, u64)>> =
         par_map(&cands, |&(ci, li, cj, _)| {
            let src = &clusters[ci].proof;
            let dst = &clusters[cj].proof;
            let gi = src.global_rows[li];
            let w_orig = src.row_weights[li];
            let scaled = scale_book_row_ceil(book.rows[gi as usize], w_orig).ok()?;
            let row_gross = row_gross_payout(&scaled).max(1);
            let old_sum = src.cap_c.saturating_add(dst.cap_c);

            let max_move = w_orig - 100;
            let w1 = ((w_orig as u128 * dst.cap_c as u128) / (row_gross as u128))
               .clamp(100, max_move as u128) as u16;
            let w2 = (w_orig / 2).clamp(100, max_move);
            let mut try_ws = [w1, 0u16];
            let n_try = if w1.abs_diff(w2) >= 300 {
               try_ws[1] = w2;
               2
            } else {
               1
            };

            let mut best: Option<(IslandCluster, IslandCluster, u64)> = None;
            for &move_bps in &try_ws[..n_try] {
               let mut src_weights = src.row_weights.clone();
               src_weights[li] = w_orig - move_bps;
               let mut dst_rows = Vec::with_capacity(dst.global_rows.len() + 1);
               dst_rows.extend_from_slice(&dst.global_rows);
               dst_rows.push(gi);
               let mut dst_weights = Vec::with_capacity(dst.row_weights.len() + 1);
               dst_weights.extend_from_slice(&dst.row_weights);
               dst_weights.push(move_bps);

               let new_src = IslandCluster::build_weighted(
                  book,
                  op_approved,
                  src.global_rows.clone(),
                  src_weights,
                  config,
               );
               let new_dst = IslandCluster::build_weighted(
                  book,
                  op_approved,
                  dst_rows,
                  dst_weights,
                  config,
               );
               let new_sum = new_src.proof.cap_c.saturating_add(new_dst.proof.cap_c);
               if new_sum < old_sum {
                  let sav = old_sum - new_sum;
                  if best.as_ref().map(|b| sav > b.2).unwrap_or(true) {
                     best = Some((new_src, new_dst, sav));
                  }
               }
            }
            best.map(|(ns, nd, sav)| (ci, cj, ns, nd, sav))
         });

      let mut winners: Vec<(usize, usize, IslandCluster, IslandCluster, u64)> =
         probes.into_iter().flatten().collect();
      if winners.is_empty() {
         break;
      }
      winners.sort_by(|a, b| b.4.cmp(&a.4));

      let mut touched = vec![false; nc];
      let mut splits_done = 0usize;
      let mut round_saved = 0u64;
      for (ci, cj, new_src, new_dst, sav) in winners {
         if !touched[ci] && !touched[cj] {
            touched[ci] = true;
            touched[cj] = true;
            clusters[ci] = new_src;
            clusters[cj] = new_dst;
            splits_done += 1;
            round_saved = round_saved.saturating_add(sav);
         }
      }
      if splits_done == 0 {
         break;
      }
      total_cap_est = total_cap_est.saturating_sub(round_saved);
      if round_saved.saturating_mul(2_000) < total_cap_est {
         break;
      }
   }

   clusters.into_iter().map(|c| c.proof).collect()
}

fn par_map<T: Sync, R: Send, F: Fn(&T) -> R + Sync>(items: &[T], f: F) -> Vec<R> {
   let n = items.len();
   if n <= 1 {
      return items.iter().map(f).collect();
   }
   let workers = std::thread::available_parallelism()
      .map(|p| p.get())
      .unwrap_or(1)
      .min(n);
   if workers <= 1 {
      return items.iter().map(f).collect();
   }
   let chunk_size = (n + workers - 1) / workers;
   let mut parts: Vec<Vec<R>> = Vec::with_capacity(workers);
   std::thread::scope(|s| {
      let handles: Vec<_> = items
         .chunks(chunk_size)
         .map(|chunk| s.spawn(|| chunk.iter().map(&f).collect::<Vec<R>>()))
         .collect();
      for h in handles {
         parts.push(h.join().expect("par_map worker panicked"));
      }
   });
   parts.into_iter().flatten().collect()
}

fn eval_frame_sum(
   book: &BookMirror,
   scaled_rows: &[BookRow],
   frame: &StackFrame,
   session_ts: u64,
) -> u64 {
   eval_leaf_sum(
      frame,
      scaled_rows.len(),
      session_ts,
      |li| Ok(scaled_rows[li]),
      |leg_i| Ok(book.legs[leg_i as usize]),
   )
   .unwrap_or(u64::MAX)
}

fn rows_strictly_conflict(
   book: &BookMirror,
   op_approved: &[bool],
   ga: usize,
   gb: usize,
   session_ts: u64,
) -> bool {
   let ra = book.rows[ga];
   let rb = book.rows[gb];
   for la_i in 0..(ra.num_legs as usize) {
      let la = book.legs[ra.leg_start as usize + la_i];
      if leg_is_rollbackable(&la, session_ts)
         || !op_approved.get(la.operator_idx as usize).copied().unwrap_or(false)
      {
         continue;
      }
      for lb_i in 0..(rb.num_legs as usize) {
         let lb = book.legs[rb.leg_start as usize + lb_i];
         if legs_strictly_conflict(&la, &lb, session_ts) {
            return true;
         }
      }
   }
   false
}

struct IslandMarketEntry {
   local_row: u16,
   leg_idx: u8,
   leg: BookLeg,
   global_leg_idx: u32,
   side_masks: Vec<[u64; ISLAND_MASK_WORDS]>,
   side_survive: Vec<[u64; ISLAND_MASK_WORDS]>,
}

/// Precomputed per-island metadata for fast best-first tree building.
struct IslandCtx {
   n: usize,
   scaled_rows: Vec<BookRow>,
   grosses: Vec<u64>,
   conflict_adj: Vec<[u64; ISLAND_MASK_WORDS]>,
   markets: Vec<IslandMarketEntry>,
   // Eligible specialized leaf event candidates: (local_row, leg_idx, op_idx, EventId, period, touch_mask, kind)
   // kind: 0 = EventGrid, 1 = EventStaircase, 2 = FightGrid
   event_leaves: Vec<(u16, u8, u8, EventId, u8, [u64; ISLAND_MASK_WORDS], u8)>,
}

impl IslandCtx {
   fn build(
      book: &BookMirror,
      op_approved: &[bool],
      global_rows: &[u16],
      row_weights: &[u16],
      session_ts: u64,
   ) -> Self {
      let n = global_rows.len();
      let scaled_rows: Vec<BookRow> = global_rows
         .iter()
         .zip(row_weights.iter())
         .map(|(&gi, &w)| {
            scale_book_row_ceil(book.rows[gi as usize], w).expect("valid fractional row weight")
         })
         .collect();
      let grosses: Vec<u64> = scaled_rows.iter().map(row_gross_payout).collect();

      let mut conflict_adj = vec![[0u64; ISLAND_MASK_WORDS]; n];
      for i in 0..n {
         for j in (i + 1)..n {
            if rows_strictly_conflict(
               book,
               op_approved,
               global_rows[i] as usize,
               global_rows[j] as usize,
               session_ts,
            ) {
               mask_set(&mut conflict_adj[i], j);
               mask_set(&mut conflict_adj[j], i);
            }
         }
      }

      let mut all_ones = [0u64; ISLAND_MASK_WORDS];
      for li in 0..n {
         mask_set(&mut all_ones, li);
      }

      let mut markets: Vec<IslandMarketEntry> = Vec::new();
      let mut event_leaves: Vec<(u16, u8, u8, EventId, u8, [u64; ISLAND_MASK_WORDS], u8)> =
         Vec::new();
      let mut seen_ev_leaf: HashMap<(u8, [u8; 11], u8, u8), usize> = HashMap::new();

      for (li, &gi) in global_rows.iter().enumerate() {
         let row = book.rows[gi as usize];
         for l in 0..(row.num_legs as usize) {
            let leg = book.legs[row.leg_start as usize + l];
            if !op_approved.get(leg.operator_idx as usize).copied().unwrap_or(false) {
               continue;
            }
            if let Some(info) = split_market_info(leg.event_id.sport, leg.player, leg.mkt) {
               let pos = if let Some(p) = markets.iter().position(|m| same_market_key(&m.leg, &leg)) {
                  p
               } else {
                  let p = markets.len();
                  let global_leg_idx = row.leg_start + l as u32;
                  let ns = info.num_sides as usize;
                  markets.push(IslandMarketEntry {
                     local_row: li as u16,
                     leg_idx: l as u8,
                     leg,
                     global_leg_idx,
                     side_masks: vec![[0u64; ISLAND_MASK_WORDS]; ns],
                     side_survive: vec![all_ones; ns],
                  });
                  p
               };
               let s = leg.side as usize;
               let m = &mut markets[pos];
               if s < m.side_masks.len() {
                  mask_set(&mut m.side_masks[s], li);
                  for other_s in 0..m.side_survive.len() {
                     if other_s != s {
                        m.side_survive[other_s][li >> 6] &= !(1u64 << (li & 63));
                     }
                  }
               }
            }

            // Track eligible specialized event-level leaves
            let ev_wire = leg.event_id.as_wire_bytes();
            if fixed_grid_market_eligible(leg.event_id.sport, leg.period, leg.player, leg.mkt) {
               let k = (leg.operator_idx, ev_wire, leg.period, 0u8);
               let idx = *seen_ev_leaf.entry(k).or_insert_with(|| {
                  let id = event_leaves.len();
                  event_leaves.push((
                     li as u16,
                     l as u8,
                     leg.operator_idx,
                     leg.event_id,
                     leg.period,
                     [0u64; ISLAND_MASK_WORDS],
                     0,
                  ));
                  id
               });
               mask_set(&mut event_leaves[idx].5, li);
            }
            if staircase_cuts_for_market(leg.event_id.sport, leg.period, leg.player, leg.mkt)
               .is_some()
            {
               let k = (leg.operator_idx, ev_wire, leg.period, 1u8);
               let idx = *seen_ev_leaf.entry(k).or_insert_with(|| {
                  let id = event_leaves.len();
                  event_leaves.push((
                     li as u16,
                     l as u8,
                     leg.operator_idx,
                     leg.event_id,
                     leg.period,
                     [0u64; ISLAND_MASK_WORDS],
                     1,
                  ));
                  id
               });
               mask_set(&mut event_leaves[idx].5, li);
            }
            if fight_grid_market_eligible(
               leg.event_id.sport,
               leg.period,
               leg.player,
               leg.mkt,
               leg.side,
            ) {
               let k = (leg.operator_idx, ev_wire, leg.period, 2u8);
               let idx = *seen_ev_leaf.entry(k).or_insert_with(|| {
                  let id = event_leaves.len();
                  event_leaves.push((
                     li as u16,
                     l as u8,
                     leg.operator_idx,
                     leg.event_id,
                     leg.period,
                     [0u64; ISLAND_MASK_WORDS],
                     2,
                  ));
                  id
               });
               mask_set(&mut event_leaves[idx].5, li);
            }
         }
      }

      // Only keep event leaves touched by >= 2 rows
      event_leaves.retain(|e| e.5.iter().map(|w| w.count_ones()).sum::<u32>() >= 2);

      Self {
         n,
         scaled_rows,
         grosses,
         conflict_adj,
         markets,
         event_leaves,
      }
   }
}

/// Evaluate the tightest single-op leaf closing `frame` (`LeafSum`, `LeafCliques`, `LeafEventGrid`,
/// `LeafEventStaircase`, or `LeafFightGrid`) using exact on-chain evaluators.
fn eval_best_leaf(
   book: &BookMirror,
   op_approved: &[bool],
   ctx: &IslandCtx,
   frame: &StackFrame,
   session_ts: u64,
) -> (u64, u64, FinderTreeOp) {
   let raw_sum = eval_frame_sum(book, &ctx.scaled_rows, frame, session_ts);
   let mut best_val = raw_sum;
   let mut best_op = FinderTreeOp::LeafSum;

   let full_count: u32 = frame.full_mask.iter().map(|w| w.count_ones()).sum();
   if full_count < 2 {
      return (best_val, raw_sum, best_op);
   }

   // 1. Fast precomputed-adjacency greedy clique packing
   let mut full_rows: Vec<(usize, u64)> = Vec::with_capacity(full_count as usize);
   let mut mod_rows: Vec<usize> = Vec::new();
   for li in 0..ctx.n {
      if mask_get(&frame.full_mask, li) {
         full_rows.push((li, ctx.grosses[li]));
      } else if mask_get(&frame.mod_mask, li) {
         mod_rows.push(li);
      }
   }
   full_rows.sort_by(|a, b| b.1.cmp(&a.1));

   let mut groups: Vec<Vec<usize>> = Vec::new();
   let mut clique_possible = true;
   for (li, _) in &full_rows {
      let mut placed = false;
      for g in &mut groups {
         if g.iter().all(|&other| mask_get(&ctx.conflict_adj[*li], other)) {
            g.push(*li);
            placed = true;
            break;
         }
      }
      if !placed {
         if groups.len() + mod_rows.len() >= MAX_CLIQUE_GROUPS {
            clique_possible = false;
            break;
         }
         groups.push(vec![*li]);
      }
   }
   if clique_possible {
      for m in mod_rows {
         groups.push(vec![m]);
      }
      if !groups.is_empty()
         && groups.len() <= MAX_CLIQUE_GROUPS
         && groups.iter().any(|g| g.len() >= 2)
      {
         let mut group_masks = [[0u64; ISLAND_MASK_WORDS]; MAX_CLIQUE_GROUPS];
         for (gi, members) in groups.iter().enumerate() {
            for &li in members {
               mask_set(&mut group_masks[gi], li);
            }
         }
         if let Ok(total) = eval_leaf_cliques(
            frame,
            ctx.n,
            groups.len(),
            &group_masks,
            session_ts,
            |li| Ok(ctx.scaled_rows[li]),
            |leg_i| Ok(book.legs[leg_i as usize]),
            |op_idx| Ok(op_approved.get(op_idx as usize).copied().unwrap_or(false)),
         ) {
            if total < best_val {
               best_val = total;
               best_op = FinderTreeOp::LeafCliques {
                  num_groups: groups.len() as u8,
                  group_masks,
               };
            }
         }
      }
   }

   // 2. Specialized single-event leaves.
   //    For compact islands (`<= 4` event leaves), check all eligible events.
   //    For wide multi-event islands, only check the single dominant event touching >= 30% of `raw_sum`.
   let wide_island = ctx.event_leaves.len() > 4;
   let mut best_wide_ev: Option<(usize, u64)> = None;
   for (ei, &(_, _, _, _, _, ref touch_mask, _)) in ctx.event_leaves.iter().enumerate() {
      let mut hits = 0u32;
      let mut ev_sum = 0u64;
      for w in 0..ISLAND_MASK_WORDS {
         let mut bits = frame.full_mask[w] & touch_mask[w];
         hits += bits.count_ones();
         if wide_island {
            let base = w << 6;
            while bits != 0 {
               let tz = bits.trailing_zeros() as usize;
               ev_sum = ev_sum.saturating_add(ctx.grosses[base + tz]);
               bits &= bits - 1;
            }
         }
      }
      if hits < 2 {
         continue;
      }
      if wide_island {
         if ev_sum.saturating_mul(10) >= raw_sum.saturating_mul(3)
            && best_wide_ev.map(|b| ev_sum > b.1).unwrap_or(true)
         {
            best_wide_ev = Some((ei, ev_sum));
         }
         continue;
      }
      let (local_row, leg_idx, op_idx, eid, period, _, kind) = ctx.event_leaves[ei];
      let res = match kind {
         0 => eval_leaf_event_grid(
            frame,
            ctx.n,
            op_idx,
            &eid,
            period,
            session_ts,
            |li| Ok(ctx.scaled_rows[li]),
            |leg_i| Ok(book.legs[leg_i as usize]),
         )
         .ok()
         .map(|v| (v, FinderTreeOp::LeafEventGrid { local_row, leg_idx })),
         1 => eval_leaf_event_staircase(
            frame,
            ctx.n,
            op_idx,
            &eid,
            period,
            session_ts,
            |li| Ok(ctx.scaled_rows[li]),
            |leg_i| Ok(book.legs[leg_i as usize]),
         )
         .ok()
         .map(|v| (v, FinderTreeOp::LeafEventStaircase { local_row, leg_idx })),
         _ => eval_leaf_fight_grid(
            frame,
            ctx.n,
            op_idx,
            &eid,
            period,
            session_ts,
            |li| Ok(ctx.scaled_rows[li]),
            |leg_i| Ok(book.legs[leg_i as usize]),
         )
         .ok()
         .map(|v| (v, FinderTreeOp::LeafFightGrid { local_row, leg_idx })),
      };
      if let Some((v, op)) = res {
         if v < best_val {
            best_val = v;
            best_op = op;
         }
      }
   }
   if let Some((ei, _)) = best_wide_ev {
      let (local_row, leg_idx, op_idx, eid, period, _, kind) = ctx.event_leaves[ei];
      let res = match kind {
         0 => eval_leaf_event_grid(
            frame,
            ctx.n,
            op_idx,
            &eid,
            period,
            session_ts,
            |li| Ok(ctx.scaled_rows[li]),
            |leg_i| Ok(book.legs[leg_i as usize]),
         )
         .ok()
         .map(|v| (v, FinderTreeOp::LeafEventGrid { local_row, leg_idx })),
         1 => eval_leaf_event_staircase(
            frame,
            ctx.n,
            op_idx,
            &eid,
            period,
            session_ts,
            |li| Ok(ctx.scaled_rows[li]),
            |leg_i| Ok(book.legs[leg_i as usize]),
         )
         .ok()
         .map(|v| (v, FinderTreeOp::LeafEventStaircase { local_row, leg_idx })),
         _ => eval_leaf_fight_grid(
            frame,
            ctx.n,
            op_idx,
            &eid,
            period,
            session_ts,
            |li| Ok(ctx.scaled_rows[li]),
            |leg_i| Ok(book.legs[leg_i as usize]),
         )
         .ok()
         .map(|v| (v, FinderTreeOp::LeafFightGrid { local_row, leg_idx })),
      };
      if let Some((v, op)) = res {
         if v < best_val {
            best_val = v;
            best_op = op;
         }
      }
   }

   (best_val, raw_sum, best_op)
}

struct TreeNode {
   frame: StackFrame,
   depth: usize,
   raw_sum: u64,
   leaf_op: FinderTreeOp,
   // If split: (local_row, leg_idx, children_node_ids in `build_split_children` push order)
   split: Option<(u16, u8, Vec<usize>)>,
}

#[derive(Copy, Clone, Eq, PartialEq)]
struct HeapItem {
   leaf_val: u64,
   depth: usize,
   node_id: usize,
}

impl Ord for HeapItem {
   fn cmp(&self, other: &Self) -> Ordering {
      self
         .leaf_val
         .cmp(&other.leaf_val)
         .then_with(|| other.depth.cmp(&self.depth))
         .then_with(|| other.node_id.cmp(&self.node_id))
   }
}

impl PartialOrd for HeapItem {
   fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
      Some(self.cmp(other))
   }
}

fn serialize_arena_lifo(arena: &[TreeNode], node_id: usize, out: &mut Vec<FinderTreeOp>) {
   let node = &arena[node_id];
   if let Some((local_row, leg_idx, ref children)) = node.split {
      out.push(FinderTreeOp::SplitMarket { local_row, leg_idx });
      // Exact LIFO pop order matching Solana's stack: last pushed child pops FIRST.
      for &cid in children.iter().rev() {
         serialize_arena_lifo(arena, cid, out);
      }
   } else {
      out.push(node.leaf_op.clone());
   }
}

/// Single-pass best-first (max-heap) tree builder over exact on-chain verification primitives.
fn solve_island_best_first(
   book: &BookMirror,
   op_approved: &[bool],
   global_rows: Vec<u16>,
   row_weights: Vec<u16>,
   config: &FinderConfig,
) -> IslandProof {
   let n = global_rows.len();
   let mut root = StackFrame::default();
   let mut ub = 0u64;
   let mut lb = 0u64;
   for (li, (&gi, &w)) in global_rows.iter().zip(row_weights.iter()).enumerate() {
      mask_set(&mut root.full_mask, li);
      let scaled = scale_book_row_ceil(book.rows[gi as usize], w).expect("valid row weight");
      let p = row_gross_payout(&scaled);
      ub = ub.saturating_add(p);
      if p > lb {
         lb = p;
      }
   }

   if n <= 1 || config.max_ops_per_island <= 1 {
      return IslandProof {
         global_rows,
         row_weights,
         cap_c: ub,
         ops: vec![FinderTreeOp::LeafSum],
      };
   }

   let session_ts = config.session_ts;
   let ops_budget = config.max_ops_per_island;
   let ctx = IslandCtx::build(book, op_approved, &global_rows, &row_weights, session_ts);

   let (root_val, root_raw, root_op) = eval_best_leaf(book, op_approved, &ctx, &root, session_ts);
   if root_val <= lb || ctx.markets.is_empty() {
      return IslandProof {
         global_rows,
         row_weights,
         cap_c: root_val,
         ops: vec![root_op],
      };
   }

   let mut arena: Vec<TreeNode> = Vec::with_capacity(ops_budget.min(1024));
   arena.push(TreeNode {
      frame: root,
      depth: 0,
      raw_sum: root_raw,
      leaf_op: root_op,
      split: None,
   });

   let mut heap: BinaryHeap<HeapItem> = BinaryHeap::new();
   heap.push(HeapItem {
      leaf_val: root_val,
      depth: 0,
      node_id: 0,
   });
   let mut ops_used = 1usize;
   let mut best_cap = root_val;
   let mut split_history: Vec<usize> = Vec::new();
   let mut best_history_len = 0usize;

   while ops_used < ops_budget {
      let Some(top) = heap.pop() else {
         break;
      };
      if top.leaf_val <= lb || top.depth + 2 >= MAX_STACK_DEPTH {
         heap.push(top);
         break;
      }

      let cur_frame = arena[top.node_id].frame;
      let cur_depth = arena[top.node_id].depth;
      let cur_raw = arena[top.node_id].raw_sum;

      // Score all active opposing markets using precomputed bitmasks (nanoseconds!), then only call
      // exact `build_split_children` on the top 2 winners.
      let mut cand_mkts: Vec<(usize, (u64, u64, usize))> = Vec::new();
      let mut single_side_mkts: Vec<(usize, u64)> = Vec::new();
      let mut alive_mask = [0u64; ISLAND_MASK_WORDS];
      for w in 0..ISLAND_MASK_WORDS {
         alive_mask[w] = cur_frame.full_mask[w] | cur_frame.mod_mask[w];
      }

      for (mi, m) in ctx.markets.iter().enumerate() {
         // Skip markets already dropped (cancelled/pushed) on an ancestor frame
         let already_dropped = (0..(cur_frame.num_drops as usize)).any(|d| {
            let d_leg = book.legs[cur_frame.drop_legs[d] as usize];
            same_market_key(&d_leg, &m.leg)
         });
         if already_dropped {
            continue;
         }
         let mut active_sides = 0usize;
         let mut tot_touch = 0u64;
         for side_mask in &m.side_masks {
            let mut any = false;
            for w in 0..ISLAND_MASK_WORDS {
               let bits = alive_mask[w] & side_mask[w];
               if bits != 0 {
                  any = true;
                  if active_sides == 0 {
                     let mut b = bits;
                     let base = w << 6;
                     while b != 0 {
                        let tz = b.trailing_zeros() as usize;
                        tot_touch = tot_touch.saturating_add(ctx.grosses[base + tz]);
                        b &= b - 1;
                     }
                  }
               }
            }
            if any {
               active_sides += 1;
            }
         }
         if active_sides >= 2 {
            let mut worst_s = 0u64;
            let mut sum_s = 0u64;
            for surv in &m.side_survive {
               let mut s_val = 0u64;
               for w in 0..ISLAND_MASK_WORDS {
                  let mut bits = alive_mask[w] & surv[w];
                  let base = w << 6;
                  while bits != 0 {
                     let tz = bits.trailing_zeros() as usize;
                     s_val = s_val.saturating_add(ctx.grosses[base + tz]);
                     bits &= bits - 1;
                  }
               }
               if s_val > worst_s {
                  worst_s = s_val;
               }
               sum_s = sum_s.saturating_add(s_val);
            }
            let avg_s = sum_s / (m.side_survive.len().max(1) as u64);
            cand_mkts.push((mi, (worst_s, avg_s, m.side_survive.len())));
         } else if active_sides == 1 {
            single_side_mkts.push((mi, tot_touch));
         }
      }

      let to_verify: Vec<usize> = if !cand_mkts.is_empty() {
         cand_mkts.sort_by(|a, b| a.1.cmp(&b.1));
         cand_mkts.into_iter().take(4).map(|(mi, _)| mi).collect()
      } else if !single_side_mkts.is_empty() {
         single_side_mkts.sort_by(|a, b| b.1.cmp(&a.1));
         single_side_mkts.into_iter().take(4).map(|(mi, _)| mi).collect()
      } else {
         heap.push(top);
         break;
      };

      let mut best_split: Option<(u16, u8, [StackFrame; 12], usize, (u64, u64, usize))> = None;

      for mi in to_verify {
         let m = &ctx.markets[mi];
         let (local_row, leg_idx, target_leg, target_global_leg_idx) =
            (m.local_row, m.leg_idx, m.leg, m.global_leg_idx);
         let Some(info) =
            split_market_info(target_leg.event_id.sport, target_leg.player, target_leg.mkt)
         else {
            continue;
         };
         let mut children = [StackFrame::default(); 12];
         let Ok(num_children) = build_split_children(
            &cur_frame,
            n,
            &target_leg,
            target_global_leg_idx,
            info,
            session_ts,
            |li| Ok(ctx.scaled_rows[li]),
            |leg_i| Ok(book.legs[leg_i as usize]),
            &mut children,
         ) else {
            continue;
         };
         if cur_depth + num_children > MAX_STACK_DEPTH || ops_used + num_children > ops_budget {
            continue;
         }

         let mut worst = 0u64;
         let mut total = 0u64;
         let mut made_progress = false;
         let mut has_identical_child = false;
         for c in 0..num_children {
            if children[c] == cur_frame {
               has_identical_child = true;
               break;
            }
            let s = eval_frame_sum(book, &ctx.scaled_rows, &children[c], session_ts);
            if s < cur_raw {
               made_progress = true;
            }
            if s > worst {
               worst = s;
            }
            total = total.saturating_add(s);
         }
         if has_identical_child || !made_progress {
            continue;
         }
         let avg = total / (num_children as u64);
         let score = (worst, avg, num_children);
         if best_split.as_ref().map(|b| score < b.4).unwrap_or(true) {
            best_split = Some((local_row, leg_idx, children, num_children, score));
         }
      }

      let Some((local_row, leg_idx, children, num_children, _)) = best_split else {
         heap.push(top);
         break;
      };

      ops_used += num_children;
      let mut child_ids = Vec::with_capacity(num_children);
      for c in 0..num_children {
         let child_frame = children[c];
         let child_depth = cur_depth + c;
         let (c_val, c_raw, c_op) =
            eval_best_leaf(book, op_approved, &ctx, &child_frame, session_ts);
         let cid = arena.len();
         arena.push(TreeNode {
            frame: child_frame,
            depth: child_depth,
            raw_sum: c_raw,
            leaf_op: c_op,
            split: None,
         });
         child_ids.push(cid);
         heap.push(HeapItem {
            leaf_val: c_val,
            depth: child_depth,
            node_id: cid,
         });
      }
      arena[top.node_id].split = Some((local_row, leg_idx, child_ids));
      split_history.push(top.node_id);

      let cur_cap = heap.peek().map(|h| h.leaf_val).unwrap_or(ub);
      if cur_cap < best_cap {
         best_cap = cur_cap;
         best_history_len = split_history.len();
      }
   }

   for &nid in &split_history[best_history_len..] {
      arena[nid].split = None;
   }

   let mut ops = Vec::with_capacity(ops_used);
   serialize_arena_lifo(&arena, 0, &mut ops);

   IslandProof {
      global_rows,
      row_weights,
      cap_c: best_cap,
      ops,
   }
}
