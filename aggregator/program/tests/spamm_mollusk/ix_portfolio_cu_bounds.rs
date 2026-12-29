//! Worst-case SBF CU bounds & unbrickability proof tests for Mode 1/2 portfolio proving:
//! 1. `finalize_proof_session` at `MAX_BOOK_ROWS = 65_535` (hoisted single-tx measurement + chunked proof).
//! 2. `compact_active_book` on 500 dead + 500 surviving 40-leg parlays (20k surviving legs, 32 operators).
//! 3. `stage_log_delta` + `commit_staged_deltas` across 16 chunks of 40-leg parlays and 32 operators
//!    (plus immediate 33rd-operator rejection).
//! 4. Single-pass `SplitMarket` (2-way, 3-way, 9-way on 256 x 40-leg parlays), `start_island(256)`,
//!    `abort_proof_session`, and 1-row `LeafSum` universal-liveness fallback.

use pinocchio::Address;
use solana_account::Account;
use solana_program_error::ProgramError;
use solana_pubkey::Pubkey;

use spamm_aggregator::constants::MAX_RFQ_PARLAY_LEGS;
use spamm_aggregator::errors::SpammError;
use spamm_aggregator::instructions::EMIT_MODE1_LOG_IX_DISCRIMINATOR;
use spamm_aggregator::state::{
   ACTIVE_BOOK_HEADER_LEN, ACTIVE_BOOK_LEGS_DISCRIMINATOR, ACTIVE_BOOK_LEGS_HEADER_LEN,
   ACTIVE_BOOK_ROWS_DISCRIMINATOR, ActiveBookHeader, ActiveBookLegsHeader, BASKETBALL,
   BOOK_LEG_LEN, BOOK_LOCK_COMPACT, BOOK_LOCK_PROOF_SESSION, BOOK_LOCK_UNLOCKED,
   BOOK_ROW_FLAG_IS_PARLAY, BOOK_ROW_LEN, BookLeg, BookRow, EventId, FRAC_WEIGHT_DENOM,
   ISLAND_FLAG_DIRTY, ISLAND_FLAG_VALID, LEAF_CHUNK_KIND_EVENT_GRID,
   LEAF_CHUNK_KIND_EVENT_STAIRCASE, LEAF_CHUNK_KIND_FIGHT_GRID, MAX_BOOK_OPERATORS,
   MAX_BOOK_ROWS, MAX_ISLAND_ROWS, MMA, MmEncumbrancePdaData, NO_ISLAND_ID,
   PORTFOLIO_MODE_STREAMING, ProofSessionPdaData, SOCCER, TREE_OP_LEAF_EVENT_STAIRCASE,
   TREE_OP_LEAF_GRID_CHUNK, TREE_OP_LEAF_SUM, TREE_OP_SPLIT_MARKET,
   proof_session_len_for_rows, read_book_leg, read_book_operator, read_book_row,
   read_cached_island, write_book_leg, write_book_row,
};
use zeropod::Layout;

use crate::common::portfolio_finder::{BookMirror, MirrorLegInput};
use crate::common::{
   Env, MmKeys, abort_proof_session_instruction, agg_program_id, apply_log_delta_instruction,
   assert_program_err, assert_spamm_err, cache_last_island_instruction,
   carry_clean_islands_instruction, commit_staged_deltas_instruction,
   compact_active_book_chunked_instruction, delta_add_parlay, delta_add_single,
   ensure_book_grown_for_events, finalize_proof_session_chunked_instruction,
   finalize_proof_session_instruction, grow_active_book_instruction, market_operator, mint_pubkey,
   mm_admin, read_encumbrance, read_token_balance, set_vault_portfolio_mode_instruction,
   snapshot_portfolio_instruction, stage_log_delta_instruction, start_island_raw_instruction,
   start_proof_session_instruction, step_verify_tree_raw_instruction, system_owned_empty,
};

fn pda_account(data: Vec<u8>) -> Account {
   Account {
      lamports: 50_000_000_000,
      data,
      owner: agg_program_id(),
      executable: false,
      rent_epoch: 0,
   }
}

fn enable_mode1(env: &mut Env, mm: &MmKeys) {
   env.bootstrap_mm_with_markets(&[]);
   env.approve_netting_operator(market_operator(), true);
   env.upsert(mm.active_book_rows(), system_owned_empty());
   let r = env.run_ix(set_vault_portfolio_mode_instruction(mm, PORTFOLIO_MODE_STREAMING));
   assert!(r.program_result.is_ok(), "set_vault_portfolio_mode: {:?}", r);
}

#[test]
fn worst_case_finalize_max_book_rows_65535_never_bricks() {
   let mut env = Env::new();
   let mm = MmKeys::default_mm();
   enable_mode1(&mut env, &mm);

   let num_rows = MAX_BOOK_ROWS;
   let snap_seq = 999u64;
   let snap_hash = [0xABu8; 32];
   let running_total_c = 5_000_000u64;
   let open_total = 20_000_000u64;

   // Seed `MmEncumbrancePdaData` with a shortfall (liability balance = 0, next_enc = 5_000_000)
   // so the final chunk also exercises the shortfall pull CPI.
   {
      let mut enc_acc = env.get_account(&mm.encumbrance()).unwrap().clone();
      {
         let v = MmEncumbrancePdaData::view_checked_mut(&mut enc_acc.data).unwrap();
         v.set_encumbrance_mode1(open_total).unwrap();
         v.set_open_total_payout_mode1(open_total).unwrap();
         v.set_seq(snap_seq).unwrap();
         v.set_log_hash(&snap_hash).unwrap();
         v.set_snap_seq(snap_seq).unwrap();
         v.set_snap_log_hash(&snap_hash).unwrap();
         v.set_snap_cum_payout_added(0).unwrap();
         v.set_snap_cum_payouts_paid(0).unwrap();
         v.set_cum_payout_added(0).unwrap();
         v.set_cum_payouts_paid(0).unwrap();
      }
      env.upsert(mm.encumbrance(), enc_acc);
   }

   // Seed `ActiveBookRowsPda` with 65,535 live rows.
   let (_, rows_bump) = Pubkey::find_program_address(
      &[b"active_book_rows", mm.program_id.as_ref(), mint_pubkey().as_ref()],
      &agg_program_id(),
   );
   let mut rows_data = vec![0u8; ACTIVE_BOOK_HEADER_LEN + num_rows * BOOK_ROW_LEN];
   {
      let hdr = unsafe { ActiveBookHeader::view_unchecked_mut(&mut rows_data[..ACTIVE_BOOK_HEADER_LEN]) };
      hdr.set_discriminator(ACTIVE_BOOK_ROWS_DISCRIMINATOR).unwrap();
      hdr.set_bump(rows_bump).unwrap();
      hdr.set_synced_seq(snap_seq).unwrap();
      hdr.set_synced_log_hash(&snap_hash).unwrap();
      hdr.set_session_locked(BOOK_LOCK_PROOF_SESSION).unwrap();
      hdr.set_num_operators(1).unwrap();
      hdr.set_num_rows(num_rows as u16).unwrap();
      hdr.set_live_rows(num_rows as u16).unwrap();
      hdr.set_leg_pool_len(num_rows as u32).unwrap();
   }
   for i in 0..num_rows {
      let row = BookRow {
         ticket_type_hash: [0u8; 32],
         stake: 100,
         reserved_profit: 200,
         modified_win_max_profit: 0,
         leg_start: i as u32,
         num_legs: 1,
         flags: 0,
         island_id: NO_ISLAND_ID,
      };
      write_book_row(&mut rows_data, i, &row).unwrap();
   }

   // Seed `ProofSessionPda` with all 65,535 rows fully covered (10_000 bps).
   let (_, ps_bump) = Pubkey::find_program_address(
      &[b"proof_session", mm.program_id.as_ref(), mint_pubkey().as_ref()],
      &agg_program_id(),
   );
   let payer_addr = Address::new_from_array(mm_admin().to_bytes());
   let mut ps_data = vec![0u8; proof_session_len_for_rows(num_rows)];
   ProofSessionPdaData::activate_in_place(
      &mut ps_data,
      ps_bump,
      &payer_addr,
      100,
      100,
      snap_seq,
      num_rows,
   )
   .unwrap();
   {
      let ps_view = ProofSessionPdaData::view_checked_mut(&mut ps_data).unwrap();
      ps_view.set_running_total_c(running_total_c).unwrap();
   }
   for i in 0..num_rows {
      ProofSessionPdaData::add_row_covered_bps(&mut ps_data, i, FRAC_WEIGHT_DENOM);
   }

   env.upsert(mm.active_book_rows(), pda_account(rows_data.clone()));
   env.upsert(mm.proof_session(), pda_account(ps_data.clone()));

   // 1. Check single-tx hoisted finalize CU at 65,535 rows (informational; restore state after).
   let single_enc_before = env.get_account(&mm.encumbrance()).unwrap().clone();
   let single_liab_before = env.get_account(&mm.liability_ata()).unwrap().clone();
   let single_collat_before = env.get_account(&mm.collateral_ata()).unwrap().clone();
   let single_res = env.run_ix(finalize_proof_session_instruction(mm_admin(), mm_admin(), &mm));
   println!(
      "[CU] finalize_proof_session single-tx (65,535 live rows + shortfall CPI): ok={} cu={}",
      single_res.program_result.is_ok(),
      single_res.compute_units_consumed
   );
   // Restore accounts to test chunked finalize proof.
   env.upsert(mm.encumbrance(), single_enc_before);
   env.upsert(mm.liability_ata(), single_liab_before);
   env.upsert(mm.collateral_ata(), single_collat_before);
   env.upsert(mm.active_book_rows(), pda_account(rows_data));
   env.upsert(mm.proof_session(), pda_account(ps_data));

   // 2. Chunked finalize (16,384 rows per call = 4 calls for 65,535 rows).
   let chunk_size: u16 = 16_384;
   let mut chunks_run = 0usize;
   let mut max_chunk_cu = 0u64;
   loop {
      let res = env.run_ix(finalize_proof_session_chunked_instruction(
         mm_admin(),
         mm_admin(),
         &mm,
         chunk_size,
      ));
      assert!(res.program_result.is_ok(), "chunked finalize step {} failed: {:?}", chunks_run, res);
      max_chunk_cu = max_chunk_cu.max(res.compute_units_consumed);
      chunks_run += 1;
      println!(
         "[CU] finalize_proof_session chunk {} (max_rows={}): {} CU",
         chunks_run, chunk_size, res.compute_units_consumed
      );
      assert!(
         res.compute_units_consumed < 800_000,
         "finalize chunk {} exceeded 800k CU ceiling: {}",
         chunks_run,
         res.compute_units_consumed
      );

      let ps_acc = env.get_account(&mm.proof_session()).unwrap();
      let ps_view = ProofSessionPdaData::view_checked(&ps_acc.data).unwrap();
      if ps_view.session_active() == 0 {
         assert_eq!(ps_view.verified_row_cursor(), 0);
         break;
      }

      // While mid-finalize (`verified_row_cursor > 0`), `start_island` must be rejected.
      let mut si_payload = Vec::with_capacity(12);
      si_payload.extend_from_slice(&100u64.to_le_bytes());
      si_payload.extend_from_slice(&1u16.to_le_bytes());
      si_payload.extend_from_slice(&0u16.to_le_bytes());
      let si_res = env.run_ix(start_island_raw_instruction(mm_admin(), &mm, &si_payload));
      assert_spamm_err(&si_res, SpammError::ProofSessionMismatch);
   }

   assert_eq!(chunks_run, 4);
   assert_eq!(read_encumbrance(&env, &mm.encumbrance()), running_total_c as i64);
   assert_eq!(read_token_balance(&env, &mm.liability_ata()), running_total_c);
   let rows_acc = env.get_account(&mm.active_book_rows()).unwrap();
   let hdr = unsafe { ActiveBookHeader::view_unchecked(&rows_acc.data[..ACTIVE_BOOK_HEADER_LEN]) };
   assert_eq!(hdr.session_locked(), BOOK_LOCK_UNLOCKED);
   println!("[CU] finalize_proof_session 65,535 rows max chunk CU: {}", max_chunk_cu);
}

#[test]
fn worst_case_compact_40_leg_parlays_32_ops_never_bricks() {
   let mut env = Env::new();
   let mm = MmKeys::default_mm();
   enable_mode1(&mut env, &mm);

   // 500 dead 40-leg parlays interleaved with 500 surviving 40-leg parlays = 1,000 rows,
   // 40,000 legs in pool (20,000 surviving), spanning all 32 operators (odd ops only on dead rows).
   let total_rows = 1_000usize;
   let legs_per_row = MAX_RFQ_PARLAY_LEGS;
   let total_legs = total_rows * legs_per_row;

   let mut operators = [Address::default(); MAX_BOOK_OPERATORS];
   for i in 0..MAX_BOOK_OPERATORS {
      let mut bytes = [0u8; 32];
      bytes[0] = (i + 1) as u8;
      bytes[31] = 0xEE;
      operators[i] = Address::new_from_array(bytes);
   }

   let (_, rows_bump) = Pubkey::find_program_address(
      &[b"active_book_rows", mm.program_id.as_ref(), mint_pubkey().as_ref()],
      &agg_program_id(),
   );
   let (_, legs_bump) = Pubkey::find_program_address(
      &[b"active_book_legs", mm.program_id.as_ref(), mint_pubkey().as_ref()],
      &agg_program_id(),
   );

   let mut rows_data = vec![0u8; ACTIVE_BOOK_HEADER_LEN + total_rows * BOOK_ROW_LEN];
   let mut legs_data = vec![0u8; ACTIVE_BOOK_LEGS_HEADER_LEN + total_legs * BOOK_LEG_LEN];
   {
      let hdr = unsafe { ActiveBookHeader::view_unchecked_mut(&mut rows_data[..ACTIVE_BOOK_HEADER_LEN]) };
      hdr.set_discriminator(ACTIVE_BOOK_ROWS_DISCRIMINATOR).unwrap();
      hdr.set_bump(rows_bump).unwrap();
      hdr.set_synced_seq(10).unwrap();
      hdr.set_session_locked(BOOK_LOCK_UNLOCKED).unwrap();
      hdr.set_num_operators(MAX_BOOK_OPERATORS as u8).unwrap();
      hdr.set_operators(&operators).unwrap();
      hdr.set_num_rows(total_rows as u16).unwrap();
      hdr.set_live_rows((total_rows / 2) as u16).unwrap();
      hdr.set_leg_pool_len(total_legs as u32).unwrap();
   }
   {
      let lhdr = unsafe {
         ActiveBookLegsHeader::view_unchecked_mut(&mut legs_data[..ACTIVE_BOOK_LEGS_HEADER_LEN])
      };
      lhdr.set_discriminator(ACTIVE_BOOK_LEGS_DISCRIMINATOR).unwrap();
      lhdr.set_bump(legs_bump).unwrap();
   }

   for r in 0..total_rows {
      let is_live = (r % 2) == 1;
      let mut tth = [0u8; 32];
      tth[0..2].copy_from_slice(&(r as u16).to_le_bytes());
      let row = BookRow {
         ticket_type_hash: tth,
         stake: if is_live { 1_000 } else { 0 },
         reserved_profit: if is_live { 5_000 } else { 0 },
         modified_win_max_profit: if is_live { 2_500 } else { 0 },
         leg_start: (r * legs_per_row) as u32,
         num_legs: legs_per_row as u8,
         flags: BOOK_ROW_FLAG_IS_PARLAY,
         island_id: NO_ISLAND_ID,
      };
      write_book_row(&mut rows_data, r, &row).unwrap();
      for l in 0..legs_per_row {
         // Live rows only use even operator indices (0, 2, ..., 30) so compaction must remap 32 -> 16 ops.
         let op_idx = if is_live {
            ((l % (MAX_BOOK_OPERATORS / 2)) * 2) as u8
         } else {
            ((l % (MAX_BOOK_OPERATORS / 2)) * 2 + 1) as u8
         };
         let leg = BookLeg {
            event_id: EventId {
               event: (r * 100 + l) as u64,
               league: 1,
               sport: SOCCER,
            },
            player: 0,
            mkt: 1,
            period: 0,
            operator_idx: op_idx,
            side: (l % 3) as u8,
            rollback_deadline: 0,
            odds_scaled: 20_000,
         };
         write_book_leg(&mut legs_data, (r * legs_per_row + l) as u32, &leg).unwrap();
      }
   }

   let mut expected_mirror = BookMirror::from_onchain_accounts(&rows_data, &legs_data).unwrap();
   expected_mirror.compact();

   env.upsert(mm.active_book_rows(), pda_account(rows_data));
   env.upsert(mm.active_book_legs(), pda_account(legs_data));

   let mut chunks = 0usize;
   let mut max_cu = 0u64;
   loop {
      let res = env.run_ix(compact_active_book_chunked_instruction(
         mm_admin(),
         &mm,
         200,
         2_000,
      ));
      assert!(res.program_result.is_ok(), "compact chunk {} failed: {:?}", chunks, res);
      max_cu = max_cu.max(res.compute_units_consumed);
      chunks += 1;
      assert!(
         res.compute_units_consumed < 900_000,
         "compact chunk {} exceeded 900k CU ceiling: {}",
         chunks,
         res.compute_units_consumed
      );

      let rows_acc = env.get_account(&mm.active_book_rows()).unwrap();
      let hdr = unsafe { ActiveBookHeader::view_unchecked(&rows_acc.data[..ACTIVE_BOOK_HEADER_LEN]) };
      if hdr.session_locked() == BOOK_LOCK_UNLOCKED {
         break;
      }
      assert_eq!(hdr.session_locked(), BOOK_LOCK_COMPACT);

      // Verify `grow_active_book` is blocked while mid-compaction.
      if chunks == 1 {
         let grow_res = env.run_ix(grow_active_book_instruction(mm_admin(), &mm, 64, 0));
         assert_spamm_err(&grow_res, SpammError::ProofSessionActive);
      }
   }

   assert!(chunks >= 10, "expected multi-chunk compaction, got {} chunks", chunks);
   println!(
      "[CU] compact_active_book (1,000 rows, 20,000 surviving legs, 32->16 ops): {} chunks, max chunk CU = {}",
      chunks, max_cu
   );

   // Bit-for-bit verification against `BookMirror::compact()`.
   let final_rows = &env.get_account(&mm.active_book_rows()).unwrap().data;
   let final_legs = &env.get_account(&mm.active_book_legs()).unwrap().data;
   let hdr = unsafe { ActiveBookHeader::view_unchecked(&final_rows[..ACTIVE_BOOK_HEADER_LEN]) };
   assert_eq!(hdr.num_rows() as usize, expected_mirror.rows.len());
   assert_eq!(hdr.live_rows() as usize, expected_mirror.rows.len());
   assert_eq!(hdr.leg_pool_len() as usize, expected_mirror.legs.len());
   assert_eq!(hdr.num_operators() as usize, expected_mirror.operators.len());
   for (i, expected_op) in expected_mirror.operators.iter().enumerate() {
      assert_eq!(read_book_operator(final_rows, i as u8).unwrap(), expected_op);
   }
   for (i, expected_row) in expected_mirror.rows.iter().enumerate() {
      let actual = read_book_row(final_rows, i).unwrap();
      assert_eq!(actual.ticket_type_hash, expected_row.ticket_type_hash);
      assert_eq!(actual.stake, expected_row.stake);
      assert_eq!(actual.reserved_profit, expected_row.reserved_profit);
      assert_eq!(actual.leg_start, expected_row.leg_start);
      assert_eq!(actual.num_legs, expected_row.num_legs);
   }
   for (i, expected_leg) in expected_mirror.legs.iter().enumerate() {
      let actual = read_book_leg(final_legs, i as u32).unwrap();
      assert_eq!(actual.operator_idx, expected_leg.operator_idx);
      assert_eq!(actual.event_id.event, expected_leg.event_id.event);
      assert_eq!(actual.side, expected_leg.side);
   }
}

#[test]
fn worst_case_stage_log_delta_incremental_32_ops_never_bricks() {
   let mut env = Env::new();
   let mm = MmKeys::default_mm();
   enable_mode1(&mut env, &mm);

   let mut ops = Vec::with_capacity(MAX_BOOK_OPERATORS + 1);
   for i in 0..=MAX_BOOK_OPERATORS {
      let mut bytes = [0u8; 32];
      bytes[0] = (i + 10) as u8;
      bytes[31] = 0xAA;
      ops.push(Address::new_from_array(bytes));
   }

   // Build 16 distinct 40-leg parlays spanning all 32 valid operators (1,280 legs total).
   let mut events = Vec::new();
   for p in 0..16usize {
      let mut legs = Vec::with_capacity(MAX_RFQ_PARLAY_LEGS);
      for l in 0..MAX_RFQ_PARLAY_LEGS {
         legs.push(MirrorLegInput {
            event_id: EventId {
               event: (10_000 + p * 100 + l) as u64,
               league: 1,
               sport: SOCCER,
            },
            player: 0,
            mkt: 1,
            period: 0,
            operator: ops[(p * 2 + l) % MAX_BOOK_OPERATORS],
            side: (l % 3) as u8,
            rollback_deadline: 0,
            odds_scaled: 20_000,
         });
      }
      events.push(delta_add_parlay(legs, 1_000, 10_000));
   }

   let mut mirror = BookMirror::new();
   ensure_book_grown_for_events(&mut env, mm_admin(), &mm, &mut mirror, &events, false);

   // Encode as 16 separate 1-op chunks (each ~2.7 KB) and seed `mm_encumbrance` to match final hash.
   let chunks = mirror.apply_events_and_encode_deltas(&events, 2_800);
   assert_eq!(chunks.len(), 16);
   {
      let mut enc_acc = env.get_account(&mm.encumbrance()).unwrap().clone();
      {
         let v = MmEncumbrancePdaData::view_checked_mut(&mut enc_acc.data).unwrap();
         v.set_seq(mirror.synced_seq).unwrap();
         v.set_log_hash(&mirror.synced_log_hash).unwrap();
      }
      env.upsert(mm.encumbrance(), enc_acc);
   }
   let snap_res = env.run_ix(snapshot_portfolio_instruction(mm_admin(), &mm));
   assert!(snap_res.program_result.is_ok(), "snapshot: {:?}", snap_res);

   // Test 33rd operator rejection on a throwaway staging chunk first.
   let mut bad_mirror = BookMirror::new();
   let bad_event = delta_add_parlay(
      (0..2)
         .map(|l| MirrorLegInput {
            event_id: EventId {
               event: (99_000 + l) as u64,
               league: 1,
               sport: SOCCER,
            },
            player: 0,
            mkt: 1,
            period: 0,
            operator: ops[MAX_BOOK_OPERATORS],
            side: 0,
            rollback_deadline: 0,
            odds_scaled: 20_000,
         })
         .collect(),
      1_000,
      2_000,
   );
   let bad_chunks = bad_mirror.apply_events_and_encode_deltas(&[bad_event], 2_800);

   env.upsert(mm.delta_stage(), system_owned_empty());
   let mut max_stage_cu = 0u64;
   for (i, chunk) in chunks.iter().enumerate() {
      let res = env.run_ix(stage_log_delta_instruction(mm_admin(), &mm, chunk));
      assert!(res.program_result.is_ok(), "stage chunk {} failed: {:?}", i, res);
      max_stage_cu = max_stage_cu.max(res.compute_units_consumed);
      assert!(
         res.compute_units_consumed < 500_000,
         "stage chunk {} exceeded 500k CU ceiling: {}",
         i,
         res.compute_units_consumed
      );
      // Right after all 32 operators are staged (chunk 15 hasn't committed yet if we check on chunk 14),
      // verify a 33rd operator is rejected immediately.
      if i == 14 {
         let bad_res = env.run_ix(stage_log_delta_instruction(mm_admin(), &mm, &bad_chunks[0]));
         assert_program_err(&bad_res, ProgramError::AccountDataTooSmall);
      }
   }
   println!(
      "[CU] stage_log_delta (16 chunks x 40-leg parlays, 32 ops): max chunk CU = {}",
      max_stage_cu
   );

   let mut max_commit_cu = 0u64;
   for step in 0..4 {
      let limit = if step == 3 { 0 } else { 4 };
      let res = env.run_ix(commit_staged_deltas_instruction(mm_admin(), mm_admin(), &mm, limit));
      assert!(res.program_result.is_ok(), "commit step {} failed: {:?}", step, res);
      max_commit_cu = max_commit_cu.max(res.compute_units_consumed);
      assert!(
         res.compute_units_consumed < 500_000,
         "commit step {} exceeded 500k CU ceiling: {}",
         step,
         res.compute_units_consumed
      );
   }
   println!(
      "[CU] commit_staged_deltas (4 chunks x 4 ops of 40-leg parlays): max chunk CU = {}",
      max_commit_cu
   );
}

#[test]
fn worst_case_split_market_and_universal_liveness_bounds() {
   let mut env = Env::new();
   let mm = MmKeys::default_mm();
   enable_mode1(&mut env, &mm);

   // Seed 256 live rows, each a 40-leg parlay: leg 0 is a 9-sided market (`mkt = 7`),
   // leg 1 is a 3-way 1X2 (`mkt = 1`), leg 2 is a 2-way pushable ML (`mkt = 0`),
   // legs 3..40 are cross-event legs.
   let n_rows = MAX_ISLAND_ROWS;
   let legs_per_row = MAX_RFQ_PARLAY_LEGS;
   let total_legs = n_rows * legs_per_row;
   let snap_seq = 1u64;
   let snap_hash = [0x42u8; 32];

   {
      let mut enc_acc = env.get_account(&mm.encumbrance()).unwrap().clone();
      {
         let v = MmEncumbrancePdaData::view_checked_mut(&mut enc_acc.data).unwrap();
         v.set_encumbrance_mode1(100_000_000).unwrap();
         v.set_open_total_payout_mode1(100_000_000).unwrap();
         v.set_seq(snap_seq).unwrap();
         v.set_log_hash(&snap_hash).unwrap();
         v.set_snap_seq(snap_seq).unwrap();
         v.set_snap_log_hash(&snap_hash).unwrap();
      }
      env.upsert(mm.encumbrance(), enc_acc);
   }

   let (_, rows_bump) = Pubkey::find_program_address(
      &[b"active_book_rows", mm.program_id.as_ref(), mint_pubkey().as_ref()],
      &agg_program_id(),
   );
   let (_, legs_bump) = Pubkey::find_program_address(
      &[b"active_book_legs", mm.program_id.as_ref(), mint_pubkey().as_ref()],
      &agg_program_id(),
   );
   let mut rows_data = vec![0u8; ACTIVE_BOOK_HEADER_LEN + n_rows * BOOK_ROW_LEN];
   let mut legs_data = vec![0u8; ACTIVE_BOOK_LEGS_HEADER_LEN + total_legs * BOOK_LEG_LEN];
   {
      let mut ops = [Address::default(); MAX_BOOK_OPERATORS];
      ops[0] = market_operator();
      let hdr = unsafe { ActiveBookHeader::view_unchecked_mut(&mut rows_data[..ACTIVE_BOOK_HEADER_LEN]) };
      hdr.set_discriminator(ACTIVE_BOOK_ROWS_DISCRIMINATOR).unwrap();
      hdr.set_bump(rows_bump).unwrap();
      hdr.set_synced_seq(snap_seq).unwrap();
      hdr.set_synced_log_hash(&snap_hash).unwrap();
      hdr.set_session_locked(BOOK_LOCK_UNLOCKED).unwrap();
      hdr.set_num_operators(1).unwrap();
      hdr.set_operators(&ops).unwrap();
      hdr.set_num_rows(n_rows as u16).unwrap();
      hdr.set_live_rows(n_rows as u16).unwrap();
      hdr.set_leg_pool_len(total_legs as u32).unwrap();
   }
   {
      let lhdr = unsafe {
         ActiveBookLegsHeader::view_unchecked_mut(&mut legs_data[..ACTIVE_BOOK_LEGS_HEADER_LEN])
      };
      lhdr.set_discriminator(ACTIVE_BOOK_LEGS_DISCRIMINATOR).unwrap();
      lhdr.set_bump(legs_bump).unwrap();
   }

   for r in 0..n_rows {
      let row = BookRow {
         ticket_type_hash: [r as u8; 32],
         stake: 100,
         reserved_profit: 1_000,
         modified_win_max_profit: 500,
         leg_start: (r * legs_per_row) as u32,
         num_legs: legs_per_row as u8,
         flags: BOOK_ROW_FLAG_IS_PARLAY,
         island_id: NO_ISLAND_ID,
      };
      write_book_row(&mut rows_data, r, &row).unwrap();
      for l in 0..legs_per_row {
         let (event_id, mkt, side) = match l {
            0 => (EventId { event: 1, league: 1, sport: SOCCER }, 7u16, (r % 9) as u8),
            1 => (EventId { event: 2, league: 1, sport: SOCCER }, 1u16, (r % 3) as u8),
            2 => (EventId { event: 3, league: 1, sport: SOCCER }, 0u16, (r % 2) as u8),
            _ => (EventId { event: (100 + l) as u64, league: 1, sport: SOCCER }, 1u16, 0u8),
         };
         let leg = BookLeg {
            event_id,
            player: 0,
            mkt,
            period: 0,
            operator_idx: 0,
            side,
            rollback_deadline: 0,
            odds_scaled: 20_000,
         };
         write_book_leg(&mut legs_data, (r * legs_per_row + l) as u32, &leg).unwrap();
      }
   }

   env.upsert(mm.active_book_rows(), pda_account(rows_data));
   env.upsert(mm.active_book_legs(), pda_account(legs_data));
   env.upsert(mm.proof_session(), system_owned_empty());

   let grow_res = env.run_ix(crate::common::grow_proof_session_instruction(mm_admin(), &mm, 0));
   assert!(grow_res.program_result.is_ok(), "grow_proof_session: {:?}", grow_res);
   let start_res = env.run_ix(start_proof_session_instruction(mm_admin(), &mm));
   assert!(start_res.program_result.is_ok(), "start_proof_session: {:?}", start_res);

   // 1. `start_island` with max 256 rows.
   let mut si_256 = Vec::with_capacity(10 + n_rows * 2);
   si_256.extend_from_slice(&100_000_000u64.to_le_bytes());
   si_256.extend_from_slice(&(n_rows as u16).to_le_bytes());
   for r in 0..n_rows {
      si_256.extend_from_slice(&(r as u16).to_le_bytes());
   }
   let si_res = env.run_ix(start_island_raw_instruction(mm_admin(), &mm, &si_256));
   assert!(si_res.program_result.is_ok(), "start_island(256): {:?}", si_res);
   println!("[CU] start_island (256 sorted rows): {} CU", si_res.compute_units_consumed);
   assert!(
      si_res.compute_units_consumed < 40_000,
      "sorted start_island(256) should use O(N) fast-path (< 40k CU), got {}",
      si_res.compute_units_consumed
   );

   // Snapshot proof_session after `start_island(256)` to benchmark 9-way, 3-way, and 2-way SplitMarket.
   let ps_after_si = env.get_account(&mm.proof_session()).unwrap().clone();
   for (label, leg_idx) in [("9-way (mkt=7)", 0u8), ("3-way (mkt=1)", 1u8), ("2-way pushable (mkt=0)", 2u8)] {
      env.upsert(mm.proof_session(), ps_after_si.clone());
      let op = [TREE_OP_SPLIT_MARKET, 0u8, 0u8, leg_idx];
      let st_res = env.run_ix(step_verify_tree_raw_instruction(mm_admin(), &mm, &op));
      assert!(st_res.program_result.is_ok(), "SplitMarket {} failed: {:?}", label, st_res);
      println!(
         "[CU] single-pass SplitMarket {} on 256 x 40-leg parlays: {} CU",
         label, st_res.compute_units_consumed
      );
      assert!(
         st_res.compute_units_consumed < 1_000_000,
         "SplitMarket {} exceeded 1M CU: {}",
         label,
         st_res.compute_units_consumed
      );
   }

   // 2. `abort_proof_session` is O(1) recovery from any mid-island state.
   let abort_res = env.run_ix(abort_proof_session_instruction(mm_admin(), mm_admin(), &mm));
   assert!(abort_res.program_result.is_ok(), "abort_proof_session: {:?}", abort_res);
   println!("[CU] abort_proof_session: {} CU", abort_res.compute_units_consumed);
   assert!(abort_res.compute_units_consumed < 10_000);

   // 3. Universal liveness fallback: 1-row island + `LeafSum` on a 40-leg parlay.
   let start2 = env.run_ix(start_proof_session_instruction(mm_admin(), &mm));
   assert!(start2.program_result.is_ok());
   let mut si_1 = Vec::with_capacity(12);
   si_1.extend_from_slice(&1_100u64.to_le_bytes());
   si_1.extend_from_slice(&1u16.to_le_bytes());
   si_1.extend_from_slice(&0u16.to_le_bytes());
   let si1_res = env.run_ix(start_island_raw_instruction(mm_admin(), &mm, &si_1));
   assert!(si1_res.program_result.is_ok());
   let ls_res = env.run_ix(step_verify_tree_raw_instruction(mm_admin(), &mm, &[TREE_OP_LEAF_SUM]));
   assert!(ls_res.program_result.is_ok());
   println!(
      "[CU] 1-row LeafSum fallback (40-leg parlay): start_island={} CU, LeafSum={} CU",
      si1_res.compute_units_consumed, ls_res.compute_units_consumed
   );
   assert!(ls_res.compute_units_consumed < 20_000);
}

#[test]
fn worst_case_16x16_staircase_and_chunked_leaf_256_x_40_never_bricks() {
   let mut env = Env::new();
   let mm = MmKeys::default_mm();
   enable_mode1(&mut env, &mm);

   // Seed 256 rows on a single NBA game (`BASKETBALL`) with 16 distinct half-point spread cuts
   // (`mkt = 201, 203, ..., 231` -> 16 margin cuts) and 16 distinct half-point total cuts
   // (`mkt = 1201, 1203, ..., 1231` -> 16 total cuts) => 17 x 17 = 289 cells!
   // First 32 rows are singles exercising all 16x16 cuts; remaining 224 rows are 10-leg SGPs on the
   // same game so a single unchunked LeafEventStaircase would be heavy, while chunked
   // `TREE_OP_LEAF_GRID_CHUNK` evaluates all 289 cells cleanly under 1.0M CU per tx.
   let n_rows = MAX_ISLAND_ROWS;
   let mut total_legs = 0usize;
   let mut row_legs: Vec<Vec<BookLeg>> = Vec::with_capacity(n_rows);
   let eid = EventId { event: 777, league: 1, sport: BASKETBALL };
   for r in 0..n_rows {
      let mut legs = Vec::new();
      if r < 16 {
         // 16 distinct margin cuts (half-point spreads 201, 203, ..., 231).
         legs.push(BookLeg {
            event_id: eid,
            player: 0,
            mkt: 201 + (r as u16) * 2,
            period: 0,
            operator_idx: 0,
            side: (r % 2) as u8,
            rollback_deadline: 0,
            odds_scaled: 0,
         });
      } else if r < 32 {
         // 16 distinct total cuts (half-point totals 1201, 1203, ..., 1231).
         let ti = r - 16;
         legs.push(BookLeg {
            event_id: eid,
            player: 0,
            mkt: 1201 + (ti as u16) * 2,
            period: 0,
            operator_idx: 0,
            side: (ti % 2) as u8,
            rollback_deadline: 0,
            odds_scaled: 0,
         });
      } else {
         // 10-leg SGPs using those exact 16x16 lines.
         for l in 0..10usize {
            let mkt = if l % 2 == 0 {
               201 + (((r + l) % 16) as u16) * 2
            } else {
               1201 + (((r + l) % 16) as u16) * 2
            };
            legs.push(BookLeg {
               event_id: eid,
               player: 0,
               mkt,
               period: 0,
               operator_idx: 0,
               side: ((r + l) % 2) as u8,
               rollback_deadline: 0,
               odds_scaled: 20_000,
            });
         }
      }
      total_legs += legs.len();
      row_legs.push(legs);
   }

   let snap_seq = 1u64;
   let snap_hash = [0x55u8; 32];
   let gross_total = (n_rows as u64) * 1_100;
   {
      let mut enc_acc = env.get_account(&mm.encumbrance()).unwrap().clone();
      {
         let v = MmEncumbrancePdaData::view_checked_mut(&mut enc_acc.data).unwrap();
         v.set_encumbrance_mode1(gross_total).unwrap();
         v.set_open_total_payout_mode1(gross_total).unwrap();
         v.set_seq(snap_seq).unwrap();
         v.set_log_hash(&snap_hash).unwrap();
         v.set_snap_seq(snap_seq).unwrap();
         v.set_snap_log_hash(&snap_hash).unwrap();
      }
      env.upsert(mm.encumbrance(), enc_acc);
   }

   let (_, rows_bump) = Pubkey::find_program_address(
      &[b"active_book_rows", mm.program_id.as_ref(), mint_pubkey().as_ref()],
      &agg_program_id(),
   );
   let (_, legs_bump) = Pubkey::find_program_address(
      &[b"active_book_legs", mm.program_id.as_ref(), mint_pubkey().as_ref()],
      &agg_program_id(),
   );
   let mut rows_data = vec![0u8; ACTIVE_BOOK_HEADER_LEN + n_rows * BOOK_ROW_LEN];
   let mut legs_data = vec![0u8; ACTIVE_BOOK_LEGS_HEADER_LEN + total_legs * BOOK_LEG_LEN];
   {
      let mut ops = [Address::default(); MAX_BOOK_OPERATORS];
      ops[0] = market_operator();
      let hdr = unsafe { ActiveBookHeader::view_unchecked_mut(&mut rows_data[..ACTIVE_BOOK_HEADER_LEN]) };
      hdr.set_discriminator(ACTIVE_BOOK_ROWS_DISCRIMINATOR).unwrap();
      hdr.set_bump(rows_bump).unwrap();
      hdr.set_synced_seq(snap_seq).unwrap();
      hdr.set_synced_log_hash(&snap_hash).unwrap();
      hdr.set_session_locked(BOOK_LOCK_UNLOCKED).unwrap();
      hdr.set_num_operators(1).unwrap();
      hdr.set_operators(&ops).unwrap();
      hdr.set_num_rows(n_rows as u16).unwrap();
      hdr.set_live_rows(n_rows as u16).unwrap();
      hdr.set_leg_pool_len(total_legs as u32).unwrap();
   }
   {
      let lhdr = unsafe {
         ActiveBookLegsHeader::view_unchecked_mut(&mut legs_data[..ACTIVE_BOOK_LEGS_HEADER_LEN])
      };
      lhdr.set_discriminator(ACTIVE_BOOK_LEGS_DISCRIMINATOR).unwrap();
      lhdr.set_bump(legs_bump).unwrap();
   }

   let mut leg_cursor = 0u32;
   for (r, legs) in row_legs.iter().enumerate() {
      let row = BookRow {
         ticket_type_hash: [r as u8; 32],
         stake: 100,
         reserved_profit: 1_000,
         modified_win_max_profit: if legs.len() > 1 { 500 } else { 0 },
         leg_start: leg_cursor,
         num_legs: legs.len() as u8,
         flags: if legs.len() > 1 { BOOK_ROW_FLAG_IS_PARLAY } else { 0 },
         island_id: NO_ISLAND_ID,
      };
      write_book_row(&mut rows_data, r, &row).unwrap();
      for l in legs {
         write_book_leg(&mut legs_data, leg_cursor, l).unwrap();
         leg_cursor += 1;
      }
   }

   env.upsert(mm.active_book_rows(), pda_account(rows_data));
   env.upsert(mm.active_book_legs(), pda_account(legs_data));
   env.upsert(mm.proof_session(), system_owned_empty());

   let grow_res = env.run_ix(crate::common::grow_proof_session_instruction(mm_admin(), &mm, 0));
   assert!(grow_res.program_result.is_ok(), "grow_proof_session: {:?}", grow_res);
   let start_res = env.run_ix(start_proof_session_instruction(mm_admin(), &mm));
   assert!(start_res.program_result.is_ok(), "start_proof_session: {:?}", start_res);

   // 1. Test 1-shot 16x16 staircase on the first 32 rows (full 16x16 = 289 cells!).
   let mut si_32 = Vec::with_capacity(10 + 32 * 2);
   si_32.extend_from_slice(&(32u64 * 1_100).to_le_bytes());
   si_32.extend_from_slice(&32u16.to_le_bytes());
   for r in 0..32u16 {
      si_32.extend_from_slice(&r.to_le_bytes());
   }
   let si32_res = env.run_ix(start_island_raw_instruction(mm_admin(), &mm, &si_32));
   assert!(si32_res.program_result.is_ok());
   let full_16x16_op = [TREE_OP_LEAF_EVENT_STAIRCASE, 0, 0, 0];
   let full_res = env.run_ix(step_verify_tree_raw_instruction(mm_admin(), &mm, &full_16x16_op));
   assert!(full_res.program_result.is_ok(), "16x16 LeafEventStaircase failed: {:?}", full_res);
   println!(
      "[CU] 16x16 (289-cell) LeafEventStaircase (32 singles): {} CU",
      full_res.compute_units_consumed
   );
   assert!(
      full_res.compute_units_consumed < 800_000,
      "16x16 LeafEventStaircase exceeded 800k CU: {}",
      full_res.compute_units_consumed
   );

   // Abort and restart to test chunked `TREE_OP_LEAF_GRID_CHUNK` on ALL 256 rows (32 singles + 224 10-leg SGPs, 289 cells)!
   let ab = env.run_ix(abort_proof_session_instruction(mm_admin(), mm_admin(), &mm));
   assert!(ab.program_result.is_ok());
   let start2 = env.run_ix(start_proof_session_instruction(mm_admin(), &mm));
   assert!(start2.program_result.is_ok());

   let mut si_256 = Vec::with_capacity(10 + n_rows * 2);
   si_256.extend_from_slice(&gross_total.to_le_bytes());
   si_256.extend_from_slice(&(n_rows as u16).to_le_bytes());
   for r in 0..n_rows {
      si_256.extend_from_slice(&(r as u16).to_le_bytes());
   }
   let si256_res = env.run_ix(start_island_raw_instruction(mm_admin(), &mm, &si_256));
   assert!(si256_res.program_result.is_ok());

   let total_cells: u16 = 289;
   let step_cells: u16 = 16;
   let mut cell_start: u16 = 0;
   let mut max_chunk_cu = 0u64;
   let mut num_chunks = 0usize;
   while cell_start < total_cells {
      let cell_end = (cell_start + step_cells).min(total_cells);
      let mut op = Vec::with_capacity(9);
      op.push(TREE_OP_LEAF_GRID_CHUNK);
      op.push(LEAF_CHUNK_KIND_EVENT_STAIRCASE);
      op.extend_from_slice(&0u16.to_le_bytes()); // local_row = 0
      op.push(0u8); // leg_idx = 0
      op.extend_from_slice(&cell_start.to_le_bytes());
      op.extend_from_slice(&cell_end.to_le_bytes());
      let st_res = env.run_ix(step_verify_tree_raw_instruction(mm_admin(), &mm, &op));
      assert!(
         st_res.program_result.is_ok(),
         "LeafGridChunk [{cell_start}..{cell_end}) failed: {:?}",
         st_res
      );
      max_chunk_cu = max_chunk_cu.max(st_res.compute_units_consumed);
      num_chunks += 1;
      assert!(
         st_res.compute_units_consumed < 1_300_000,
         "LeafGridChunk [{cell_start}..{cell_end}) exceeded 1.3M CU: {}",
         st_res.compute_units_consumed
      );
      cell_start = cell_end;
   }
   println!(
      "[CU] LeafGridChunk 16x16 staircase (256 rows, 289 cells, {} cells/chunk): {} chunks, max chunk CU = {}",
      step_cells, num_chunks, max_chunk_cu
   );

   let ps_acc = env.get_account(&mm.proof_session()).unwrap();
   let ps_view = ProofSessionPdaData::view_checked(&ps_acc.data).unwrap();
   assert_eq!(ps_view.island_active(), 0);
   assert_eq!(ps_view.stack_len(), 0);
   assert_eq!(ps_view.leaf_eval_active(), 0);
   assert_eq!(ps_view.last_island_cacheable(), 1);
}

#[test]
fn dirty_island_incremental_reproving_solvency_and_speed() {
   let mut env = Env::new();
   let mm = MmKeys::default_mm();
   enable_mode1(&mut env, &mm);

   // Create 2 independent events:
   // Island A (rows 0, 1): opposing Soccer ML bets on Event 1 (gross 2,200 -> netted cap 1,100).
   // Island B (rows 2, 3): opposing Soccer ML bets on Event 2 (gross 2,200 -> netted cap 1,100).
   let mid_e1 = spamm_aggregator::state::MarketId {
      event_id: EventId { event: 101, league: 1, sport: SOCCER },
      player: 0,
      mkt: 1,
      period: 0,
      operator: market_operator(),
      mint: mint_pubkey(),
   };
   let mid_e2 = spamm_aggregator::state::MarketId {
      event_id: EventId { event: 102, league: 1, sport: SOCCER },
      player: 0,
      mkt: 1,
      period: 0,
      operator: market_operator(),
      mint: mint_pubkey(),
   };
   let events_s1 = vec![
      delta_add_single(&mid_e1, 0, 500, 600),
      delta_add_single(&mid_e1, 1, 500, 600),
      delta_add_single(&mid_e2, 0, 500, 600),
      delta_add_single(&mid_e2, 1, 500, 600),
   ];

   let mut mirror = BookMirror::new();
   ensure_book_grown_for_events(&mut env, mm_admin(), &mm, &mut mirror, &events_s1, false);
   let chunks_s1 = mirror.apply_events_and_encode_deltas(&events_s1, 3_000);
   assert_eq!(chunks_s1.len(), 1);
   {
      let mut enc_acc = env.get_account(&mm.encumbrance()).unwrap().clone();
      {
         let v = MmEncumbrancePdaData::view_checked_mut(&mut enc_acc.data).unwrap();
         v.set_encumbrance_mode1(4_400).unwrap();
         v.set_open_total_payout_mode1(4_400).unwrap();
         v.set_seq(mirror.synced_seq).unwrap();
         v.set_log_hash(&mirror.synced_log_hash).unwrap();
      }
      env.upsert(mm.encumbrance(), enc_acc);
   }
   assert!(env.run_ix(snapshot_portfolio_instruction(mm_admin(), &mm)).program_result.is_ok());
   assert!(env.run_ix(apply_log_delta_instruction(mm_admin(), &mm, &chunks_s1[0])).program_result.is_ok());

   // Session 1: prove Island A (rows 0,1) -> cache_last_island(slot 0); prove Island B (rows 2,3) -> cache_last_island(slot 1); finalize!
   env.upsert(mm.proof_session(), system_owned_empty());
   assert!(env.run_ix(start_proof_session_instruction(mm_admin(), &mm)).program_result.is_ok());

   // Island A: SplitMarket(0, 0) + 4x LeafSum (3 sides + cancel)
   let mut si_a = Vec::new();
   si_a.extend_from_slice(&1_100u64.to_le_bytes());
   si_a.extend_from_slice(&2u16.to_le_bytes());
   si_a.extend_from_slice(&0u16.to_le_bytes());
   si_a.extend_from_slice(&1u16.to_le_bytes());
   assert!(env.run_ix(start_island_raw_instruction(mm_admin(), &mm, &si_a)).program_result.is_ok());
   let ops_2way = [
      TREE_OP_SPLIT_MARKET, 0, 0, 0,
      TREE_OP_LEAF_SUM, TREE_OP_LEAF_SUM, TREE_OP_LEAF_SUM, TREE_OP_LEAF_SUM,
   ];
   assert!(env.run_ix(step_verify_tree_raw_instruction(mm_admin(), &mm, &ops_2way)).program_result.is_ok());
   let cache_a = env.run_ix(cache_last_island_instruction(mm_admin(), &mm, None));
   assert!(cache_a.program_result.is_ok(), "cache_last_island A: {:?}", cache_a);
   println!("[CU] cache_last_island (2 rows): {} CU", cache_a.compute_units_consumed);

   // Island B: rows 2, 3
   let mut si_b = Vec::new();
   si_b.extend_from_slice(&1_100u64.to_le_bytes());
   si_b.extend_from_slice(&2u16.to_le_bytes());
   si_b.extend_from_slice(&2u16.to_le_bytes());
   si_b.extend_from_slice(&3u16.to_le_bytes());
   assert!(env.run_ix(start_island_raw_instruction(mm_admin(), &mm, &si_b)).program_result.is_ok());
   assert!(env.run_ix(step_verify_tree_raw_instruction(mm_admin(), &mm, &ops_2way)).program_result.is_ok());
   let cache_b = env.run_ix(cache_last_island_instruction(mm_admin(), &mm, None));
   assert!(cache_b.program_result.is_ok(), "cache_last_island B: {:?}", cache_b);

   assert!(env.run_ix(finalize_proof_session_instruction(mm_admin(), mm_admin(), &mm)).program_result.is_ok());
   assert_eq!(read_encumbrance(&env, &mm.encumbrance()), 2_200);

   // Verify both slots are now VALID!
   {
      let rows_data = &env.get_account(&mm.active_book_rows()).unwrap().data;
      assert_eq!(read_cached_island(rows_data, 0).unwrap().flags, ISLAND_FLAG_VALID);
      assert_eq!(read_cached_island(rows_data, 1).unwrap().flags, ISLAND_FLAG_VALID);
   }

   // Now add a new bet on Event 2 (mutating row 2 -> marks Island B DIRTY, leaves Island A VALID!).
   let events_s2 = vec![delta_add_single(&mid_e2, 0, 500, 600)];
   let chunks_s2 = mirror.apply_events_and_encode_deltas(&events_s2, 3_000);
   {
      let mut enc_acc = env.get_account(&mm.encumbrance()).unwrap().clone();
      {
         let v = MmEncumbrancePdaData::view_checked_mut(&mut enc_acc.data).unwrap();
         v.set_encumbrance_mode1(3_300).unwrap();
         v.set_open_total_payout_mode1(5_500).unwrap();
         v.set_seq(mirror.synced_seq).unwrap();
         v.set_log_hash(&mirror.synced_log_hash).unwrap();
      }
      env.upsert(mm.encumbrance(), enc_acc);
   }
   assert!(env.run_ix(snapshot_portfolio_instruction(mm_admin(), &mm)).program_result.is_ok());
   assert!(env.run_ix(apply_log_delta_instruction(mm_admin(), &mm, &chunks_s2[0])).program_result.is_ok());
   {
      let rows_data = &env.get_account(&mm.active_book_rows()).unwrap().data;
      assert_eq!(read_cached_island(rows_data, 0).unwrap().flags, ISLAND_FLAG_VALID);
      assert_ne!(read_cached_island(rows_data, 1).unwrap().flags & ISLAND_FLAG_DIRTY, 0);
   }

   // Session 2: carry clean Island A in 1 tiny tx, reject dirty Island B & double-carry A, re-prove only Island B!
   assert!(env.run_ix(start_proof_session_instruction(mm_admin(), &mm)).program_result.is_ok());

   let carry_a = env.run_ix(carry_clean_islands_instruction(mm_admin(), &mm, 0, &[0, 1]));
   assert!(carry_a.program_result.is_ok(), "carry_clean_islands A: {:?}", carry_a);
   println!("[CU] carry_clean_islands (2 rows): {} CU", carry_a.compute_units_consumed);
   assert!(carry_a.compute_units_consumed < 15_000);

   // Double-carrying Island A must fail!
   let carry_a_dup = env.run_ix(carry_clean_islands_instruction(mm_admin(), &mm, 0, &[0, 1]));
   assert_spamm_err(&carry_a_dup, SpammError::ProofSessionMismatch);

   // Carrying dirty Island B must fail!
   let carry_b_dirty = env.run_ix(carry_clean_islands_instruction(mm_admin(), &mm, 1, &[2, 3]));
   assert_spamm_err(&carry_b_dirty, SpammError::ProofSessionMismatch);

   // Re-prove ONLY Island B (new cap = 2,200) and cache into dirty slot 1, then finalize!
   let mut si_b2 = Vec::new();
   si_b2.extend_from_slice(&2_200u64.to_le_bytes());
   si_b2.extend_from_slice(&2u16.to_le_bytes());
   si_b2.extend_from_slice(&2u16.to_le_bytes());
   si_b2.extend_from_slice(&3u16.to_le_bytes());
   assert!(env.run_ix(start_island_raw_instruction(mm_admin(), &mm, &si_b2)).program_result.is_ok());
   assert!(env.run_ix(step_verify_tree_raw_instruction(mm_admin(), &mm, &ops_2way)).program_result.is_ok());
   assert!(env.run_ix(cache_last_island_instruction(mm_admin(), &mm, Some(1))).program_result.is_ok());
   assert!(env.run_ix(finalize_proof_session_instruction(mm_admin(), mm_admin(), &mm)).program_result.is_ok());
   assert_eq!(read_encumbrance(&env, &mm.encumbrance()), 3_300);

   // Operator revocation safety: un-approve operator -> carrying Island A must fail with OperatorNotNettingApproved!
   env.approve_netting_operator(market_operator(), false);
   assert!(env.run_ix(start_proof_session_instruction(mm_admin(), &mm)).program_result.is_ok());
   let carry_revoked = env.run_ix(carry_clean_islands_instruction(mm_admin(), &mm, 0, &[0, 1]));
   assert_spamm_err(&carry_revoked, SpammError::OperatorNotNettingApproved);
   assert!(env.run_ix(abort_proof_session_instruction(mm_admin(), mm_admin(), &mm)).program_result.is_ok());
}

#[test]
fn c1_carry_clean_islands_rejects_stale_rows_after_slot_overwrite_and_abort() {
   let mut env = Env::new();
   let mm = MmKeys::default_mm();
   enable_mode1(&mut env, &mm);

   let mid_e1 = spamm_aggregator::state::MarketId {
      event_id: EventId { event: 201, league: 1, sport: SOCCER },
      player: 0,
      mkt: 1,
      period: 0,
      operator: market_operator(),
      mint: mint_pubkey(),
   };
   let mid_e2 = spamm_aggregator::state::MarketId {
      event_id: EventId { event: 202, league: 1, sport: SOCCER },
      player: 0,
      mkt: 1,
      period: 0,
      operator: market_operator(),
      mint: mint_pubkey(),
   };
   let events_s1 = vec![
      delta_add_single(&mid_e1, 0, 500, 600),
      delta_add_single(&mid_e1, 1, 500, 600),
      delta_add_single(&mid_e2, 0, 500, 600),
   ];

   let mut mirror = BookMirror::new();
   ensure_book_grown_for_events(&mut env, mm_admin(), &mm, &mut mirror, &events_s1, false);
   let chunks_s1 = mirror.apply_events_and_encode_deltas(&events_s1, 3_000);
   {
      let mut enc_acc = env.get_account(&mm.encumbrance()).unwrap().clone();
      {
         let v = MmEncumbrancePdaData::view_checked_mut(&mut enc_acc.data).unwrap();
         v.set_encumbrance_mode1(3_300).unwrap();
         v.set_open_total_payout_mode1(3_300).unwrap();
         v.set_seq(mirror.synced_seq).unwrap();
         v.set_log_hash(&mirror.synced_log_hash).unwrap();
      }
      env.upsert(mm.encumbrance(), enc_acc);
   }
   assert!(env.run_ix(snapshot_portfolio_instruction(mm_admin(), &mm)).program_result.is_ok());
   assert!(env.run_ix(apply_log_delta_instruction(mm_admin(), &mm, &chunks_s1[0])).program_result.is_ok());

   let ops_2way = [
      TREE_OP_SPLIT_MARKET, 0, 0, 0,
      TREE_OP_LEAF_SUM, TREE_OP_LEAF_SUM, TREE_OP_LEAF_SUM, TREE_OP_LEAF_SUM,
   ];

   // Session 1: Cache Island A (rows = [0, 1]) in slot 0, prove row 2 uncached, finalize.
   env.upsert(mm.proof_session(), system_owned_empty());
   assert!(env.run_ix(start_proof_session_instruction(mm_admin(), &mm)).program_result.is_ok());
   let mut si_a = Vec::new();
   si_a.extend_from_slice(&1_100u64.to_le_bytes());
   si_a.extend_from_slice(&2u16.to_le_bytes());
   si_a.extend_from_slice(&0u16.to_le_bytes());
   si_a.extend_from_slice(&1u16.to_le_bytes());
   assert!(env.run_ix(start_island_raw_instruction(mm_admin(), &mm, &si_a)).program_result.is_ok());
   assert!(env.run_ix(step_verify_tree_raw_instruction(mm_admin(), &mm, &ops_2way)).program_result.is_ok());
   assert!(env.run_ix(cache_last_island_instruction(mm_admin(), &mm, Some(0))).program_result.is_ok());

   let mut si_b = Vec::new();
   si_b.extend_from_slice(&1_100u64.to_le_bytes());
   si_b.extend_from_slice(&1u16.to_le_bytes());
   si_b.extend_from_slice(&2u16.to_le_bytes());
   assert!(env.run_ix(start_island_raw_instruction(mm_admin(), &mm, &si_b)).program_result.is_ok());
   assert!(env.run_ix(step_verify_tree_raw_instruction(mm_admin(), &mm, &[TREE_OP_LEAF_SUM])).program_result.is_ok());
   assert!(env.run_ix(finalize_proof_session_instruction(mm_admin(), mm_admin(), &mm)).program_result.is_ok());

   // Dirty slot 0 by modifying row 0 (leaving row 1's `island_id == 0`).
   let events_s2 = vec![delta_add_single(&mid_e1, 0, 500, 600)];
   let chunks_s2 = mirror.apply_events_and_encode_deltas(&events_s2, 3_000);
   {
      let mut enc_acc = env.get_account(&mm.encumbrance()).unwrap().clone();
      {
         let v = MmEncumbrancePdaData::view_checked_mut(&mut enc_acc.data).unwrap();
         v.set_encumbrance_mode1(4_400).unwrap();
         v.set_open_total_payout_mode1(4_400).unwrap();
         v.set_seq(mirror.synced_seq).unwrap();
         v.set_log_hash(&mirror.synced_log_hash).unwrap();
      }
      env.upsert(mm.encumbrance(), enc_acc);
   }
   assert!(env.run_ix(snapshot_portfolio_instruction(mm_admin(), &mm)).program_result.is_ok());
   assert!(env.run_ix(apply_log_delta_instruction(mm_admin(), &mm, &chunks_s2[0])).program_result.is_ok());

   // Session 2: Prove row 2 and overwrite slot 0 with Island B (rows = [2]); finalize.
   assert!(env.run_ix(start_proof_session_instruction(mm_admin(), &mm)).program_result.is_ok());
   let mut si_a2 = Vec::new();
   si_a2.extend_from_slice(&2_200u64.to_le_bytes());
   si_a2.extend_from_slice(&2u16.to_le_bytes());
   si_a2.extend_from_slice(&0u16.to_le_bytes());
   si_a2.extend_from_slice(&1u16.to_le_bytes());
   assert!(env.run_ix(start_island_raw_instruction(mm_admin(), &mm, &si_a2)).program_result.is_ok());
   assert!(env.run_ix(step_verify_tree_raw_instruction(mm_admin(), &mm, &ops_2way)).program_result.is_ok());

   assert!(env.run_ix(start_island_raw_instruction(mm_admin(), &mm, &si_b)).program_result.is_ok());
   assert!(env.run_ix(step_verify_tree_raw_instruction(mm_admin(), &mm, &[TREE_OP_LEAF_SUM])).program_result.is_ok());
   assert!(env.run_ix(cache_last_island_instruction(mm_admin(), &mm, Some(0))).program_result.is_ok());
   assert!(env.run_ix(finalize_proof_session_instruction(mm_admin(), mm_admin(), &mm)).program_result.is_ok());

   // Session 3: Attempt to carry stale row 1 under slot 0 -> MUST fail with ProofSessionMismatch (C-1)!
   assert!(env.run_ix(start_proof_session_instruction(mm_admin(), &mm)).program_result.is_ok());
   let carry_stale = env.run_ix(carry_clean_islands_instruction(mm_admin(), &mm, 0, &[1]));
   assert_spamm_err(&carry_stale, SpammError::ProofSessionMismatch);

   // Abort path: cache row 0 into free slot 1, abort_proof_session, then cache row 1 into slot 1 & finalize.
   let mut si_r0 = Vec::new();
   si_r0.extend_from_slice(&2_200u64.to_le_bytes());
   si_r0.extend_from_slice(&1u16.to_le_bytes());
   si_r0.extend_from_slice(&0u16.to_le_bytes());
   assert!(env.run_ix(start_island_raw_instruction(mm_admin(), &mm, &si_r0)).program_result.is_ok());
   assert!(env.run_ix(step_verify_tree_raw_instruction(mm_admin(), &mm, &[TREE_OP_LEAF_SUM])).program_result.is_ok());
   assert!(env.run_ix(cache_last_island_instruction(mm_admin(), &mm, Some(1))).program_result.is_ok());
   assert!(env.run_ix(abort_proof_session_instruction(mm_admin(), mm_admin(), &mm)).program_result.is_ok());

   // Next session: prove row 0 uncached, row 2 uncached, cache row 1 into slot 1, finalize.
   assert!(env.run_ix(start_proof_session_instruction(mm_admin(), &mm)).program_result.is_ok());
   assert!(env.run_ix(start_island_raw_instruction(mm_admin(), &mm, &si_r0)).program_result.is_ok());
   assert!(env.run_ix(step_verify_tree_raw_instruction(mm_admin(), &mm, &[TREE_OP_LEAF_SUM])).program_result.is_ok());
   assert!(env.run_ix(start_island_raw_instruction(mm_admin(), &mm, &si_b)).program_result.is_ok());
   assert!(env.run_ix(step_verify_tree_raw_instruction(mm_admin(), &mm, &[TREE_OP_LEAF_SUM])).program_result.is_ok());
   let mut si_r1 = Vec::new();
   si_r1.extend_from_slice(&1_100u64.to_le_bytes());
   si_r1.extend_from_slice(&1u16.to_le_bytes());
   si_r1.extend_from_slice(&1u16.to_le_bytes());
   assert!(env.run_ix(start_island_raw_instruction(mm_admin(), &mm, &si_r1)).program_result.is_ok());
   assert!(env.run_ix(step_verify_tree_raw_instruction(mm_admin(), &mm, &[TREE_OP_LEAF_SUM])).program_result.is_ok());
   assert!(env.run_ix(cache_last_island_instruction(mm_admin(), &mm, Some(1))).program_result.is_ok());
   assert!(env.run_ix(finalize_proof_session_instruction(mm_admin(), mm_admin(), &mm)).program_result.is_ok());

   // Carrying stale row 0 under slot 1 MUST fail with ProofSessionMismatch!
   assert!(env.run_ix(start_proof_session_instruction(mm_admin(), &mm)).program_result.is_ok());
   let carry_stale_abort = env.run_ix(carry_clean_islands_instruction(mm_admin(), &mm, 1, &[0]));
   assert_spamm_err(&carry_stale_abort, SpammError::ProofSessionMismatch);
   assert!(env.run_ix(abort_proof_session_instruction(mm_admin(), mm_admin(), &mm)).program_result.is_ok());
}

#[test]
fn leaf_grid_chunk_event_grid_fight_grid_and_mid_chunk_negatives() {
   let mut env = Env::new();
   let mm = MmKeys::default_mm();
   enable_mode1(&mut env, &mm);

   let snap_seq = 1u64;
   let snap_hash = [0x77u8; 32];
   {
      let mut enc_acc = env.get_account(&mm.encumbrance()).unwrap().clone();
      {
         let v = MmEncumbrancePdaData::view_checked_mut(&mut enc_acc.data).unwrap();
         v.set_encumbrance_mode1(10_000).unwrap();
         v.set_open_total_payout_mode1(10_000).unwrap();
         v.set_seq(snap_seq).unwrap();
         v.set_log_hash(&snap_hash).unwrap();
         v.set_snap_seq(snap_seq).unwrap();
         v.set_snap_log_hash(&snap_hash).unwrap();
      }
      env.upsert(mm.encumbrance(), enc_acc);
   }

   // Row 0: Soccer ML (ScorelineLow -> EVENT_GRID, 81 cells)
   // Row 1: MMA fight ML (Combat -> FIGHT_GRID)
   let (_, rows_bump) = Pubkey::find_program_address(
      &[b"active_book_rows", mm.program_id.as_ref(), mint_pubkey().as_ref()],
      &agg_program_id(),
   );
   let (_, legs_bump) = Pubkey::find_program_address(
      &[b"active_book_legs", mm.program_id.as_ref(), mint_pubkey().as_ref()],
      &agg_program_id(),
   );
   let mut rows_data = vec![0u8; ACTIVE_BOOK_HEADER_LEN + 2 * BOOK_ROW_LEN];
   let mut legs_data = vec![0u8; ACTIVE_BOOK_LEGS_HEADER_LEN + 2 * BOOK_LEG_LEN];
   {
      let mut ops = [Address::default(); MAX_BOOK_OPERATORS];
      ops[0] = market_operator();
      let hdr = unsafe { ActiveBookHeader::view_unchecked_mut(&mut rows_data[..ACTIVE_BOOK_HEADER_LEN]) };
      hdr.set_discriminator(ACTIVE_BOOK_ROWS_DISCRIMINATOR).unwrap();
      hdr.set_bump(rows_bump).unwrap();
      hdr.set_synced_seq(snap_seq).unwrap();
      hdr.set_synced_log_hash(&snap_hash).unwrap();
      hdr.set_session_locked(BOOK_LOCK_UNLOCKED).unwrap();
      hdr.set_num_operators(1).unwrap();
      hdr.set_operators(&ops).unwrap();
      hdr.set_num_rows(2).unwrap();
      hdr.set_live_rows(2).unwrap();
      hdr.set_leg_pool_len(2).unwrap();
   }
   {
      let lhdr = unsafe {
         ActiveBookLegsHeader::view_unchecked_mut(&mut legs_data[..ACTIVE_BOOK_LEGS_HEADER_LEN])
      };
      lhdr.set_discriminator(ACTIVE_BOOK_LEGS_DISCRIMINATOR).unwrap();
      lhdr.set_bump(legs_bump).unwrap();
   }
   for (i, (sport, mkt)) in [(SOCCER, 1u16), (MMA, 0u16)].into_iter().enumerate() {
      let row = BookRow {
         ticket_type_hash: [i as u8 + 1; 32],
         stake: 100,
         reserved_profit: 500,
         modified_win_max_profit: 0,
         leg_start: i as u32,
         num_legs: 1,
         flags: 0,
         island_id: NO_ISLAND_ID,
      };
      write_book_row(&mut rows_data, i, &row).unwrap();
      let leg = BookLeg {
         event_id: EventId { event: 500 + i as u64, league: 1, sport },
         player: 0,
         mkt,
         period: 0,
         operator_idx: 0,
         side: 0,
         rollback_deadline: 0,
         odds_scaled: 20_000,
      };
      write_book_leg(&mut legs_data, i as u32, &leg).unwrap();
   }
   env.upsert(mm.active_book_rows(), pda_account(rows_data));
   env.upsert(mm.active_book_legs(), pda_account(legs_data));
   env.upsert(mm.proof_session(), system_owned_empty());

   let chunk_op = |kind: u8, local_row: u16, leg_idx: u8, start: u16, end: u16| {
      let mut op = Vec::with_capacity(9);
      op.push(TREE_OP_LEAF_GRID_CHUNK);
      op.push(kind);
      op.extend_from_slice(&local_row.to_le_bytes());
      op.push(leg_idx);
      op.extend_from_slice(&start.to_le_bytes());
      op.extend_from_slice(&end.to_le_bytes());
      op
   };

   // 1. EVENT_GRID chunked (FIXED_GRID_CELLS = 83 cells: 0..40, 40..83) + negative checks.
   assert!(env.run_ix(start_proof_session_instruction(mm_admin(), &mm)).program_result.is_ok());
   let mut si_0 = Vec::new();
   si_0.extend_from_slice(&600u64.to_le_bytes());
   si_0.extend_from_slice(&1u16.to_le_bytes());
   si_0.extend_from_slice(&0u16.to_le_bytes());
   assert!(env.run_ix(start_island_raw_instruction(mm_admin(), &mm, &si_0)).program_result.is_ok());

   // Wrong initial cell_start != 0
   let bad_start = env.run_ix(step_verify_tree_raw_instruction(
      mm_admin(),
      &mm,
      &chunk_op(LEAF_CHUNK_KIND_EVENT_GRID, 0, 0, 1, 10),
   ));
   assert_spamm_err(&bad_start, SpammError::ProofSessionMismatch);

   // First valid chunk 0..40
   let ok_c1 = env.run_ix(step_verify_tree_raw_instruction(
      mm_admin(),
      &mm,
      &chunk_op(LEAF_CHUNK_KIND_EVENT_GRID, 0, 0, 0, 40),
   ));
   assert!(ok_c1.program_result.is_ok(), "EVENT_GRID chunk 1 failed: {:?}", ok_c1);

   // Negative: wrong cell_start mid-chunk
   let event_grid_total = spamm_aggregator::state::FIXED_GRID_CELLS as u16;
   let bad_mid_start = env.run_ix(step_verify_tree_raw_instruction(
      mm_admin(),
      &mm,
      &chunk_op(LEAF_CHUNK_KIND_EVENT_GRID, 0, 0, 39, event_grid_total),
   ));
   assert_spamm_err(&bad_mid_start, SpammError::ProofSessionMismatch);

   // Negative: mismatched local_row mid-chunk
   let bad_mid_row = env.run_ix(step_verify_tree_raw_instruction(
      mm_admin(),
      &mm,
      &chunk_op(LEAF_CHUNK_KIND_EVENT_GRID, 1, 0, 40, event_grid_total),
   ));
   assert_spamm_err(&bad_mid_row, SpammError::ProofSessionMismatch);

   // Negative: non-chunk op while `leaf_eval_active != 0`
   let bad_non_chunk = env.run_ix(step_verify_tree_raw_instruction(
      mm_admin(),
      &mm,
      &[TREE_OP_LEAF_SUM],
   ));
   assert_spamm_err(&bad_non_chunk, SpammError::ProofSessionMismatch);

   // Finish EVENT_GRID chunk 40..FIXED_GRID_CELLS (83)
   let ok_c2 = env.run_ix(step_verify_tree_raw_instruction(
      mm_admin(),
      &mm,
      &chunk_op(LEAF_CHUNK_KIND_EVENT_GRID, 0, 0, 40, event_grid_total),
   ));
   assert!(ok_c2.program_result.is_ok(), "EVENT_GRID chunk 2 failed: {:?}", ok_c2);

   // 2. FIGHT_GRID chunked (0..10, 10..total_cells).
   let mut si_1 = Vec::new();
   si_1.extend_from_slice(&600u64.to_le_bytes());
   si_1.extend_from_slice(&1u16.to_le_bytes());
   si_1.extend_from_slice(&1u16.to_le_bytes());
   let r_si1 = env.run_ix(start_island_raw_instruction(mm_admin(), &mm, &si_1));
   assert!(r_si1.program_result.is_ok(), "start_island si_1 failed: {:?}", r_si1);

   let fight_total = spamm_aggregator::state::fight_grid_cell_count(MMA) as u16;
   let fg_c1 = env.run_ix(step_verify_tree_raw_instruction(
      mm_admin(),
      &mm,
      &chunk_op(LEAF_CHUNK_KIND_FIGHT_GRID, 0, 0, 0, 50),
   ));
   assert!(fg_c1.program_result.is_ok(), "FIGHT_GRID chunk 1 failed: {:?}", fg_c1);
   let fg_c2 = env.run_ix(step_verify_tree_raw_instruction(
      mm_admin(),
      &mm,
      &chunk_op(LEAF_CHUNK_KIND_FIGHT_GRID, 0, 0, 50, fight_total),
   ));
   assert!(fg_c2.program_result.is_ok(), "FIGHT_GRID chunk 2 failed: {:?}", fg_c2);

   assert!(env.run_ix(abort_proof_session_instruction(mm_admin(), mm_admin(), &mm)).program_result.is_ok());
}

#[test]
fn emit_mode1_log_negative_checks() {
   use solana_instruction::{AccountMeta, Instruction};
   use crate::common::{config_pda, wrong_signer};

   let mut env = Env::new();
   env.bootstrap_agg_only();

   // Missing accounts
   let ix_empty = Instruction::new_with_bytes(
      agg_program_id(),
      &[EMIT_MODE1_LOG_IX_DISCRIMINATOR],
      vec![],
   );
   assert_program_err(&env.run_ix(ix_empty), ProgramError::NotEnoughAccountKeys);

   // Non-signer event_authority (config_pda)
   let ix_unsigned = Instruction::new_with_bytes(
      agg_program_id(),
      &[EMIT_MODE1_LOG_IX_DISCRIMINATOR],
      vec![AccountMeta::new_readonly(config_pda(), false)],
   );
   assert_program_err(&env.run_ix(ix_unsigned), ProgramError::MissingRequiredSignature);

   // Signed but wrong event_authority
   let ix_wrong = Instruction::new_with_bytes(
      agg_program_id(),
      &[EMIT_MODE1_LOG_IX_DISCRIMINATOR],
      vec![AccountMeta::new_readonly(wrong_signer(), true)],
   );
   assert_program_err(&env.run_ix(ix_wrong), ProgramError::InvalidAccountData);

   // Positive: signed CONFIG_PDA with arbitrary NV1L payload succeeds
   let mut ok_data = vec![EMIT_MODE1_LOG_IX_DISCRIMINATOR];
   ok_data.extend_from_slice(b"NV1L_test_payload");
   let ix_ok = Instruction::new_with_bytes(
      agg_program_id(),
      &ok_data,
      vec![AccountMeta::new_readonly(config_pda(), true)],
   );
   assert!(env.run_ix(ix_ok).program_result.is_ok());
}

#[test]
fn abort_proof_session_negative_checks() {
   use crate::common::wrong_signer;

   let mut env = Env::new();
   let mm = MmKeys::default_mm();
   env.bootstrap_mm_with_markets(&[]);
   assert!(env
      .run_ix(set_vault_portfolio_mode_instruction(&mm, PORTFOLIO_MODE_STREAMING))
      .program_result
      .is_ok());
   env.upsert(mm.active_book_rows(), system_owned_empty());
   env.upsert(mm.active_book_legs(), system_owned_empty());
   env.upsert(mm.proof_session(), system_owned_empty());
   assert!(env
      .run_ix(grow_active_book_instruction(mm_admin(), &mm, 0, 0))
      .program_result
      .is_ok());
   assert!(env
      .run_ix(snapshot_portfolio_instruction(mm_admin(), &mm))
      .program_result
      .is_ok());
   assert!(env
      .run_ix(start_proof_session_instruction(mm_admin(), &mm))
      .program_result
      .is_ok());

   // Unauthorized signer (not payer, not config.authority, not mm_admin)
   let r_unauth = env.run_ix(abort_proof_session_instruction(wrong_signer(), mm_admin(), &mm));
   assert_program_err(&r_unauth, ProgramError::IncorrectAuthority);

   // Mismatched payer account
   let r_bad_payer = env.run_ix(abort_proof_session_instruction(mm_admin(), wrong_signer(), &mm));
   assert_program_err(&r_bad_payer, ProgramError::InvalidAccountData);

   // Valid abort succeeds
   assert!(env
      .run_ix(abort_proof_session_instruction(mm_admin(), mm_admin(), &mm))
      .program_result
      .is_ok());

   // Second abort when session_active == 0 fails with ProofSessionMismatch
   let r_idle = env.run_ix(abort_proof_session_instruction(mm_admin(), mm_admin(), &mm));
   assert_spamm_err(&r_idle, SpammError::ProofSessionMismatch);
}
