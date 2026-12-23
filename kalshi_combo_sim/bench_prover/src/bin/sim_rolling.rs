use std::collections::{HashMap, HashSet};
use std::env;
use std::fs::File;
use std::io::{BufRead, BufReader, BufWriter, Write};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::thread;
use std::time::Instant;

use pinocchio::Address;
use portfolio_prover::{
   BookMirror, DeltaEvent, FinderConfig, MirrorLegInput, find_portfolio_proof_with_config,
};
use spamm_aggregator::state::EventId;

const USDC_SCALE: f64 = 1_000_000.0;
const ODDS_SCALE: u32 = 10_000;
const PLACEHOLDER_OP: Address = Address::new_from_array([7u8; 32]);

#[derive(Clone)]
struct FillRecord {
   created_ms: i64,
   settle_ms: i64,
   kind: u8,
   is_combo: bool,
   stake: u64,
   reserved: u64,
   legs: Vec<MirrorLegInput>,
   key: String,
}

#[derive(Default)]
struct DayStats {
   ticks: usize,
   sum_naive: f64,
   sum_kalshi: f64,
   sum_spamm: f64,
   peak_naive: f64,
   peak_kalshi: f64,
   peak_spamm: f64,
   peak_rows: usize,
}

fn load_fills(path: &str) -> Result<Vec<FillRecord>, String> {
   let file = File::open(path).map_err(|e| format!("open {path}: {e}"))?;
   let reader = BufReader::new(file);
   let mut out = Vec::new();

   for line in reader.lines() {
      let line = line.map_err(|e| format!("read line: {e}"))?;
      if line.is_empty() {
         continue;
      }
      let mut p = line.split('\t');
      let created_ms: i64 = p.next().ok_or("created_ms")?.parse().map_err(|e| format!("{e}"))?;
      let settle_ms: i64 = p.next().ok_or("settle_ms")?.parse().map_err(|e| format!("{e}"))?;
      let kind: u8 = p.next().ok_or("kind")?.parse().map_err(|e| format!("{e}"))?;
      let is_combo: bool = p.next().ok_or("is_combo")? == "1";
      let stake: u64 = p.next().ok_or("stake")?.parse().map_err(|e| format!("{e}"))?;
      let reserved: u64 = p.next().ok_or("reserved")?.parse().map_err(|e| format!("{e}"))?;
      let legs_str = p.next().ok_or("legs")?;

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

      let key = format!("{kind}|{legs_str}");
      out.push(FillRecord {
         created_ms,
         settle_ms,
         kind,
         is_combo,
         stake,
         reserved,
         legs,
         key,
      });
   }
   Ok(out)
}

/// Compute Kalshi Collateral Return MM collateral on the currently open fills:
/// - Singles on 2-way ML (`mkt=0`) / 3-way 1X2 (`mkt=1`) / DC (`mkt=5`): exact worst-case across outcomes
/// - Singles on exact same `(event, player, mkt, period)` for spreads/totals/props: binary `max(side0, side1)`
/// - Combos: zero cross-combo or combo-vs-single netting (`reserved_profit` full).
fn compute_kalshi_cr_mm(open_fills: &[&FillRecord]) -> u64 {
   let mut combo_res = 0u64;
   // (sport, league, event, period) -> [home_gross, away_gross, draw_gross] + total_stake
   let mut game_ml: HashMap<(u8, u16, u64, u8), ([u64; 3], u64)> = HashMap::new();
   // (sport, league, event, player, mkt, period) -> ([side0_gross, side1_gross], total_stake)
   let mut binary_mkt: HashMap<(u8, u16, u64, u64, u16, u8), ([u64; 2], u64)> = HashMap::new();

   for f in open_fills {
      if f.is_combo {
         combo_res = combo_res.saturating_add(f.reserved);
         continue;
      }
      let l = &f.legs[0];
      let gross = f.stake.saturating_add(f.reserved);
      if l.player == 0 && (l.mkt == 0 || l.mkt == 1 || l.mkt == 5) {
         let e = game_ml
            .entry((l.event_id.sport, l.event_id.league, l.event_id.event, l.period))
            .or_insert(([0; 3], 0));
         e.1 = e.1.saturating_add(f.stake);
         if l.mkt == 0 || l.mkt == 1 {
            if (l.side as usize) < 3 {
               e.0[l.side as usize] = e.0[l.side as usize].saturating_add(gross);
            }
         } else {
            // Double Chance: side 0 = X2 (away or draw), side 1 = 1X (home or draw), side 2 = 12 (home or away)
            if l.side == 0 {
               e.0[1] = e.0[1].saturating_add(gross);
               e.0[2] = e.0[2].saturating_add(gross);
            } else if l.side == 1 {
               e.0[0] = e.0[0].saturating_add(gross);
               e.0[2] = e.0[2].saturating_add(gross);
            } else {
               e.0[0] = e.0[0].saturating_add(gross);
               e.0[1] = e.0[1].saturating_add(gross);
            }
         }
      } else {
         let e = binary_mkt
            .entry((
               l.event_id.sport,
               l.event_id.league,
               l.event_id.event,
               l.player,
               l.mkt,
               l.period,
            ))
            .or_insert(([0; 2], 0));
         e.1 = e.1.saturating_add(f.stake);
         if (l.side as usize) < 2 {
            e.0[l.side as usize] = e.0[l.side as usize].saturating_add(gross);
         }
      }
   }

   let mut single_mm = 0u64;
   for (outs, st) in game_ml.values() {
      let worst = outs[0].max(outs[1]).max(outs[2]);
      single_mm = single_mm.saturating_add(worst.saturating_sub(*st));
   }
   for (sides, st) in binary_mkt.values() {
      let worst = sides[0].max(sides[1]);
      single_mm = single_mm.saturating_add(worst.saturating_sub(*st));
   }

   combo_res.saturating_add(single_mm)
}

#[derive(Clone)]
struct TickResult {
   tick_idx: usize,
   tick: i64,
   open_fills: usize,
   open_rows: usize,
   islands: usize,
   naive_usd: f64,
   kalshi_usd: f64,
   spamm_usd: f64,
   prove_ms: u128,
}

fn solve_tick(
   tick_idx: usize,
   tick: i64,
   indices: &[usize],
   fills: &[FillRecord],
   approved: &HashSet<Address>,
   cfg: &FinderConfig,
) -> TickResult {
   let open_refs: Vec<&FillRecord> = indices.iter().map(|&i| &fills[i]).collect();

   let mut agg: HashMap<&str, (u8, u64, u64, &Vec<MirrorLegInput>)> = HashMap::new();
   let mut total_stake = 0u64;
   let mut total_reserved = 0u64;
   for f in &open_refs {
      total_stake = total_stake.saturating_add(f.stake);
      total_reserved = total_reserved.saturating_add(f.reserved);
      agg.entry(f.key.as_str())
         .and_modify(|e| {
            e.1 = e.1.saturating_add(f.stake);
            e.2 = e.2.saturating_add(f.reserved);
         })
         .or_insert((f.kind, f.stake, f.reserved, &f.legs));
   }

   let mut events = Vec::with_capacity(agg.len());
   for (_, (kind, stake, reserved_profit, legs)) in agg {
      events.push(DeltaEvent::Add {
         kind,
         stake,
         reserved_profit,
         legs: legs.clone(),
      });
   }

   let mut book = BookMirror::new();
   book.apply_events_and_encode_deltas(&events, 1024 * 1024);

   let t0 = Instant::now();
   let plan = find_portfolio_proof_with_config(&book, approved, cfg);
   let prove_ms = t0.elapsed().as_millis();

   let kalshi_mm = compute_kalshi_cr_mm(&open_refs);
   let spamm_mm = plan.total_c.saturating_sub(total_stake);

   TickResult {
      tick_idx,
      tick,
      open_fills: open_refs.len(),
      open_rows: book.rows.len(),
      islands: plan.islands.len(),
      naive_usd: total_reserved as f64 / USDC_SCALE,
      kalshi_usd: kalshi_mm as f64 / USDC_SCALE,
      spamm_usd: spamm_mm as f64 / USDC_SCALE,
      prove_ms,
   }
}

fn day_label(ts_ms: i64) -> &'static str {
   // 2025-12-19T00:00:00Z = 1766102400000 ms
   let d0: i64 = 1_766_102_400_000;
   let day_ms: i64 = 86_400_000;
   match (ts_ms - d0).div_euclid(day_ms) {
      0 => "Fri Dec 19",
      1 => "Sat Dec 20",
      2 => "Sun Dec 21",
      3 => "Mon Dec 22",
      _ => "Other",
   }
}

fn main() -> Result<(), String> {
   let args: Vec<String> = env::args().collect();
   let path = args
      .get(1)
      .cloned()
      .unwrap_or_else(|| "kalshi_combo_sim/data/rolling_mm_small_4.tsv".to_string());
   let interval_min: i64 = args
      .get(2)
      .and_then(|s| s.parse().ok())
      .unwrap_or(10);
   let csv_path = args.get(3).cloned();
   let mut csv_writer = match csv_path {
      Some(ref p) => {
         let f = File::create(p).map_err(|e| format!("create {p}: {e}"))?;
         let mut w = BufWriter::new(f);
         writeln!(w, "ts_ms,naive_usd,kalshi_usd,spamm_usd,open_fills,open_rows,prove_ms")
            .map_err(|e| format!("write header: {e}"))?;
         Some(w)
      }
      None => None,
   };

   let fills = load_fills(&path)?;
   if fills.is_empty() {
      return Err("No fills loaded".into());
   }

   let min_ts = fills.first().unwrap().created_ms;
   let max_ts = fills.last().unwrap().created_ms;
   let step_ms = interval_min * 60_000;
   let start_tick = ((min_ts / step_ms) + 1) * step_ms;
   let end_tick = ((max_ts / step_ms) + 1) * step_ms;

   let approved: HashSet<Address> = HashSet::from([PLACEHOLDER_OP]);
   let cfg = FinderConfig::production(1024);

   // Build active fill snapshots for every non-empty tick
   let mut tick_jobs: Vec<(usize, i64, Vec<usize>)> = Vec::new();
   let mut active_indices: Vec<usize> = Vec::new();
   let mut next_fill = 0usize;
   let mut tick = start_tick;
   let mut tick_idx = 0usize;
   while tick <= end_tick {
      while next_fill < fills.len() && fills[next_fill].created_ms <= tick {
         if fills[next_fill].settle_ms > tick {
            active_indices.push(next_fill);
         }
         next_fill += 1;
      }
      active_indices.retain(|&idx| fills[idx].settle_ms > tick);
      if !active_indices.is_empty() {
         tick_jobs.push((tick_idx, tick, active_indices.clone()));
      }
      tick += step_ms;
      tick_idx += 1;
   }

   let n_jobs = tick_jobs.len();
   let n_threads: usize = args
      .get(4)
      .and_then(|s| s.parse().ok())
      .unwrap_or(1)
      .max(1)
      .min(n_jobs.max(1));
   println!("Solving {n_jobs} ticks (outer_threads={n_threads}, finder uses internal parallelism)...");

   let next_job = AtomicUsize::new(0);
   let done_count = AtomicUsize::new(0);
   let results_slot: Mutex<Vec<Option<TickResult>>> = Mutex::new(vec![None; n_jobs]);

   thread::scope(|s| {
      for _ in 0..n_threads {
         s.spawn(|| {
            loop {
               let j = next_job.fetch_add(1, Ordering::Relaxed);
               if j >= n_jobs {
                  break;
               }
               let (t_idx, t_ms, ref idxs) = tick_jobs[j];
               let res = solve_tick(t_idx, t_ms, idxs, &fills, &approved, &cfg);
               let done = done_count.fetch_add(1, Ordering::Relaxed) + 1;
               if done % 18 == 0 || done == n_jobs {
                  let sav_pct = if res.naive_usd > 0.0 {
                     ((res.naive_usd - res.spamm_usd) / res.naive_usd) * 100.0
                  } else {
                     0.0
                  };
                  println!(
                     "[done {:>3}/{n_jobs} | tick {:>3} | {:<10}] fills={:<5} rows={:<5} isl={:<3} naive=${:>9.0} kalshi=${:>9.0} spamm=${:>9.0} saved={:>5.2}% prove={}ms",
                     done,
                     res.tick_idx,
                     day_label(res.tick),
                     res.open_fills,
                     res.open_rows,
                     res.islands,
                     res.naive_usd,
                     res.kalshi_usd,
                     res.spamm_usd,
                     sav_pct,
                     res.prove_ms
                  );
               }
               results_slot.lock().unwrap()[j] = Some(res);
            }
         });
      }
   });

   let mut ticks_nonempty = 0usize;
   let mut sum_naive = 0.0f64;
   let mut sum_kalshi = 0.0f64;
   let mut sum_spamm = 0.0f64;
   let mut peak_naive = 0.0f64;
   let mut peak_kalshi = 0.0f64;
   let mut peak_spamm = 0.0f64;
   let mut peak_rows = 0usize;
   let mut peak_fills = 0usize;
   let mut prove_times: Vec<u128> = Vec::with_capacity(n_jobs);
   let mut by_day: HashMap<&'static str, DayStats> = HashMap::new();

   let final_results = results_slot.into_inner().unwrap();
   for opt in final_results {
      let r = opt.unwrap();
      if let Some(ref mut w) = csv_writer {
         writeln!(
            w,
            "{},{:.2},{:.2},{:.2},{},{},{}",
            r.tick, r.naive_usd, r.kalshi_usd, r.spamm_usd, r.open_fills, r.open_rows, r.prove_ms
         )
         .map_err(|e| format!("write csv row: {e}"))?;
      }
      prove_times.push(r.prove_ms);
      ticks_nonempty += 1;
      sum_naive += r.naive_usd;
      sum_kalshi += r.kalshi_usd;
      sum_spamm += r.spamm_usd;
      if r.naive_usd > peak_naive {
         peak_naive = r.naive_usd;
      }
      if r.kalshi_usd > peak_kalshi {
         peak_kalshi = r.kalshi_usd;
      }
      if r.spamm_usd > peak_spamm {
         peak_spamm = r.spamm_usd;
      }
      if r.open_rows > peak_rows {
         peak_rows = r.open_rows;
      }
      if r.open_fills > peak_fills {
         peak_fills = r.open_fills;
      }

      let d = by_day.entry(day_label(r.tick)).or_default();
      d.ticks += 1;
      d.sum_naive += r.naive_usd;
      d.sum_kalshi += r.kalshi_usd;
      d.sum_spamm += r.spamm_usd;
      if r.naive_usd > d.peak_naive {
         d.peak_naive = r.naive_usd;
      }
      if r.kalshi_usd > d.peak_kalshi {
         d.peak_kalshi = r.kalshi_usd;
      }
      if r.spamm_usd > d.peak_spamm {
         d.peak_spamm = r.spamm_usd;
      }
      if r.open_rows > d.peak_rows {
         d.peak_rows = r.open_rows;
      }
   }

   prove_times.sort_unstable();
   let avg_prove = if prove_times.is_empty() {
      0
   } else {
      prove_times.iter().sum::<u128>() / prove_times.len() as u128
   };
   let p95_prove = prove_times
      .get((prove_times.len() * 95) / 100)
      .copied()
      .unwrap_or(0);
   let max_prove = prove_times.last().copied().unwrap_or(0);

   let avg_naive = sum_naive / ticks_nonempty.max(1) as f64;
   let avg_kalshi = sum_kalshi / ticks_nonempty.max(1) as f64;
   let avg_spamm = sum_spamm / ticks_nonempty.max(1) as f64;

   println!("\n==================== 4-DAY ROLLING {interval_min}-MIN SUMMARY ====================");
   println!(
      "Total fills: {} | Non-empty {interval_min}m ticks: {} | Peak open fills: {} | Peak unique rows: {}",
      fills.len(),
      ticks_nonempty,
      peak_fills,
      peak_rows
   );
   println!(
      "TIME-WEIGHTED AVG MM COLLATERAL: Naive=${:.0} | Kalshi CR=${:.0} (saved {:.2}%) | SPAMM=${:.0} (saved {:.2}%, {:.2}% lower than Kalshi)",
      avg_naive,
      avg_kalshi,
      ((avg_naive - avg_kalshi) / avg_naive.max(1.0)) * 100.0,
      avg_spamm,
      ((avg_naive - avg_spamm) / avg_naive.max(1.0)) * 100.0,
      ((avg_kalshi - avg_spamm) / avg_kalshi.max(1.0)) * 100.0
   );
   println!(
      "PEAK MM COLLATERAL REQUIRED:     Naive=${:.0} | Kalshi CR=${:.0} (saved {:.2}%) | SPAMM=${:.0} (saved {:.2}%, {:.2}% lower than Kalshi)",
      peak_naive,
      peak_kalshi,
      ((peak_naive - peak_kalshi) / peak_naive.max(1.0)) * 100.0,
      peak_spamm,
      ((peak_naive - peak_spamm) / peak_naive.max(1.0)) * 100.0,
      ((peak_kalshi - peak_spamm) / peak_kalshi.max(1.0)) * 100.0
   );
   println!(
      "PROVE TIME ({} ticks): avg={}ms | p95={}ms | max={}ms",
      prove_times.len(),
      avg_prove,
      p95_prove,
      max_prove
   );

   println!("\n--- Daily Breakdown ---");
   println!(
      "{:<12} {:<6} {:<9} {:<12} {:<12} {:<12} {:<9} {:<12} {:<12}",
      "Day", "Ticks", "PeakRows", "AvgNaive", "AvgKalshi", "AvgSPAMM", "AvgSaved", "PeakNaive", "PeakSPAMM"
   );
   for day in ["Fri Dec 19", "Sat Dec 20", "Sun Dec 21", "Mon Dec 22"] {
      if let Some(d) = by_day.get(day) {
         let an = d.sum_naive / d.ticks.max(1) as f64;
         let ak = d.sum_kalshi / d.ticks.max(1) as f64;
         let as_ = d.sum_spamm / d.ticks.max(1) as f64;
         let sav = ((an - as_) / an.max(1.0)) * 100.0;
         println!(
            "{:<12} {:<6} {:<9} ${:<11.0} ${:<11.0} ${:<11.0} {:<8.2}% ${:<11.0} ${:<11.0}",
            day, d.ticks, d.peak_rows, an, ak, as_, sav, d.peak_naive, d.peak_spamm
         );
      }
   }

   Ok(())
}
