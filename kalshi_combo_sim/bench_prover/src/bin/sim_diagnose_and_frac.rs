use std::collections::HashMap;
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

#[derive(Clone)]
struct RowData {
   stake: u64,
   gross: u64,
   legs: Vec<(usize, u8)>, // (global_market_id, side)
}

#[derive(Clone)]
struct MarketMeta {
   num_sides: u8,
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
      for l in 0..(row.num_legs as usize) {
         let leg = book.legs[start + l];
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
         let gm = if let Some(&id) = mkt_map.get(&key) {
            id
         } else {
            let id = markets.len();
            mkt_map.insert(key, id);
            markets.push(MarketMeta {
               num_sides: info.num_sides,
            });
            id
         };
         row_legs.push((gm, leg.side));
      }
      rows_out.push(RowData {
         stake: row.stake,
         gross: row.stake.saturating_add(row.reserved_profit),
         legs: row_legs,
      });
   }

   Ok((rows_out, markets, total_stake, total_reserved))
}

/// Test 1: Pure 1-Market Fractional Row-Splitting (literally depth-1 SplitMarket islands!).
/// Every row `i` starts with remaining uncovered gross payout `rem[i] = rows[i].gross` (and
/// remaining stake `rem_stake[i] = rows[i].stake`, proportional to `rem[i] / gross[i]`).
/// Repeatedly pick the market `m` with the largest cancellable remaining payout (`total - max_side`),
/// take opposing slices of EQUAL gross payout `d` from Side 0 and Side 1 (or 3-way), and emit a
/// depth-1 `SplitMarket` island whose cap is `max(d, cancel_stake)`!
/// Notice:
/// - Soundness: for every row `i`, sum of covered fractions across islands == 1.0!
/// - Every island is a SINGLE `SplitMarket` (depth 1, 4 ops)!
/// - We also track how many fractional chunks / islands it uses!
fn sim_fractional_depth1(rows: &[RowData], markets: &[MarketMeta]) -> (f64, usize, usize) {
   let n = rows.len();
   let mut rem_gross: Vec<f64> = rows.iter().map(|r| r.gross as f64).collect();
   let stake_ratio: Vec<f64> = rows
      .iter()
      .map(|r| if r.gross > 0 { r.stake as f64 / r.gross as f64 } else { 0.0 })
      .collect();

   let mut mkt_side_rows: Vec<Vec<Vec<usize>>> = markets
      .iter()
      .map(|m| vec![Vec::new(); m.num_sides as usize])
      .collect();
   for (ri, r) in rows.iter().enumerate() {
      for &(gm, s) in &r.legs {
         if (s as usize) < mkt_side_rows[gm].len() {
            mkt_side_rows[gm][s as usize].push(ri);
         }
      }
   }

   // Sort each side list by gross descending
   for sides in &mut mkt_side_rows {
      for list in sides {
         list.sort_by(|&a, &b| rows[b].gross.cmp(&rows[a].gross));
      }
   }

   let mut total_c = 0.0f64;
   let mut num_islands = 0usize;
   let mut total_row_refs = 0usize;

   loop {
      // Find market with largest remaining cancellable payout
      let mut best_mkt: Option<usize> = None;
      let mut best_cancel = 0.0f64;

      for (gm, sides) in mkt_side_rows.iter().enumerate() {
         let mut tot = 0.0f64;
         let mut mx = 0.0f64;
         let mut active = 0usize;
         for list in sides {
            let mut s_sum = 0.0f64;
            for &ri in list {
               if rem_gross[ri] > 1.0 {
                  s_sum += rem_gross[ri];
               }
            }
            if s_sum > 1.0 {
               active += 1;
               tot += s_sum;
               if s_sum > mx {
                  mx = s_sum;
               }
            }
         }
         if active >= 2 {
            let cancel = tot - mx;
            if cancel > best_cancel {
               best_cancel = cancel;
               best_mkt = Some(gm);
            }
         }
      }

      let Some(gm) = best_mkt else {
         break;
      };
      if best_cancel < 100.0 {
         break;
      }

      // Compute available sum on each side of `gm`
      let ns = mkt_side_rows[gm].len();
      let mut side_avail: Vec<(usize, f64)> = (0..ns)
         .map(|s| {
            let sum: f64 = mkt_side_rows[gm][s].iter().map(|&ri| rem_gross[ri]).sum();
            (s, sum)
         })
         .filter(|&(_, sum)| sum > 1.0)
         .collect();
      if side_avail.len() < 2 {
         break;
      }
      // Sort sides descending by available sum; the 2nd largest side determines the matched amount `match_amt`!
      side_avail.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap());
      let match_amt = side_avail[1].1;

      // Consume `min(avail_s, match_amt)` from each active side!
      let mut cancel_stake = 0.0f64;
      let mut island_refs = 0usize;
      for &(s, avail) in &side_avail {
         let mut need = avail.min(match_amt);
         for &ri in &mkt_side_rows[gm][s] {
            if need <= 1e-6 {
               break;
            }
            if rem_gross[ri] <= 1e-6 {
               continue;
            }
            let take = rem_gross[ri].min(need);
            rem_gross[ri] -= take;
            need -= take;
            cancel_stake += take * stake_ratio[ri];
            island_refs += 1;
         }
      }

      // Exact depth-1 SplitMarket cap = max(match_amt, cancel_stake)
      let cap = match_amt.max(cancel_stake);
      total_c += cap;
      num_islands += 1;
      total_row_refs += island_refs;
   }

   // Add all remaining uncovered gross payout as LeafSum
   let mut rem_sum = 0.0f64;
   let mut rem_rows = 0usize;
   for &rg in &rem_gross {
      if rg > 1e-6 {
         rem_sum += rg;
         rem_rows += 1;
      }
   }
   total_c += rem_sum;
   total_row_refs += rem_rows;

   (total_c, num_islands, total_row_refs)
}

/// Test 2: Fractional Depth-1 + Iterative Pairwise-Event (2-Market) Fractional Cover!
/// Even better: what is the EXACT LP lower bound for ANY depth-1 SplitMarket fractional cover?
/// Actually, notice: greedy highest-cancellation-first already gives a super tight achievable
/// fractional depth-1 cover, AND we can also do a simple 2nd pass:
/// What if instead of taking ALL of `match_amt` greedily on 1 market, we check how much
/// *single-market* fractional splitting alone achieves vs *true_ceiling*!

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

   println!(
      "{:<10} {:<6} {:<12} {:<12} {:<9} {:<8} {:<10} {:<8}",
      "mm_id", "rows", "naive_mm", "frac_d1_mm", "saved_%", "islands", "row_refs", "time_ms"
   );

   for entry in manifest {
      if let Some(ref target) = only_mm {
         if &entry.mm_id != target {
            continue;
         }
      }
      let (rows, markets, total_stake, total_reserved) = load_tsv(&entry.path)?;
      let t0 = Instant::now();
      let (total_c, islands, row_refs) = sim_fractional_depth1(&rows, &markets);
      let ms = t0.elapsed().as_millis();
      let mm_c = (total_c - total_stake as f64).max(0.0);
      let saved = if total_reserved > 0 {
         ((total_reserved as f64 - mm_c) / total_reserved as f64) * 100.0
      } else {
         0.0
      };
      println!(
         "{:<10} {:<6} ${:<11.0} ${:<11.0} {:<8.2}% {:<8} {:<10} {:<8}",
         entry.mm_id,
         rows.len(),
         total_reserved as f64 / USDC_SCALE,
         mm_c / USDC_SCALE,
         saved,
         islands,
         row_refs,
         ms
      );
   }

   Ok(())
}
