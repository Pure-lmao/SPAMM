//! Mode 1 portfolio instruction builders and proof-cycle driver using `portfolio_finder`.

use std::collections::HashSet;

use pinocchio::Address;
use solana_instruction::{AccountMeta, Instruction};
use solana_pubkey::Pubkey;

use spamm_aggregator::instructions::{
   ABORT_DELTA_STAGE_IX_DISCRIMINATOR, ABORT_PROOF_SESSION_IX_DISCRIMINATOR,
   APPLY_LOG_DELTA_IX_DISCRIMINATOR, CACHE_LAST_ISLAND_IX_DISCRIMINATOR,
   CARRY_CLEAN_ISLANDS_IX_DISCRIMINATOR, CLOSE_ACTIVE_BOOK_IX_DISCRIMINATOR,
   CLOSE_PROOF_SESSION_IX_DISCRIMINATOR, COMMIT_STAGED_DELTAS_IX_DISCRIMINATOR,
   COMPACT_ACTIVE_BOOK_IX_DISCRIMINATOR, FINALIZE_PROOF_SESSION_IX_DISCRIMINATOR,
   GROW_ACTIVE_BOOK_IX_DISCRIMINATOR, GROW_PROOF_SESSION_IX_DISCRIMINATOR,
   SNAPSHOT_PORTFOLIO_IX_DISCRIMINATOR, STAGE_LOG_DELTA_IX_DISCRIMINATOR,
   START_ISLAND_IX_DISCRIMINATOR, START_PROOF_SESSION_IX_DISCRIMINATOR,
   STEP_VERIFY_TREE_IX_DISCRIMINATOR,
};
use spamm_aggregator::constants::DEFAULT_LIVE_ROLLBACK_BUCKET_SECS;
use spamm_aggregator::state::{
   ACTIVE_BOOK_HEADER_LEN, ConfigPdaData, ACTIVE_BOOK_LEGS_HEADER_LEN, MAX_SINGLE_REALLOC_BYTES, MarketId,
   TICKET_KIND_PARLAY, TICKET_KIND_SINGLE,
};

use super::env::{Env, assert_ok_record_cu, system_owned_empty};
use super::fixtures::*;
use super::mm_keys::MmKeys;
use super::portfolio_finder::{
   BookMirror, DeltaEvent, MirrorLegInput, PortfolioProofPlan, find_portfolio_proof,
};

fn system_program_id() -> Pubkey {
   solana_sdk_ids::system_program::ID
}

pub fn grow_active_book_instruction(
   payer: Pubkey,
   keys: &MmKeys,
   add_rows_bytes: u32,
   add_legs_bytes: u32,
) -> Instruction {
   let mut data = Vec::with_capacity(9);
   data.push(GROW_ACTIVE_BOOK_IX_DISCRIMINATOR);
   data.extend_from_slice(&add_rows_bytes.to_le_bytes());
   data.extend_from_slice(&add_legs_bytes.to_le_bytes());
   Instruction::new_with_bytes(
      agg_program_id(),
      &data,
      vec![
         AccountMeta::new(payer, true),
         AccountMeta::new_readonly(keys.program_id, false),
         AccountMeta::new_readonly(keys.config, false),
         AccountMeta::new_readonly(config_pda(), false),
         AccountMeta::new_readonly(keys.encumbrance(), false),
         AccountMeta::new_readonly(mint_pubkey(), false),
         AccountMeta::new(keys.active_book_rows(), false),
         AccountMeta::new(keys.active_book_legs(), false),
         AccountMeta::new_readonly(rent_sysvar_pubkey(), false),
         AccountMeta::new_readonly(system_program_id(), false),
         AccountMeta::new_readonly(clock_sysvar_pubkey(), false),
      ],
   )
}

pub fn compact_active_book_instruction(authority: Pubkey, keys: &MmKeys) -> Instruction {
   compact_active_book_chunked_instruction(authority, keys, 0, 0)
}

pub fn compact_active_book_chunked_instruction(
   authority: Pubkey,
   keys: &MmKeys,
   max_rows: u16,
   max_legs: u32,
) -> Instruction {
   let mut data = Vec::with_capacity(7);
   data.push(COMPACT_ACTIVE_BOOK_IX_DISCRIMINATOR);
   if max_rows > 0 || max_legs > 0 {
      data.extend_from_slice(&max_rows.to_le_bytes());
      data.extend_from_slice(&max_legs.to_le_bytes());
   }
   Instruction::new_with_bytes(
      agg_program_id(),
      &data,
      vec![
         AccountMeta::new_readonly(authority, true),
         AccountMeta::new(keys.admin, false),
         AccountMeta::new_readonly(keys.program_id, false),
         AccountMeta::new_readonly(keys.config, false),
         AccountMeta::new_readonly(config_pda(), false),
         AccountMeta::new_readonly(keys.encumbrance(), false),
         AccountMeta::new_readonly(mint_pubkey(), false),
         AccountMeta::new(keys.active_book_rows(), false),
         AccountMeta::new(keys.active_book_legs(), false),
         AccountMeta::new_readonly(rent_sysvar_pubkey(), false),
         AccountMeta::new_readonly(clock_sysvar_pubkey(), false),
      ],
   )
}

pub fn close_active_book_instruction(
   authority: Pubkey,
   rent_recipient: Pubkey,
   keys: &MmKeys,
) -> Instruction {
   Instruction::new_with_bytes(
      agg_program_id(),
      &[CLOSE_ACTIVE_BOOK_IX_DISCRIMINATOR],
      vec![
         AccountMeta::new_readonly(authority, true),
         AccountMeta::new(rent_recipient, false),
         AccountMeta::new_readonly(keys.program_id, false),
         AccountMeta::new_readonly(keys.config, false),
         AccountMeta::new_readonly(config_pda(), false),
         AccountMeta::new_readonly(keys.encumbrance(), false),
         AccountMeta::new_readonly(mint_pubkey(), false),
         AccountMeta::new(keys.active_book_rows(), false),
         AccountMeta::new(keys.active_book_legs(), false),
         AccountMeta::new_readonly(system_program_id(), false),
      ],
   )
}

pub fn snapshot_portfolio_instruction(authority: Pubkey, keys: &MmKeys) -> Instruction {
   Instruction::new_with_bytes(
      agg_program_id(),
      &[SNAPSHOT_PORTFOLIO_IX_DISCRIMINATOR],
      vec![
         AccountMeta::new_readonly(authority, true),
         AccountMeta::new_readonly(keys.program_id, false),
         AccountMeta::new_readonly(keys.config, false),
         AccountMeta::new_readonly(config_pda(), false),
         AccountMeta::new(keys.encumbrance(), false),
         AccountMeta::new_readonly(mint_pubkey(), false),
         AccountMeta::new_readonly(keys.active_book_rows(), false),
         AccountMeta::new_readonly(clock_sysvar_pubkey(), false),
      ],
   )
}

pub fn apply_log_delta_instruction(
   authority: Pubkey,
   keys: &MmKeys,
   delta_stream: &[u8],
) -> Instruction {
   let mut data = Vec::with_capacity(1 + delta_stream.len());
   data.push(APPLY_LOG_DELTA_IX_DISCRIMINATOR);
   data.extend_from_slice(delta_stream);
   Instruction::new_with_bytes(
      agg_program_id(),
      &data,
      vec![
         AccountMeta::new_readonly(authority, true),
         AccountMeta::new_readonly(keys.program_id, false),
         AccountMeta::new_readonly(keys.config, false),
         AccountMeta::new_readonly(config_pda(), false),
         AccountMeta::new_readonly(keys.encumbrance(), false),
         AccountMeta::new_readonly(mint_pubkey(), false),
         AccountMeta::new(keys.active_book_rows(), false),
         AccountMeta::new(keys.active_book_legs(), false),
         AccountMeta::new_readonly(clock_sysvar_pubkey(), false),
      ],
   )
}

pub fn stage_log_delta_instruction(
   payer: Pubkey,
   keys: &MmKeys,
   delta_stream: &[u8],
) -> Instruction {
   let mut data = Vec::with_capacity(1 + delta_stream.len());
   data.push(STAGE_LOG_DELTA_IX_DISCRIMINATOR);
   data.extend_from_slice(delta_stream);
   Instruction::new_with_bytes(
      agg_program_id(),
      &data,
      vec![
         AccountMeta::new(payer, true),
         AccountMeta::new_readonly(keys.program_id, false),
         AccountMeta::new_readonly(keys.config, false),
         AccountMeta::new_readonly(config_pda(), false),
         AccountMeta::new_readonly(keys.encumbrance(), false),
         AccountMeta::new_readonly(mint_pubkey(), false),
         AccountMeta::new_readonly(keys.active_book_rows(), false),
         AccountMeta::new(keys.delta_stage(), false),
         AccountMeta::new_readonly(rent_sysvar_pubkey(), false),
         AccountMeta::new_readonly(system_program_id(), false),
         AccountMeta::new_readonly(clock_sysvar_pubkey(), false),
      ],
   )
}

pub fn commit_staged_deltas_instruction(
   authority: Pubkey,
   payer: Pubkey,
   keys: &MmKeys,
   max_ops: u16,
) -> Instruction {
   let mut data = Vec::with_capacity(3);
   data.push(COMMIT_STAGED_DELTAS_IX_DISCRIMINATOR);
   if max_ops > 0 {
      data.extend_from_slice(&max_ops.to_le_bytes());
   }
   Instruction::new_with_bytes(
      agg_program_id(),
      &data,
      vec![
         AccountMeta::new_readonly(authority, true),
         AccountMeta::new(payer, false),
         AccountMeta::new_readonly(keys.program_id, false),
         AccountMeta::new_readonly(keys.config, false),
         AccountMeta::new_readonly(config_pda(), false),
         AccountMeta::new_readonly(keys.encumbrance(), false),
         AccountMeta::new_readonly(mint_pubkey(), false),
         AccountMeta::new(keys.active_book_rows(), false),
         AccountMeta::new(keys.active_book_legs(), false),
         AccountMeta::new(keys.delta_stage(), false),
         AccountMeta::new_readonly(clock_sysvar_pubkey(), false),
      ],
   )
}

pub fn abort_delta_stage_instruction(
   authority: Pubkey,
   payer: Pubkey,
   keys: &MmKeys,
) -> Instruction {
   Instruction::new_with_bytes(
      agg_program_id(),
      &[ABORT_DELTA_STAGE_IX_DISCRIMINATOR],
      vec![
         AccountMeta::new_readonly(authority, true),
         AccountMeta::new(payer, false),
         AccountMeta::new_readonly(keys.program_id, false),
         AccountMeta::new_readonly(keys.config, false),
         AccountMeta::new_readonly(config_pda(), false),
         AccountMeta::new_readonly(keys.encumbrance(), false),
         AccountMeta::new_readonly(mint_pubkey(), false),
         AccountMeta::new_readonly(keys.active_book_rows(), false),
         AccountMeta::new(keys.delta_stage(), false),
         AccountMeta::new_readonly(clock_sysvar_pubkey(), false),
      ],
   )
}

/// Apply 1 chunk via atomic `apply_log_delta`, or > 1 chunks via atomic `stage_log_delta` +
/// `commit_staged_deltas`.
pub fn sync_mode1_deltas(
   env: &mut Env,
   payer: Pubkey,
   keys: &MmKeys,
   delta_chunks: &[Vec<u8>],
   total_events: usize,
   record_cus: bool,
) {
   if delta_chunks.is_empty() {
      return;
   }
   if delta_chunks.len() == 1 {
      let res = env.run_ix(apply_log_delta_instruction(payer, keys, &delta_chunks[0]));
      if record_cus {
         assert_ok_record_cu("apply_log_delta", &res);
      } else {
         assert!(res.program_result.is_ok(), "apply_log_delta {:?}", res);
      }
      return;
   }
   env.upsert(keys.delta_stage(), system_owned_empty());
   for chunk in delta_chunks {
      let res = env.run_ix(stage_log_delta_instruction(payer, keys, chunk));
      if record_cus {
         assert_ok_record_cu("stage_log_delta", &res);
      } else {
         assert!(res.program_result.is_ok(), "stage_log_delta {:?}", res);
      }
   }
   let ops_per_commit: u16 = 32;
   let commit_steps = total_events.max(1).div_ceil(ops_per_commit as usize);
   for i in 0..commit_steps {
      let limit = if i + 1 == commit_steps { 0 } else { ops_per_commit };
      let res = env.run_ix(commit_staged_deltas_instruction(payer, payer, keys, limit));
      if record_cus {
         assert_ok_record_cu("commit_staged_deltas", &res);
      } else {
         assert!(res.program_result.is_ok(), "commit_staged_deltas {:?}", res);
      }
   }
}

pub fn grow_proof_session_instruction(
   payer: Pubkey,
   keys: &MmKeys,
   add_bytes: u32,
) -> Instruction {
   let mut data = Vec::with_capacity(5);
   data.push(GROW_PROOF_SESSION_IX_DISCRIMINATOR);
   data.extend_from_slice(&add_bytes.to_le_bytes());
   Instruction::new_with_bytes(
      agg_program_id(),
      &data,
      vec![
         AccountMeta::new(payer, true),
         AccountMeta::new_readonly(keys.program_id, false),
         AccountMeta::new_readonly(keys.config, false),
         AccountMeta::new_readonly(config_pda(), false),
         AccountMeta::new_readonly(keys.encumbrance(), false),
         AccountMeta::new_readonly(mint_pubkey(), false),
         AccountMeta::new_readonly(keys.active_book_rows(), false),
         AccountMeta::new(keys.proof_session(), false),
         AccountMeta::new_readonly(rent_sysvar_pubkey(), false),
         AccountMeta::new_readonly(system_program_id(), false),
         AccountMeta::new_readonly(clock_sysvar_pubkey(), false),
      ],
   )
}

pub fn close_proof_session_instruction(
   authority: Pubkey,
   rent_recipient: Pubkey,
   keys: &MmKeys,
) -> Instruction {
   Instruction::new_with_bytes(
      agg_program_id(),
      &[CLOSE_PROOF_SESSION_IX_DISCRIMINATOR],
      vec![
         AccountMeta::new_readonly(authority, true),
         AccountMeta::new(rent_recipient, false),
         AccountMeta::new_readonly(keys.program_id, false),
         AccountMeta::new_readonly(keys.config, false),
         AccountMeta::new_readonly(config_pda(), false),
         AccountMeta::new_readonly(keys.encumbrance(), false),
         AccountMeta::new_readonly(mint_pubkey(), false),
         AccountMeta::new(keys.proof_session(), false),
         AccountMeta::new_readonly(system_program_id(), false),
      ],
   )
}

pub fn start_proof_session_instruction(payer: Pubkey, keys: &MmKeys) -> Instruction {
   Instruction::new_with_bytes(
      agg_program_id(),
      &[START_PROOF_SESSION_IX_DISCRIMINATOR],
      vec![
         AccountMeta::new(payer, true),
         AccountMeta::new_readonly(keys.program_id, false),
         AccountMeta::new_readonly(keys.config, false),
         AccountMeta::new_readonly(config_pda(), false),
         AccountMeta::new_readonly(keys.encumbrance(), false),
         AccountMeta::new_readonly(mint_pubkey(), false),
         AccountMeta::new(keys.active_book_rows(), false),
         AccountMeta::new(keys.proof_session(), false),
         AccountMeta::new_readonly(rent_sysvar_pubkey(), false),
         AccountMeta::new_readonly(system_program_id(), false),
         AccountMeta::new_readonly(clock_sysvar_pubkey(), false),
      ],
   )
}

pub fn start_island_raw_instruction(
   authority: Pubkey,
   keys: &MmKeys,
   payload: &[u8],
) -> Instruction {
   let mut data = Vec::with_capacity(1 + payload.len());
   data.push(START_ISLAND_IX_DISCRIMINATOR);
   data.extend_from_slice(payload);
   Instruction::new_with_bytes(
      agg_program_id(),
      &data,
      vec![
         AccountMeta::new_readonly(authority, true),
         AccountMeta::new_readonly(keys.program_id, false),
         AccountMeta::new_readonly(keys.config, false),
         AccountMeta::new_readonly(config_pda(), false),
         AccountMeta::new_readonly(keys.encumbrance(), false),
         AccountMeta::new_readonly(mint_pubkey(), false),
         AccountMeta::new_readonly(keys.active_book_rows(), false),
         AccountMeta::new(keys.proof_session(), false),
         AccountMeta::new_readonly(clock_sysvar_pubkey(), false),
      ],
   )
}

pub fn step_verify_tree_raw_instruction(
   authority: Pubkey,
   keys: &MmKeys,
   ops_bytes: &[u8],
) -> Instruction {
   let mut data = Vec::with_capacity(1 + ops_bytes.len());
   data.push(STEP_VERIFY_TREE_IX_DISCRIMINATOR);
   data.extend_from_slice(ops_bytes);
   Instruction::new_with_bytes(
      agg_program_id(),
      &data,
      vec![
         AccountMeta::new_readonly(authority, true),
         AccountMeta::new_readonly(keys.program_id, false),
         AccountMeta::new_readonly(keys.config, false),
         AccountMeta::new_readonly(config_pda(), false),
         AccountMeta::new_readonly(keys.encumbrance(), false),
         AccountMeta::new_readonly(mint_pubkey(), false),
         AccountMeta::new_readonly(keys.active_book_rows(), false),
         AccountMeta::new_readonly(keys.active_book_legs(), false),
         AccountMeta::new(keys.proof_session(), false),
         AccountMeta::new_readonly(clock_sysvar_pubkey(), false),
      ],
   )
}

pub fn finalize_proof_session_instruction(
   authority: Pubkey,
   payer: Pubkey,
   keys: &MmKeys,
) -> Instruction {
   finalize_proof_session_chunked_instruction(authority, payer, keys, 0)
}

pub fn finalize_proof_session_chunked_instruction(
   authority: Pubkey,
   payer: Pubkey,
   keys: &MmKeys,
   max_rows: u16,
) -> Instruction {
   let mut data = Vec::with_capacity(3);
   data.push(FINALIZE_PROOF_SESSION_IX_DISCRIMINATOR);
   if max_rows > 0 {
      data.extend_from_slice(&max_rows.to_le_bytes());
   }
   Instruction::new_with_bytes(
      agg_program_id(),
      &data,
      vec![
         AccountMeta::new_readonly(authority, true),
         AccountMeta::new(payer, false),
         AccountMeta::new_readonly(keys.program_id, false),
         AccountMeta::new(keys.config, false),
         AccountMeta::new_readonly(config_pda(), false),
         AccountMeta::new(keys.encumbrance(), false),
         AccountMeta::new_readonly(mint_pubkey(), false),
         AccountMeta::new(keys.active_book_rows(), false),
         AccountMeta::new(keys.proof_session(), false),
         AccountMeta::new_readonly(clock_sysvar_pubkey(), false),
         AccountMeta::new_readonly(system_program_id(), false),
         AccountMeta::new_readonly(keys.mm_info(), false),
         AccountMeta::new(keys.collateral_ata(), false),
         AccountMeta::new(keys.liability_ata(), false),
         AccountMeta::new_readonly(mollusk_svm_programs_token::token::ID, false),
      ],
   )
}

pub fn abort_proof_session_instruction(
   authority: Pubkey,
   payer: Pubkey,
   keys: &MmKeys,
) -> Instruction {
   Instruction::new_with_bytes(
      agg_program_id(),
      &[ABORT_PROOF_SESSION_IX_DISCRIMINATOR],
      vec![
         AccountMeta::new_readonly(authority, true),
         AccountMeta::new(payer, false),
         AccountMeta::new_readonly(keys.program_id, false),
         AccountMeta::new_readonly(keys.config, false),
         AccountMeta::new_readonly(config_pda(), false),
         AccountMeta::new_readonly(keys.encumbrance(), false),
         AccountMeta::new_readonly(mint_pubkey(), false),
         AccountMeta::new(keys.active_book_rows(), false),
         AccountMeta::new(keys.proof_session(), false),
         AccountMeta::new_readonly(clock_sysvar_pubkey(), false),
         AccountMeta::new_readonly(system_program_id(), false),
      ],
   )
}

pub fn carry_clean_islands_instruction(
   authority: Pubkey,
   keys: &MmKeys,
   island_id: u16,
   row_indices: &[u16],
) -> Instruction {
   let mut data = Vec::with_capacity(3 + row_indices.len() * 2);
   data.push(CARRY_CLEAN_ISLANDS_IX_DISCRIMINATOR);
   data.extend_from_slice(&island_id.to_le_bytes());
   for &r in row_indices {
      data.extend_from_slice(&r.to_le_bytes());
   }
   Instruction::new_with_bytes(
      agg_program_id(),
      &data,
      vec![
         AccountMeta::new_readonly(authority, true),
         AccountMeta::new_readonly(keys.program_id, false),
         AccountMeta::new_readonly(keys.config, false),
         AccountMeta::new_readonly(config_pda(), false),
         AccountMeta::new_readonly(keys.encumbrance(), false),
         AccountMeta::new_readonly(mint_pubkey(), false),
         AccountMeta::new_readonly(keys.active_book_rows(), false),
         AccountMeta::new(keys.proof_session(), false),
         AccountMeta::new_readonly(clock_sysvar_pubkey(), false),
      ],
   )
}

pub fn cache_last_island_instruction(
   authority: Pubkey,
   keys: &MmKeys,
   slot: Option<u16>,
) -> Instruction {
   let mut data = Vec::with_capacity(3);
   data.push(CACHE_LAST_ISLAND_IX_DISCRIMINATOR);
   if let Some(s) = slot {
      data.extend_from_slice(&s.to_le_bytes());
   }
   Instruction::new_with_bytes(
      agg_program_id(),
      &data,
      vec![
         AccountMeta::new_readonly(authority, true),
         AccountMeta::new_readonly(keys.program_id, false),
         AccountMeta::new_readonly(keys.config, false),
         AccountMeta::new_readonly(config_pda(), false),
         AccountMeta::new_readonly(keys.encumbrance(), false),
         AccountMeta::new_readonly(mint_pubkey(), false),
         AccountMeta::new(keys.active_book_rows(), false),
         AccountMeta::new_readonly(keys.active_book_legs(), false),
         AccountMeta::new(keys.proof_session(), false),
         AccountMeta::new_readonly(clock_sysvar_pubkey(), false),
      ],
   )
}

/// On-chain rollback_deadline for a leg filled at fill_ts with the default config bucket:
/// 0 for pregame, ((fill_ts / bucket) + 2) * bucket for live.
pub fn rollback_deadline_for(market: &MarketId, fill_ts: u64) -> u64 {
   if super::test_market_is_pregame(market) {
      0
   } else {
      ConfigPdaData::compute_rollback_deadline(fill_ts, DEFAULT_LIVE_ROLLBACK_BUCKET_SECS)
   }
}

/// Mirror leg for a ticket filled at the Mollusk default clock (unix_timestamp = 0).
pub fn leg_input_from_market(market: &MarketId, side: u8, odds_scaled: u32) -> MirrorLegInput {
   leg_input_from_market_at(market, side, odds_scaled, 0)
}

/// Mirror leg for a ticket filled at fill_ts.
pub fn leg_input_from_market_at(
   market: &MarketId,
   side: u8,
   odds_scaled: u32,
   fill_ts: u64,
) -> MirrorLegInput {
   MirrorLegInput {
      event_id: market.event_id,
      player: market.player,
      mkt: market.mkt,
      period: market.period,
      operator: market.operator,
      side,
      rollback_deadline: rollback_deadline_for(market, fill_ts),
      odds_scaled,
   }
}

pub fn delta_add_single(
   market: &MarketId,
   side: u8,
   stake: u64,
   reserved_profit: u64,
) -> DeltaEvent {
   delta_add_single_at(market, side, stake, reserved_profit, 0)
}

/// `delta_add_single` for a ticket filled at `fill_ts` (sets the live leg's rollback deadline).
pub fn delta_add_single_at(
   market: &MarketId,
   side: u8,
   stake: u64,
   reserved_profit: u64,
   fill_ts: u64,
) -> DeltaEvent {
   DeltaEvent::Add {
      kind: TICKET_KIND_SINGLE,
      stake,
      reserved_profit,
      legs: vec![leg_input_from_market_at(market, side, 0, fill_ts)],
   }
}

pub fn delta_remove_single(
   market: &MarketId,
   side: u8,
   stake: u64,
   reserved_profit: u64,
) -> DeltaEvent {
   delta_remove_single_at(market, side, stake, reserved_profit, 0)
}

/// `delta_remove_single` for a ticket filled at `fill_ts`.
pub fn delta_remove_single_at(
   market: &MarketId,
   side: u8,
   stake: u64,
   reserved_profit: u64,
   fill_ts: u64,
) -> DeltaEvent {
   DeltaEvent::Remove {
      kind: TICKET_KIND_SINGLE,
      stake,
      reserved_profit,
      legs: vec![leg_input_from_market_at(market, side, 0, fill_ts)],
   }
}

pub fn delta_add_parlay(
   legs: Vec<MirrorLegInput>,
   stake: u64,
   reserved_profit: u64,
) -> DeltaEvent {
   DeltaEvent::Add {
      kind: TICKET_KIND_PARLAY,
      stake,
      reserved_profit,
      legs,
   }
}

pub fn delta_remove_parlay(
   legs: Vec<MirrorLegInput>,
   stake: u64,
   reserved_profit: u64,
) -> DeltaEvent {
   DeltaEvent::Remove {
      kind: TICKET_KIND_PARLAY,
      stake,
      reserved_profit,
      legs,
   }
}

/// Ensure active book PDAs exist and have enough room for `new_events`, calling `grow_active_book`
/// in chunks up to `MAX_SINGLE_REALLOC_BYTES`.
pub fn ensure_book_grown_for_events(
   env: &mut Env,
   payer: Pubkey,
   keys: &MmKeys,
   mirror: &mut BookMirror,
   new_events: &[DeltaEvent],
   record_cus: bool,
) {
   let initialized = env
      .get_account(&keys.active_book_rows())
      .map(|a| !a.data.is_empty())
      .unwrap_or(false);
   let (mut rem_rows, mut rem_legs) = mirror.needed_growth_for_events(new_events);
   if !initialized {
      env.upsert(keys.active_book_rows(), system_owned_empty());
      env.upsert(keys.active_book_legs(), system_owned_empty());
      rem_rows = rem_rows.saturating_sub(ACTIVE_BOOK_HEADER_LEN);
      rem_legs = rem_legs.saturating_sub(ACTIVE_BOOK_LEGS_HEADER_LEN);
      let r_chunk = rem_rows.min(MAX_SINGLE_REALLOC_BYTES - ACTIVE_BOOK_HEADER_LEN);
      let l_chunk = rem_legs.min(MAX_SINGLE_REALLOC_BYTES - ACTIVE_BOOK_LEGS_HEADER_LEN);
      let res = env.run_ix(grow_active_book_instruction(
         payer,
         keys,
         r_chunk as u32,
         l_chunk as u32,
      ));
      if record_cus {
         assert_ok_record_cu("grow_active_book", &res);
      } else {
         assert!(res.program_result.is_ok(), "grow_active_book init {:?}", res);
      }
      mirror.allocated_rows_bytes = env.get_account(&keys.active_book_rows()).unwrap().data.len();
      mirror.allocated_legs_bytes = env.get_account(&keys.active_book_legs()).unwrap().data.len();
      rem_rows = rem_rows.saturating_sub(r_chunk);
      rem_legs = rem_legs.saturating_sub(l_chunk);
   }
   while rem_rows > 0 || rem_legs > 0 {
      let r_chunk = rem_rows.min(MAX_SINGLE_REALLOC_BYTES);
      let l_chunk = rem_legs.min(MAX_SINGLE_REALLOC_BYTES);
      let res = env.run_ix(grow_active_book_instruction(
         payer,
         keys,
         r_chunk as u32,
         l_chunk as u32,
      ));
      assert!(res.program_result.is_ok(), "grow_active_book {:?}", res);
      mirror.allocated_rows_bytes = env.get_account(&keys.active_book_rows()).unwrap().data.len();
      mirror.allocated_legs_bytes = env.get_account(&keys.active_book_legs()).unwrap().data.len();
      rem_rows = rem_rows.saturating_sub(r_chunk);
      rem_legs = rem_legs.saturating_sub(l_chunk);
   }
}

/// Read the approved netting operators currently listed on `config_pda` in `env`.
pub fn approved_operators_set(env: &Env, _keys: &MmKeys) -> HashSet<Address> {
   let cfg_data = &env.get_account(&config_pda()).unwrap().data;
   portfolio_prover::decode_approved_operators(cfg_data).expect("decode_approved_operators")
}

/// Execute a full Mode 1 proof cycle: grow -> snapshot -> apply_log_delta -> find_portfolio_proof
/// -> start_proof_session -> start_island + step_verify_tree -> finalize_proof_session.
pub fn run_mode1_proof_cycle(
   env: &mut Env,
   payer: Pubkey,
   keys: &MmKeys,
   mirror: &mut BookMirror,
   new_events: &[DeltaEvent],
   record_cus: bool,
) -> PortfolioProofPlan {
   ensure_book_grown_for_events(env, payer, keys, mirror, new_events, record_cus);

   let snap_res = env.run_ix(snapshot_portfolio_instruction(payer, keys));
   if record_cus {
      assert_ok_record_cu("snapshot_portfolio", &snap_res);
   } else {
      assert!(snap_res.program_result.is_ok(), "snapshot_portfolio {:?}", snap_res);
   }

   let delta_chunks = mirror.apply_events_and_encode_deltas(new_events, 700);
   sync_mode1_deltas(env, payer, keys, &delta_chunks, new_events.len(), record_cus);

   let approved = approved_operators_set(env, keys);
   let plan = find_portfolio_proof(mirror, &approved, 256);

   env.upsert(keys.proof_session(), system_owned_empty());
   let start_res = env.run_ix(start_proof_session_instruction(payer, keys));
   if record_cus {
      assert_ok_record_cu("start_proof_session", &start_res);
   } else {
      assert!(start_res.program_result.is_ok(), "start_proof_session {:?}", start_res);
   }

   for island in &plan.islands {
      let si_res = env.run_ix(start_island_raw_instruction(
         payer,
         keys,
         &island.encode_start_island(),
      ));
      if record_cus {
         assert_ok_record_cu("start_island", &si_res);
      } else {
         assert!(si_res.program_result.is_ok(), "start_island {:?}", si_res);
      }
      for chunk in island.encode_step_chunks(12) {
         let st_res = env.run_ix(step_verify_tree_raw_instruction(payer, keys, &chunk));
         if record_cus {
            assert_ok_record_cu("step_verify_tree", &st_res);
         } else {
            assert!(st_res.program_result.is_ok(), "step_verify_tree {:?}", st_res);
         }
      }
   }

   let fin_res = env.run_ix(finalize_proof_session_instruction(payer, payer, keys));
   if record_cus {
      assert_ok_record_cu("finalize_proof_session", &fin_res);
   } else {
      assert!(fin_res.program_result.is_ok(), "finalize_proof_session {:?}", fin_res);
   }

   plan
}
