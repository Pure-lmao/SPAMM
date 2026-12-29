//! Off-chain Mode 1 Smart Finder: single-pass best-first (max-heap) proof tree builder over exact
//! on-chain verification primitives, paired with single-event + balanced-pivot + parallel greedy
//! island merging and CU-aware `step_verify_tree` chunking.

use std::cell::OnceCell;
use std::cmp::Ordering;
use std::collections::{BTreeMap, BinaryHeap, HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering as AtomicOrdering};

use pinocchio::Address;
use spamm_aggregator::{
   instructions::portfolio::proof_session::{
      TREE_OP_LEAF_CLIQUES, TREE_OP_LEAF_EVENT_GRID, TREE_OP_LEAF_EVENT_STAIRCASE,
      TREE_OP_LEAF_FIGHT_GRID, TREE_OP_LEAF_GRID_CHUNK, TREE_OP_LEAF_SUM, TREE_OP_SPLIT_MARKET,
   },
   state::{
      BOOK_ROW_FLAG_IS_NEGATED, BookLeg, BookRow, EventId, FRAC_WEIGHT_DENOM, ISLAND_MASK_BYTES,
      ISLAND_MASK_WORDS, LEAF_CHUNK_KIND_EVENT_GRID, LEAF_CHUNK_KIND_EVENT_STAIRCASE,
      LEAF_CHUNK_KIND_FIGHT_GRID, MAX_CLIQUE_GROUPS, MAX_FRAME_DROPS, MAX_ISLAND_ROWS,
      MAX_LEAF_CHUNK_CELLS, MAX_STACK_DEPTH, StackFrame,
      account_bet::BetResult,
      account_result::{evaluate_fight_market, evaluate_score_market, market_uses_event_result_parts},
      build_split_children, eval_leaf_event_staircase, eval_leaf_event_staircase_chunk,
      eval_mod_row_profit, leg_is_rollbackable, leg_shares_result_pda, legs_strictly_conflict,
      mask_get, mask_set,
      netting_grids::{
         FIXED_GRID_CELLS, MAX_FIGHT_GRID_CELLS, fight_grid_cell_count,
         fight_grid_market_eligible, fight_grid_rep_outcome, fixed_grid_market_eligible,
         fixed_grid_rep_score, single_payout_for_result_ceil, staircase_cuts_for_market,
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
   LeafGridChunk {
      kind: u8,
      local_row: u16,
      leg_idx: u8,
      cell_start: u16,
      cell_end: u16,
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
         Self::LeafGridChunk {
            kind,
            local_row,
            leg_idx,
            cell_start,
            cell_end,
         } => {
            out.push(TREE_OP_LEAF_GRID_CHUNK);
            out.push(kind);
            out.extend_from_slice(&local_row.to_le_bytes());
            out.push(leg_idx);
            out.extend_from_slice(&cell_start.to_le_bytes());
            out.extend_from_slice(&cell_end.to_le_bytes());
         }
      }
   }

   pub fn encoded_len(&self) -> usize {
      match *self {
         Self::SplitMarket { .. }
         | Self::LeafEventGrid { .. }
         | Self::LeafEventStaircase { .. }
         | Self::LeafFightGrid { .. } => 4,
         Self::LeafGridChunk { .. } => 9,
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
      session_ts: u64,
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

      let island_len = self.global_rows.len();
      let scaled_rows: Vec<BookRow> = self
         .global_rows
         .iter()
         .enumerate()
         .map(|(li, &gi)| {
            let row = book.rows[gi as usize];
            let w = self.row_weights.get(li).copied().unwrap_or(FRAC_WEIGHT_DENOM);
            scale_book_row_ceil(row, w).expect("valid fractional row weight")
         })
         .collect();
      let mut root_frame = StackFrame::default();
      for li in 0..island_len {
         mask_set(&mut root_frame.full_mask, li);
      }
      let mut frame_stack: Vec<StackFrame> = vec![root_frame];

      for op in &self.ops {
         let est_cu = match op {
            FinderTreeOp::SplitMarket { .. } => 8_000 + (n_rows as u64) * avg_legs * 80,
            FinderTreeOp::LeafSum => 3_000 + (n_rows as u64) * 140,
            FinderTreeOp::LeafCliques { num_groups, .. } => {
               30_000 + (n_rows as u64) * (*num_groups as u64).max(1) * avg_legs * 600
            }
            FinderTreeOp::LeafEventGrid { .. } => 80_000 + (n_rows as u64) * avg_legs * 1_000,
            FinderTreeOp::LeafEventStaircase { .. } => 90_000 + (n_rows as u64) * avg_legs * 1_400,
            FinderTreeOp::LeafFightGrid { .. } => 100_000 + (n_rows as u64) * avg_legs * 1_400,
            FinderTreeOp::LeafGridChunk {
               cell_start,
               cell_end,
               ..
            } => {
               let cells = (*cell_end).saturating_sub(*cell_start) as u64;
               20_000 + (n_rows as u64) * avg_legs * cells.max(1) * 20
            }
         };

         // Split large single-event leaves into `TREE_OP_LEAF_GRID_CHUNK` ops when the full leaf
         // exceeds the single-tx CU budget.
         let chunked_grid: Option<(u8, u16, u8, u16)> = if base_overhead + est_cu > max_cu_per_tx {
            match *op {
               FinderTreeOp::LeafEventGrid { local_row, leg_idx } => Some((
                  LEAF_CHUNK_KIND_EVENT_GRID,
                  local_row,
                  leg_idx,
                  FIXED_GRID_CELLS as u16,
               )),
               FinderTreeOp::LeafFightGrid { local_row, leg_idx } => {
                  let row = scaled_rows[local_row as usize];
                  let leg = book.legs[row.leg_start as usize + leg_idx as usize];
                  let total = fight_grid_cell_count(leg.event_id.sport) as u16;
                  if total > 0 {
                     Some((LEAF_CHUNK_KIND_FIGHT_GRID, local_row, leg_idx, total))
                  } else {
                     None
                  }
               }
               FinderTreeOp::LeafEventStaircase { local_row, leg_idx } => {
                  let row = scaled_rows[local_row as usize];
                  let leg = book.legs[row.leg_start as usize + leg_idx as usize];
                  if let Some(frame) = frame_stack.last() {
                     eval_leaf_event_staircase_chunk(
                        frame,
                        island_len,
                        leg.operator_idx,
                        &leg.event_id,
                        leg.period,
                        session_ts,
                        0,
                        1,
                        |li| Ok(scaled_rows[li]),
                        |leg_i| Ok(book.legs[leg_i as usize]),
                     )
                     .ok()
                     .map(|(_, total)| (LEAF_CHUNK_KIND_EVENT_STAIRCASE, local_row, leg_idx, total))
                  } else {
                     None
                  }
               }
               _ => None,
            }
         } else {
            None
         };

         if let Some((kind, local_row, leg_idx, total_cells)) = chunked_grid {
            let max_cells_u16 = MAX_LEAF_CHUNK_CELLS as u16;
            let mut cell_start = 0u16;
            while cell_start < total_cells {
               let cell_end = cell_start.saturating_add(max_cells_u16).min(total_cells);
               let chunk_op = FinderTreeOp::LeafGridChunk {
                  kind,
                  local_row,
                  leg_idx,
                  cell_start,
                  cell_end,
               };
               let chunk_cells = (cell_end - cell_start) as u64;
               let chunk_cu = (20_000 + (n_rows as u64) * avg_legs * chunk_cells.max(1) * 20)
                  .min(max_cu_per_tx.saturating_sub(base_overhead));
               let op_len = chunk_op.encoded_len();
               if !cur.is_empty()
                  && (cur_cu + chunk_cu > max_cu_per_tx || cur.len() + op_len > max_bytes_per_tx)
               {
                  chunks.push((cur, cur_cu));
                  cur = Vec::new();
                  cur_cu = base_overhead;
               }
               chunk_op.encode(&mut cur);
               cur_cu += chunk_cu;
               cell_start = cell_end;
            }
         } else {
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

         match *op {
            FinderTreeOp::SplitMarket { local_row, leg_idx } => {
               if let Some(frame) = frame_stack.pop() {
                  let row = scaled_rows[local_row as usize];
                  let target_global_leg_idx = row.leg_start + leg_idx as u32;
                  let leg = book.legs[target_global_leg_idx as usize];
                  if let Some(info) = split_market_info(leg.event_id.sport, leg.player, leg.mkt) {
                     let mut children = [StackFrame::default(); 12];
                     if let Ok(num_children) = build_split_children(
                        &frame,
                        island_len,
                        &leg,
                        target_global_leg_idx,
                        info,
                        session_ts,
                        |li| Ok(scaled_rows[li]),
                        |leg_i| Ok(book.legs[leg_i as usize]),
                        &mut children,
                     ) {
                        for ci in 0..num_children {
                           frame_stack.push(children[ci]);
                        }
                     }
                  }
               }
            }
            _ => {
               frame_stack.pop();
            }
         }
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
      session_ts: u64,
   ) -> Vec<Vec<u8>> {
      self
         .encode_step_chunks_with_cu(
            book,
            max_cu_per_tx,
            max_bytes_per_tx,
            session_ts,
         )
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
   find_portfolio_proof_excluding(book, approved_operators, config, &HashSet::new())
}

/// Same as [`find_portfolio_proof_with_config`], skipping any global row indices in `skip_rows`
/// (used when clean cached islands are carried forward via `carry_clean_islands`).
pub fn find_portfolio_proof_excluding(
   book: &BookMirror,
   approved_operators: &HashSet<Address>,
   config: &FinderConfig,
   skip_rows: &HashSet<u16>,
) -> PortfolioProofPlan {
   let live: Vec<usize> = book
      .live_row_indices()
      .into_iter()
      .filter(|&gi| !skip_rows.contains(&(gi as u16)))
      .collect();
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

   // 2. Solve simple components (`<= MAX_ISLAND_ROWS` and `<= 5` events) in parallel, then solve
   //    wide/oversized components sequentially at the outer level so their internal `par_map`
   //    passes (Steps 2–4) can utilize all CPU cores without being serialized by `IN_PAR_MAP`.
   let mut simple_comps: Vec<Vec<u16>> = Vec::new();
   let mut wide_comps: Vec<Vec<u16>> = Vec::new();
   for rows in groups.into_values() {
      if rows.len() > MAX_ISLAND_ROWS {
         wide_comps.push(rows);
      } else {
         let mut evs: Vec<ApprovedEventKey> = Vec::with_capacity(6);
         let mut is_wide = false;
         'outer: for &gi in &rows {
            let row = book.rows[gi as usize];
            let start = row.leg_start as usize;
            for l in 0..(row.num_legs as usize) {
               let leg = book.legs[start + l];
               if op_approved.get(leg.operator_idx as usize).copied().unwrap_or(false) {
                  let key = (leg.operator_idx, leg.event_id.as_wire_bytes());
                  if !evs.contains(&key) {
                     if evs.len() >= 5 {
                        is_wide = true;
                        break 'outer;
                     }
                     evs.push(key);
                  }
               }
            }
         }
         if is_wide {
            wide_comps.push(rows);
         } else {
            simple_comps.push(rows);
         }
      }
   }

   let simple_results: Vec<IslandProof> = par_map(&simple_comps, |rows| {
      let weights = vec![FRAC_WEIGHT_DENOM; rows.len()];
      solve_island_best_first(book, &op_approved, rows.clone(), weights, config)
   });
   let mut raw_islands = simple_results;
   for rows in wide_comps {
      raw_islands.extend(decompose_and_solve_component(book, &op_approved, rows, config));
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
   id: u64,
   proof: IslandProof,
   // Maps market key -> (yes_sides_mask, neg_sides_mask).
   mkt_sides: HashMap<PivotMarketKey, (u16, u16)>,
}

impl IslandCluster {
   fn from_proof(
      id: u64,
      book: &BookMirror,
      op_approved: &[bool],
      proof: IslandProof,
   ) -> Self {
      let mut mkt_sides: HashMap<PivotMarketKey, (u16, u16)> = HashMap::new();
      for &gi in &proof.global_rows {
         let is_neg = (book.rows[gi as usize].flags & BOOK_ROW_FLAG_IS_NEGATED) != 0;
         for (key, side) in collect_row_splittable_sides(book, op_approved, gi) {
            if side < 16 {
               let entry = mkt_sides.entry(key).or_insert((0, 0));
               if is_neg {
                  entry.1 |= 1u16 << side;
               } else {
                  entry.0 |= 1u16 << side;
               }
            }
         }
      }
      Self { id, proof, mkt_sides }
   }

   fn build(
      id: u64,
      book: &BookMirror,
      op_approved: &[bool],
      global_rows: Vec<u16>,
      config: &FinderConfig,
   ) -> Self {
      let row_weights = vec![FRAC_WEIGHT_DENOM; global_rows.len()];
      let proof = solve_island_best_first(book, op_approved, global_rows, row_weights, config);
      Self::from_proof(id, book, op_approved, proof)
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
   let indexed_groups: Vec<(u64, &Vec<u16>)> = initial_groups
      .iter()
      .enumerate()
      .map(|(idx, g)| (idx as u64, g))
      .collect();
   let mut next_cluster_id: u64 = initial_groups.len() as u64;
   let mut clusters: Vec<IslandCluster> = par_map(&indexed_groups, |&(id, g)| {
      IslandCluster::build(id, book, op_approved, g.clone(), config)
   });

   // Step 3: Multi-round parallel greedy island merging (with pair-probe memoization)
   let mut total_cap_est: u64 = clusters.iter().map(|c| c.proof.cap_c).sum();
   let mut merge_probe_cache: HashMap<(u64, u64), Option<(IslandProof, u64)>> = HashMap::new();
   for _round in 0..60 {
      let nc = clusters.len();
      if nc < 2 {
         break;
      }

      let mut mkt_to_clusters: HashMap<PivotMarketKey, Vec<(usize, (u16, u16))>> = HashMap::new();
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
            let (ci, (yes_i, neg_i)) = sorted[a];
            for b in (a + 1)..sorted.len() {
               let (cj, (yes_j, neg_j)) = sorted[b];
               let yes_diff = (yes_i | yes_j).count_ones() >= 2
                  && (yes_i != yes_j || yes_i.count_ones() >= 2);
               let yes_neg_opp = (yes_i & neg_j) != 0 || (neg_i & yes_j) != 0;
               if yes_diff || yes_neg_opp {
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
         .filter(|&((i, j), _)| {
            let ck = if clusters[i].id < clusters[j].id {
               (clusters[i].id, clusters[j].id)
            } else {
               (clusters[j].id, clusters[i].id)
            };
            !matches!(merge_probe_cache.get(&ck), Some(None))
         })
         .map(|((i, j), opp)| {
            (
               i,
               j,
               clusters[i].proof.cap_c.min(clusters[j].proof.cap_c),
               opp,
            )
         })
         .collect();
      if cand_pairs.is_empty() {
         break;
      }
      cand_pairs.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| b.3.cmp(&a.3)));
      cand_pairs.truncate(256);

      let mut uncached: Vec<(usize, usize, (u64, u64))> = Vec::new();
      let mut winners: Vec<(usize, usize, IslandProof, u64)> = Vec::new();
      for &(i, j, _, _) in &cand_pairs {
         let ck = if clusters[i].id < clusters[j].id {
            (clusters[i].id, clusters[j].id)
         } else {
            (clusters[j].id, clusters[i].id)
         };
         if let Some(cached) = merge_probe_cache.get(&ck) {
            if let Some((ref proof, sav)) = cached {
               winners.push((i, j, proof.clone(), *sav));
            }
         } else {
            uncached.push((i, j, ck));
         }
      }

      let probe_cfg = FinderConfig {
         max_ops_per_island: (config.max_ops_per_island / 4).clamp(64, 256).min(config.max_ops_per_island),
         ..config.clone()
      };
      let probes: Vec<((u64, u64), usize, usize, Option<(IslandProof, u64)>)> =
         par_map(&uncached, |&(i, j, ck)| {
            let sum_cap = clusters[i]
               .proof
               .cap_c
               .saturating_add(clusters[j].proof.cap_c);
            let mut merged_rows = Vec::with_capacity(
               clusters[i].proof.global_rows.len() + clusters[j].proof.global_rows.len(),
            );
            merged_rows.extend_from_slice(&clusters[i].proof.global_rows);
            merged_rows.extend_from_slice(&clusters[j].proof.global_rows);
            let row_weights = vec![FRAC_WEIGHT_DENOM; merged_rows.len()];
            let merged_proof =
               solve_island_best_first(book, op_approved, merged_rows, row_weights, &probe_cfg);
            let res = if merged_proof.cap_c < sum_cap {
               let sav = sum_cap - merged_proof.cap_c;
               Some((merged_proof, sav))
            } else {
               None
            };
            (ck, i, j, res)
         });

      for (ck, i, j, res) in probes {
         if let Some((ref proof, sav)) = res {
            winners.push((i, j, proof.clone(), sav));
         }
         merge_probe_cache.insert(ck, res);
      }

      if winners.is_empty() {
         break;
      }
      winners.sort_by(|a, b| b.3.cmp(&a.3));

      let mut merged_flag = vec![false; nc];
      let mut accepted: Vec<(usize, usize, IslandProof, u64)> = Vec::new();
      for (i, j, merged_proof, sav) in winners {
         if !merged_flag[i] && !merged_flag[j] {
            merged_flag[i] = true;
            merged_flag[j] = true;
            accepted.push((i, j, merged_proof, sav));
         }
      }
      if accepted.is_empty() {
         break;
      }
      // Refine any accepted merge that came close to the probe ops budget using full `config`.
      let refined: Vec<(IslandProof, u64)> = par_map(&accepted, |&(i, j, ref proof, sav)| {
         if probe_cfg.max_ops_per_island < config.max_ops_per_island
            && proof.ops.len() + 16 >= probe_cfg.max_ops_per_island
         {
            let sum_cap = clusters[i].proof.cap_c.saturating_add(clusters[j].proof.cap_c);
            let full = solve_island_best_first(
               book,
               op_approved,
               proof.global_rows.clone(),
               proof.row_weights.clone(),
               config,
            );
            if full.cap_c < proof.cap_c {
               let full_sav = sum_cap.saturating_sub(full.cap_c);
               return (full, full_sav);
            }
         }
         (proof.clone(), sav)
      });
      let mut next_clusters: Vec<IslandCluster> = Vec::with_capacity(nc);
      let mut round_saved = 0u64;
      for (merged_proof, sav) in refined {
         let cid = next_cluster_id;
         next_cluster_id += 1;
         next_clusters.push(IslandCluster::from_proof(cid, book, op_approved, merged_proof));
         round_saved = round_saved.saturating_add(sav);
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
   let mut row_sides_cache: HashMap<u16, Vec<(PivotMarketKey, u8)>> = HashMap::new();
   for c in &clusters {
      for &gi in &c.proof.global_rows {
         row_sides_cache
            .entry(gi)
            .or_insert_with(|| collect_row_splittable_sides(book, op_approved, gi));
      }
   }
   let mut failed_splits: HashSet<(u64, u64, u16)> = HashSet::new();
   for _frac_round in 0..12 {
      let nc = clusters.len();
      if nc < 2 {
         break;
      }

      let mut mkt_to_clusters: HashMap<PivotMarketKey, Vec<(usize, (u16, u16))>> = HashMap::new();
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
            let row_is_neg = (book.rows[gi as usize].flags & BOOK_ROW_FLAG_IS_NEGATED) != 0;
            let Some(sides) = row_sides_cache.get(&gi) else {
               continue;
            };
            for &(mk, side) in sides {
               if side >= 16 {
                  continue;
               }
               let side_bit = 1u16 << side;
               let Some(dsts) = mkt_to_clusters.get(&mk) else {
                  continue;
               };
               for &(cj, (yes_j, neg_j)) in dsts {
                  if cj == ci {
                     continue;
                  }
                  if failed_splits.contains(&(clusters[ci].id, clusters[cj].id, gi)) {
                     continue;
                  }
                  let opposes = if row_is_neg {
                     (yes_j & side_bit) != 0
                  } else {
                     (yes_j & !side_bit) != 0 || (neg_j & side_bit) != 0
                  };
                  if !opposes {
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

      let probe_cfg = FinderConfig {
         max_ops_per_island: (config.max_ops_per_island / 4).clamp(64, 256).min(config.max_ops_per_island),
         ..config.clone()
      };
      let probes: Vec<((u64, u64, u16), Option<(usize, usize, IslandProof, IslandProof, u64)>)> =
         par_map(&cands, |&(ci, li, cj, _)| {
            let src = &clusters[ci].proof;
            let dst = &clusters[cj].proof;
            let gi = src.global_rows[li];
            let fk = (clusters[ci].id, clusters[cj].id, gi);
            let w_orig = src.row_weights[li];
            let Some(scaled) = scale_book_row_ceil(book.rows[gi as usize], w_orig).ok() else {
               return (fk, None);
            };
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

            let mut best: Option<(IslandProof, IslandProof, u64)> = None;
            for &move_bps in &try_ws[..n_try] {
               let mut src_weights = src.row_weights.clone();
               src_weights[li] = w_orig - move_bps;
               let mut dst_rows = Vec::with_capacity(dst.global_rows.len() + 1);
               dst_rows.extend_from_slice(&dst.global_rows);
               dst_rows.push(gi);
               let mut dst_weights = Vec::with_capacity(dst.row_weights.len() + 1);
               dst_weights.extend_from_slice(&dst.row_weights);
               dst_weights.push(move_bps);

               let new_src = solve_island_best_first(
                  book,
                  op_approved,
                  src.global_rows.clone(),
                  src_weights,
                  &probe_cfg,
               );
               let new_dst = solve_island_best_first(
                  book,
                  op_approved,
                  dst_rows,
                  dst_weights,
                  &probe_cfg,
               );
               let new_sum = new_src.cap_c.saturating_add(new_dst.cap_c);
               if new_sum < old_sum {
                  let sav = old_sum - new_sum;
                  if best.as_ref().map(|b| sav > b.2).unwrap_or(true) {
                     best = Some((new_src, new_dst, sav));
                  }
               }
            }
            (fk, best.map(|(ns, nd, sav)| (ci, cj, ns, nd, sav)))
         });

      let mut winners: Vec<(usize, usize, IslandProof, IslandProof, u64)> = Vec::new();
      for (fk, res) in probes {
         if let Some(w) = res {
            winners.push(w);
         } else {
            failed_splits.insert(fk);
         }
      }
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
            let id_src = next_cluster_id;
            next_cluster_id += 1;
            let id_dst = next_cluster_id;
            next_cluster_id += 1;
            clusters[ci] = IslandCluster::from_proof(id_src, book, op_approved, new_src);
            clusters[cj] = IslandCluster::from_proof(id_dst, book, op_approved, new_dst);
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

static IN_PAR_MAP: AtomicBool = AtomicBool::new(false);

fn par_map<T: Sync, R: Send, F: Fn(&T) -> R + Sync>(items: &[T], f: F) -> Vec<R> {
   let n = items.len();
   if n <= 1 {
      return items.iter().map(f).collect();
   }
   if IN_PAR_MAP.swap(true, AtomicOrdering::AcqRel) {
      return items.iter().map(f).collect();
   }
   struct ResetGuard;
   impl Drop for ResetGuard {
      fn drop(&mut self) {
         IN_PAR_MAP.store(false, AtomicOrdering::Release);
      }
   }
   let _guard = ResetGuard;

   let workers = std::thread::available_parallelism()
      .map(|p| p.get())
      .unwrap_or(1)
      .min(n);
   if workers <= 1 {
      return items.iter().map(f).collect();
   }
   let cursor = AtomicUsize::new(0);
   let mut indexed_parts: Vec<Vec<(usize, R)>> = Vec::with_capacity(workers);
   std::thread::scope(|s| {
      let handles: Vec<_> = (0..workers)
         .map(|_| {
            s.spawn(|| {
               let mut local = Vec::new();
               loop {
                  let idx = cursor.fetch_add(1, AtomicOrdering::Relaxed);
                  if idx >= n {
                     break;
                  }
                  local.push((idx, f(&items[idx])));
               }
               local
            })
         })
         .collect();
      for h in handles {
         indexed_parts.push(h.join().expect("par_map worker panicked"));
      }
   });
   let mut slots: Vec<Option<R>> = (0..n).map(|_| None).collect();
   for part in indexed_parts {
      for (idx, val) in part {
         slots[idx] = Some(val);
      }
   }
   slots.into_iter().map(|v| v.expect("par_map slot filled")).collect()
}

fn eval_frame_sum(
   book: &BookMirror,
   ctx: &IslandCtx,
   frame: &StackFrame,
   session_ts: u64,
) -> u64 {
   let mut sum = 0u64;
   for w in 0..ISLAND_MASK_WORDS {
      let base = w << 6;
      if base >= ctx.n {
         break;
      }
      let mut fb = frame.full_mask[w];
      while fb != 0 {
         let tz = fb.trailing_zeros() as usize;
         fb &= fb - 1;
         sum = sum.saturating_add(ctx.grosses[base + tz]);
      }
      let mut mb = frame.mod_mask[w];
      while mb != 0 {
         let tz = mb.trailing_zeros() as usize;
         mb &= mb - 1;
         let li = base + tz;
         let row = &ctx.scaled_rows[li];
         let mod_p = eval_mod_row_profit(frame, row, session_ts, |leg_i| {
            Ok(book.legs[leg_i as usize])
         })
         .unwrap_or(row.modified_win_max_profit);
         sum = sum.saturating_add(row.stake.saturating_add(mod_p));
      }
      let mut sb = frame.stake_only_mask[w];
      while sb != 0 {
         let tz = sb.trailing_zeros() as usize;
         sb &= sb - 1;
         sum = sum.saturating_add(ctx.scaled_rows[base + tz].stake);
      }
   }
   sum
}

/// Returns `(conflicts, shared_pda_conflict)` matching `eval_leaf_cliques` exactly.
fn rows_strictly_conflict_info(
   book: &BookMirror,
   op_approved: &[bool],
   ga: usize,
   gb: usize,
   session_ts: u64,
) -> (bool, bool) {
   let ra = book.rows[ga];
   let rb = book.rows[gb];
   let a_neg = (ra.flags & BOOK_ROW_FLAG_IS_NEGATED) != 0;
   let b_neg = (rb.flags & BOOK_ROW_FLAG_IS_NEGATED) != 0;
   if a_neg && b_neg {
      return (false, false);
   }
   if a_neg || b_neg {
      let (neg_row, yes_row) = if a_neg { (ra, rb) } else { (rb, ra) };
      for ln_i in 0..(neg_row.num_legs as usize) {
         let ln = book.legs[neg_row.leg_start as usize + ln_i];
         if leg_is_rollbackable(&ln, session_ts)
            || !op_approved.get(ln.operator_idx as usize).copied().unwrap_or(false)
         {
            return (false, false);
         }
         let mut found = false;
         for ly_i in 0..(yes_row.num_legs as usize) {
            let ly = book.legs[yes_row.leg_start as usize + ly_i];
            if same_market_key(&ln, &ly)
               && ln.side == ly.side
               && !leg_is_rollbackable(&ly, session_ts)
            {
               found = true;
               break;
            }
         }
         if !found {
            return (false, false);
         }
      }
      return (true, false);
   }
   let mut conflicts = false;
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
            conflicts = true;
            if leg_shares_result_pda(&la, &lb) {
               return (true, true);
            }
         }
      }
   }
   (conflicts, false)
}

struct IslandMarketEntry {
   local_row: u16,
   leg_idx: u8,
   leg: BookLeg,
   global_leg_idx: u32,
   side_masks: Vec<[u64; ISLAND_MASK_WORDS]>,
   yes_side_masks: Vec<[u64; ISLAND_MASK_WORDS]>,
   neg_side_masks: Vec<[u64; ISLAND_MASK_WORDS]>,
   neg_single_masks: Vec<[u64; ISLAND_MASK_WORDS]>,
}

/// Precomputed per-row cell payout vectors (flat single allocation) for a `LeafEventGrid` or `LeafFightGrid`.
struct PrecomputedGridLeaf {
   n_cells: usize,
   /// Indexed by `local_row`: `Some((cancel_contrib, flat_offset))` if the row maps onto the grid.
   row_meta: Vec<Option<(u64, usize)>>,
   payouts_flat: Vec<u64>,
}

/// Precomputed per-island metadata for fast best-first tree building.
struct IslandCtx {
   n: usize,
   scaled_rows: Vec<BookRow>,
   grosses: Vec<u64>,
   cancel_costs: Vec<u64>,
   any_conflict_mask: [u64; ISLAND_MASK_WORDS],
   conflict_adj: Vec<[u64; ISLAND_MASK_WORDS]>,
   shared_pda_conflict_adj: Vec<[u64; ISLAND_MASK_WORDS]>,
   markets: Vec<IslandMarketEntry>,
   // Eligible specialized leaf event candidates: (local_row, leg_idx, op_idx, EventId, period, touch_mask, kind)
   // kind: 0 = EventGrid, 1 = EventStaircase, 2 = FightGrid
   event_leaves: Vec<(u16, u8, u8, EventId, u8, [u64; ISLAND_MASK_WORDS], u8)>,
   precomputed_grids: Vec<OnceCell<Option<PrecomputedGridLeaf>>>,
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
      let cancel_costs: Vec<u64> = scaled_rows
         .iter()
         .map(|r| {
            if r.num_legs > 1 {
               r.stake.saturating_add(r.modified_win_max_profit)
            } else {
               r.stake
            }
         })
         .collect();

      let mut markets: Vec<IslandMarketEntry> = Vec::new();
      let mut mkt_index: HashMap<PivotMarketKey, usize> = HashMap::new();
      let mut non_rb_yes_by_mkt: Vec<Vec<[u64; ISLAND_MASK_WORDS]>> = Vec::new();
      let mut event_leaves: Vec<(u16, u8, u8, EventId, u8, [u64; ISLAND_MASK_WORDS], u8)> =
         Vec::new();
      let mut seen_ev_leaf: HashMap<(u8, [u8; 11], u8, u8), usize> = HashMap::new();
      let mut by_event: HashMap<(u8, [u8; 11]), Vec<usize>> = HashMap::new();

      for (li, &gi) in global_rows.iter().enumerate() {
         let row = book.rows[gi as usize];
         let is_neg = (row.flags & BOOK_ROW_FLAG_IS_NEGATED) != 0;
         for l in 0..(row.num_legs as usize) {
            let leg = book.legs[row.leg_start as usize + l];
            if !op_approved.get(leg.operator_idx as usize).copied().unwrap_or(false) {
               continue;
            }
            let ev_wire = leg.event_id.as_wire_bytes();
            let ev_list = by_event.entry((leg.operator_idx, ev_wire)).or_default();
            if ev_list.last().copied() != Some(li) {
               ev_list.push(li);
            }

            if let Some(info) = split_market_info(leg.event_id.sport, leg.player, leg.mkt) {
               let mkey = (leg.operator_idx, ev_wire, leg.player, leg.mkt, leg.period);
               let pos = *mkt_index.entry(mkey).or_insert_with(|| {
                  let p = markets.len();
                  let global_leg_idx = row.leg_start + l as u32;
                  let ns = info.num_sides as usize;
                  markets.push(IslandMarketEntry {
                     local_row: li as u16,
                     leg_idx: l as u8,
                     leg,
                     global_leg_idx,
                     side_masks: vec![[0u64; ISLAND_MASK_WORDS]; ns],
                     yes_side_masks: vec![[0u64; ISLAND_MASK_WORDS]; ns],
                     neg_side_masks: vec![[0u64; ISLAND_MASK_WORDS]; ns],
                     neg_single_masks: vec![[0u64; ISLAND_MASK_WORDS]; ns],
                  });
                  non_rb_yes_by_mkt.push(vec![[0u64; ISLAND_MASK_WORDS]; ns]);
                  p
               });
               let s = leg.side as usize;
               let m = &mut markets[pos];
               if s < m.side_masks.len() {
                  mask_set(&mut m.side_masks[s], li);
                  if is_neg {
                     mask_set(&mut m.neg_side_masks[s], li);
                     if row.num_legs == 1 {
                        mask_set(&mut m.neg_single_masks[s], li);
                     }
                  } else {
                     mask_set(&mut m.yes_side_masks[s], li);
                     if !leg_is_rollbackable(&leg, session_ts) {
                        mask_set(&mut non_rb_yes_by_mkt[pos][s], li);
                     }
                  }
               }
            }

            // Track eligible specialized event-level leaves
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

      // Fast conflict adjacency:
      // 1. Same-market opposing non-rollbackable YES sides strictly conflict & share a PDA
      //    when the market is non-pushable, non-quarter-ball, and (multi-way or event-result).
      let mut conflict_adj = vec![[0u64; ISLAND_MASK_WORDS]; n];
      let mut shared_pda_conflict_adj = vec![[0u64; ISLAND_MASK_WORDS]; n];
      for (m_idx, side_masks) in non_rb_yes_by_mkt.iter().enumerate() {
         let leg = markets[m_idx].leg;
         let Some(info) = split_market_info(leg.event_id.sport, leg.player, leg.mkt) else {
            continue;
         };
         let uses_event = market_uses_event_result_parts(
            leg.event_id.sport,
            leg.period,
            leg.player,
            leg.mkt,
         );
         if info.has_push
            || info.quarter_half_win_side.is_some()
            || (info.num_sides == 2 && !uses_event)
         {
            continue;
         }
         let ns = side_masks.len();
         let mut union_mask = [0u64; ISLAND_MASK_WORDS];
         for sm in side_masks {
            for w in 0..ISLAND_MASK_WORDS {
               union_mask[w] |= sm[w];
            }
         }
         for s in 0..ns {
            let mut other = [0u64; ISLAND_MASK_WORDS];
            let mut any_other = false;
            for w in 0..ISLAND_MASK_WORDS {
               let o = union_mask[w] & !side_masks[s][w];
               other[w] = o;
               if o != 0 {
                  any_other = true;
               }
            }
            if !any_other {
               continue;
            }
            for w in 0..ISLAND_MASK_WORDS {
               let mut bits = side_masks[s][w];
               let base = w << 6;
               while bits != 0 {
                  let tz = bits.trailing_zeros() as usize;
                  bits &= bits - 1;
                  let li = base + tz;
                  for ww in 0..ISLAND_MASK_WORDS {
                     conflict_adj[li][ww] |= other[ww];
                     shared_pda_conflict_adj[li][ww] |= other[ww];
                  }
               }
            }
         }
      }
      // 2. Remaining conflicts can only occur between pairs sharing at least one `(op, event_id)`.
      for ev_rows in by_event.values() {
         let len = ev_rows.len();
         if len < 2 {
            continue;
         }
         for a in 0..len {
            let i = ev_rows[a];
            for b in (a + 1)..len {
               let j = ev_rows[b];
               if mask_get(&shared_pda_conflict_adj[i], j) {
                  continue;
               }
               let (conflicts, shared_pda) = rows_strictly_conflict_info(
                  book,
                  op_approved,
                  global_rows[i] as usize,
                  global_rows[j] as usize,
                  session_ts,
               );
               if conflicts {
                  mask_set(&mut conflict_adj[i], j);
                  mask_set(&mut conflict_adj[j], i);
                  if shared_pda {
                     mask_set(&mut shared_pda_conflict_adj[i], j);
                     mask_set(&mut shared_pda_conflict_adj[j], i);
                  }
               }
            }
         }
      }

      let mut any_conflict_mask = [0u64; ISLAND_MASK_WORDS];
      for i in 0..n {
         if conflict_adj[i].iter().any(|&w| w != 0) {
            mask_set(&mut any_conflict_mask, i);
         }
      }

      // Only keep event leaves touched by >= 2 rows
      event_leaves.retain(|e| e.5.iter().map(|w| w.count_ones()).sum::<u32>() >= 2);
      let precomputed_grids = (0..event_leaves.len()).map(|_| OnceCell::new()).collect();

      Self {
         n,
         scaled_rows,
         grosses,
         cancel_costs,
         any_conflict_mask,
         conflict_adj,
         shared_pda_conflict_adj,
         markets,
         event_leaves,
         precomputed_grids,
      }
   }

   fn get_or_build_grid(
      &self,
      book: &BookMirror,
      ei: usize,
      session_ts: u64,
   ) -> Option<&PrecomputedGridLeaf> {
      self.precomputed_grids[ei]
         .get_or_init(|| {
            let (_, _, op_idx, eid, period, ref touch_mask, kind) = self.event_leaves[ei];
            if kind != 0 && kind != 2 {
               return None;
            }
            let n_cells = if kind == 0 {
               FIXED_GRID_CELLS
            } else {
               fight_grid_cell_count(eid.sport)
            };
            if n_cells == 0 {
               return None;
            }
            let touch_count: usize = touch_mask.iter().map(|w| w.count_ones() as usize).sum();
            let mut row_meta: Vec<Option<(u64, usize)>> = vec![None; self.n];
            let mut payouts_flat: Vec<u64> = Vec::with_capacity(touch_count * n_cells);
            let mut scratch = [0u64; MAX_FIGHT_GRID_CELLS];

            for w in 0..ISLAND_MASK_WORDS {
               let base = w << 6;
               if base >= self.n {
                  break;
               }
               let mut bits = touch_mask[w];
               while bits != 0 {
                  let tz = bits.trailing_zeros() as usize;
                  bits &= bits - 1;
                  let li = base + tz;
                  let row = self.scaled_rows[li];
                  if (row.flags & BOOK_ROW_FLAG_IS_NEGATED) != 0 {
                     continue;
                  }
                  let n_legs = row.num_legs as usize;
                  let mut has_live_multi_risk = false;
                  let mut all_legs_share_target_pda = true;
                  let mut elig_legs: Vec<(u16, u8)> = Vec::new();
                  let mut single_is_rb = false;
                  for l in 0..n_legs {
                     let leg = book.legs[row.leg_start as usize + l];
                     if l == 0 {
                        single_is_rb = leg_is_rollbackable(&leg, session_ts);
                     }
                     if leg.operator_idx == op_idx && leg.event_id.eq(&eid) && leg.period == period
                     {
                        if n_legs > 1 && leg_is_rollbackable(&leg, session_ts) {
                           has_live_multi_risk = true;
                        }
                        let is_elig = if kind == 0 {
                           fixed_grid_market_eligible(
                              leg.event_id.sport,
                              leg.period,
                              leg.player,
                              leg.mkt,
                           )
                        } else {
                           fight_grid_market_eligible(
                              leg.event_id.sport,
                              leg.period,
                              leg.player,
                              leg.mkt,
                              leg.side,
                           )
                        };
                        if is_elig {
                           elig_legs.push((leg.mkt, leg.side));
                        }
                        if !market_uses_event_result_parts(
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
                  if elig_legs.is_empty() || has_live_multi_risk {
                     continue;
                  }
                  let cancel_contrib = if all_legs_share_target_pda {
                     row.stake
                  } else {
                     row.stake.saturating_add(row.modified_win_max_profit)
                  };
                  let gross = self.grosses[li];
                  scratch[..n_cells].fill(0);
                  let mut ok = true;
                  if kind == 0 {
                     if n_legs == 1 {
                        let (lm, ls) = elig_legs[0];
                        for c in 0..n_cells {
                           let (h, a) = fixed_grid_rep_score(c);
                           match evaluate_score_market(lm, ls, h, a) {
                              Ok(res) => {
                                 scratch[c] = single_payout_for_result_ceil(
                                    res,
                                    row.stake,
                                    row.reserved_profit,
                                    single_is_rb,
                                 );
                              }
                              Err(_) => {
                                 ok = false;
                                 break;
                              }
                           }
                        }
                     } else {
                        for c in 0..n_cells {
                           let (h, a) = fixed_grid_rep_score(c);
                           let mut alive = true;
                           for &(lm, ls) in &elig_legs {
                              match evaluate_score_market(lm, ls, h, a) {
                                 Ok(BetResult::Lost) => {
                                    alive = false;
                                    break;
                                 }
                                 Ok(_) => {}
                                 Err(_) => {
                                    ok = false;
                                    break;
                                 }
                              }
                           }
                           if !ok {
                              break;
                           }
                           if alive {
                              scratch[c] = gross;
                           }
                        }
                     }
                  } else if n_legs == 1 {
                     let (lm, ls) = elig_legs[0];
                     for c in 0..n_cells {
                        let outcome = fight_grid_rep_outcome(eid.sport, c);
                        match evaluate_fight_market(lm, ls, outcome) {
                           Ok(res) => {
                              scratch[c] = single_payout_for_result_ceil(
                                 res,
                                 row.stake,
                                 row.reserved_profit,
                                 single_is_rb,
                              );
                           }
                           Err(_) => {
                              ok = false;
                              break;
                           }
                        }
                     }
                  } else {
                     for c in 0..n_cells {
                        let outcome = fight_grid_rep_outcome(eid.sport, c);
                        let mut alive = true;
                        for &(lm, ls) in &elig_legs {
                           match evaluate_fight_market(lm, ls, outcome) {
                              Ok(BetResult::Lost) => {
                                 alive = false;
                                 break;
                              }
                              Ok(_) => {}
                              Err(_) => {
                                 ok = false;
                                 break;
                              }
                           }
                        }
                        if !ok {
                           break;
                        }
                        if alive {
                           scratch[c] = gross;
                        }
                     }
                  }
                  if ok {
                     let off = payouts_flat.len();
                     payouts_flat.extend_from_slice(&scratch[..n_cells]);
                     row_meta[li] = Some((cancel_contrib, off));
                  }
               }
            }
            Some(PrecomputedGridLeaf {
               n_cells,
               row_meta,
               payouts_flat,
            })
         })
         .as_ref()
   }
}

fn eval_precomputed_grid_fast(
   book: &BookMirror,
   ctx: &IslandCtx,
   grid: &PrecomputedGridLeaf,
   frame: &StackFrame,
   session_ts: u64,
) -> u64 {
   let n_cells = grid.n_cells;
   let mut cells = [0u64; MAX_FIGHT_GRID_CELLS];
   let cell_slice = &mut cells[..n_cells];
   let mut cancel_total = 0u64;
   let mut other_extra = 0u64;

   for w in 0..ISLAND_MASK_WORDS {
      let base = w << 6;
      if base >= ctx.n {
         break;
      }
      let mut fb = frame.full_mask[w];
      while fb != 0 {
         let tz = fb.trailing_zeros() as usize;
         fb &= fb - 1;
         let li = base + tz;
         if let Some((cc, off)) = grid.row_meta[li] {
            cancel_total = cancel_total.saturating_add(cc);
            let src = &grid.payouts_flat[off..(off + n_cells)];
            for c in 0..n_cells {
               cell_slice[c] = cell_slice[c].saturating_add(src[c]);
            }
         } else {
            other_extra = other_extra.saturating_add(ctx.grosses[li]);
         }
      }
      let mut mb = frame.mod_mask[w];
      while mb != 0 {
         let tz = mb.trailing_zeros() as usize;
         mb &= mb - 1;
         let li = base + tz;
         let row = &ctx.scaled_rows[li];
         let mod_p = eval_mod_row_profit(frame, row, session_ts, |leg_i| {
            Ok(book.legs[leg_i as usize])
         })
         .unwrap_or(row.modified_win_max_profit);
         other_extra = other_extra.saturating_add(row.stake.saturating_add(mod_p));
      }
      let mut sb = frame.stake_only_mask[w];
      while sb != 0 {
         let tz = sb.trailing_zeros() as usize;
         sb &= sb - 1;
         other_extra = other_extra.saturating_add(ctx.scaled_rows[base + tz].stake);
      }
   }

   let mut peak = cancel_total;
   for &v in cell_slice.iter() {
      if v > peak {
         peak = v;
      }
   }
   peak.saturating_add(other_extra)
}

/// Evaluate the tightest single-op leaf closing `frame` (`LeafSum`, `LeafCliques`, `LeafEventGrid`,
/// `LeafEventStaircase`, or `LeafFightGrid`) using exact on-chain evaluators.
fn eval_best_leaf(
   book: &BookMirror,
   _op_approved: &[bool],
   ctx: &IslandCtx,
   frame: &StackFrame,
   session_ts: u64,
) -> (u64, u64, FinderTreeOp) {
   let raw_sum = eval_frame_sum(book, ctx, frame, session_ts);
   let mut best_val = raw_sum;
   let mut best_op = FinderTreeOp::LeafSum;

   let full_count: u32 = frame.full_mask.iter().map(|w| w.count_ones()).sum();
   if full_count < 2 {
      return (best_val, raw_sum, best_op);
   }

   // 1. Zero-allocation bitmask greedy clique packing + O(M) bitmask shared-PDA check
   //    Fast-skip if fewer than 2 rows in `full_mask` have any conflict at all.
   let conflicting_in_frame: u32 = (0..ISLAND_MASK_WORDS)
      .map(|w| (frame.full_mask[w] & ctx.any_conflict_mask[w]).count_ones())
      .sum();
   if conflicting_in_frame >= 2 {
   let mut full_rows = [(0usize, 0u64); MAX_ISLAND_ROWS];
   let mut n_full = 0usize;
   let mut mod_rows = [0usize; MAX_ISLAND_ROWS];
   let mut n_mod = 0usize;
   let mut stake_only_sum = 0u64;
   for w in 0..ISLAND_MASK_WORDS {
      let base = w << 6;
      if base >= ctx.n {
         break;
      }
      let mut fb = frame.full_mask[w];
      while fb != 0 {
         let tz = fb.trailing_zeros() as usize;
         fb &= fb - 1;
         let li = base + tz;
         full_rows[n_full] = (li, ctx.grosses[li]);
         n_full += 1;
      }
      let mut mb = frame.mod_mask[w];
      while mb != 0 {
         let tz = mb.trailing_zeros() as usize;
         mb &= mb - 1;
         mod_rows[n_mod] = base + tz;
         n_mod += 1;
      }
      let mut sb = frame.stake_only_mask[w];
      while sb != 0 {
         let tz = sb.trailing_zeros() as usize;
         sb &= sb - 1;
         stake_only_sum = stake_only_sum.saturating_add(ctx.scaled_rows[base + tz].stake);
      }
   }
   let full_slice = &mut full_rows[..n_full];
   full_slice.sort_unstable_by(|a, b| b.1.cmp(&a.1));

   let mut group_masks = [[0u64; ISLAND_MASK_WORDS]; MAX_CLIQUE_GROUPS];
   let mut group_lens = [0u16; MAX_CLIQUE_GROUPS];
   let mut n_full_groups = 0usize;
   let mut clique_possible = true;
   let mut any_pair_group = false;

   for &(li, _) in full_slice.iter() {
      let adj = &ctx.conflict_adj[li];
      let mut placed = false;
      for g in 0..n_full_groups {
         let gm = &group_masks[g];
         let mut all_ok = true;
         for w in 0..ISLAND_MASK_WORDS {
            if (adj[w] & gm[w]) != gm[w] {
               all_ok = false;
               break;
            }
         }
         if all_ok {
            mask_set(&mut group_masks[g], li);
            group_lens[g] += 1;
            any_pair_group = true;
            placed = true;
            break;
         }
      }
      if !placed {
         if n_full_groups + n_mod >= MAX_CLIQUE_GROUPS {
            clique_possible = false;
            break;
         }
         mask_set(&mut group_masks[n_full_groups], li);
         group_lens[n_full_groups] = 1;
         n_full_groups += 1;
      }
   }

   if clique_possible && any_pair_group {
      let total_groups = n_full_groups + n_mod;
      if total_groups > 0 && total_groups <= MAX_CLIQUE_GROUPS {
         let mut total = stake_only_sum;
         for g in 0..n_full_groups {
            let gm = &group_masks[g];
            if group_lens[g] == 1 {
               for w in 0..ISLAND_MASK_WORDS {
                  if gm[w] != 0 {
                     let li = (w << 6) + gm[w].trailing_zeros() as usize;
                     total = total.saturating_add(ctx.grosses[li]);
                     break;
                  }
               }
            } else {
               let mut max_full = 0u64;
               let mut sum_cancel = 0u64;
               let mut max_profit_above_cancel = 0u64;
               let mut any_independent_cancel = false;
               for w in 0..ISLAND_MASK_WORDS {
                  let mut bits = gm[w];
                  let base = w << 6;
                  while bits != 0 {
                     let tz = bits.trailing_zeros() as usize;
                     bits &= bits - 1;
                     let a_idx = base + tz;
                     let full_a = ctx.grosses[a_idx];
                     if full_a > max_full {
                        max_full = full_a;
                     }
                     let cancel_a = ctx.cancel_costs[a_idx];
                     let profit_above = full_a.saturating_sub(cancel_a);
                     if profit_above > max_profit_above_cancel {
                        max_profit_above_cancel = profit_above;
                     }
                     sum_cancel = sum_cancel.saturating_add(cancel_a);
                     if !any_independent_cancel {
                        let spda = &ctx.shared_pda_conflict_adj[a_idx];
                        for ww in 0..ISLAND_MASK_WORDS {
                           let self_bit = if ww == w { 1u64 << tz } else { 0 };
                           if ((spda[ww] | self_bit) & gm[ww]) != gm[ww] {
                              any_independent_cancel = true;
                              break;
                           }
                        }
                     }
                  }
               }
               let group_cost = if any_independent_cancel {
                  sum_cancel.saturating_add(max_profit_above_cancel)
               } else {
                  max_full.max(sum_cancel)
               };
               total = total.saturating_add(group_cost);
            }
         }
         for &m in &mod_rows[..n_mod] {
            let row = &ctx.scaled_rows[m];
            let mod_p = eval_mod_row_profit(frame, row, session_ts, |leg_i| {
               Ok(book.legs[leg_i as usize])
            })
            .unwrap_or(row.modified_win_max_profit);
            total = total.saturating_add(row.stake.saturating_add(mod_p));
         }
         if total < best_val {
            for (mi, &m) in mod_rows[..n_mod].iter().enumerate() {
               mask_set(&mut group_masks[n_full_groups + mi], m);
            }
            best_val = total;
            best_op = FinderTreeOp::LeafCliques {
               num_groups: total_groups as u8,
               group_masks,
            };
         }
      }
   }
   }

   // 2. Specialized single-event leaves.
   let eval_ev_leaf = |ei: usize| -> Option<(u64, FinderTreeOp)> {
      let (local_row, leg_idx, op_idx, eid, period, _, kind) = ctx.event_leaves[ei];
      match kind {
         0 => ctx.get_or_build_grid(book, ei, session_ts).map(|g| {
            (
               eval_precomputed_grid_fast(book, ctx, g, frame, session_ts),
               FinderTreeOp::LeafEventGrid { local_row, leg_idx },
            )
         }),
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
         _ => ctx.get_or_build_grid(book, ei, session_ts).map(|g| {
            (
               eval_precomputed_grid_fast(book, ctx, g, frame, session_ts),
               FinderTreeOp::LeafFightGrid { local_row, leg_idx },
            )
         }),
      }
   };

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
      if let Some((v, op)) = eval_ev_leaf(ei) {
         if v < best_val {
            best_val = v;
            best_op = op;
         }
      }
   }
   if let Some((ei, _)) = best_wide_ev {
      if let Some((v, op)) = eval_ev_leaf(ei) {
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
   let mut stale_splits = 0usize;
   const MAX_STALE_SPLITS: usize = 96;

   while ops_used < ops_budget && stale_splits < MAX_STALE_SPLITS {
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

      // Score all active opposing markets using precomputed bitmasks (zero heap allocs),
      // keeping only the top 2 winners for exact `build_split_children`.
      let mut best_cands: [(usize, (u64, u64, usize)); 2] = [(0, (u64::MAX, u64::MAX, usize::MAX)); 2];
      let mut n_cands = 0usize;
      let mut best_singles: [(usize, u64); 2] = [(0, 0); 2];
      let mut n_singles = 0usize;
      let mut alive_mask = [0u64; ISLAND_MASK_WORDS];
      let mut alive_gross_sum = 0u64;
      for w in 0..ISLAND_MASK_WORDS {
         let mut bits = cur_frame.full_mask[w] | cur_frame.mod_mask[w];
         alive_mask[w] = bits;
         let base = w << 6;
         while bits != 0 {
            let tz = bits.trailing_zeros() as usize;
            alive_gross_sum = alive_gross_sum.saturating_add(ctx.grosses[base + tz]);
            bits &= bits - 1;
         }
      }

      let n_drops = (cur_frame.num_drops as usize).min(MAX_FRAME_DROPS);
      let mut dropped_legs = [ctx.markets[0].leg; MAX_FRAME_DROPS];
      for d in 0..n_drops {
         dropped_legs[d] = book.legs[cur_frame.drop_legs[d] as usize];
      }

      for (mi, m) in ctx.markets.iter().enumerate() {
         // Skip markets already dropped (cancelled/pushed) on an ancestor frame
         if n_drops > 0 {
            let mut already_dropped = false;
            for d in 0..n_drops {
               if same_market_key(&dropped_legs[d], &m.leg) {
                  already_dropped = true;
                  break;
               }
            }
            if already_dropped {
               continue;
            }
         }
         let ns = m.side_masks.len();
         let mut active_sides = 0usize;
         let mut has_yes_neg_opp = false;
         let mut tot_touch = 0u64;
         let mut side_yes_sums = [0u64; 16];
         let mut side_neg_single_sums = [0u64; 16];
         let mut total_yes_sum = 0u64;
         for s in 0..ns {
            let side_mask = &m.side_masks[s];
            let mut any = false;
            let mut any_yes = false;
            let mut any_neg = false;
            let mut yes_s = 0u64;
            let mut neg_single_s = 0u64;
            for w in 0..ISLAND_MASK_WORDS {
               let bits = alive_mask[w] & side_mask[w];
               if bits != 0 {
                  any = true;
                  let base = w << 6;
                  let mut yb = alive_mask[w] & m.yes_side_masks[s][w];
                  if yb != 0 {
                     any_yes = true;
                     while yb != 0 {
                        let tz = yb.trailing_zeros() as usize;
                        yes_s = yes_s.saturating_add(ctx.grosses[base + tz]);
                        yb &= yb - 1;
                     }
                  }
                  let mut nb = alive_mask[w] & m.neg_side_masks[s][w];
                  if nb != 0 {
                     any_neg = true;
                     let mut nsb = alive_mask[w] & m.neg_single_masks[s][w];
                     while nsb != 0 {
                        let tz = nsb.trailing_zeros() as usize;
                        neg_single_s = neg_single_s.saturating_add(ctx.grosses[base + tz]);
                        nsb &= nsb - 1;
                     }
                     if active_sides == 0 {
                        while nb != 0 {
                           let tz = nb.trailing_zeros() as usize;
                           tot_touch = tot_touch.saturating_add(ctx.grosses[base + tz]);
                           nb &= nb - 1;
                        }
                     }
                  }
               }
            }
            if s < 16 {
               side_yes_sums[s] = yes_s;
               side_neg_single_sums[s] = neg_single_s;
            }
            total_yes_sum = total_yes_sum.saturating_add(yes_s);
            if active_sides == 0 {
               tot_touch = tot_touch.saturating_add(yes_s);
            }
            if any_yes && any_neg {
               has_yes_neg_opp = true;
            }
            if any {
               active_sides += 1;
            }
         }
         if active_sides >= 2 || has_yes_neg_opp {
            let mut worst_s = 0u64;
            let mut sum_s = 0u64;
            for s in 0..ns {
               let dead = total_yes_sum
                  .saturating_sub(if s < 16 { side_yes_sums[s] } else { 0 })
                  .saturating_add(if s < 16 { side_neg_single_sums[s] } else { 0 });
               let s_val = alive_gross_sum.saturating_sub(dead);
               if s_val > worst_s {
                  worst_s = s_val;
               }
               sum_s = sum_s.saturating_add(s_val);
            }
            let avg_s = sum_s / (ns.max(1) as u64);
            let score = (worst_s, avg_s, ns);
            if n_cands == 0 {
               best_cands[0] = (mi, score);
               n_cands = 1;
            } else if score < best_cands[0].1 {
               best_cands[1] = best_cands[0];
               best_cands[0] = (mi, score);
               n_cands = 2;
            } else if n_cands == 1 || score < best_cands[1].1 {
               best_cands[1] = (mi, score);
               n_cands = 2;
            }
         } else if active_sides == 1 && n_cands == 0 {
            if n_singles == 0 {
               best_singles[0] = (mi, tot_touch);
               n_singles = 1;
            } else if tot_touch > best_singles[0].1 {
               best_singles[1] = best_singles[0];
               best_singles[0] = (mi, tot_touch);
               n_singles = 2;
            } else if n_singles == 1 || tot_touch > best_singles[1].1 {
               best_singles[1] = (mi, tot_touch);
               n_singles = 2;
            }
         }
      }

      let mut to_verify = [0usize; 2];
      let n_verify = if n_cands > 0 {
         for k in 0..n_cands {
            to_verify[k] = best_cands[k].0;
         }
         n_cands
      } else if n_singles > 0 {
         for k in 0..n_singles {
            to_verify[k] = best_singles[k].0;
         }
         n_singles
      } else {
         heap.push(top);
         break;
      };

      let mut best_split: Option<(u16, u8, [StackFrame; 12], usize, (u64, u64, usize))> = None;

      for &mi in &to_verify[..n_verify] {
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
            let s = eval_frame_sum(book, &ctx, &children[c], session_ts);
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
         stale_splits = 0;
      } else {
         stale_splits += 1;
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
