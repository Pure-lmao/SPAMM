use std::collections::HashSet;
use std::env;
use std::fs::{self, File};
use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::time::Instant;

use pinocchio::Address;
use portfolio_prover::{
   BookMirror, DeltaEvent, FinderConfig, MirrorLegInput, find_portfolio_proof_with_config,
};
use serde::{Deserialize, Serialize};
use spamm_aggregator::state::EventId;

const USDC_SCALE: f64 = 1_000_000.0;
const ODDS_SCALE: u32 = 10_000;
const PLACEHOLDER_OP: Address = Address::new_from_array([7u8; 32]);

#[derive(Debug, Deserialize)]
struct ManifestEntry {
   mm_id: String,
   path: String,
   fills: usize,
   combo_fills: usize,
   single_fills: usize,
   unique_rows: usize,
}

#[derive(Debug, Serialize)]
struct BenchResult {
   mm_id: String,
   fills: usize,
   combo_fills: usize,
   single_fills: usize,
   unique_rows: usize,
   mirror_rows: usize,
   islands: usize,
   total_ops: usize,
   total_stake_usd: f64,
   naive_mm_collateral_usd: f64,
   gross_payout_usd: f64,
   spamm_total_c_usd: f64,
   spamm_mm_collateral_usd: f64,
   savings_usd: f64,
   savings_pct: f64,
   gross_reduction_pct: f64,
   prove_ms: u128,
}

fn load_book_from_tsv(path: &str) -> Result<(BookMirror, u64, u64), String> {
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
      let kind: u8 = parts
         .next()
         .ok_or("missing kind")?
         .parse()
         .map_err(|e| format!("bad kind: {e}"))?;
      let stake: u64 = parts
         .next()
         .ok_or("missing stake")?
         .parse()
         .map_err(|e| format!("bad stake: {e}"))?;
      let reserved_profit: u64 = parts
         .next()
         .ok_or("missing reserved_profit")?
         .parse()
         .map_err(|e| format!("bad reserved_profit: {e}"))?;
      let _odds_scaled: u32 = parts
         .next()
         .ok_or("missing odds_scaled")?
         .parse()
         .map_err(|e| format!("bad odds_scaled: {e}"))?;
      let legs_str = parts.next().ok_or("missing legs")?;

      let mut legs = Vec::new();
      for tok in legs_str.split(';') {
         let mut f = tok.split(',');
         let sport: u8 = f.next().ok_or("sport")?.parse().map_err(|e| format!("sport: {e}"))?;
         let league: u16 = f.next().ok_or("league")?.parse().map_err(|e| format!("league: {e}"))?;
         let event: u64 = f.next().ok_or("event")?.parse().map_err(|e| format!("event: {e}"))?;
         let player: u64 = f.next().ok_or("player")?.parse().map_err(|e| format!("player: {e}"))?;
         let mkt: u16 = f.next().ok_or("mkt")?.parse().map_err(|e| format!("mkt: {e}"))?;
         let period: u8 = f.next().ok_or("period")?.parse().map_err(|e| format!("period: {e}"))?;
         let side: u8 = f.next().ok_or("side")?.parse().map_err(|e| format!("side: {e}"))?;

         legs.push(MirrorLegInput {
            event_id: EventId {
               event,
               league,
               sport,
            },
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
   Ok((book, total_stake, total_reserved))
}

fn main() -> Result<(), String> {
   let args: Vec<String> = env::args().collect();
   let portfolios_dir = args
      .get(1)
      .map(PathBuf::from)
      .unwrap_or_else(|| PathBuf::from("../data/portfolios"));
   let only_mm: Option<String> = args.get(2).cloned();

   let manifest_path = portfolios_dir.join("manifest.json");
   let manifest_raw =
      fs::read_to_string(&manifest_path).map_err(|e| format!("read manifest: {e}"))?;
   let manifest: Vec<ManifestEntry> =
      serde_json::from_str(&manifest_raw).map_err(|e| format!("parse manifest: {e}"))?;

   let approved: HashSet<Address> = HashSet::from([PLACEHOLDER_OP]);
   let cfg = FinderConfig::production(1024);
   let mut results = Vec::new();

   for entry in manifest {
      if let Some(ref target) = only_mm {
         if &entry.mm_id != target {
            continue;
         }
      }

      if entry.unique_rows > 65_000 {
         eprintln!(
            "Skipping {} (unique_rows={} exceeds u16 ActiveBook row index)",
            entry.mm_id, entry.unique_rows
         );
         continue;
      }

      let t0 = Instant::now();
      let (book, total_stake, total_reserved) = load_book_from_tsv(&entry.path)?;
      let load_ms = t0.elapsed().as_millis();

      let t1 = Instant::now();
      let plan = find_portfolio_proof_with_config(&book, &approved, &cfg);
      let prove_ms = t1.elapsed().as_millis();

      let gross_payout = total_stake.saturating_add(total_reserved);
      let spamm_mm_collateral = plan.total_c.saturating_sub(total_stake);
      let savings = total_reserved.saturating_sub(spamm_mm_collateral);
      let savings_pct = if total_reserved > 0 {
         (savings as f64 / total_reserved as f64) * 100.0
      } else {
         0.0
      };
      let gross_reduction_pct = if gross_payout > 0 {
         ((gross_payout.saturating_sub(plan.total_c)) as f64 / gross_payout as f64) * 100.0
      } else {
         0.0
      };
      let total_ops: usize = plan.islands.iter().map(|i| i.ops.len()).sum();

      let r = BenchResult {
         mm_id: entry.mm_id.clone(),
         fills: entry.fills,
         combo_fills: entry.combo_fills,
         single_fills: entry.single_fills,
         unique_rows: entry.unique_rows,
         mirror_rows: book.rows.len(),
         islands: plan.islands.len(),
         total_ops,
         total_stake_usd: total_stake as f64 / USDC_SCALE,
         naive_mm_collateral_usd: total_reserved as f64 / USDC_SCALE,
         gross_payout_usd: gross_payout as f64 / USDC_SCALE,
         spamm_total_c_usd: plan.total_c as f64 / USDC_SCALE,
         spamm_mm_collateral_usd: spamm_mm_collateral as f64 / USDC_SCALE,
         savings_usd: savings as f64 / USDC_SCALE,
         savings_pct,
         gross_reduction_pct,
         prove_ms,
      };

      println!(
         "{:<10} rows={:<5} islands={:<4} naive_mm=${:>11.0} spamm_mm=${:>11.0} saved={:>6.2}% (gross_red={:>5.2}%) load={}ms prove={}ms",
         r.mm_id,
         r.mirror_rows,
         r.islands,
         r.naive_mm_collateral_usd,
         r.spamm_mm_collateral_usd,
         r.savings_pct,
         r.gross_reduction_pct,
         load_ms,
         r.prove_ms
      );

      results.push(r);
   }

   let out_path = portfolios_dir.join("..").join("results.json");
   fs::write(
      &out_path,
      serde_json::to_string_pretty(&results).map_err(|e| e.to_string())?,
   )
   .map_err(|e| format!("write results: {e}"))?;
   println!("Saved results to {}", out_path.display());

   Ok(())
}
