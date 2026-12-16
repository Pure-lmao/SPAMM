//! `spamm-prover` CLI & multi-vault daemon.
//!
//! Subcommands:
//! - `spamm-prover run --once --mm <MM> --mint <MINT> --keypair <PATH> --rpc <URL>`
//! - `spamm-prover daemon --interval 30s --min-savings <U64> --config vaults.json`
//! - `spamm-prover plan --mm <MM> --mint <MINT> --rpc <URL> [--authority <PUBKEY>] --json`

use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::ExitCode;
use std::thread::sleep;
use std::time::Duration;

use pinocchio::Address;
use solana_keypair::{EncodableKey, Keypair};
use solana_signer::Signer;

use portfolio_prover::{
   FinderConfig, RunCycleConfig, SolanaRpcClient, build_proof_plan_rpc, derive_vault_pdas,
   run_proof_cycle_rpc,
   runner::{format_address, parse_address},
};
use serde::Deserialize;
use spamm_aggregator::ID as DEFAULT_PROGRAM_ID;

#[derive(Debug, Deserialize)]
struct DaemonConfigFile {
   rpc: Option<String>,
   keypair: Option<String>,
   program_id: Option<String>,
   min_savings: Option<u64>,
   tolerance_bps: Option<u16>,
   priority_fee: Option<u64>,
   vaults: Vec<VaultEntry>,
}

#[derive(Debug, Deserialize)]
struct VaultEntry {
   mm: String,
   mint: String,
   min_savings: Option<u64>,
}

fn print_usage() {
   eprintln!(
      "Usage:
  spamm-prover run --once --mm <MM_PROGRAM> --mint <MINT> --keypair <PATH> --rpc <URL>
      [--program-id <ID>] [--min-savings <U64>] [--tolerance-bps <U16>]
      [--priority-fee <MICRO_LAMPORTS>] [--max-delta-bytes <USIZE>]
      [--max-tx-bytes <USIZE>] [--legacy]

  spamm-prover daemon --config <VAULTS_JSON> [--interval <SECS|30s>] [--min-savings <U64>]
      [--rpc <URL>] [--keypair <PATH>] [--program-id <ID>] [--tolerance-bps <U16>]
      [--priority-fee <MICRO_LAMPORTS>] [--legacy]

  spamm-prover plan --mm <MM_PROGRAM> --mint <MINT> --rpc <URL> [--json]
      [--authority <PUBKEY>] [--program-id <ID>] [--tolerance-bps <U16>]
      [--max-delta-bytes <USIZE>] [--max-tx-bytes <USIZE>] [--legacy]"
   );
}

fn parse_duration_secs(raw: &str) -> Result<u64, String> {
   let trimmed = raw.trim();
   if let Some(s) = trimmed.strip_suffix('s') {
      s.parse::<u64>()
         .map_err(|e| format!("invalid duration {raw:?}: {e}"))
   } else if let Some(m) = trimmed.strip_suffix('m') {
      m.parse::<u64>()
         .map(|v| v * 60)
         .map_err(|e| format!("invalid duration {raw:?}: {e}"))
   } else {
      trimmed
         .parse::<u64>()
         .map_err(|e| format!("invalid duration {raw:?}: {e}"))
   }
}

fn take_opt(args: &[String], idx: &mut usize, flag: &str) -> Result<String, String> {
   *idx += 1;
   args
      .get(*idx)
      .cloned()
      .ok_or_else(|| format!("missing value for {flag}"))
}

fn cmd_run(args: &[String]) -> Result<(), String> {
   let mut mm = None;
   let mut mint = None;
   let mut keypair_path = None;
   let mut rpc_url = None;
   let mut program_id = DEFAULT_PROGRAM_ID;
   let mut cfg = RunCycleConfig::default();

   let mut i = 0;
   while i < args.len() {
      match args[i].as_str() {
         "--once" => {}
         "--mm" => mm = Some(take_opt(args, &mut i, "--mm")?),
         "--mint" => mint = Some(take_opt(args, &mut i, "--mint")?),
         "--keypair" => keypair_path = Some(PathBuf::from(take_opt(args, &mut i, "--keypair")?)),
         "--rpc" => rpc_url = Some(take_opt(args, &mut i, "--rpc")?),
         "--program-id" => program_id = parse_address(&take_opt(args, &mut i, "--program-id")?)?,
         "--min-savings" => {
            cfg.min_savings = take_opt(args, &mut i, "--min-savings")?
               .parse()
               .map_err(|e| format!("invalid --min-savings: {e}"))?;
         }
         "--tolerance-bps" => {
            let bps: u16 = take_opt(args, &mut i, "--tolerance-bps")?
               .parse()
               .map_err(|e| format!("invalid --tolerance-bps: {e}"))?;
            cfg.finder = FinderConfig {
               rel_tolerance_bps: bps,
               ..cfg.finder
            };
         }
         "--priority-fee" => {
            cfg.priority_fee_micro_lamports = take_opt(args, &mut i, "--priority-fee")?
               .parse()
               .map_err(|e| format!("invalid --priority-fee: {e}"))?;
         }
         "--legacy" => cfg = RunCycleConfig::legacy(),
         "--max-tx-bytes" => {
            cfg.max_tx_bytes = take_opt(args, &mut i, "--max-tx-bytes")?
               .parse()
               .map_err(|e| format!("invalid --max-tx-bytes: {e}"))?;
         }
         "--max-delta-bytes" => {
            cfg.max_delta_chunk_bytes = take_opt(args, &mut i, "--max-delta-bytes")?
               .parse()
               .map_err(|e| format!("invalid --max-delta-bytes: {e}"))?;
         }
         other => return Err(format!("unknown flag for run: {other}")),
      }
      i += 1;
   }

   let mm_addr = parse_address(&mm.ok_or("run requires --mm <MM_PROGRAM>")?)?;
   let mint_addr = parse_address(&mint.ok_or("run requires --mint <MINT>")?)?;
   let kp = Keypair::read_from_file(&keypair_path.ok_or("run requires --keypair <PATH>")?)
      .map_err(|e| format!("failed to read keypair: {e}"))?;
   let rpc = SolanaRpcClient::new(rpc_url.ok_or("run requires --rpc <URL>")?);
   let pdas = derive_vault_pdas(&program_id, &mm_addr, &mint_addr);

   let outcome = run_proof_cycle_rpc(&rpc, &pdas, &kp, &cfg)?;
   let out_json = serde_json::to_string_pretty(&outcome)
      .map_err(|e| format!("serialize outcome: {e}"))?;
   println!("{out_json}");
   Ok(())
}

fn cmd_plan(args: &[String]) -> Result<(), String> {
   let mut mm = None;
   let mut mint = None;
   let mut rpc_url = None;
   let mut authority = None;
   let mut program_id = DEFAULT_PROGRAM_ID;
   let mut as_json = false;
   let mut cfg = RunCycleConfig::default();

   let mut i = 0;
   while i < args.len() {
      match args[i].as_str() {
         "--json" => as_json = true,
         "--mm" => mm = Some(take_opt(args, &mut i, "--mm")?),
         "--mint" => mint = Some(take_opt(args, &mut i, "--mint")?),
         "--rpc" => rpc_url = Some(take_opt(args, &mut i, "--rpc")?),
         "--authority" => authority = Some(parse_address(&take_opt(args, &mut i, "--authority")?)?),
         "--program-id" => program_id = parse_address(&take_opt(args, &mut i, "--program-id")?)?,
         "--tolerance-bps" => {
            let bps: u16 = take_opt(args, &mut i, "--tolerance-bps")?
               .parse()
               .map_err(|e| format!("invalid --tolerance-bps: {e}"))?;
            cfg.finder = FinderConfig {
               rel_tolerance_bps: bps,
               ..cfg.finder
            };
         }
         "--legacy" => cfg = RunCycleConfig::legacy(),
         "--max-tx-bytes" => {
            cfg.max_tx_bytes = take_opt(args, &mut i, "--max-tx-bytes")?
               .parse()
               .map_err(|e| format!("invalid --max-tx-bytes: {e}"))?;
         }
         "--max-delta-bytes" => {
            cfg.max_delta_chunk_bytes = take_opt(args, &mut i, "--max-delta-bytes")?
               .parse()
               .map_err(|e| format!("invalid --max-delta-bytes: {e}"))?;
         }
         other => return Err(format!("unknown flag for plan: {other}")),
      }
      i += 1;
   }

   let mm_addr = parse_address(&mm.ok_or("plan requires --mm <MM_PROGRAM>")?)?;
   let mint_addr = parse_address(&mint.ok_or("plan requires --mint <MINT>")?)?;
   let rpc = SolanaRpcClient::new(rpc_url.ok_or("plan requires --rpc <URL>")?);
   let auth_addr = authority.unwrap_or_else(|| Address::new_from_array([0u8; 32]));
   let pdas = derive_vault_pdas(&program_id, &mm_addr, &mint_addr);

   let plan = build_proof_plan_rpc(&rpc, &pdas, &auth_addr, &cfg)?;
   if as_json {
      let json = serde_json::to_string_pretty(&plan).map_err(|e| format!("serialize plan: {e}"))?;
      println!("{json}");
   } else {
      println!(
         "Vault mm={} mint={} encumbrance={} -> projected={} (savings={}, deltas={}, islands={}, ixs={}, tx_batches={})",
         plan.mm_program,
         plan.mint,
         plan.current_encumbrance,
         plan.projected_encumbrance,
         plan.estimated_savings,
         plan.delta_event_count,
         plan.island_count,
         plan.instructions.len(),
         plan.tx_batches.len()
      );
   }
   Ok(())
}

fn cmd_daemon(args: &[String]) -> Result<(), String> {
   let mut config_path = None;
   let mut interval_secs = 30u64;
   let mut cli_min_savings = None;
   let mut cli_rpc = None;
   let mut cli_keypair = None;
   let mut cli_program_id = None;
   let mut cli_tolerance_bps = None;
   let mut cli_priority_fee = None;
   let mut use_legacy = false;

   let mut i = 0;
   while i < args.len() {
      match args[i].as_str() {
         "--legacy" => use_legacy = true,
         "--config" => config_path = Some(PathBuf::from(take_opt(args, &mut i, "--config")?)),
         "--interval" => {
            interval_secs = parse_duration_secs(&take_opt(args, &mut i, "--interval")?)?;
         }
         "--min-savings" => {
            cli_min_savings = Some(
               take_opt(args, &mut i, "--min-savings")?
                  .parse::<u64>()
                  .map_err(|e| format!("invalid --min-savings: {e}"))?,
            );
         }
         "--rpc" => cli_rpc = Some(take_opt(args, &mut i, "--rpc")?),
         "--keypair" => cli_keypair = Some(take_opt(args, &mut i, "--keypair")?),
         "--program-id" => {
            cli_program_id = Some(parse_address(&take_opt(args, &mut i, "--program-id")?)?);
         }
         "--tolerance-bps" => {
            cli_tolerance_bps = Some(
               take_opt(args, &mut i, "--tolerance-bps")?
                  .parse::<u16>()
                  .map_err(|e| format!("invalid --tolerance-bps: {e}"))?,
            );
         }
         "--priority-fee" => {
            cli_priority_fee = Some(
               take_opt(args, &mut i, "--priority-fee")?
                  .parse::<u64>()
                  .map_err(|e| format!("invalid --priority-fee: {e}"))?,
            );
         }
         other => return Err(format!("unknown flag for daemon: {other}")),
      }
      i += 1;
   }

   let cfg_path = config_path.ok_or("daemon requires --config <VAULTS_JSON>")?;
   let cfg_text = fs::read_to_string(&cfg_path)
      .map_err(|e| format!("failed reading {}: {e}", cfg_path.display()))?;
   let file_cfg: DaemonConfigFile = serde_json::from_str(&cfg_text)
      .map_err(|e| format!("invalid daemon config JSON: {e}"))?;

   let rpc_url = cli_rpc
      .or(file_cfg.rpc)
      .ok_or("daemon requires rpc URL (via --rpc or config JSON)")?;
   let kp_str = cli_keypair
      .or(file_cfg.keypair)
      .ok_or("daemon requires keypair path (via --keypair or config JSON)")?;
   let program_id = match (cli_program_id, file_cfg.program_id) {
      (Some(p), _) => p,
      (None, Some(s)) => parse_address(&s)?,
      (None, None) => DEFAULT_PROGRAM_ID,
   };

   let kp = Keypair::read_from_file(&PathBuf::from(kp_str))
      .map_err(|e| format!("failed to read keypair: {e}"))?;
   let rpc = SolanaRpcClient::new(rpc_url);

   let mut base_cfg = if use_legacy {
      RunCycleConfig::legacy()
   } else {
      RunCycleConfig::v1()
   };
   if let Some(ms) = cli_min_savings.or(file_cfg.min_savings) {
      base_cfg.min_savings = ms;
   }
   if let Some(bps) = cli_tolerance_bps.or(file_cfg.tolerance_bps) {
      base_cfg.finder.rel_tolerance_bps = bps;
   }
   if let Some(pf) = cli_priority_fee.or(file_cfg.priority_fee) {
      base_cfg.priority_fee_micro_lamports = pf;
   }

   let kp_addr = Address::new_from_array(kp.pubkey().to_bytes());
   eprintln!(
      "spamm-prover daemon started: authority={} program_id={} vaults={} interval={}s",
      format_address(&kp_addr),
      format_address(&program_id),
      file_cfg.vaults.len(),
      interval_secs
   );

   loop {
      for vault in &file_cfg.vaults {
         let mm_addr = match parse_address(&vault.mm) {
            Ok(a) => a,
            Err(e) => {
               eprintln!("[error] invalid vault mm {}: {e}", vault.mm);
               continue;
            }
         };
         let mint_addr = match parse_address(&vault.mint) {
            Ok(a) => a,
            Err(e) => {
               eprintln!("[error] invalid vault mint {}: {e}", vault.mint);
               continue;
            }
         };
         let mut vault_cfg = base_cfg.clone();
         if let Some(ms) = vault.min_savings {
            vault_cfg.min_savings = ms;
         }
         let pdas = derive_vault_pdas(&program_id, &mm_addr, &mint_addr);
         match run_proof_cycle_rpc(&rpc, &pdas, &kp, &vault_cfg) {
            Ok(outcome) => {
               eprintln!(
                  "[vault mm={} mint={}] executed={} enc={}->{} savings={} txs={} ({})",
                  vault.mm,
                  vault.mint,
                  outcome.executed,
                  outcome.previous_encumbrance,
                  outcome.projected_encumbrance,
                  outcome.estimated_savings,
                  outcome.transactions_sent,
                  outcome.reason
               );
            }
            Err(e) => {
               eprintln!("[vault mm={} mint={}] error: {e}", vault.mm, vault.mint);
            }
         }
      }
      sleep(Duration::from_secs(interval_secs));
   }
}

fn main() -> ExitCode {
   let args: Vec<String> = env::args().skip(1).collect();
   let Some((sub, rest)) = args.split_first() else {
      print_usage();
      return ExitCode::FAILURE;
   };

   let res = match sub.as_str() {
      "run" => cmd_run(rest),
      "plan" => cmd_plan(rest),
      "daemon" => cmd_daemon(rest),
      "-h" | "--help" | "help" => {
         print_usage();
         return ExitCode::SUCCESS;
      }
      other => Err(format!("unknown subcommand: {other}")),
   };

   match res {
      Ok(()) => ExitCode::SUCCESS,
      Err(e) => {
         eprintln!("error: {e}");
         ExitCode::FAILURE
      }
   }
}
