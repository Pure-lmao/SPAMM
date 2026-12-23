use std::cmp::Ordering;
use std::collections::{BinaryHeap, HashMap, HashSet};
use std::env;
use std::fs::{self, File};
use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::time::Instant;

use pinocchio::Address;
use portfolio_prover::{BookMirror, DeltaEvent, MirrorLegInput};
use serde::Deserialize;
use spamm_aggregator::state::{BookLeg, EventId, legs_strictly_conflict, split_market_info};

const USDC_SCALE: f64 = 1_000_000.0;
const ODDS_SCALE: u32 = 10_000;
const PLACEHOLDER_OP: Address = Address::new_from_array([7u8; 32]);

#[derive(Debug, Deserialize)]
struct ManifestEntry {
   mm_id: String,
   path: String,
}

type MarketKey = (u8, [u8; 11], u64, u16, u8);
type ResultKey = (u8, [u8; 11], u8, u64);
type EventKey = (u8, [u8; 11]);

#[derive(Clone)]
struct RowData {
   stake: u64,
   gross: u64,
   legs: Vec<(usize, u8)>,
   raw_legs: Vec<BookLeg>,
   events: Vec<EventKey>,
}

#[derive(Clone)]
struct MarketMeta {
   result_key: ResultKey,
   num_sides: u8,
   has_push: bool,
}

#[derive(Clone)]
struct BitMask {
   words: Vec<u64>,
}

impl BitMask {
   fn zero(n_words: usize) -> Self {
      Self {
         words: vec![0u64; n_words],
      }
   }

   fn all_ones(n_rows: usize, n_words: usize) -> Self {
      let mut words = vec![0u64; n_words];
      for i in 0..n_rows {
         words[i >> 6] |= 1u64 << (i & 63);
      }
      Self { words }
   }

   #[inline(always)]
   fn set(&mut self, i: usize) {
      self.words[i >> 6] |= 1u64 << (i & 63);
   }

   #[inline(always)]
   fn is_empty(&self) -> bool {
      self.words.iter().all(|&w| w == 0)
   }

   fn and(&self, other: &Self) -> Self {
      let mut out = vec![0u64; self.words.len()];
      for i in 0..self.words.len() {
         out[i] = self.words[i] & other.words[i];
      }
      Self { words: out }
   }

   fn and_not(&self, other: &Self) -> Self {
      let mut out = vec![0u64; self.words.len()];
      for i in 0..self.words.len() {
         out[i] = self.words[i] & !other.words[i];
      }
      Self { words: out }
   }

   fn or_and(&self, a: &Self, b: &Self) -> Self {
      let mut out = vec![0u64; self.words.len()];
      for i in 0..self.words.len() {
         out[i] = self.words[i] | (a.words[i] & b.words[i]);
      }
      Self { words: out }
   }

   #[inline(always)]
   fn sum_weights(&self, weights: &[u64]) -> u64 {
      let mut total = 0u64;
      for (wi, &mut_w) in self.words.iter().enumerate() {
         let mut w = mut_w;
         let base = wi << 6;
         while w != 0 {
            let tz = w.trailing_zeros() as usize;
            total = total.saturating_add(weights[base + tz]);
            w &= w - 1;
         }
      }
      total
   }
}

struct IslandMarketMasks {
   num_sides: u8,
   has_push: bool,
   has_other_on_result: bool,
   side_survive: Vec<BitMask>,
   side_has: Vec<BitMask>,
   mkt_touch: BitMask,
   result_touch: BitMask,
}

#[derive(Clone)]
struct HeapLeaf {
   leaf_val: u64,
   raw_sum: u64,
   depth: usize,
   full_mask: BitMask,
   stake_mask: BitMask,
}

impl PartialEq for HeapLeaf {
   fn eq(&self, other: &Self) -> bool {
      self.leaf_val == other.leaf_val && self.depth == other.depth
   }
}
impl Eq for HeapLeaf {}
impl PartialOrd for HeapLeaf {
   fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
      Some(self.cmp(other))
   }
}
impl Ord for HeapLeaf {
   fn cmp(&self, other: &Self) -> Ordering {
      self.leaf_val
         .cmp(&other.leaf_val)
         .then_with(|| other.depth.cmp(&self.depth))
   }
}

fn rows_conflict(a: &RowData, b: &RowData) -> bool {
   for la in &a.raw_legs {
      for lb in &b.raw_legs {
         if legs_strictly_conflict(la, lb, 0) {
            return true;
         }
      }
   }
   false
}

fn eval_leaf_with_cliques(
   full_mask: &BitMask,
   stake_mask: &BitMask,
   grosses: &[u64],
   stakes: &[u64],
   conflict_adj: &[BitMask],
   max_clique_groups: usize,
) -> (u64, u64) {
   let stake_sum = stake_mask.sum_weights(stakes);
   let full_sum = full_mask.sum_weights(grosses);
   let raw_sum = full_sum.saturating_add(stake_sum);

   let mut alive: Vec<(usize, u64)> = Vec::new();
   for (wi, &mut_w) in full_mask.words.iter().enumerate() {
      let mut w = mut_w;
      let base = wi << 6;
      while w != 0 {
         let tz = w.trailing_zeros() as usize;
         let li = base + tz;
         alive.push((li, grosses[li]));
         w &= w - 1;
      }
   }
   if alive.len() < 2 {
      return (raw_sum, raw_sum);
   }
   alive.sort_by(|a, b| b.1.cmp(&a.1));

   let mut groups: Vec<(Vec<usize>, u64)> = Vec::new();
   for (li, p) in alive {
      let mut placed = false;
      for (members, _) in &mut groups {
         let conflicts_all = members
            .iter()
            .all(|&other| (conflict_adj[li].words[other >> 6] & (1u64 << (other & 63))) != 0);
         if conflicts_all {
            members.push(li);
            placed = true;
            break;
         }
      }
      if !placed {
         if groups.len() >= max_clique_groups {
            return (raw_sum, raw_sum);
         }
         groups.push((vec![li], p));
      }
   }

   let clique_sum: u64 = groups
      .iter()
      .map(|(_, max_p)| *max_p)
      .fold(stake_sum, |acc, x| acc.saturating_add(x));
   (clique_sum.min(raw_sum), raw_sum)
}

struct IslandSolveResult {
   cap_c: u64,
   ops_used: usize,
}

fn solve_island_bf(
   island_rows: &[usize],
   rows: &[RowData],
   markets: &[MarketMeta],
   ops_budget: usize,
   max_stack_depth: usize,
   max_clique_groups: usize,
) -> IslandSolveResult {
   let n = island_rows.len();
   let n_words = (n + 63) / 64;

   let mut stakes = Vec::with_capacity(n);
   let mut grosses = Vec::with_capacity(n);
   let mut ub = 0u64;
   let mut lb = 0u64;
   for &gi in island_rows {
      let r = &rows[gi];
      stakes.push(r.stake);
      grosses.push(r.gross);
      ub = ub.saturating_add(r.gross);
      if r.gross > lb {
         lb = r.gross;
      }
   }

   if n <= 1 || ops_budget <= 1 {
      return IslandSolveResult {
         cap_c: ub,
         ops_used: 1,
      };
   }

   let use_cliques = max_clique_groups > 0 && n <= 512;
   let mut conflict_adj: Vec<BitMask> = if use_cliques {
      vec![BitMask::zero(n_words); n]
   } else {
      Vec::new()
   };
   if use_cliques {
      for i in 0..n {
         for j in (i + 1)..n {
            if rows_conflict(&rows[island_rows[i]], &rows[island_rows[j]]) {
               conflict_adj[i].set(j);
               conflict_adj[j].set(i);
            }
         }
      }
   }

   let root_full = BitMask::all_ones(n, n_words);
   let root_stake = BitMask::zero(n_words);
   let (root_val, root_raw) = if use_cliques {
      eval_leaf_with_cliques(&root_full, &root_stake, &grosses, &stakes, &conflict_adj, max_clique_groups)
   } else {
      (ub, ub)
   };

   if root_val <= lb {
      return IslandSolveResult {
         cap_c: root_val,
         ops_used: 1,
      };
   }

   let mut local_mkt_map: HashMap<usize, usize> = HashMap::new();
   let mut local_mkts: Vec<usize> = Vec::new();
   let mut result_to_rows: HashMap<ResultKey, BitMask> = HashMap::new();
   let mut result_mkt_count: HashMap<ResultKey, HashSet<usize>> = HashMap::new();

   for (li, &gi) in island_rows.iter().enumerate() {
      for &(gm, _side) in &rows[gi].legs {
         if !local_mkt_map.contains_key(&gm) {
            let idx = local_mkts.len();
            local_mkt_map.insert(gm, idx);
            local_mkts.push(gm);
         }
         let rk = markets[gm].result_key;
         result_to_rows
            .entry(rk)
            .or_insert_with(|| BitMask::zero(n_words))
            .set(li);
         result_mkt_count.entry(rk).or_default().insert(gm);
      }
   }

   let mut mkt_masks: Vec<IslandMarketMasks> = Vec::with_capacity(local_mkts.len());
   for &gm in &local_mkts {
      let meta = &markets[gm];
      let ns = meta.num_sides as usize;
      mkt_masks.push(IslandMarketMasks {
         num_sides: meta.num_sides,
         has_push: meta.has_push,
         has_other_on_result: result_mkt_count[&meta.result_key].len() > 1,
         side_survive: vec![BitMask::all_ones(n, n_words); ns],
         side_has: vec![BitMask::zero(n_words); ns],
         mkt_touch: BitMask::zero(n_words),
         result_touch: result_to_rows[&meta.result_key].clone(),
      });
   }

   for (li, &gi) in island_rows.iter().enumerate() {
      for &(gm, side) in &rows[gi].legs {
         let lm = local_mkt_map[&gm];
         let mm = &mut mkt_masks[lm];
         let s = side as usize;
         if s < mm.side_has.len() {
            mm.side_has[s].set(li);
         }
         mm.mkt_touch.set(li);
         for other_s in 0..mm.side_survive.len() {
            if other_s != s {
               mm.side_survive[other_s].words[li >> 6] &= !(1u64 << (li & 63));
            }
         }
      }
   }

   let active_mkts: Vec<IslandMarketMasks> = mkt_masks
      .into_iter()
      .filter(|m| m.side_has.iter().filter(|sh| !sh.is_empty()).count() >= 2)
      .collect();

   if active_mkts.is_empty() {
      return IslandSolveResult {
         cap_c: root_val,
         ops_used: 1,
      };
   }

   let mut heap: BinaryHeap<HeapLeaf> = BinaryHeap::new();
   heap.push(HeapLeaf {
      leaf_val: root_val,
      raw_sum: root_raw,
      depth: 0,
      full_mask: root_full,
      stake_mask: root_stake,
   });
   let mut ops_used = 1usize;

   while ops_used < ops_budget {
      let Some(cur) = heap.pop() else {
         break;
      };
      if cur.leaf_val <= lb || cur.depth + 3 > max_stack_depth {
         heap.push(cur);
         break;
      }

      let base_stake_sum = cur.stake_mask.sum_weights(&stakes);
      let mut best_choice: Option<(usize, (u64, u64, usize))> = None;

      for (mi, mm) in active_mkts.iter().enumerate() {
         let emit_push = mm.has_push && mm.has_other_on_result;
         let num_children = (mm.num_sides as usize) + 1 + usize::from(emit_push);
         if cur.depth + num_children > max_stack_depth || ops_used + num_children > ops_budget {
            continue;
         }

         let mut sides_active = 0usize;
         for s in 0..(mm.num_sides as usize) {
            let mut any = false;
            for wi in 0..n_words {
               if (cur.full_mask.words[wi] & mm.side_has[s].words[wi]) != 0 {
                  any = true;
                  break;
               }
            }
            if any {
               sides_active += 1;
            }
         }
         if sides_active < 2 {
            continue;
         }

         let mut worst = 0u64;
         let mut total = 0u64;
         let mut made_progress = false;

         for s in 0..(mm.num_sides as usize) {
            let mut full_sum = 0u64;
            for wi in 0..n_words {
               let mut w = cur.full_mask.words[wi] & mm.side_survive[s].words[wi];
               let base = wi << 6;
               while w != 0 {
                  let tz = w.trailing_zeros() as usize;
                  full_sum = full_sum.saturating_add(grosses[base + tz]);
                  w &= w - 1;
               }
            }
            let c_sum = full_sum.saturating_add(base_stake_sum);
            if c_sum < cur.raw_sum {
               made_progress = true;
            }
            if c_sum > worst {
               worst = c_sum;
            }
            total = total.saturating_add(c_sum);
         }

         {
            let mut c_sum = base_stake_sum;
            for wi in 0..n_words {
               let keep_w = cur.full_mask.words[wi] & !mm.result_touch.words[wi];
               let drop_w = cur.full_mask.words[wi] & mm.result_touch.words[wi];
               let base = wi << 6;
               let mut w = keep_w;
               while w != 0 {
                  let tz = w.trailing_zeros() as usize;
                  c_sum = c_sum.saturating_add(grosses[base + tz]);
                  w &= w - 1;
               }
               let mut w2 = drop_w;
               while w2 != 0 {
                  let tz = w2.trailing_zeros() as usize;
                  c_sum = c_sum.saturating_add(stakes[base + tz]);
                  w2 &= w2 - 1;
               }
            }
            if c_sum < cur.raw_sum {
               made_progress = true;
            }
            if c_sum > worst {
               worst = c_sum;
            }
            total = total.saturating_add(c_sum);
         }

         if emit_push {
            let mut c_sum = base_stake_sum;
            for wi in 0..n_words {
               let keep_w = cur.full_mask.words[wi] & !mm.mkt_touch.words[wi];
               let drop_w = cur.full_mask.words[wi] & mm.mkt_touch.words[wi];
               let base = wi << 6;
               let mut w = keep_w;
               while w != 0 {
                  let tz = w.trailing_zeros() as usize;
                  c_sum = c_sum.saturating_add(grosses[base + tz]);
                  w &= w - 1;
               }
               let mut w2 = drop_w;
               while w2 != 0 {
                  let tz = w2.trailing_zeros() as usize;
                  c_sum = c_sum.saturating_add(stakes[base + tz]);
                  w2 &= w2 - 1;
               }
            }
            if c_sum < cur.raw_sum {
               made_progress = true;
            }
            if c_sum > worst {
               worst = c_sum;
            }
            total = total.saturating_add(c_sum);
         }

         if !made_progress {
            continue;
         }

         let avg = total / (num_children as u64);
         let score = (worst, avg, num_children);
         if best_choice.as_ref().map(|b| score < b.1).unwrap_or(true) {
            best_choice = Some((mi, score));
         }
      }

      let Some((mi, _)) = best_choice else {
         heap.push(cur);
         break;
      };

      let mm = &active_mkts[mi];
      let emit_push = mm.has_push && mm.has_other_on_result;
      let num_children = (mm.num_sides as usize) + 1 + usize::from(emit_push);
      ops_used += num_children;

      let mut push_child = |cf: BitMask, cs: BitMask, d: usize| {
         let (val, raw) = if use_cliques {
            eval_leaf_with_cliques(&cf, &cs, &grosses, &stakes, &conflict_adj, max_clique_groups)
         } else {
            let s = cf.sum_weights(&grosses).saturating_add(cs.sum_weights(&stakes));
            (s, s)
         };
         heap.push(HeapLeaf {
            leaf_val: val,
            raw_sum: raw,
            depth: d,
            full_mask: cf,
            stake_mask: cs,
         });
      };

      let mut child_idx = 0usize;
      {
         let cf = cur.full_mask.and_not(&mm.result_touch);
         let cs = cur.stake_mask.or_and(&cur.full_mask, &mm.result_touch);
         push_child(cf, cs, cur.depth + child_idx);
         child_idx += 1;
      }

      if emit_push {
         let pf = cur.full_mask.and_not(&mm.mkt_touch);
         let ps = cur.stake_mask.or_and(&cur.full_mask, &mm.mkt_touch);
         push_child(pf, ps, cur.depth + child_idx);
         child_idx += 1;
      }

      for s in (0..(mm.num_sides as usize)).rev() {
         let sf = cur.full_mask.and(&mm.side_survive[s]);
         let ss = cur.stake_mask.clone();
         push_child(sf, ss, cur.depth + child_idx);
         child_idx += 1;
      }
   }

   let top = heap.pop().unwrap();
   IslandSolveResult {
      cap_c: top.leaf_val,
      ops_used,
   }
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
         parts.push(h.join().expect("worker panicked"));
      }
   });
   parts.into_iter().flatten().collect()
}

/// Multi-Market Hypercube (Conflict-Core) Packer:
/// Repeatedly selects a tight core `S = {m_1, ..., m_D}` of `core_dim` (e.g. 4–6) co-occurring
/// high-conflict markets, then packs up to `max_island_rows` unassigned rows that touch the MOST
/// markets in `S` (highest gross payout first, balanced across signatures of `S`!), so a single
/// `D`-level `SplitMarket` tree cancels rows across ALL `D` markets simultaneously (`1 - 1/2^D`)!
fn solve_hypercube(
   rows: &[RowData],
   markets: &[MarketMeta],
   max_island_rows: usize,
   ops_budget: usize,
   max_stack_depth: usize,
   max_clique_groups: usize,
   core_dim: usize,
) -> (u64, usize, usize) {
   let n = rows.len();
   let mut used = vec![false; n];

   let mut mkt_side_rows: Vec<Vec<Vec<usize>>> = markets
      .iter()
      .map(|m| vec![Vec::new(); m.num_sides as usize])
      .collect();
   for (ri, r) in rows.iter().enumerate() {
      for &(gm, side) in &r.legs {
         let s = side as usize;
         if s < mkt_side_rows[gm].len() {
            mkt_side_rows[gm][s].push(ri);
         }
      }
   }

   let mut pending_islands: Vec<Vec<usize>> = Vec::new();

   // Helper: compute remaining cancellable payout for a market on a subset (or all unused)
   loop {
      // 1. Pick seed market m_1 with largest remaining cancellable payout across all unused rows
      let mut best_m1: Option<usize> = None;
      let mut best_c1: u64 = 0;
      for (gm, sides) in mkt_side_rows.iter().enumerate() {
         let mut tot = 0u64;
         let mut mx = 0u64;
         let mut active = 0usize;
         for list in sides {
            let mut s_sum = 0u64;
            for &ri in list {
               if !used[ri] {
                  s_sum = s_sum.saturating_add(rows[ri].gross);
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
            if cancel > best_c1 {
               best_c1 = cancel;
               best_m1 = Some(gm);
            }
         }
      }

      let Some(m1) = best_m1 else {
         break;
      };

      // 2. Grow a tight conflict core `S = {m_1, ..., m_D}` of co-occurring high-conflict markets!
      let mut core: Vec<usize> = vec![m1];
      let mut core_set: HashSet<usize> = HashSet::from([m1]);
      let mut pool_set: HashSet<usize> = HashSet::new();
      for list in &mkt_side_rows[m1] {
         for &ri in list {
            if !used[ri] {
               pool_set.insert(ri);
            }
         }
      }

      while core.len() < core_dim {
         // Score candidate co-occurring markets by their cancellable payout INSIDE `pool_set`!
         let mut co_mkt_sides: HashMap<usize, HashMap<u8, u64>> = HashMap::new();
         for &ri in &pool_set {
            let g = rows[ri].gross;
            for &(gm, s) in &rows[ri].legs {
               if !core_set.contains(&gm) {
                  *co_mkt_sides.entry(gm).or_default().entry(s).or_insert(0) += g;
               }
            }
         }
         let mut best_next: Option<usize> = None;
         let mut best_next_cancel: u64 = 0;
         for (gm, side_map) in co_mkt_sides {
            if side_map.len() < 2 {
               continue;
            }
            let mut tot = 0u64;
            let mut mx = 0u64;
            for v in side_map.values() {
               tot = tot.saturating_add(*v);
               if *v > mx {
                  mx = *v;
               }
            }
            let cancel = tot.saturating_sub(mx);
            if cancel > best_next_cancel {
               best_next_cancel = cancel;
               best_next = Some(gm);
            }
         }
         let Some(next_m) = best_next else {
            break;
         };
         core.push(next_m);
         core_set.insert(next_m);
         for list in &mkt_side_rows[next_m] {
            for &ri in list {
               if !used[ri] {
                  pool_set.insert(ri);
               }
            }
         }
      }

      // 3. Bucket candidate rows in `pool_set` by their EXACT signature on `core`
      //    (a vector of `Option<u8>` of length `core.len()`), and also count how many core markets each touches.
      let mut sig_buckets: HashMap<Vec<u8>, Vec<usize>> = HashMap::new();
      let mut row_core_hits: HashMap<usize, usize> = HashMap::new();
      for &ri in &pool_set {
         let mut sig = vec![255u8; core.len()];
         let mut hits = 0usize;
         for &(gm, s) in &rows[ri].legs {
            if let Some(pos) = core.iter().position(|&cm| cm == gm) {
               sig[pos] = s;
               hits += 1;
            }
         }
         if hits > 0 {
            row_core_hits.insert(ri, hits);
            sig_buckets.entry(sig).or_default().push(ri);
         }
      }

      for list in sig_buckets.values_mut() {
         list.sort_by(|&a, &b| rows[b].gross.cmp(&rows[a].gross));
      }

      // Interleave rows across ALL distinct signatures of `core`, prioritizing signatures with
      // the MOST core hits and largest remaining gross payout, so every orthant of the `D`-cube
      // gets populated symmetrically!
      let mut bucket_keys: Vec<(Vec<u8>, usize, u64)> = sig_buckets
         .iter()
         .map(|(sig, list)| {
            let hits = sig.iter().filter(|&&x| x != 255).count();
            let sum: u64 = list.iter().map(|&ri| rows[ri].gross).sum();
            (sig.clone(), hits, sum)
         })
         .collect();
      bucket_keys.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| b.2.cmp(&a.2)));

      let mut cursors: Vec<usize> = vec![0; bucket_keys.len()];
      let mut bucket_sums: Vec<u64> = vec![0; bucket_keys.len()];
      let mut island: Vec<usize> = Vec::with_capacity(max_island_rows);

      // First pass: pick highest-payout rows across signatures, prioritizing multi-hit signatures
      // and balancing payout across signatures!
      while island.len() < max_island_rows {
         // Among buckets that still have rows, pick the one with highest `(hits >= 2, remaining_top_row)`
         // preferring buckets with smaller current `bucket_sums` so opposite orthants stay balanced!
         let mut best_b: Option<usize> = None;
         let mut best_score: (usize, u64) = (0, 0);
         for bi in 0..bucket_keys.len() {
            let list = &sig_buckets[&bucket_keys[bi].0];
            if cursors[bi] >= list.len() {
               continue;
            }
            let ri = list[cursors[bi]];
            let hits = bucket_keys[bi].1;
            // Weight multi-hit rows higher; penalize already-heavy buckets
            let eff_val = rows[ri].gross / (1 + bucket_sums[bi] / 50_000_000); // $50 buckets
            let score = (if hits >= 2 { 1 } else { 0 }, eff_val.max(1));
            if best_b.is_none() || score > best_score {
               best_score = score;
               best_b = Some(bi);
            }
         }
         let Some(bi) = best_b else {
            break;
         };
         let ri = sig_buckets[&bucket_keys[bi].0][cursors[bi]];
         cursors[bi] += 1;
         used[ri] = true;
         bucket_sums[bi] = bucket_sums[bi].saturating_add(rows[ri].gross);
         island.push(ri);
      }

      if island.len() >= 2 {
         pending_islands.push(island);
      } else {
         if let Some(&ri) = island.first() {
            used[ri] = false;
         }
         break;
      }
   }

   // Solve all hypercube islands in parallel!
   let solved: Vec<IslandSolveResult> = par_map(&pending_islands, |isl| {
      solve_island_bf(isl, rows, markets, ops_budget, max_stack_depth, max_clique_groups)
   });

   let mut total_c = 0u64;
   let mut num_islands = solved.len();
   let mut total_ops = 0usize;
   for res in solved {
      total_c = total_c.saturating_add(res.cap_c);
      total_ops += res.ops_used;
   }

   // Remaining non-conflicting rows in coalesced LeafSum batches
   let mut rem_count = 0usize;
   let mut rem_sum = 0u64;
   for (ri, r) in rows.iter().enumerate() {
      if !used[ri] {
         rem_sum = rem_sum.saturating_add(r.gross);
         rem_count += 1;
      }
   }
   if rem_count > 0 {
      let batches = (rem_count + max_island_rows - 1) / max_island_rows;
      total_c = total_c.saturating_add(rem_sum);
      num_islands += batches;
      total_ops += batches;
   }

   (total_c, num_islands, total_ops)
}

fn load_tsv(path: &str) -> Result<(Vec<RowData>, Vec<MarketMeta>, u64, u64), String> {
   let file = File::open(path).map_err(|e| format!("open {path}: {e}"))?;
   let reader = BufReader::new(file);

   let mut events = Vec::new();
   let mut total_stake: u64 = 0;
   let mut total_reserved: u64 = 0;

   for line in reader.lines() {
      let line = line.map_err(|e| format!("read line: {e}"))?;
      if line.is_empty() {
         continue;
      }
      let mut parts = line.split('\t');
      let kind: u8 = parts.next().ok_or("kind")?.parse().map_err(|e| format!("{e}"))?;
      let stake: u64 = parts.next().ok_or("stake")?.parse().map_err(|e| format!("{e}"))?;
      let reserved_profit: u64 = parts
         .next()
         .ok_or("reserved_profit")?
         .parse()
         .map_err(|e| format!("{e}"))?;
      let _odds_scaled: u32 = parts.next().ok_or("odds")?.parse().map_err(|e| format!("{e}"))?;
      let legs_str = parts.next().ok_or("legs")?;

      let mut legs = Vec::new();
      for tok in legs_str.split(';') {
         let mut f = tok.split(',');
         let sport: u8 = f.next().ok_or("sport")?.parse().map_err(|e| format!("{e}"))?;
         let league: u16 = f.next().ok_or("league")?.parse().map_err(|e| format!("{e}"))?;
         let event: u64 = f.next().ok_or("event")?.parse().map_err(|e| format!("{e}"))?;
         let player: u64 = f.next().ok_or("player")?.parse().map_err(|e| format!("{e}"))?;
         let mkt: u16 = f.next().ok_or("mkt")?.parse().map_err(|e| format!("{e}"))?;
         let period: u8 = f.next().ok_or("period")?.parse().map_err(|e| format!("{e}"))?;
         let side: u8 = f.next().ok_or("side")?.parse().map_err(|e| format!("{e}"))?;

         legs.push(MirrorLegInput {
            event_id: EventId { event, league, sport },
            player,
            mkt,
            period,
            operator: PLACEHOLDER_OP,
            side,
            rollback_deadline: 0,
            odds_scaled: ODDS_SCALE,
         });
      }

      total_stake = total_stake.saturating_add(stake);
      total_reserved = total_reserved.saturating_add(reserved_profit);
      events.push(DeltaEvent::Add {
         kind,
         stake,
         reserved_profit,
         legs,
      });
   }

   let mut book = BookMirror::new();
   book.apply_events_and_encode_deltas(&events, 1024 * 1024);

   let mut mkt_map: HashMap<MarketKey, usize> = HashMap::new();
   let mut markets: Vec<MarketMeta> = Vec::new();
   let mut rows_out: Vec<RowData> = Vec::with_capacity(book.rows.len());

   for row in &book.rows {
      if row.stake == 0 && row.reserved_profit == 0 {
         continue;
      }
      let start = row.leg_start as usize;
      let mut row_legs = Vec::new();
      let mut raw_legs = Vec::new();
      let mut row_evs = Vec::new();
      for l in 0..(row.num_legs as usize) {
         let leg = book.legs[start + l];
         raw_legs.push(leg);
         let ev_k = (leg.operator_idx, leg.event_id.as_wire_bytes());
         if !row_evs.contains(&ev_k) {
            row_evs.push(ev_k);
         }
         let Some(info) = split_market_info(leg.event_id.sport, leg.player, leg.mkt) else {
            continue;
         };
         let key: MarketKey = (
            leg.operator_idx,
            leg.event_id.as_wire_bytes(),
            leg.player,
            leg.mkt,
            leg.period,
         );
         let rk: ResultKey = (
            leg.operator_idx,
            leg.event_id.as_wire_bytes(),
            leg.period,
            leg.player,
         );
         let gm = if let Some(&id) = mkt_map.get(&key) {
            id
         } else {
            let id = markets.len();
            mkt_map.insert(key, id);
            markets.push(MarketMeta {
               result_key: rk,
               num_sides: info.num_sides,
               has_push: info.has_push,
            });
            id
         };
         row_legs.push((gm, leg.side));
      }
      rows_out.push(RowData {
         stake: row.stake,
         gross: row.stake.saturating_add(row.reserved_profit),
         legs: row_legs,
         raw_legs,
         events: row_evs,
      });
   }

   Ok((rows_out, markets, total_stake, total_reserved))
}

fn main() -> Result<(), String> {
   let args: Vec<String> = env::args().collect();
   let portfolios_dir = args
      .get(1)
      .map(PathBuf::from)
      .unwrap_or_else(|| PathBuf::from("../data/portfolios"));
   let only_mm: Option<String> = args.get(2).cloned();

   let manifest_path = portfolios_dir.join("manifest.json");
   let manifest_raw = fs::read_to_string(&manifest_path).map_err(|e| format!("{e}"))?;
   let manifest: Vec<ManifestEntry> = serde_json::from_str(&manifest_raw).map_err(|e| format!("{e}"))?;

   for entry in manifest {
      if let Some(ref target) = only_mm {
         if &entry.mm_id != target {
            continue;
         }
      }
      let (rows, markets, total_stake, total_reserved) = load_tsv(&entry.path)?;
      println!(
         "\n==================== {} (rows={}, markets={}, naive_mm=${:.0}) ====================",
         entry.mm_id,
         rows.len(),
         markets.len(),
         total_reserved as f64 / USDC_SCALE
      );
      println!(
         "{:<9} {:<6} {:<8} {:<8} {:<10} {:<14} {:<9} {:<8}",
         "max_rows", "dim", "ops_cap", "islands", "tot_ops", "spamm_mm_usd", "saved_%", "time_ms"
      );

      let configs = [
         (64usize, 4usize, 1024usize),
         (128, 5, 1024),
         (256, 5, 1024),
         (256, 6, 2048),
         (512, 6, 2048),
         (512, 7, 4096),
         (1024, 7, 4096),
      ];

      for &(k, dim, ops) in &configs {
         let t0 = Instant::now();
         let (total_c, islands, tot_ops) =
            solve_hypercube(&rows, &markets, k, ops, 32, 8, dim);
         let ms = t0.elapsed().as_millis();
         let mm_c = total_c.saturating_sub(total_stake);
         let saved = ((total_reserved.saturating_sub(mm_c)) as f64 / total_reserved as f64) * 100.0;
         println!(
            "{:<9} {:<6} {:<8} {:<8} {:<10} ${:<13.0} {:<8.2}% {:<8}",
            k,
            dim,
            ops,
            islands,
            tot_ops,
            mm_c as f64 / USDC_SCALE,
            saved,
            ms
         );
      }
   }

   Ok(())
}
