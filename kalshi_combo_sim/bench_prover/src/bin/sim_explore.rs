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
use spamm_aggregator::state::{EventId, split_market_info};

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

#[derive(Clone, Debug)]
struct RowData {
   stake: u64,
   gross: u64,
   legs: Vec<(usize, u8)>,
   events: Vec<(u8, [u8; 11])>,
}

#[derive(Clone, Debug)]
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
   fn get(&self, i: usize) -> bool {
      (self.words[i >> 6] & (1u64 << (i & 63))) != 0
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
   sum: u64,
   depth: usize,
   full_mask: BitMask,
   stake_mask: BitMask,
}

impl PartialEq for HeapLeaf {
   fn eq(&self, other: &Self) -> bool {
      self.sum == other.sum && self.depth == other.depth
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
      self.sum.cmp(&other.sum).then_with(|| other.depth.cmp(&self.depth))
   }
}

struct IslandSolveResult {
   cap_c: u64,
   ops_used: usize,
   max_depth_hit: usize,
   bottleneck_full: BitMask,
}

fn solve_island_bf(
   island_rows: &[usize],
   rows: &[RowData],
   markets: &[MarketMeta],
   ops_budget: usize,
   max_stack_depth: usize,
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

   let root_full = BitMask::all_ones(n, n_words);
   let root_stake = BitMask::zero(n_words);

   if n <= 1 || ops_budget <= 1 {
      return IslandSolveResult {
         cap_c: ub,
         ops_used: 1,
         max_depth_hit: 0,
         bottleneck_full: root_full,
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
         cap_c: ub,
         ops_used: 1,
         max_depth_hit: 0,
         bottleneck_full: root_full,
      };
   }

   let mut heap: BinaryHeap<HeapLeaf> = BinaryHeap::new();
   heap.push(HeapLeaf {
      sum: ub,
      depth: 0,
      full_mask: root_full,
      stake_mask: root_stake,
   });
   let mut ops_used = 1usize;
   let mut max_depth_hit = 0usize;

   while ops_used < ops_budget {
      let Some(cur) = heap.pop() else {
         break;
      };
      if cur.sum <= lb || cur.depth + 3 > max_stack_depth {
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
            if c_sum < cur.sum {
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
            if c_sum < cur.sum {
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
            if c_sum < cur.sum {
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

      let mut child_idx = 0usize;
      {
         let cf = cur.full_mask.and_not(&mm.result_touch);
         let cs = cur.stake_mask.or_and(&cur.full_mask, &mm.result_touch);
         let sum = cf.sum_weights(&grosses).saturating_add(cs.sum_weights(&stakes));
         let d = cur.depth + child_idx;
         if d > max_depth_hit {
            max_depth_hit = d;
         }
         heap.push(HeapLeaf {
            sum,
            depth: d,
            full_mask: cf,
            stake_mask: cs,
         });
         child_idx += 1;
      }

      if emit_push {
         let pf = cur.full_mask.and_not(&mm.mkt_touch);
         let ps = cur.stake_mask.or_and(&cur.full_mask, &mm.mkt_touch);
         let sum = pf.sum_weights(&grosses).saturating_add(ps.sum_weights(&stakes));
         let d = cur.depth + child_idx;
         if d > max_depth_hit {
            max_depth_hit = d;
         }
         heap.push(HeapLeaf {
            sum,
            depth: d,
            full_mask: pf,
            stake_mask: ps,
         });
         child_idx += 1;
      }

      for s in (0..(mm.num_sides as usize)).rev() {
         let sf = cur.full_mask.and(&mm.side_survive[s]);
         let ss = cur.stake_mask.clone();
         let sum = sf.sum_weights(&grosses).saturating_add(ss.sum_weights(&stakes));
         let d = cur.depth + child_idx;
         if d > max_depth_hit {
            max_depth_hit = d;
         }
         heap.push(HeapLeaf {
            sum,
            depth: d,
            full_mask: sf,
            stake_mask: ss,
         });
         child_idx += 1;
      }
   }

   let top = heap.pop().unwrap();
   IslandSolveResult {
      cap_c: top.sum,
      ops_used,
      max_depth_hit,
      bottleneck_full: top.full_mask,
   }
}

/// Strategy 2: Compact Event-Cluster + Iterative Multi-Pivot Splitting
/// Step 1: Group rows sharing exact single-event or small event-sets (<= 2 events) first.
/// Step 2: For remaining multi-event rows, build compact islands of size `<= max_island_rows`
/// by picking the highest-cancellation pivot market `M` and ONLY adding opposing rows on `M`
/// (up to `max_island_rows`, balanced by payout on Side 0 vs Side 1 — NOT deleting `M` until exhausted!).
/// Step 3: Within each pivot island, also try greedy merge of small islands sharing events.
fn pack_pivot_balanced(
   rows: &[RowData],
   markets: &[MarketMeta],
   max_island_rows: usize,
   ops_budget: usize,
   max_stack_depth: usize,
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
   for sides in &mut mkt_side_rows {
      for list in sides {
         list.sort_by(|&a, &b| rows[b].gross.cmp(&rows[a].gross));
      }
   }

   let mut total_c = 0u64;
   let mut num_islands = 0usize;
   let mut total_ops = 0usize;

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

      // Balance PAYOUT across sides (always pick from the side with the SMALLEST current sum!)
      // so we don't waste 128 slots on $1 rows against $50k rows!
      let ns = mkt_side_rows[pivot].len();
      let mut cursors = vec![0usize; ns];
      let mut side_sums = vec![0u64; ns];
      let mut island: Vec<usize> = Vec::with_capacity(max_island_rows);

      while island.len() < max_island_rows {
         // Pick the side with the lowest current sum that still has unused rows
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
         // If one side is completely exhausted and we already have >= 2 sides, STOP!
         // Don't stuff extra un-cancellable rows from the heavy side into this island —
         // leave them free to cancel on ANOTHER market!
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
            // Only allow if this side is strictly smaller than the max side (still cancelling!)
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

      if island.len() < 2 {
         if let Some(&ri) = island.first() {
            used[ri] = false;
         }
         break;
      }

      let res = solve_island_bf(&island, rows, markets, ops_budget, max_stack_depth);
      total_c = total_c.saturating_add(res.cap_c);
      num_islands += 1;
      total_ops += res.ops_used;
   }

   let mut rem_count = 0usize;
   let mut rem_sum = 0u64;
   for (ri, r) in rows.iter().enumerate() {
      if !used[ri] {
         rem_sum = rem_sum.saturating_add(r.gross);
         rem_count += 1;
      }
   }
   if rem_count > 0 {
      let leaf_islands = (rem_count + max_island_rows - 1) / max_island_rows;
      total_c = total_c.saturating_add(rem_sum);
      num_islands += leaf_islands;
      total_ops += leaf_islands;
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
      let mut row_evs = Vec::new();
      for l in 0..(row.num_legs as usize) {
         let leg = book.legs[start + l];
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

      // Test 1: Single giant island (all rows at once!) if <= 2000 rows, sweeping ops_cap & stack_depth
      if rows.len() <= 2000 {
         println!("\n--- [A] SINGLE GIANT ISLAND (all {} rows in 1 island) ---", rows.len());
         let all_idx: Vec<usize> = (0..rows.len()).collect();
         for &depth in &[24usize, 48] {
            for &ops in &[1024usize, 4096, 16384, 65536] {
               let t0 = Instant::now();
               let res = solve_island_bf(&all_idx, &rows, &markets, ops, depth);
               let ms = t0.elapsed().as_millis();
               let mm_c = res.cap_c.saturating_sub(total_stake);
               let saved = ((total_reserved.saturating_sub(mm_c)) as f64 / total_reserved as f64) * 100.0;
               println!(
                  "depth={:<2} ops_cap={:<6} ops_used={:<6} max_d={:<2} spamm_mm=${:<10.0} saved={:.2}% ({}ms)",
                  depth, ops, res.ops_used, res.max_depth_hit, mm_c as f64 / USDC_SCALE, saved, ms
               );
            }
         }
      }

      // Test 2: Balanced-Payout Pivot Packing (NOT abandoning leftover heavy-side rows!)
      println!("\n--- [B] BALANCED-PAYOUT PIVOT PACKING ---");
      println!(
         "{:<10} {:<8} {:<8} {:<10} {:<14} {:<9} {:<8}",
         "max_rows", "ops_cap", "islands", "tot_ops", "spamm_mm_usd", "saved_%", "time_ms"
      );
      for &k in &[32usize, 64, 128, 256, 512, 1024] {
         for &ops in &[512usize, 1024, 2048] {
            if k >= 512 && ops < 1024 {
               continue;
            }
            let t0 = Instant::now();
            let (total_c, islands, tot_ops) = pack_pivot_balanced(&rows, &markets, k, ops, 24);
            let ms = t0.elapsed().as_millis();
            let mm_c = total_c.saturating_sub(total_stake);
            let saved = ((total_reserved.saturating_sub(mm_c)) as f64 / total_reserved as f64) * 100.0;
            println!(
               "{:<10} {:<8} {:<8} {:<10} ${:<13.0} {:<8.2}% {:<8}",
               k,
               ops,
               islands,
               tot_ops,
               mm_c as f64 / USDC_SCALE,
               saved,
               ms
            );
         }
      }
   }

   Ok(())
}
