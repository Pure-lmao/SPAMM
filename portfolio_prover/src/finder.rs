//! Off-chain Mode 1 Smart Finder: connected-component island decomposition with cluster-aware
//! oversized splitting, randomized rollout + 1-flip hill-climbing lower-bound probing, binary
//! search over exact on-chain verification primitives, and CU-aware `step_verify_tree` chunking.

use std::collections::{BTreeMap, HashMap, HashSet};

use pinocchio::Address;
use spamm_aggregator::{
   instructions::portfolio::proof_session::{
      TREE_OP_LEAF_CLIQUES, TREE_OP_LEAF_EVENT_GRID, TREE_OP_LEAF_EVENT_STAIRCASE,
      TREE_OP_LEAF_FIGHT_GRID, TREE_OP_LEAF_SUM, TREE_OP_SPLIT_MARKET,
   },
   state::{
      BOOK_ROW_FLAG_IS_MULTI_EVENT, BookLeg, BookRow, EventId, MAX_CLIQUE_GROUPS, MAX_ISLAND_ROWS,
      MAX_STACK_DEPTH, StackFrame, build_split_children, eval_leaf_cliques, eval_leaf_event_grid,
      eval_leaf_event_staircase, eval_leaf_fight_grid, eval_leaf_sum, leg_is_rollbackable,
      legs_strictly_conflict, mask_get, mask_set,
      netting_grids::{
         fight_grid_market_eligible, fixed_grid_market_eligible, staircase_cuts_for_market,
      },
      same_market_key, split_market_info,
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
   /// Stop binary search once `hi - lo <= max(1, hi * rel_tolerance_bps / 10_000)`.
   /// `0` searches to exact integer optimality; `20` corresponds to `0.2%` (`hi / 500`).
   pub rel_tolerance_bps: u16,
   /// Number of randomized rollout + 1-flip local hill-climbing trials to estimate a tight cap.
   pub max_rollouts: usize,
   /// Proof session timestamp (`<= on-chain started_at`) used to check live rollback expiry.
   pub session_ts: u32,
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

   pub fn with_session_ts(mut self, session_ts: u32) -> Self {
      self.session_ts = session_ts;
      self
   }
}

#[derive(Clone, Debug)]
pub enum FinderTreeOp {
   SplitMarket {
      local_row: u8,
      leg_idx: u8,
   },
   LeafSum,
   LeafCliques {
      num_groups: u8,
      group_masks: [[u64; 4]; MAX_CLIQUE_GROUPS],
   },
   LeafEventGrid {
      local_row: u8,
      leg_idx: u8,
   },
   LeafEventStaircase {
      local_row: u8,
      leg_idx: u8,
   },
   LeafFightGrid {
      local_row: u8,
      leg_idx: u8,
   },
}

impl FinderTreeOp {
   pub fn encode(&self, out: &mut Vec<u8>) {
      match *self {
         Self::SplitMarket { local_row, leg_idx } => {
            out.push(TREE_OP_SPLIT_MARKET);
            out.push(local_row);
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
               for w in 0..4 {
                  out.extend_from_slice(&group_masks[g][w].to_le_bytes());
               }
            }
         }
         Self::LeafEventGrid { local_row, leg_idx } => {
            out.push(TREE_OP_LEAF_EVENT_GRID);
            out.push(local_row);
            out.push(leg_idx);
         }
         Self::LeafEventStaircase { local_row, leg_idx } => {
            out.push(TREE_OP_LEAF_EVENT_STAIRCASE);
            out.push(local_row);
            out.push(leg_idx);
         }
         Self::LeafFightGrid { local_row, leg_idx } => {
            out.push(TREE_OP_LEAF_FIGHT_GRID);
            out.push(local_row);
            out.push(leg_idx);
         }
      }
   }

   pub fn encoded_len(&self) -> usize {
      match *self {
         Self::SplitMarket { .. }
         | Self::LeafEventGrid { .. }
         | Self::LeafEventStaircase { .. }
         | Self::LeafFightGrid { .. } => 3,
         Self::LeafSum => 1,
         Self::LeafCliques { num_groups, .. } => 2 + (num_groups as usize) * 32,
      }
   }
}

#[derive(Clone, Debug)]
pub struct IslandProof {
   pub global_rows: Vec<u16>,
   pub cap_c: u64,
   pub ops: Vec<FinderTreeOp>,
}

impl IslandProof {
   /// Encode `start_island` ix payload.
   pub fn encode_start_island(&self) -> Vec<u8> {
      let mut out = Vec::with_capacity(10 + self.global_rows.len() * 2);
      out.extend_from_slice(&self.cap_c.to_le_bytes());
      out.extend_from_slice(&(self.global_rows.len() as u16).to_le_bytes());
      for &r in &self.global_rows {
         out.extend_from_slice(&r.to_le_bytes());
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
   /// `max_cu_per_tx` (e.g. `900_000`) and `max_bytes_per_tx` (e.g. `3_200` V1 or `680` legacy).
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
            FinderTreeOp::SplitMarket { .. } => 6_000 + (n_rows as u64) * avg_legs * 180,
            FinderTreeOp::LeafSum => 2_000 + (n_rows as u64) * 80,
            FinderTreeOp::LeafCliques { num_groups, .. } => {
               20_000 + (n_rows as u64) * (*num_groups as u64).max(1) * avg_legs * 200
            }
            FinderTreeOp::LeafEventGrid { .. } => 60_000 + (n_rows as u64) * avg_legs * 350,
            FinderTreeOp::LeafEventStaircase { .. } => 65_000 + (n_rows as u64) * avg_legs * 350,
            FinderTreeOp::LeafFightGrid { .. } => 70_000 + (n_rows as u64) * avg_legs * 400,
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

/// Partition live rows into `<= 256`-row islands (with cluster-aware oversized splitting) and find
/// an on-chain verifiable proof plan using rollout LB probing + binary search.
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

   // 2. Decompose wide or oversized connected components into compact subadditive islands.
   let mut raw_islands = Vec::new();
   for (_, rows) in groups {
      raw_islands.extend(decompose_and_solve_component(book, &op_approved, rows, config));
   }

   // 3. Coalesce trivial `LeafSum`-only islands (e.g. unapproved ops or one-sided longtails)
   //    into `<= MAX_ISLAND_ROWS` batches to avoid paying 2 txs per unnetted row.
   let mut islands = Vec::with_capacity(raw_islands.len());
   let mut leaf_sum_rows: Vec<u16> = Vec::new();
   let mut leaf_sum_cap: u64 = 0;

   for proof in raw_islands {
      let is_trivial_leaf_sum =
         proof.ops.len() == 1 && matches!(proof.ops[0], FinderTreeOp::LeafSum);
      if is_trivial_leaf_sum {
         if !leaf_sum_rows.is_empty()
            && leaf_sum_rows.len() + proof.global_rows.len() > MAX_ISLAND_ROWS
         {
            islands.push(IslandProof {
               global_rows: std::mem::take(&mut leaf_sum_rows),
               cap_c: leaf_sum_cap,
               ops: vec![FinderTreeOp::LeafSum],
            });
            leaf_sum_cap = 0;
         }
         leaf_sum_rows.extend_from_slice(&proof.global_rows);
         leaf_sum_cap += proof.cap_c;
      } else {
         islands.push(proof);
      }
   }
   if !leaf_sum_rows.is_empty() {
      islands.push(IslandProof {
         global_rows: leaf_sum_rows,
         cap_c: leaf_sum_cap,
         ops: vec![FinderTreeOp::LeafSum],
      });
   }

   let total_c: u64 = islands.iter().map(|isl| isl.cap_c).sum();
   PortfolioProofPlan { total_c, islands }
}

type ApprovedEventKey = (u8, [u8; 11]);

/// Extract sorted, deduplicated approved event keys touched by global row `gi`.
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

fn union_events(a: &[ApprovedEventKey], b: &[ApprovedEventKey]) -> Vec<ApprovedEventKey> {
   let mut out = a.to_vec();
   for k in b {
      if !out.contains(k) {
         out.push(*k);
      }
   }
   out.sort_unstable();
   out
}

fn shared_event_count(a: &[ApprovedEventKey], b: &[ApprovedEventKey]) -> usize {
   a.iter().filter(|k| b.contains(k)).count()
}

fn is_event_subset(sub: &[ApprovedEventKey], sup: &[ApprovedEventKey]) -> bool {
   sub.iter().all(|k| sup.contains(k))
}

struct IslandCluster {
   core_events: Vec<ApprovedEventKey>,
   all_events: Vec<ApprovedEventKey>,
   proof: IslandProof,
}

impl IslandCluster {
   fn new(
      core_events: Vec<ApprovedEventKey>,
      all_events: Vec<ApprovedEventKey>,
      proof: IslandProof,
   ) -> Self {
      Self {
         core_events,
         all_events,
         proof,
      }
   }
}

/// Decompose a connected component into compact, high-leverage subadditive islands.
///
/// Small components (`<= max_events` distinct events and `<= MAX_ISLAND_ROWS` rows) solve directly
/// as a single island. Wide components (e.g. multi-league books bridged by cross-league parlays or
/// longshots) are factored into dense event-set clusters, greedily merged only where merging
/// strictly reduces the verified cap, and bridge rows are absorbed wherever marginal cost beats
/// standalone collateral.
fn decompose_and_solve_component(
   book: &BookMirror,
   op_approved: &[bool],
   rows: Vec<u16>,
   config: &FinderConfig,
) -> Vec<IslandProof> {
   let max_events = if config.max_ops_per_island >= 512 { 5 } else { 4 };

   let mut comp_events: HashSet<ApprovedEventKey> = HashSet::new();
   let mut row_events: HashMap<u16, Vec<ApprovedEventKey>> = HashMap::with_capacity(rows.len());
   for &gi in &rows {
      let evs = row_approved_events(book, op_approved, gi);
      for &e in &evs {
         comp_events.insert(e);
      }
      row_events.insert(gi, evs);
   }

   // Fast path: compact component fits comfortably inside a single DFS tree.
   if rows.len() <= MAX_ISLAND_ROWS && comp_events.len() <= max_events {
      return vec![solve_island(book, op_approved, rows, config)];
   }

   // Phase A: Bucket rows by exact approved event-set.
   let mut buckets: BTreeMap<Vec<ApprovedEventKey>, Vec<u16>> = BTreeMap::new();
   let mut bridge_rows: Vec<u16> = Vec::new();
   for &gi in &rows {
      let evs = &row_events[&gi];
      if evs.is_empty() || evs.len() > max_events {
         bridge_rows.push(gi);
      } else {
         buckets.entry(evs.clone()).or_default().push(gi);
      }
   }

   // Multi-event singletons have zero internal netting on their own; route them through
   // bridge absorption so they can attach to the highest-leverage core island.
   let mut clusters: Vec<IslandCluster> = Vec::new();
   for (evs, mut b_rows) in buckets {
      if evs.len() >= 2 && b_rows.len() == 1 {
         bridge_rows.push(b_rows[0]);
         continue;
      }
      if b_rows.len() > MAX_ISLAND_ROWS {
         b_rows.sort_by(|&a, &b| {
            row_gross_payout(&book.rows[b as usize]).cmp(&row_gross_payout(&book.rows[a as usize]))
         });
         for chunk in b_rows.chunks(MAX_ISLAND_ROWS) {
            let proof = solve_island(book, op_approved, chunk.to_vec(), config);
            clusters.push(IslandCluster::new(evs.clone(), evs.clone(), proof));
         }
      } else {
         let proof = solve_island(book, op_approved, b_rows, config);
         clusters.push(IslandCluster::new(evs.clone(), evs.clone(), proof));
      }
   }

   // Phase B: Merge core clusters sharing events while `|E_a U E_b| <= max_events` and strictly saving.
   greedy_merge_clusters(book, op_approved, &mut clusters, max_events, config, 128);

   // Phase C: Absorb bridge rows (largest total payout first) into whichever core island minimizes
   // marginal cap increase (`marginal < row.stake + row.reserved_profit`).
   bridge_rows.sort_by(|&a, &b| {
      row_gross_payout(&book.rows[b as usize]).cmp(&row_gross_payout(&book.rows[a as usize]))
   });

   let mut unabsorbed: Vec<u16> = Vec::new();
   for gi in bridge_rows {
      let row_payout = row_gross_payout(&book.rows[gi as usize]);
      let evs = &row_events[&gi];
      if evs.is_empty() {
         unabsorbed.push(gi);
         continue;
      }

      // Rank candidate clusters by shared core events (descending), then total shared events.
      let mut cand_indices: Vec<(usize, usize, usize)> = clusters
         .iter()
         .enumerate()
         .filter(|(_, c)| c.proof.global_rows.len() < MAX_ISLAND_ROWS)
         .filter_map(|(idx, c)| {
            let core_shared = shared_event_count(evs, &c.core_events);
            let all_shared = shared_event_count(evs, &c.all_events);
            if all_shared > 0 {
               Some((idx, core_shared, all_shared))
            } else {
               None
            }
         })
         .collect();
      cand_indices.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| b.2.cmp(&a.2)));
      cand_indices.truncate(4);

      let mut best_absorption: Option<(usize, IslandProof, u64)> = None;
      for (idx, _, _) in cand_indices {
         let old_cap = clusters[idx].proof.cap_c;
         let mut trial_rows = clusters[idx].proof.global_rows.clone();
         trial_rows.push(gi);

         let max_allowed = old_cap.saturating_add(row_payout).saturating_sub(1);
         let Some(trial_proof) = try_solve_island_at_most(
            book,
            op_approved,
            trial_rows,
            config,
            old_cap,
            max_allowed,
         ) else {
            continue;
         };
         let marginal = trial_proof.cap_c.saturating_sub(old_cap);
         if best_absorption.as_ref().map(|b| marginal < b.2).unwrap_or(true) {
            best_absorption = Some((idx, trial_proof, marginal));
            if marginal == 0 {
               break;
            }
         }
      }

      if let Some((idx, new_proof, _)) = best_absorption {
         clusters[idx].all_events = union_events(&clusters[idx].all_events, evs);
         clusters[idx].proof = new_proof;
      } else {
         unabsorbed.push(gi);
      }
   }

   // Phase D: Group remaining unabsorbed bridge rows by conflicting shared approved markets so
   // opposing cross-league parlays still net against each other.
   if !unabsorbed.is_empty() {
      let mut residual_clusters = group_conflicting_residual_rows(
         book,
         op_approved,
         &unabsorbed,
         &row_events,
         config,
      );
      clusters.append(&mut residual_clusters);
   }

   // Phase E: Final bounded merge pass across small clusters whose combined core events fit.
   greedy_merge_clusters(book, op_approved, &mut clusters, max_events, config, 64);

   clusters.into_iter().map(|c| c.proof).collect()
}

fn greedy_merge_clusters(
   book: &BookMirror,
   op_approved: &[bool],
   clusters: &mut Vec<IslandCluster>,
   max_events: usize,
   config: &FinderConfig,
   mut probe_budget: usize,
) {
   loop {
      if probe_budget == 0 || clusters.len() < 2 {
         break;
      }

      // Collect candidate pairs sharing >= 1 core event within the event & row limits.
      let mut pairs: Vec<(usize, usize, bool, u64)> = Vec::new();
      for i in 0..clusters.len() {
         for j in (i + 1)..clusters.len() {
            if clusters[i].proof.global_rows.len() + clusters[j].proof.global_rows.len()
               > MAX_ISLAND_ROWS
            {
               continue;
            }
            if shared_event_count(&clusters[i].core_events, &clusters[j].core_events) == 0 {
               continue;
            }
            let merged_core = union_events(&clusters[i].core_events, &clusters[j].core_events);
            if merged_core.len() > max_events {
               continue;
            }
            let is_subset = is_event_subset(&clusters[i].core_events, &clusters[j].core_events)
               || is_event_subset(&clusters[j].core_events, &clusters[i].core_events);
            let potential = clusters[i].proof.cap_c.min(clusters[j].proof.cap_c);
            pairs.push((i, j, is_subset, potential));
         }
      }

      if pairs.is_empty() {
         break;
      }

      // Prioritize subset merges (zero added tree depth) and highest potential savings.
      pairs.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| b.3.cmp(&a.3)));

      let mut best_merge: Option<(usize, usize, IslandProof, u64)> = None;
      for (i, j, _, _) in pairs.into_iter().take(24) {
         if probe_budget == 0 {
            break;
         }
         probe_budget -= 1;

         let sum_cap = clusters[i].proof.cap_c.saturating_add(clusters[j].proof.cap_c);
         if sum_cap == 0 {
            continue;
         }
         let mut merged_rows = Vec::with_capacity(
            clusters[i].proof.global_rows.len() + clusters[j].proof.global_rows.len(),
         );
         merged_rows.extend_from_slice(&clusters[i].proof.global_rows);
         merged_rows.extend_from_slice(&clusters[j].proof.global_rows);

         let max_allowed = sum_cap.saturating_sub(1);
         let min_possible = clusters[i].proof.cap_c.max(clusters[j].proof.cap_c);
         let Some(proof) = try_solve_island_at_most(
            book,
            op_approved,
            merged_rows,
            config,
            min_possible,
            max_allowed,
         ) else {
            continue;
         };
         let savings = sum_cap.saturating_sub(proof.cap_c);
         if best_merge.as_ref().map(|b| savings > b.3).unwrap_or(true) {
            best_merge = Some((i, j, proof, savings));
         }
      }

      let Some((i, j, merged_proof, _)) = best_merge else {
         break;
      };
      let merged_core = union_events(&clusters[i].core_events, &clusters[j].core_events);
      let merged_all = union_events(&clusters[i].all_events, &clusters[j].all_events);
      clusters[i] = IslandCluster::new(merged_core, merged_all, merged_proof);
      clusters.swap_remove(j);
   }
}

/// Group unabsorbed bridge rows into small islands whenever two rows strictly conflict on an
/// approved market (or share a splittable approved market on opposing sides).
fn group_conflicting_residual_rows(
   book: &BookMirror,
   op_approved: &[bool],
   residual: &[u16],
   row_events: &HashMap<u16, Vec<ApprovedEventKey>>,
   config: &FinderConfig,
) -> Vec<IslandCluster> {
   let mut used = vec![false; residual.len()];
   let mut out = Vec::new();

   for i in 0..residual.len() {
      if used[i] {
         continue;
      }
      used[i] = true;
      let mut group = vec![residual[i]];
      let mut group_events = row_events[&residual[i]].clone();

      for j in (i + 1)..residual.len() {
         if used[j] || group.len() >= 16 {
            continue;
         }
         let gi_j = residual[j];
         let opposes_group = group
            .iter()
            .any(|&gi_g| rows_oppose_on_splittable_market(book, op_approved, gi_g as usize, gi_j as usize));
         if opposes_group {
            used[j] = true;
            group.push(gi_j);
            group_events = union_events(&group_events, &row_events[&gi_j]);
         }
      }

      let proof = solve_island(book, op_approved, group, config);
      out.push(IslandCluster::new(group_events.clone(), group_events, proof));
   }

   out
}

fn rows_oppose_on_splittable_market(
   book: &BookMirror,
   op_approved: &[bool],
   ga: usize,
   gb: usize,
) -> bool {
   let ra = book.rows[ga];
   let rb = book.rows[gb];
   for la_i in 0..(ra.num_legs as usize) {
      let la = book.legs[ra.leg_start as usize + la_i];
      if !op_approved.get(la.operator_idx as usize).copied().unwrap_or(false) {
         continue;
      }
      if split_market_info(la.event_id.sport, la.player, la.mkt).is_none() {
         continue;
      }
      for lb_i in 0..(rb.num_legs as usize) {
         let lb = book.legs[rb.leg_start as usize + lb_i];
         if same_market_key(&la, &lb) && la.side != lb.side {
            return true;
         }
      }
   }
   false
}

fn eval_frame_sum(
   book: &BookMirror,
   global_rows: &[u16],
   frame: &StackFrame,
   session_ts: u32,
) -> u64 {
   eval_leaf_sum(
      frame,
      global_rows.len(),
      session_ts,
      |li| Ok(book.rows[global_rows[li] as usize]),
      |leg_i| Ok(book.legs[leg_i as usize]),
   )
   .unwrap_or(u64::MAX)
}

/// Try to close `frame` with `LeafEventGrid` if `>= 1` eligible row touches one approved event/period.
fn try_leaf_event_grid(
   book: &BookMirror,
   op_approved: &[bool],
   global_rows: &[u16],
   frame: &StackFrame,
   cap_c: u64,
   session_ts: u32,
) -> Option<FinderTreeOp> {
   let mut candidates: Vec<(u8, u8, u8, EventId, u8)> = Vec::new();
   let mut seen: HashSet<(u8, [u8; 11], u8)> = HashSet::new();
   for (li, &gi) in global_rows.iter().enumerate() {
      if !mask_get(&frame.full_mask, li) {
         continue;
      }
      let row = book.rows[gi as usize];
      for l in 0..(row.num_legs as usize) {
         let leg = book.legs[row.leg_start as usize + l];
         if !op_approved.get(leg.operator_idx as usize).copied().unwrap_or(false) {
            continue;
         }
         if !fixed_grid_market_eligible(leg.event_id.sport, leg.period, leg.player, leg.mkt) {
            continue;
         }
         let key = (leg.operator_idx, leg.event_id.as_wire_bytes(), leg.period);
         if seen.insert(key) {
            candidates.push((li as u8, l as u8, leg.operator_idx, leg.event_id, leg.period));
         }
      }
   }

   for (local_row, leg_idx, op_idx, eid, period) in candidates {
      let Ok(val) = eval_leaf_event_grid(
         frame,
         global_rows.len(),
         op_idx,
         &eid,
         period,
         session_ts,
         |li| Ok(book.rows[global_rows[li] as usize]),
         |leg_i| Ok(book.legs[leg_i as usize]),
      ) else {
         continue;
      };
      if val <= cap_c {
         return Some(FinderTreeOp::LeafEventGrid { local_row, leg_idx });
      }
   }
   None
}

/// Try to close `frame` with `LeafEventStaircase` (2D Margin x Total staircase for NBA/NFL/cross-line).
fn try_leaf_event_staircase(
   book: &BookMirror,
   op_approved: &[bool],
   global_rows: &[u16],
   frame: &StackFrame,
   cap_c: u64,
   session_ts: u32,
) -> Option<FinderTreeOp> {
   let mut candidates: Vec<(u8, u8, u8, EventId, u8)> = Vec::new();
   let mut seen: HashSet<(u8, [u8; 11], u8)> = HashSet::new();
   for (li, &gi) in global_rows.iter().enumerate() {
      if !mask_get(&frame.full_mask, li) {
         continue;
      }
      let row = book.rows[gi as usize];
      for l in 0..(row.num_legs as usize) {
         let leg = book.legs[row.leg_start as usize + l];
         if !op_approved.get(leg.operator_idx as usize).copied().unwrap_or(false) {
            continue;
         }
         if staircase_cuts_for_market(leg.event_id.sport, leg.period, leg.player, leg.mkt).is_none()
         {
            continue;
         }
         let key = (leg.operator_idx, leg.event_id.as_wire_bytes(), leg.period);
         if seen.insert(key) {
            candidates.push((li as u8, l as u8, leg.operator_idx, leg.event_id, leg.period));
         }
      }
   }

   for (local_row, leg_idx, op_idx, eid, period) in candidates {
      let Ok(val) = eval_leaf_event_staircase(
         frame,
         global_rows.len(),
         op_idx,
         &eid,
         period,
         session_ts,
         |li| Ok(book.rows[global_rows[li] as usize]),
         |leg_i| Ok(book.legs[leg_i as usize]),
      ) else {
         continue;
      };
      if val <= cap_c {
         return Some(FinderTreeOp::LeafEventStaircase { local_row, leg_idx });
      }
   }
   None
}

/// Try to close `frame` with `LeafFightGrid` for Combat (MMA / Boxing) events.
fn try_leaf_fight_grid(
   book: &BookMirror,
   op_approved: &[bool],
   global_rows: &[u16],
   frame: &StackFrame,
   cap_c: u64,
   session_ts: u32,
) -> Option<FinderTreeOp> {
   let mut candidates: Vec<(u8, u8, u8, EventId, u8)> = Vec::new();
   let mut seen: HashSet<(u8, [u8; 11], u8)> = HashSet::new();
   for (li, &gi) in global_rows.iter().enumerate() {
      if !mask_get(&frame.full_mask, li) {
         continue;
      }
      let row = book.rows[gi as usize];
      for l in 0..(row.num_legs as usize) {
         let leg = book.legs[row.leg_start as usize + l];
         if !op_approved.get(leg.operator_idx as usize).copied().unwrap_or(false) {
            continue;
         }
         if !fight_grid_market_eligible(
            leg.event_id.sport,
            leg.period,
            leg.player,
            leg.mkt,
            leg.side,
         ) {
            continue;
         }
         let key = (leg.operator_idx, leg.event_id.as_wire_bytes(), leg.period);
         if seen.insert(key) {
            candidates.push((li as u8, l as u8, leg.operator_idx, leg.event_id, leg.period));
         }
      }
   }

   for (local_row, leg_idx, op_idx, eid, period) in candidates {
      let Ok(val) = eval_leaf_fight_grid(
         frame,
         global_rows.len(),
         op_idx,
         &eid,
         period,
         session_ts,
         |li| Ok(book.rows[global_rows[li] as usize]),
         |leg_i| Ok(book.legs[leg_i as usize]),
      ) else {
         continue;
      };
      if val <= cap_c {
         return Some(FinderTreeOp::LeafFightGrid { local_row, leg_idx });
      }
   }
   None
}

/// Try greedy clique packing into `<= MAX_CLIQUE_GROUPS` groups.
fn try_leaf_cliques(
   book: &BookMirror,
   op_approved: &[bool],
   global_rows: &[u16],
   frame: &StackFrame,
   cap_c: u64,
   session_ts: u32,
) -> Option<FinderTreeOp> {
   let mut full_rows: Vec<(usize, u64)> = Vec::new();
   let mut mod_rows: Vec<usize> = Vec::new();
   for (li, &gi) in global_rows.iter().enumerate() {
      if mask_get(&frame.full_mask, li) {
         full_rows.push((li, row_gross_payout(&book.rows[gi as usize])));
      } else if mask_get(&frame.mod_mask, li) {
         mod_rows.push(li);
      }
   }
   if full_rows.len() < 2 {
      return None;
   }
   full_rows.sort_by(|a, b| b.1.cmp(&a.1));

   let mut groups: Vec<Vec<usize>> = Vec::new();
   for (li, _) in full_rows {
      let mut placed = false;
      for g in &mut groups {
         let conflicts_all = g.iter().all(|&other| {
            rows_strictly_conflict(
               book,
               op_approved,
               global_rows[li] as usize,
               global_rows[other] as usize,
               session_ts,
            )
         });
         if conflicts_all {
            g.push(li);
            placed = true;
            break;
         }
      }
      if !placed {
         groups.push(vec![li]);
      }
   }
   for m in mod_rows {
      groups.push(vec![m]);
   }
   if groups.is_empty() || groups.len() > MAX_CLIQUE_GROUPS {
      return None;
   }
   if !groups.iter().any(|g| g.len() >= 2) {
      return None;
   }

   let mut group_masks = [[0u64; 4]; MAX_CLIQUE_GROUPS];
   for (gi, members) in groups.iter().enumerate() {
      for &li in members {
         mask_set(&mut group_masks[gi], li);
      }
   }
   let total = eval_leaf_cliques(
      frame,
      global_rows.len(),
      groups.len(),
      &group_masks,
      session_ts,
      |li| Ok(book.rows[global_rows[li] as usize]),
      |leg_i| Ok(book.legs[leg_i as usize]),
      |op_idx| Ok(op_approved.get(op_idx as usize).copied().unwrap_or(false)),
   )
   .ok()?;
   if total <= cap_c {
      Some(FinderTreeOp::LeafCliques {
         num_groups: groups.len() as u8,
         group_masks,
      })
   } else {
      None
   }
}

fn rows_strictly_conflict(
   book: &BookMirror,
   op_approved: &[bool],
   ga: usize,
   gb: usize,
   session_ts: u32,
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

/// Fast randomized outcome rollouts + 1-flip local hill-climbing to estimate a tight worst-case
/// total payout `lb_guess` (used to warm-start binary search cleanly).
fn estimate_rollout_cap(
   book: &BookMirror,
   op_approved: &[bool],
   global_rows: &[u16],
   max_rollouts: usize,
   session_ts: u32,
) -> u64 {
   if max_rollouts == 0 || global_rows.len() <= 1 {
      return 0;
   }

   // Collect unique approved splittable markets and per-row leg-to-market bindings.
   let mut markets: Vec<(BookLeg, u8, bool)> = Vec::new();
   let mut row_bindings: Vec<Vec<(usize, u8, bool)>> = vec![Vec::new(); global_rows.len()];

   for (li, &gi) in global_rows.iter().enumerate() {
      let row = book.rows[gi as usize];
      let start = row.leg_start as usize;
      for l in 0..(row.num_legs as usize) {
         let leg = book.legs[start + l];
         if !op_approved.get(leg.operator_idx as usize).copied().unwrap_or(false) {
            continue;
         }
         let Some(info) = split_market_info(leg.event_id.sport, leg.player, leg.mkt) else {
            continue;
         };
         let m_idx = if let Some(pos) = markets.iter().position(|(m, _, _)| same_market_key(m, &leg)) {
            pos
         } else {
            let pos = markets.len();
            markets.push((leg, info.num_sides, info.has_push));
            pos
         };
         row_bindings[li].push((m_idx, leg.side, leg_is_rollbackable(&leg, session_ts)));
      }
   }

   if markets.is_empty() {
      return 0;
   }

   // Outcome encoding per market: `0..num_sides` = winning side, `num_sides` = Cancel/Push.
   let eval_assignment = |assign: &[u8]| -> u64 {
      let mut total = 0u64;
      for (li, &gi) in global_rows.iter().enumerate() {
         let row = book.rows[gi as usize];
         let mut dead = false;
         let mut stake_only = false;
         let mut dropped = false;
         let is_multi = (row.flags & BOOK_ROW_FLAG_IS_MULTI_EVENT) != 0;
         for &(m_idx, side, is_rb) in &row_bindings[li] {
            let out = assign[m_idx];
            let num_sides = markets[m_idx].1;
            if out == num_sides {
               if row.num_legs == 1 || (!is_multi && row.modified_win_max_profit == 0) {
                  stake_only = true;
               } else {
                  dropped = true;
               }
            } else if out != side {
               if !is_rb {
                  dead = true;
                  break;
               } else if row.num_legs == 1 || row.modified_win_max_profit == 0 {
                  stake_only = true;
               } else {
                  dropped = true;
               }
            }
         }
         if !dead {
            total += if stake_only {
               row.stake
            } else if dropped {
               row.stake.saturating_add(row.modified_win_max_profit)
            } else {
               row_gross_payout(&row)
            };
         }
      }
      total
   };

   let mut rng: u64 = 0x9e37_79b9_7f4a_7c15 ^ (global_rows.len() as u64);
   let next_u64 = |state: &mut u64| -> u64 {
      let mut x = *state;
      x ^= x << 13;
      x ^= x >> 7;
      x ^= x << 17;
      *state = x;
      x
   };

   let mut best = 0u64;
   let mut assign = vec![0u8; markets.len()];
   let trials = max_rollouts.min(256);

   for trial in 0..trials {
      for (m_idx, &(_, num_sides, pushable)) in markets.iter().enumerate() {
         let choices = num_sides + u8::from(pushable || (trial % 8 == 7));
         assign[m_idx] = (next_u64(&mut rng) % (choices as u64)) as u8;
      }
      let mut cur_val = eval_assignment(&assign);

      // 1-flip local hill-climbing (bounded to keep runtime sub-millisecond).
      if markets.len() <= 32 {
         for _pass in 0..2 {
            let mut improved = false;
            for m_idx in 0..markets.len() {
               let num_sides = markets[m_idx].1;
               let choices = num_sides + 1;
               let orig = assign[m_idx];
               let mut best_choice = orig;
               for cand in 0..choices {
                  if cand == orig {
                     continue;
                  }
                  assign[m_idx] = cand;
                  let v = eval_assignment(&assign);
                  if v > cur_val {
                     cur_val = v;
                     best_choice = cand;
                     improved = true;
                  }
               }
               assign[m_idx] = best_choice;
            }
            if !improved {
               break;
            }
         }
      }

      if cur_val > best {
         best = cur_val;
      }
   }

   best
}

fn build_proof_tree(
   book: &BookMirror,
   op_approved: &[bool],
   global_rows: &[u16],
   frame: &StackFrame,
   cap_c: u64,
   session_ts: u32,
   depth: usize,
   ops: &mut Vec<FinderTreeOp>,
   ops_budget: usize,
) -> bool {
   if ops.len() >= ops_budget {
      return false;
   }
   if eval_frame_sum(book, global_rows, frame, session_ts) <= cap_c {
      ops.push(FinderTreeOp::LeafSum);
      return true;
   }
   if let Some(op) = try_leaf_cliques(book, op_approved, global_rows, frame, cap_c, session_ts) {
      ops.push(op);
      return true;
   }
   if let Some(op) = try_leaf_event_grid(book, op_approved, global_rows, frame, cap_c, session_ts) {
      ops.push(op);
      return true;
   }
   if let Some(op) =
      try_leaf_event_staircase(book, op_approved, global_rows, frame, cap_c, session_ts)
   {
      ops.push(op);
      return true;
   }
   if let Some(op) = try_leaf_fight_grid(book, op_approved, global_rows, frame, cap_c, session_ts) {
      ops.push(op);
      return true;
   }
   if depth + 1 >= MAX_STACK_DEPTH {
      return false;
   }

   let mut seen_markets: Vec<BookLeg> = Vec::new();
   let mut candidates: Vec<(u8, u8, BookLeg, u128)> = Vec::new();
   for (li, &gi) in global_rows.iter().enumerate() {
      if !mask_get(&frame.full_mask, li) && !mask_get(&frame.mod_mask, li) {
         continue;
      }
      let row = book.rows[gi as usize];
      let row_weight = if mask_get(&frame.full_mask, li) {
         row_gross_payout(&row) as u128
      } else {
         row.stake.saturating_add(row.modified_win_max_profit) as u128
      };
      for l in 0..(row.num_legs as usize) {
         let leg = book.legs[row.leg_start as usize + l];
         if !op_approved.get(leg.operator_idx as usize).copied().unwrap_or(false) {
            continue;
         }
         if split_market_info(leg.event_id.sport, leg.player, leg.mkt).is_none() {
            continue;
         }
         if let Some(pos) = seen_markets.iter().position(|m| same_market_key(m, &leg)) {
            candidates[pos].3 += row_weight;
         } else {
            seen_markets.push(leg);
            candidates.push((li as u8, l as u8, leg, row_weight));
         }
      }
   }

   if candidates.is_empty() {
      return false;
   }

   if candidates.len() > 20 {
      candidates.sort_by(|a, b| b.3.cmp(&a.3));
      candidates.truncate(20);
   }

   let cur_sum = eval_frame_sum(book, global_rows, frame, session_ts);
   let mut best: Option<(u8, u8, [StackFrame; 12], usize, (u64, u64, usize))> = None;

   for (local_row, leg_idx, target_leg, _) in candidates {
      let Some(info) = split_market_info(
         target_leg.event_id.sport,
         target_leg.player,
         target_leg.mkt,
      ) else {
         continue;
      };
      let target_global_leg_idx =
         book.rows[global_rows[local_row as usize] as usize].leg_start + leg_idx as u32;
      let mut children = [StackFrame::default(); 12];
      let Ok(num_children) = build_split_children(
         frame,
         global_rows.len(),
         &target_leg,
         target_global_leg_idx,
         info,
         session_ts,
         |li| Ok(book.rows[global_rows[li] as usize]),
         |leg_i| Ok(book.legs[leg_i as usize]),
         &mut children,
      ) else {
         continue;
      };
      if depth + num_children > MAX_STACK_DEPTH {
         continue;
      }
      let mut worst = 0u64;
      let mut total = 0u64;
      let mut made_progress = false;
      for c in 0..num_children {
         let s = eval_frame_sum(book, global_rows, &children[c], session_ts);
         if s < cur_sum {
            made_progress = true;
         }
         if s > worst {
            worst = s;
         }
         total += s;
      }
      if !made_progress {
         continue;
      }
      let avg = total / (num_children as u64);
      let score = (worst, avg, num_children);
      if best.as_ref().map(|b| score < b.4).unwrap_or(true) {
         best = Some((local_row, leg_idx, children, num_children, score));
      }
   }

   let Some((local_row, leg_idx, children, num_children, _)) = best else {
      return false;
   };

   ops.push(FinderTreeOp::SplitMarket { local_row, leg_idx });

   // Exact LIFO recursion order matching Solana's stack: `children[num_children - 1]` pops FIRST.
   for c in (0..num_children).rev() {
      if !build_proof_tree(
         book,
         op_approved,
         global_rows,
         &children[c],
         cap_c,
         session_ts,
         depth + c,
         ops,
         ops_budget,
      ) {
         return false;
      }
   }
   true
}

/// Fast 1-probe check + bounded refinement: returns `Some(proof)` only if `global_rows` can be
/// proved with `cap_c <= max_allowed`. Probes `fast_target` first to short-circuit zero-marginal
/// absorptions in a single tree build.
fn try_solve_island_at_most(
   book: &BookMirror,
   op_approved: &[bool],
   global_rows: Vec<u16>,
   config: &FinderConfig,
   fast_target: u64,
   max_allowed: u64,
) -> Option<IslandProof> {
   let mut root = StackFrame::default();
   let mut lb = 0u64;
   for (li, &gi) in global_rows.iter().enumerate() {
      mask_set(&mut root.full_mask, li);
      let p = row_gross_payout(&book.rows[gi as usize]);
      if p > lb {
         lb = p;
      }
   }
   if max_allowed < lb {
      return None;
   }

   let ops_budget = config.max_ops_per_island;
   let session_ts = config.session_ts;
   let probe_low = fast_target.clamp(lb, max_allowed);
   let mut low_ops = Vec::new();
   if build_proof_tree(
      book,
      op_approved,
      &global_rows,
      &root,
      probe_low,
      session_ts,
      0,
      &mut low_ops,
      ops_budget,
   ) {
      if probe_low == lb || probe_low == fast_target {
         return Some(IslandProof {
            global_rows,
            cap_c: probe_low,
            ops: low_ops,
         });
      }
      return Some(refine_island_bounds(
         book,
         op_approved,
         global_rows,
         &root,
         config,
         lb,
         probe_low,
         low_ops,
      ));
   }

   if probe_low == max_allowed {
      return None;
   }

   let mut hi_ops = Vec::new();
   if !build_proof_tree(
      book,
      op_approved,
      &global_rows,
      &root,
      max_allowed,
      session_ts,
      0,
      &mut hi_ops,
      ops_budget,
   ) {
      return None;
   }

   Some(refine_island_bounds(
      book,
      op_approved,
      global_rows,
      &root,
      config,
      probe_low.saturating_add(1),
      max_allowed,
      hi_ops,
   ))
}

fn refine_island_bounds(
   book: &BookMirror,
   op_approved: &[bool],
   global_rows: Vec<u16>,
   root: &StackFrame,
   config: &FinderConfig,
   mut lo: u64,
   mut hi: u64,
   mut best_ops: Vec<FinderTreeOp>,
) -> IslandProof {
   let mut best_cap = hi;
   let ops_budget = config.max_ops_per_island;
   let session_ts = config.session_ts;

   while lo < hi {
      let tol = if config.rel_tolerance_bps == 0 {
         0
      } else {
         ((hi as u128 * config.rel_tolerance_bps as u128) / 10_000)
            .max(1)
            .min(u64::MAX as u128) as u64
      };
      if hi - lo <= tol {
         break;
      }
      let mid = lo + (hi - lo) / 2;
      let mut ops = Vec::new();
      if build_proof_tree(
         book,
         op_approved,
         &global_rows,
         root,
         mid,
         session_ts,
         0,
         &mut ops,
         ops_budget,
      ) {
         best_cap = mid;
         best_ops = ops;
         hi = mid;
      } else {
         lo = mid + 1;
      }
   }

   IslandProof {
      global_rows,
      cap_c: best_cap,
      ops: best_ops,
   }
}

fn solve_island(
   book: &BookMirror,
   op_approved: &[bool],
   global_rows: Vec<u16>,
   config: &FinderConfig,
) -> IslandProof {
   let mut root = StackFrame::default();
   let mut ub = 0u64;
   let mut lb = 0u64;
   for (li, &gi) in global_rows.iter().enumerate() {
      mask_set(&mut root.full_mask, li);
      let p = row_gross_payout(&book.rows[gi as usize]);
      ub += p;
      if p > lb {
         lb = p;
      }
   }

   if global_rows.len() == 1 {
      return IslandProof {
         global_rows,
         cap_c: ub,
         ops: vec![FinderTreeOp::LeafSum],
      };
   }

   let ops_budget = config.max_ops_per_island;
   let session_ts = config.session_ts;
   let mut lo = lb;
   let mut hi = ub;
   let mut best_ops = vec![FinderTreeOp::LeafSum];

   // 1. Try trivial lower bound directly (succeeds immediately on symmetric books).
   let mut probe = Vec::new();
   if build_proof_tree(
      book,
      op_approved,
      &global_rows,
      &root,
      lo,
      session_ts,
      0,
      &mut probe,
      ops_budget,
   ) {
      return IslandProof {
         global_rows,
         cap_c: lo,
         ops: probe,
      };
   }
   lo = lo.saturating_add(1).min(hi);

   // 2. Warm-start with randomized rollout + 1-flip hill-climbing estimate.
   let rollout_guess = estimate_rollout_cap(
      book,
      op_approved,
      &global_rows,
      config.max_rollouts,
      session_ts,
   );
   if rollout_guess >= lo && rollout_guess < hi {
      let mut guess_ops = Vec::new();
      if build_proof_tree(
         book,
         op_approved,
         &global_rows,
         &root,
         rollout_guess,
         session_ts,
         0,
         &mut guess_ops,
         ops_budget,
      ) {
         best_ops = guess_ops;
         hi = rollout_guess;
      } else {
         lo = rollout_guess.saturating_add(1).min(hi);
      }
   }

   refine_island_bounds(
      book,
      op_approved,
      global_rows,
      &root,
      config,
      lo,
      hi,
      best_ops,
   )
}
