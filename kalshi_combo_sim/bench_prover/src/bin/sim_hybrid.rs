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
   // (global_market_id, side) for splittable markets
   legs: Vec<(usize, u8)>,
   // Raw BookLegs for exact `legs_strictly_conflict` (LeafCliques)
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

/// Evaluate exact `LeafCliques` upper bound (greedy clique packing into `<= max_clique_groups`),
/// returning `min(raw_sum, clique_sum)`.
fn eval_leaf_with_cliques(
   full_mask: &BitMask,
   stake_mask: &BitMask,
   island_rows: &[usize],
   rows: &[RowData],
   grosses: &[u64],
   stakes: &[u64],
   conflict_adj: &[BitMask],
   max_clique_groups: usize,
) -> (u64, u64) {
   let stake_sum = stake_mask.sum_weights(stakes);
   let full_sum = full_mask.sum_weights(grosses);
   let raw_sum = full_sum.saturating_add(stake_sum);

   // Collect surviving full rows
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

   // Fast greedy clique packing using precomputed bitmask adjacency!
   // Note: `eval_leaf_cliques` counts each clique as `max(group)` and requires total groups <= max_clique_groups.
   // If stake_mask is non-empty, each stake_only row adds `stake` (does not consume clique groups in on-chain verifier?
   // Wait: in on-chain eval_leaf_cliques, stake_only rows are summed separately without using a clique group!
   // Only full_mask and mod_mask rows must be covered by <= max_clique_groups groups.)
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
            // Cannot pack into <= max_clique_groups -> LeafCliques ineligible, fall back to LeafSum
            let _ = island_rows;
            let _ = rows;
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
   stop_reason: &'static str,
   top_depth: usize,
   top_alive_rows: usize,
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
         stop_reason: "trivial",
         top_depth: 0,
         top_alive_rows: n,
      };
   }

   // Precompute pairwise conflict bitmask for fast LeafCliques evaluation
   let mut conflict_adj: Vec<BitMask> = vec![BitMask::zero(n_words); n];
   if max_clique_groups > 0 && n <= 512 {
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
   let (root_val, root_raw) = if max_clique_groups > 0 && n <= 512 {
      eval_leaf_with_cliques(
         &root_full,
         &root_stake,
         island_rows,
         rows,
         &grosses,
         &stakes,
         &conflict_adj,
         max_clique_groups,
      )
   } else {
      (ub, ub)
   };

   if root_val <= lb {
      return IslandSolveResult {
         cap_c: root_val,
         ops_used: 1,
         stop_reason: "lb_root",
         top_depth: 0,
         top_alive_rows: n,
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
         stop_reason: "no_active_mkt",
         top_depth: 0,
         top_alive_rows: n,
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
   let mut stop_reason: &'static str = "ops_budget";

   while ops_used < ops_budget {
      let Some(cur) = heap.pop() else {
         stop_reason = "empty_heap";
         break;
      };
      if cur.leaf_val <= lb {
         stop_reason = "lb";
         heap.push(cur);
         break;
      }
      if cur.depth + 3 > max_stack_depth {
         stop_reason = "depth";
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
         stop_reason = "no_split";
         heap.push(cur);
         break;
      };

      let mm = &active_mkts[mi];
      let emit_push = mm.has_push && mm.has_other_on_result;
      let num_children = (mm.num_sides as usize) + 1 + usize::from(emit_push);
      ops_used += num_children;

      let mut push_child = |cf: BitMask, cs: BitMask, d: usize| {
         let (val, raw) = if max_clique_groups > 0 && n <= 512 {
            eval_leaf_with_cliques(
               &cf,
               &cs,
               island_rows,
               rows,
               &grosses,
               &stakes,
               &conflict_adj,
               max_clique_groups,
            )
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

      // Push Side children FIRST (depth + 0, depth + 1, ...), then Push/Cancel LAST so
      // tiny Cancel/Push leaves pop FIRST and close immediately in 1 LeafSum op!
      let mut child_idx = 0usize;
      for s in (0..(mm.num_sides as usize)).rev() {
         let sf = cur.full_mask.and(&mm.side_survive[s]);
         let ss = cur.stake_mask.clone();
         push_child(sf, ss, cur.depth + child_idx);
         child_idx += 1;
      }

      if emit_push {
         let pf = cur.full_mask.and_not(&mm.mkt_touch);
         let ps = cur.stake_mask.or_and(&cur.full_mask, &mm.mkt_touch);
         push_child(pf, ps, cur.depth + child_idx);
         child_idx += 1;
      }

      {
         let cf = cur.full_mask.and_not(&mm.result_touch);
         let cs = cur.stake_mask.or_and(&cur.full_mask, &mm.result_touch);
         push_child(cf, cs, cur.depth + child_idx);
      }
   }

   let top = heap.pop().unwrap();
   let top_alive_rows: usize = top.full_mask.words.iter().map(|w| w.count_ones() as usize).sum();
   IslandSolveResult {
      cap_c: top.leaf_val,
      ops_used,
      stop_reason,
      top_depth: top.depth,
      top_alive_rows,
   }
}

struct Cluster {
   rows: Vec<usize>,
   cap_c: u64,
   ops_used: usize,
   stop_reason: &'static str,
   top_depth: usize,
   top_alive_rows: usize,
   mkt_sides: HashMap<usize, u8>, // bitmask of sides present in this cluster
}

impl Cluster {
   fn build(
      island_rows: Vec<usize>,
      rows: &[RowData],
      markets: &[MarketMeta],
      ops_budget: usize,
      max_stack_depth: usize,
      max_clique_groups: usize,
   ) -> Self {
      let res = solve_island_bf(
         &island_rows,
         rows,
         markets,
         ops_budget,
         max_stack_depth,
         max_clique_groups,
      );
      let mut mkt_sides: HashMap<usize, u8> = HashMap::new();
      for &ri in &island_rows {
         for &(gm, s) in &rows[ri].legs {
            if s < 8 {
               *mkt_sides.entry(gm).or_insert(0) |= 1u8 << s;
            }
         }
      }
      Self {
         rows: island_rows,
         cap_c: res.cap_c,
         ops_used: res.ops_used,
         stop_reason: res.stop_reason,
         top_depth: res.top_depth,
         top_alive_rows: res.top_alive_rows,
         mkt_sides,
      }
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

/// Hybrid Packer:
/// 1. Seed single-event clusters (all rows touching ONLY 1 event -> exact single-event netting).
/// 2. Pairwise/Small balanced-payout pivot clusters on remaining rows (small seeds of <= 16 rows
///    so every pair of opposing heavy rows starts together without bloating into 150-market soup).
/// 3. Multi-round parallel greedy island merging: merge any two clusters with `|a| + |b| <= max_island_rows`
///    that share opposing markets and strictly reduce `cap_c`, prioritizing highest savings!
fn estimate_island_ceiling_gross(island_rows: &[usize], rows: &[RowData], markets: &[MarketMeta]) -> u64 {
   if island_rows.len() <= 1 {
      return island_rows.iter().map(|&ri| rows[ri].gross).sum();
   }
   // Collect markets touched by this island
   let mut mkt_to_local: HashMap<usize, usize> = HashMap::new();
   let mut local_mkts: Vec<usize> = Vec::new();
   for &ri in island_rows {
      for &(gm, _) in &rows[ri].legs {
         if !mkt_to_local.contains_key(&gm) {
            let idx = local_mkts.len();
            mkt_to_local.insert(gm, idx);
            local_mkts.push(gm);
         }
      }
   }
   if local_mkts.is_empty() {
      return island_rows.iter().map(|&ri| rows[ri].gross).sum();
   }
   let mut mkt_rows: Vec<Vec<usize>> = vec![Vec::new(); local_mkts.len()];
   let mut row_bindings: Vec<Vec<(usize, u8)>> = Vec::with_capacity(island_rows.len());
   for (li, &ri) in island_rows.iter().enumerate() {
      let mut b = Vec::new();
      for &(gm, s) in &rows[ri].legs {
         let lm = mkt_to_local[&gm];
         b.push((lm, s));
         mkt_rows[lm].push(li);
      }
      row_bindings.push(b);
   }
   // 5 restarts of coordinate ascent over independent market outcomes (upper bound on worst-case
   // payout = lower bound on savings; actually this is a REAL outcome under independent markets,
   // matching SplitMarket semantics!).
   let mut rng: u64 = 0x9e37_79b9_7f4a_7c15 ^ (island_rows.len() as u64);
   let mut next_u64 = || {
      rng ^= rng << 13;
      rng ^= rng >> 7;
      rng ^= rng << 17;
      rng
   };
   let mut best = 0u64;
   let mut assign = vec![0u8; local_mkts.len()];
   for restart in 0..5 {
      for (lm, &gm) in local_mkts.iter().enumerate() {
         let ns = markets[gm].num_sides.max(1) as u64;
         assign[lm] = if restart == 0 { 0 } else { (next_u64() % ns) as u8 };
      }
      let mut alive = vec![false; island_rows.len()];
      let mut cur = 0u64;
      for li in 0..island_rows.len() {
         let w = row_bindings[li].iter().all(|&(lm, s)| assign[lm] == s);
         alive[li] = w;
         if w {
            cur = cur.saturating_add(rows[island_rows[li]].gross);
         }
      }
      for _pass in 0..4 {
         let mut improved = false;
         for (lm, &gm) in local_mkts.iter().enumerate() {
            let ns = markets[gm].num_sides;
            let orig = assign[lm];
            let mut best_s = orig;
            let mut best_d: i128 = 0;
            for cand in 0..ns {
               if cand == orig {
                  continue;
               }
               assign[lm] = cand;
               let mut d: i128 = 0;
               for &li in &mkt_rows[lm] {
                  let w = row_bindings[li].iter().all(|&(m2, s2)| assign[m2] == s2);
                  let g = rows[island_rows[li]].gross as i128;
                  if w && !alive[li] {
                     d += g;
                  } else if !w && alive[li] {
                     d -= g;
                  }
               }
               if d > best_d {
                  best_d = d;
                  best_s = cand;
               }
            }
            if best_d > 0 {
               assign[lm] = best_s;
               for &li in &mkt_rows[lm] {
                  alive[li] = row_bindings[li].iter().all(|&(m2, s2)| assign[m2] == s2);
               }
               cur = (cur as i128 + best_d) as u64;
               improved = true;
            } else {
               assign[lm] = orig;
            }
         }
         if !improved {
            break;
         }
      }
      if cur > best {
         best = cur;
      }
   }
   best
}

fn solve_hybrid(
   rows: &[RowData],
   markets: &[MarketMeta],
   max_island_rows: usize,
   ops_budget: usize,
   max_stack_depth: usize,
   max_clique_groups: usize,
) -> (u64, usize, usize) {
   let n = rows.len();
   let mut used = vec![false; n];
   let mut initial_groups: Vec<Vec<usize>> = Vec::new();

   // Step 1: Single-event rows bucketed by event
   let mut single_ev: HashMap<EventKey, Vec<usize>> = HashMap::new();
   for (ri, r) in rows.iter().enumerate() {
      if r.events.len() == 1 {
         single_ev.entry(r.events[0]).or_default().push(ri);
      }
   }
   for (_ev, mut list) in single_ev {
      if list.len() >= 2 {
         list.sort_by(|&a, &b| rows[b].gross.cmp(&rows[a].gross));
         for chunk in list.chunks(max_island_rows) {
            for &ri in chunk {
               used[ri] = true;
            }
            initial_groups.push(chunk.to_vec());
         }
      }
   }

   // Step 2: Balanced-payout small pivot seeds (cap seed size at min(max_island_rows, 24))
   let mut mkt_side_rows: Vec<Vec<Vec<usize>>> = markets
      .iter()
      .map(|m| vec![Vec::new(); m.num_sides as usize])
      .collect();
   for (ri, r) in rows.iter().enumerate() {
      if used[ri] {
         continue;
      }
      for &(gm, side) in &r.legs {
         let s = side as usize;
         if s < mkt_side_rows[gm].len() {
            mkt_side_rows[gm][s].push(ri);
         }
      }
   }
   for sides in &mut mkt_side_rows {
      for list in sides {
         list.sort_by(|&a, &b| rows[b].gross.cmp(&rows[a].gross));
      }
   }

   let seed_cap = max_island_rows.min(24);
   loop {
      let mut best_mkt: Option<usize> = None;
      let mut best_cancel: u64 = 0;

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
            if cancel > best_cancel {
               best_cancel = cancel;
               best_mkt = Some(gm);
            }
         }
      }

      let Some(pivot) = best_mkt else {
         break;
      };

      let ns = mkt_side_rows[pivot].len();
      let mut cursors = vec![0usize; ns];
      let mut side_sums = vec![0u64; ns];
      let mut island: Vec<usize> = Vec::with_capacity(seed_cap);

      while island.len() < seed_cap {
         let mut pick_s: Option<usize> = None;
         let mut min_sum = u64::MAX;
         for s in 0..ns {
            while cursors[s] < mkt_side_rows[pivot][s].len()
               && used[mkt_side_rows[pivot][s][cursors[s]]]
            {
               cursors[s] += 1;
            }
            if cursors[s] < mkt_side_rows[pivot][s].len() && side_sums[s] < min_sum {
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
               while c < mkt_side_rows[pivot][k].len() && used[mkt_side_rows[pivot][k][c]] {
                  c += 1;
               }
               c < mkt_side_rows[pivot][k].len()
            })
            .count();
         if active_remaining < 2 && side_sums[s] > 0 {
            let max_s = *side_sums.iter().max().unwrap_or(&0);
            if side_sums[s] >= max_s {
               break;
            }
         }
         let ri = mkt_side_rows[pivot][s][cursors[s]];
         cursors[s] += 1;
         used[ri] = true;
         side_sums[s] = side_sums[s].saturating_add(rows[ri].gross);
         island.push(ri);
      }

      if island.len() >= 2 {
         initial_groups.push(island);
      } else {
         if let Some(&ri) = island.first() {
            used[ri] = false;
         }
         break;
      }
   }

   // Also add any remaining singletons as 1-row clusters so Step 3 can absorb them into opposing islands!
   for ri in 0..n {
      if !used[ri] {
         initial_groups.push(vec![ri]);
      }
   }

   // Solve initial clusters in parallel
   let mut clusters: Vec<Cluster> = par_map(&initial_groups, |g| {
      Cluster::build(
         g.clone(),
         rows,
         markets,
         ops_budget,
         max_stack_depth,
         max_clique_groups,
      )
   });

   // Step 3: Multi-round parallel greedy island merging!
   for _round in 0..120 {
      let nc = clusters.len();
      if nc < 2 {
         break;
      }

      // Build `market -> Vec<(cluster_idx, side_mask)>`
      let mut mkt_to_clusters: HashMap<usize, Vec<(usize, u8)>> = HashMap::new();
      for (ci, c) in clusters.iter().enumerate() {
         for (&gm, &sm) in &c.mkt_sides {
            mkt_to_clusters.entry(gm).or_default().push((ci, sm));
         }
      }

      // Score candidate opposing pairs `(i, j)` by `min(cap_i, cap_j)` (upper bound on merge savings)
      let mut pair_opp_count: HashMap<(usize, usize), usize> = HashMap::new();
      for list in mkt_to_clusters.values() {
         if list.len() < 2 {
            continue;
         }
         // Sort by cluster cap_c descending and cap scan at top 40 clusters per market
         let mut sorted = list.clone();
         sorted.sort_by(|a, b| clusters[b.0].cap_c.cmp(&clusters[a.0].cap_c));
         sorted.truncate(40);
         for a in 0..sorted.len() {
            let (ci, sm_i) = sorted[a];
            for b in (a + 1)..sorted.len() {
               let (cj, sm_j) = sorted[b];
               // Opposing iff `(sm_i | sm_j)` has >= 2 bits AND `sm_i != sm_j` (or both have >= 2)
               if (sm_i | sm_j).count_ones() >= 2 && (sm_i != sm_j || sm_i.count_ones() >= 2) {
                  if clusters[ci].rows.len() + clusters[cj].rows.len() <= max_island_rows {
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
         .map(|((i, j), opp)| (i, j, clusters[i].cap_c.min(clusters[j].cap_c), opp))
         .collect();
      cand_pairs.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| b.3.cmp(&a.3)));
      cand_pairs.truncate(256);

      // Probe all top 128 candidate merges in parallel!
      let probes: Vec<Option<(usize, usize, Cluster, u64)>> = par_map(&cand_pairs, |&(i, j, _, _)| {
         let sum_cap = clusters[i].cap_c.saturating_add(clusters[j].cap_c);
         let mut merged_rows = Vec::with_capacity(clusters[i].rows.len() + clusters[j].rows.len());
         merged_rows.extend_from_slice(&clusters[i].rows);
         merged_rows.extend_from_slice(&clusters[j].rows);
         let merged = Cluster::build(
            merged_rows,
            rows,
            markets,
            ops_budget,
            max_stack_depth,
            max_clique_groups,
         );
         if merged.cap_c < sum_cap {
            let sav = sum_cap - merged.cap_c;
            Some((i, j, merged, sav))
         } else {
            None
         }
      });

      let mut winners: Vec<(usize, usize, Cluster, u64)> = probes.into_iter().flatten().collect();
      if winners.is_empty() {
         break;
      }
      winners.sort_by(|a, b| b.3.cmp(&a.3));

      // Greedily apply disjoint profitable merges in one batch!
      let mut merged_flag = vec![false; nc];
      let mut next_clusters: Vec<Cluster> = Vec::with_capacity(nc);
      let mut merges_done = 0usize;
      for (i, j, merged_c, _sav) in winners {
         if !merged_flag[i] && !merged_flag[j] {
            merged_flag[i] = true;
            merged_flag[j] = true;
            next_clusters.push(merged_c);
            merges_done += 1;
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
   }

   let mut total_c = 0u64;
   let mut num_islands = 0usize;
   let mut total_ops = 0usize;
   let mut trivial_rows = 0usize;
   for c in &clusters {
      total_c = total_c.saturating_add(c.cap_c);
      if c.ops_used == 1 && c.rows.len() == 1 {
         trivial_rows += 1;
      } else {
         num_islands += 1;
         total_ops += c.ops_used;
      }
   }
   if trivial_rows > 0 {
      let batches = (trivial_rows + max_island_rows - 1) / max_island_rows;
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

#[derive(Debug, Deserialize)]
struct SliceEntry {
   mm_id: String,
   base_mm: String,
   window_min: usize,
   slice_idx: usize,
   path: String,
   unique_rows: usize,
}

fn run_slices(slices_dir: &PathBuf) -> Result<(), String> {
   let manifest_path = slices_dir.join("manifest.json");
   let manifest_raw = fs::read_to_string(&manifest_path).map_err(|e| format!("{e}"))?;
   let manifest: Vec<SliceEntry> = serde_json::from_str(&manifest_raw).map_err(|e| format!("{e}"))?;

   // Group by (base_mm, window_min)
   let mut grouped: Vec<((String, usize), Vec<SliceEntry>)> = Vec::new();
   for entry in manifest {
      let key = (entry.base_mm.clone(), entry.window_min);
      if let Some((_, list)) = grouped.iter_mut().find(|(k, _)| *k == key) {
         list.push(entry);
      } else {
         grouped.push((key, vec![entry]));
      }
   }

   println!(
      "{:<10} {:<6} {:<6} {:<8} {:<8} {:<12} {:<12} {:<9} {:<9} {:<9}",
      "mm_id", "win", "slices", "avg_row", "max_row", "naive_mm", "spamm_mm", "saved_%", "avg_ms", "tot_ms"
   );

   for ((base_mm, win_min), slices) in grouped {
      let mut sum_stake = 0u64;
      let mut sum_res = 0u64;
      let mut sum_mm = 0u64;
      let mut sum_rows = 0usize;
      let mut max_rows = 0usize;
      let mut tot_ms = 0u128;

      for s in &slices {
         let _ = (&s.mm_id, s.slice_idx, s.unique_rows);
         let (rows, markets, stake, res) = load_tsv(&s.path)?;
         sum_rows += rows.len();
         if rows.len() > max_rows {
            max_rows = rows.len();
         }
         sum_stake += stake;
         sum_res += res;

         let t0 = Instant::now();
         let (total_c, _isl, _ops) = solve_hybrid(&rows, &markets, 256, 1024, 24, 8);
         tot_ms += t0.elapsed().as_millis();
         sum_mm += total_c.saturating_sub(stake);
      }

      let _ = sum_stake;
      let saved = if sum_res > 0 {
         ((sum_res.saturating_sub(sum_mm)) as f64 / sum_res as f64) * 100.0
      } else {
         0.0
      };
      println!(
         "{:<10} {:<6} {:<6} {:<8} {:<8} ${:<11.0} ${:<11.0} {:<8.2}% {:<9} {:<9}",
         base_mm,
         format!("{}m", win_min),
         slices.len(),
         sum_rows / slices.len().max(1),
         max_rows,
         sum_res as f64 / USDC_SCALE,
         sum_mm as f64 / USDC_SCALE,
         saved,
         tot_ms / (slices.len().max(1) as u128),
         tot_ms
      );
   }
   Ok(())
}

fn main() -> Result<(), String> {
   let args: Vec<String> = env::args().collect();
   if args.get(1).map(|s| s.as_str()) == Some("--slices") {
      let dir = args
         .get(2)
         .map(PathBuf::from)
         .unwrap_or_else(|| PathBuf::from("../data/slices"));
      return run_slices(&dir);
   }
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
         "{:<9} {:<8} {:<7} {:<8} {:<10} {:<14} {:<9} {:<8}",
         "max_rows", "ops_cap", "cliques", "islands", "tot_ops", "spamm_mm_usd", "saved_%", "time_ms"
      );

      let configs = [
         (128usize, 1024usize, 24usize),
         (256, 1024, 24),
         (256, 2048, 24),
      ];

      for &(k, ops, depth) in &configs {
         let t0 = Instant::now();
         let (total_c, islands, tot_ops) = solve_hybrid(&rows, &markets, k, ops, depth, 8);
         let ms = t0.elapsed().as_millis();
         let mm_c = total_c.saturating_sub(total_stake);
         let saved = ((total_reserved.saturating_sub(mm_c)) as f64 / total_reserved as f64) * 100.0;
         println!(
            "{:<9} {:<8} {:<7} {:<8} {:<10} ${:<13.0} {:<8.2}% {:<8}",
            k,
            ops,
            depth,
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
