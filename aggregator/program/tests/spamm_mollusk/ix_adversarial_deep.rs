//! Deep adversarial, account-substitution, griefing, and coverage-gap Mollusk SBF tests.
//!
//! Categories:
//! 1. Malicious Mode 1 prover attacks (raw `TreeOp`, `LeafGridChunk`, coverage, island cache, auth).
//! 2. Legacy & core account-substitution, authority, and replay attacks.
//! 3. Negated parlay edges, `set_vault_portfolio_mode` transitions/guards, `emit_mode1_log` inner
//!    instructions, `set_netting_route_freeze` negative tests, and low-odds dust cashout slices.

use mollusk_svm_programs_token::token;
use pinocchio::Address;
use portfolio_prover::parse_NV1L_from_inner_instructions;
use solana_account::Account;
use solana_instruction::{AccountMeta, Instruction};
use solana_program_error::ProgramError;
use solana_pubkey::Pubkey;
use solana_sdk_ids::system_program;
use zeropod::Layout;

use spamm_aggregator::constants::{
   DEFAULT_LIVE_ROLLBACK_BUCKET_SECS, MAX_PROMO_ALLOWED_MMS, MAX_PROMO_ALLOWED_OPERATORS,
};
use spamm_aggregator::errors::SpammError;
use spamm_aggregator::instructions::{
   BOOSTED_FILL_RFQ_PARLAY_IX_DISCRIMINATOR, CHANGE_CONFIG_STATUS_IX_DISCRIMINATOR,
   CRANK_LIVE_NETTING_IX_DISCRIMINATOR, EMIT_MODE1_LOG_IX_DISCRIMINATOR, FILL_CASHOUT_IX_DATA_LEN,
   FILL_CASHOUT_IX_DISCRIMINATOR, FillBetIxData,
   FillCashoutIxData, FillParlayCashoutIxData, FillParlayIxData, FillRfqBetIxData,
   FillRfqParlayIxData, ISSUE_BOOST_IX_DISCRIMINATOR,
   ROLLBACK_BET_IX_DISCRIMINATOR, SET_LIVE_CASHOUT_DELAY_IX_DISCRIMINATOR,
   SET_MM_BLACKLIST_IX_DISCRIMINATOR, SET_NETTING_ROUTE_FREEZE_IX_DISCRIMINATOR,
};
use spamm_aggregator::state::account_bet::BetResult;
use spamm_aggregator::state::{
   ACTIVE_BOOK_HEADER_LEN, ACTIVE_BOOK_LEGS_DISCRIMINATOR, ACTIVE_BOOK_LEGS_HEADER_LEN,
   ACTIVE_BOOK_ROWS_DISCRIMINATOR, ActiveBookHeader, ActiveBookLegsHeader, BOOK_LEG_LEN,
   BOOK_LOCK_PROOF_SESSION, BOOK_ROW_LEN, BOOST_ACCOUNT_SEED, BookLeg, BookRow, CachedIsland,
   ConfigPdaData, EventGameState, EventId, EventResultStatus, FRAC_WEIGHT_DENOM,
   ISLAND_FLAG_DIRTY, ISLAND_FLAG_PENDING, ISLAND_FLAG_VALID, IssueBoostIxData,
   LEAF_CHUNK_KIND_EVENT_GRID, MAX_BOOK_OPERATORS,
   MarketId, MarketResultStatus, MmEncumbrancePdaData, NO_ISLAND_ID, NettingKind,
   NettingScopeIxData, PORTFOLIO_MODE_GRIDS, PORTFOLIO_MODE_HYBRID, PORTFOLIO_MODE_STREAMING,
   ParlayLegQuoted, ProofSessionPdaData, SOCCER, TREE_OP_LEAF_GRID_CHUNK, TREE_OP_LEAF_SUM,
   TREE_OP_SPLIT_MARKET, build_rfq_parlay_message, proof_session_len_for_rows, read_cached_island,
   rfq_parlay_message_len, write_book_leg, write_book_row, write_cached_island,
};

use crate::common::portfolio_finder::BookMirror;
use crate::common::rfq::sign_rfq_message;
use crate::common::{
   Env, FREEBET_ID_BASIC, MmKeys, RFQ_MAKER_SALT, RFQ_OFFER_EXPIRY, abort_proof_session_instruction,
   admin, agg_program_id, assert_program_err, assert_spamm_err, bet_pda_for, bet_token_ata,
   bootstrap_issued_freebet, cache_last_island_instruction, carry_clean_islands_instruction,
   cashout_escrow_pda_for, cashout_escrow_placeholder, cashout_parlay_pda_for, cashout_pda_for,
   claim_cashout_escrow_instruction_with_event_seqs, clock_sysvar_pubkey, config_pda,
   create_netting_account_instruction, create_promo_issuer_ata_instruction, decode_bet,
   decode_parlay_bet, delta_add_single, encumbrance_pda, event_id_soccer, event_id_soccer_b,
   event_result_pda, event_seq_pda, fill_bet_instruction, fill_bet_netting_placeholder,
   fill_cashout_instruction, fill_cashout_metas_one_mm, fill_parlay_cashout_instruction,
   fill_rfq_bet_instruction,
   fill_rfq_parlay_instruction_for, fill_rfq_parlay_metas_for, finalize_proof_session_instruction,
   freebet_fill_parlay_instruction, freebet_fill_rfq_parlay_instruction,
   init_freebet_issuer_instruction, issuer_ata, issuer_auth, issuer_pda, liability_token_ata,
   market_operator, market_soccer_ft_pregame, market_spread_pregame, mint_pubkey, mm_admin,
   mm_collateral_ata, mm_config_pda, mm_info_pda, mm_program_id, netting_pda_for_scope,
   oracle_body_three_outcome, oracle_body_two_outcome, parlay_bet_pda_for,
   parlay_cashout_snapshots, parlay_leg, parlay_legs_fill, parlay_legs_rfq,
   post_event_result_instruction, post_market_result_instruction, post_result_for_market,
   read_encumbrance, read_encumbrance_mode, read_token_balance, revert_cashout_instruction,
   revert_cashout_instruction_with_fillers,
   rich_signer_account, rollback_bet_instruction, run_mode1_proof_cycle,
   set_vault_portfolio_mode_instruction, settle_bet_instruction_with_result,
   settle_bet_metas_with_result_and_netting, settle_parlay_instruction_for,
   settle_parlay_metas_for, sign_rfq_bet_quote, sign_rfq_bet_quote_with_salt,
   start_island_raw_instruction, step_verify_tree_raw_instruction, system_owned_empty,
   upsert_cashout_accounts, user, user_b, user_b_collateral_ata, wrong_signer,
};

const ADV_BOOST_ID: u32 = 91;

fn pda_account(data: Vec<u8>) -> Account {
   Account {
      lamports: 50_000_000_000,
      data,
      owner: agg_program_id(),
      executable: false,
      rent_epoch: 0,
   }
}

fn enable_mode(env: &mut Env, mm: &MmKeys, mode: u8) {
   env.approve_netting_operator(market_operator(), true);
   env.upsert(mm.active_book_rows(), system_owned_empty());
   let r = env.run_ix(set_vault_portfolio_mode_instruction(mm, mode));
   assert!(r.program_result.is_ok(), "set_vault_portfolio_mode({mode}): {:?}", r);
}

fn encode_start_island(cap: u64, rows: &[u16], weights: Option<&[u16]>) -> Vec<u8> {
   let mut out = Vec::with_capacity(10 + rows.len() * if weights.is_some() { 4 } else { 2 });
   out.extend_from_slice(&cap.to_le_bytes());
   out.extend_from_slice(&(rows.len() as u16).to_le_bytes());
   for &r in rows {
      out.extend_from_slice(&r.to_le_bytes());
   }
   if let Some(ws) = weights {
      assert_eq!(ws.len(), rows.len());
      for &w in ws {
         out.extend_from_slice(&w.to_le_bytes());
      }
   }
   out
}

fn encode_split_op(local_row: u16, leg_idx: u8) -> Vec<u8> {
   let mut out = Vec::with_capacity(4);
   out.push(TREE_OP_SPLIT_MARKET);
   out.extend_from_slice(&local_row.to_le_bytes());
   out.push(leg_idx);
   out
}

fn encode_chunk_op(
   kind: u8,
   local_row: u16,
   leg_idx: u8,
   cell_start: u16,
   cell_end: u16,
) -> Vec<u8> {
   let mut out = Vec::with_capacity(9);
   out.push(TREE_OP_LEAF_GRID_CHUNK);
   out.push(kind);
   out.extend_from_slice(&local_row.to_le_bytes());
   out.push(leg_idx);
   out.extend_from_slice(&cell_start.to_le_bytes());
   out.extend_from_slice(&cell_end.to_le_bytes());
   out
}

fn seed_locked_book_and_session(
   env: &mut Env,
   mm: &MmKeys,
   rows: &[BookRow],
   legs: &[BookLeg],
   snap_seq: u64,
   snap_hash: [u8; 32],
   payer: Pubkey,
) {
   let (_, rows_bump) = Pubkey::find_program_address(
      &[b"active_book_rows", mm.program_id.as_ref(), mint_pubkey().as_ref()],
      &agg_program_id(),
   );
   let (_, legs_bump) = Pubkey::find_program_address(
      &[b"active_book_legs", mm.program_id.as_ref(), mint_pubkey().as_ref()],
      &agg_program_id(),
   );
   let (_, ps_bump) = Pubkey::find_program_address(
      &[b"proof_session", mm.program_id.as_ref(), mint_pubkey().as_ref()],
      &agg_program_id(),
   );

   let mut enc_acc = env.get_account(&mm.encumbrance()).unwrap().clone();
   {
      let v = MmEncumbrancePdaData::view_checked_mut(&mut enc_acc.data).unwrap();
      v.set_seq(snap_seq).unwrap();
      v.set_log_hash(&snap_hash).unwrap();
      v.set_snap_seq(snap_seq).unwrap();
      v.set_snap_log_hash(&snap_hash).unwrap();
   }
   env.upsert(mm.encumbrance(), enc_acc);

   let mut ops = [Address::default(); MAX_BOOK_OPERATORS];
   ops[0] = market_operator();

   let mut rows_data = vec![0u8; ACTIVE_BOOK_HEADER_LEN + rows.len() * BOOK_ROW_LEN];
   {
      let hdr = unsafe {
         ActiveBookHeader::view_unchecked_mut(&mut rows_data[..ACTIVE_BOOK_HEADER_LEN])
      };
      hdr.set_discriminator(ACTIVE_BOOK_ROWS_DISCRIMINATOR).unwrap();
      hdr.set_bump(rows_bump).unwrap();
      hdr.set_synced_seq(snap_seq).unwrap();
      hdr.set_synced_log_hash(&snap_hash).unwrap();
      hdr.set_session_locked(BOOK_LOCK_PROOF_SESSION).unwrap();
      hdr.set_num_operators(1).unwrap();
      hdr.set_operators(&ops).unwrap();
      hdr.set_num_rows(rows.len() as u16).unwrap();
      let live_count = rows
         .iter()
         .filter(|r| (r.stake | r.reserved_profit) != 0)
         .count();
      hdr.set_live_rows(live_count as u16).unwrap();
      hdr.set_leg_pool_len(legs.len() as u32).unwrap();
   }
   for (i, r) in rows.iter().enumerate() {
      write_book_row(&mut rows_data, i, r).unwrap();
   }

   let mut legs_data = vec![0u8; ACTIVE_BOOK_LEGS_HEADER_LEN + legs.len() * BOOK_LEG_LEN];
   {
      let lhdr = unsafe {
         ActiveBookLegsHeader::view_unchecked_mut(&mut legs_data[..ACTIVE_BOOK_LEGS_HEADER_LEN])
      };
      lhdr.set_discriminator(ACTIVE_BOOK_LEGS_DISCRIMINATOR).unwrap();
      lhdr.set_bump(legs_bump).unwrap();
   }
   for (i, l) in legs.iter().enumerate() {
      write_book_leg(&mut legs_data, i as u32, l).unwrap();
   }

   let mut ps_data = vec![0u8; proof_session_len_for_rows(rows.len())];
   ProofSessionPdaData::activate_in_place(
      &mut ps_data,
      ps_bump,
      &Address::new_from_array(payer.to_bytes()),
      100,
      100,
      snap_seq,
      rows.len(),
   )
   .unwrap();

   env.upsert(mm.active_book_rows(), pda_account(rows_data));
   env.upsert(mm.active_book_legs(), pda_account(legs_data));
   env.upsert(mm.proof_session(), pda_account(ps_data));
}

fn single_soccer_row(idx: u32, stake: u64, reserved_profit: u64) -> (BookRow, BookLeg) {
   let mut tth = [0u8; 32];
   tth[0..4].copy_from_slice(&idx.to_le_bytes());
   let row = BookRow {
      ticket_type_hash: tth,
      stake,
      reserved_profit,
      modified_win_max_profit: 0,
      leg_start: idx,
      num_legs: 1,
      flags: 0,
      island_id: NO_ISLAND_ID,
   };
   let leg = BookLeg {
      event_id: EventId {
         event: 99_000 + idx as u64,
         league: 1,
         sport: SOCCER,
      },
      player: 0,
      mkt: 1,
      period: 1,
      operator_idx: 0,
      side: 0,
      rollback_deadline: 0,
      odds_scaled: 20_000,
   };
   (row, leg)
}

fn sign_negated_rfq_parlay(
   bet_id: u64,
   legs: &[ParlayLegQuoted],
   max_stake: u64,
   odds_scaled: u32,
   offer_expiry: u64,
   maker_salt: u64,
) -> [u8; 64] {
   let mut msg = vec![0u8; rfq_parlay_message_len(legs.len())];
   let user_addr = Address::new_from_array(user().to_bytes());
   let mm_addr = Address::new_from_array(mm_program_id().to_bytes());
   build_rfq_parlay_message(
      &mut msg,
      &user_addr,
      bet_id,
      true,
      legs.len() as u8,
      legs,
      max_stake,
      odds_scaled,
      offer_expiry,
      maker_salt,
      &mm_addr,
   )
   .unwrap();
   sign_rfq_message(&msg)
}

fn set_freeze_ix(
   mm: &MmKeys,
   authority: Pubkey,
   event_id: &EventId,
   period: u8,
   operator: Pubkey,
   mint: Pubkey,
   frozen: u8,
) -> Instruction {
   let np = netting_pda_for_scope(&mm.program_id, event_id, period, &operator, &mint);
   let scope = NettingScopeIxData {
      event_id: *event_id,
      period,
      operator: operator.to_bytes().into(),
      mint: mint.to_bytes().into(),
   };
   let mut scope_buf = [0u8; spamm_aggregator::state::NETTING_SCOPE_IX_LEN];
   zeropod::write(&scope, &mut scope_buf).unwrap();
   let mut data = Vec::with_capacity(1 + spamm_aggregator::state::NETTING_SCOPE_IX_LEN + 1);
   data.push(SET_NETTING_ROUTE_FREEZE_IX_DISCRIMINATOR);
   data.extend_from_slice(&scope_buf);
   data.push(frozen);
   Instruction {
      program_id: agg_program_id(),
      accounts: vec![
         AccountMeta::new_readonly(authority, true),
         AccountMeta::new_readonly(config_pda(), false),
         AccountMeta::new_readonly(mm.program_id, false),
         AccountMeta::new_readonly(mm.config, false),
         AccountMeta::new_readonly(mm.encumbrance(), false),
         AccountMeta::new(np, false),
      ],
      data,
   }
}

fn withdraw_ix(
   signer: Pubkey,
   mm_prog: Pubkey,
   mm_cfg: Pubkey,
   enc: Pubkey,
   liab: Pubkey,
   dest: Pubkey,
   amount: u64,
) -> Instruction {
   Instruction::new_with_bytes(
      agg_program_id(),
      &{
         let mut d = Vec::with_capacity(9);
         d.push(150);
         d.extend_from_slice(&amount.to_le_bytes());
         d
      },
      vec![
         AccountMeta::new(signer, true),
         AccountMeta::new_readonly(mm_prog, false),
         AccountMeta::new(mm_cfg, false),
         AccountMeta::new(enc, false),
         AccountMeta::new(liab, false),
         AccountMeta::new(dest, false),
         AccountMeta::new_readonly(config_pda(), false),
         AccountMeta::new_readonly(mint_pubkey(), false),
         AccountMeta::new_readonly(token::ID, false),
      ],
   )
}

fn boost_pda_for(boost_id: u32) -> Pubkey {
   Pubkey::find_program_address(
      &[
         BOOST_ACCOUNT_SEED,
         issuer_auth().as_ref(),
         mint_pubkey().as_ref(),
         &boost_id.to_le_bytes(),
      ],
      &agg_program_id(),
   )
   .0
}

fn bootstrap_boost_for(env: &mut Env, boost_id: u32, min_legs: u8) {
   env.upsert(issuer_auth(), rich_signer_account());
   env.upsert(issuer_pda(), system_owned_empty());
   env.upsert(issuer_ata(), system_owned_empty());
   env.upsert(boost_pda_for(boost_id), system_owned_empty());
   env.set_clock_unix_timestamp(1);
   assert!(env.run_ix(init_freebet_issuer_instruction()).program_result.is_ok());
   assert!(env.run_ix(create_promo_issuer_ata_instruction()).program_result.is_ok());
   env.patch_spl_token_balance(issuer_ata(), 50_000_000_000);
   let parsed = IssueBoostIxData {
      boost_id,
      expiry: 1_000_000,
      max_stake: 20_000_000,
      boost_bps: 2_000,
      min_odds_scaled: 10_000,
      max_odds_scaled: 100_000,
      min_legs,
      num_mms: 0,
      num_operators: 0,
      allowed_mms: [Address::default(); MAX_PROMO_ALLOWED_MMS],
      allowed_operators: [Address::default(); MAX_PROMO_ALLOWED_OPERATORS],
   };
   let mut body = vec![0u8; spamm_aggregator::state::ISSUE_BOOST_IX_HEADER_LEN];
   parsed.write_wire(&mut body).unwrap();
   let mut buf = vec![ISSUE_BOOST_IX_DISCRIMINATOR];
   buf.extend_from_slice(&body);
   let r = env.run_ix(Instruction::new_with_bytes(
      agg_program_id(),
      &buf,
      vec![
         AccountMeta::new(issuer_auth(), true),
         AccountMeta::new(issuer_pda(), false),
         AccountMeta::new_readonly(user(), false),
         AccountMeta::new(boost_pda_for(boost_id), false),
         AccountMeta::new_readonly(mint_pubkey(), false),
         AccountMeta::new_readonly(crate::common::rent_sysvar_pubkey(), false),
         AccountMeta::new_readonly(system_program::ID, false),
         AccountMeta::new_readonly(clock_sysvar_pubkey(), false),
      ],
   ));
   assert!(r.program_result.is_ok(), "issue_boost failed: {:?}", r);
}

// ============================================================================
// Category 1: Malicious Mode 1 Prover Attacks
// ============================================================================

#[test]
fn prover_stack_overflow_rejected() {
   let mut env = Env::new();
   let mm = MmKeys::default_mm();
   env.bootstrap_mm_with_markets(&[]);
   enable_mode(&mut env, &mm, PORTFOLIO_MODE_STREAMING);

   // 26 distinct soccer FT markets (3-way splits: net +2 frames per split).
   // 25 splits take stack from 1 -> 51 > MAX_STACK_DEPTH (48).
   let mut rows = Vec::new();
   let mut legs = Vec::new();
   for i in 0..26u32 {
      let (r, l) = single_soccer_row(i, 1_000, 1_000);
      rows.push(r);
      legs.push(l);
   }
   seed_locked_book_and_session(
      &mut env,
      &mm,
      &rows,
      &legs,
      1,
      [0x11; 32],
      mm_admin(),
   );

   let row_indices: Vec<u16> = (0..26u16).collect();
   let si = encode_start_island(50_000, &row_indices, None);
   assert!(
      env.run_ix(start_island_raw_instruction(mm_admin(), &mm, &si))
         .program_result
         .is_ok()
   );

   // Soccer 1X2 SplitMarket pushes 4 children (Home/Away/Draw/Cancel = net +3 frames/split).
   // First 15 splits: stack goes 1 -> 1 + 15*3 = 46 (still <= 48).
   let mut ops_ok = Vec::new();
   for i in 0..15u16 {
      ops_ok.extend_from_slice(&encode_split_op(i, 0));
   }
   let r_ok = env.run_ix(step_verify_tree_raw_instruction(mm_admin(), &mm, &ops_ok));
   assert!(r_ok.program_result.is_ok(), "15 splits should fit: {:?}", r_ok);

   // 16th split pushes 4 frames onto popped 45 -> 49 > MAX_STACK_DEPTH (48).
   let r_ovf = env.run_ix(step_verify_tree_raw_instruction(
      mm_admin(),
      &mm,
      &encode_split_op(15, 0),
   ));
   assert_spamm_err(&r_ovf, SpammError::ProofStackOverflow);
}

#[test]
fn prover_leaf_grid_chunk_tampering_rejected() {
   let mut env = Env::new();
   let mm = MmKeys::default_mm();
   env.bootstrap_mm_with_markets(&[]);
   enable_mode(&mut env, &mm, PORTFOLIO_MODE_STREAMING);

   let (r0, l0) = single_soccer_row(0, 1_000, 1_000);
   seed_locked_book_and_session(
      &mut env,
      &mm,
      &[r0],
      &[l0],
      2,
      [0x22; 32],
      mm_admin(),
   );

   let si = encode_start_island(10_000, &[0], None);
   assert!(
      env.run_ix(start_island_raw_instruction(mm_admin(), &mm, &si))
         .program_result
         .is_ok()
   );

   // Non-zero cell_start on initial chunk.
   let r_skip_init = env.run_ix(step_verify_tree_raw_instruction(
      mm_admin(),
      &mm,
      &encode_chunk_op(LEAF_CHUNK_KIND_EVENT_GRID, 0, 0, 1, 10),
   ));
   assert_spamm_err(&r_skip_init, SpammError::ProofSessionMismatch);

   // cell_end <= cell_start.
   let r_eq = env.run_ix(step_verify_tree_raw_instruction(
      mm_admin(),
      &mm,
      &encode_chunk_op(LEAF_CHUNK_KIND_EVENT_GRID, 0, 0, 0, 0),
   ));
   assert_program_err(&r_eq, ProgramError::InvalidInstructionData);

   // cell_end > total_cells.
   let r_oob = env.run_ix(step_verify_tree_raw_instruction(
      mm_admin(),
      &mm,
      &encode_chunk_op(LEAF_CHUNK_KIND_EVENT_GRID, 0, 0, 0, u16::MAX),
   ));
   assert_program_err(&r_oob, ProgramError::InvalidInstructionData);

   // Start valid partial chunk [0, 5).
   let r_c1 = env.run_ix(step_verify_tree_raw_instruction(
      mm_admin(),
      &mm,
      &encode_chunk_op(LEAF_CHUNK_KIND_EVENT_GRID, 0, 0, 0, 5),
   ));
   assert!(r_c1.program_result.is_ok(), "partial chunk failed: {:?}", r_c1);

   // Skip cell 5 -> [6, 10).
   let r_gap = env.run_ix(step_verify_tree_raw_instruction(
      mm_admin(),
      &mm,
      &encode_chunk_op(LEAF_CHUNK_KIND_EVENT_GRID, 0, 0, 6, 10),
   ));
   assert_spamm_err(&r_gap, SpammError::ProofSessionMismatch);

   // Overlap cell 4 -> [4, 10).
   let r_overlap = env.run_ix(step_verify_tree_raw_instruction(
      mm_admin(),
      &mm,
      &encode_chunk_op(LEAF_CHUNK_KIND_EVENT_GRID, 0, 0, 4, 10),
   ));
   assert_spamm_err(&r_overlap, SpammError::ProofSessionMismatch);

   // Change kind mid-chunk.
   let r_kind = env.run_ix(step_verify_tree_raw_instruction(
      mm_admin(),
      &mm,
      &encode_chunk_op(2, 0, 0, 5, 10),
   ));
   assert_spamm_err(&r_kind, SpammError::ProofSessionMismatch);

   // Change local_row mid-chunk.
   let r_row = env.run_ix(step_verify_tree_raw_instruction(
      mm_admin(),
      &mm,
      &encode_chunk_op(LEAF_CHUNK_KIND_EVENT_GRID, 1, 0, 5, 10),
   ));
   assert_spamm_err(&r_row, SpammError::ProofSessionMismatch);

   // Change leg_idx mid-chunk.
   let r_leg = env.run_ix(step_verify_tree_raw_instruction(
      mm_admin(),
      &mm,
      &encode_chunk_op(LEAF_CHUNK_KIND_EVENT_GRID, 0, 1, 5, 10),
   ));
   assert_spamm_err(&r_leg, SpammError::ProofSessionMismatch);

   // Non-chunk op (LeafSum) while mid-chunk.
   let r_op = env.run_ix(step_verify_tree_raw_instruction(
      mm_admin(),
      &mm,
      &[TREE_OP_LEAF_SUM],
   ));
   assert_spamm_err(&r_op, SpammError::ProofSessionMismatch);

   // Finalize while chunk is still unfinished.
   let r_fin = env.run_ix(finalize_proof_session_instruction(mm_admin(), mm_admin(), &mm));
   assert_spamm_err(&r_fin, SpammError::ProofSessionMismatch);
}

#[test]
fn prover_row_coverage_and_weight_manipulation_rejected() {
   let mut env = Env::new();
   let mm = MmKeys::default_mm();
   env.bootstrap_mm_with_markets(&[]);
   enable_mode(&mut env, &mm, PORTFOLIO_MODE_STREAMING);

   let (r0, l0) = single_soccer_row(0, 10_000, 10_000);
   let (mut r_dead, l_dead) = single_soccer_row(1, 0, 0);
   r_dead.leg_start = 1;
   seed_locked_book_and_session(
      &mut env,
      &mm,
      &[r0, r_dead],
      &[l0, l_dead],
      3,
      [0x33; 32],
      mm_admin(),
   );

   // weight == 0 rejected.
   let si_zero = encode_start_island(20_000, &[0], Some(&[0]));
   assert_program_err(
      &env.run_ix(start_island_raw_instruction(mm_admin(), &mm, &si_zero)),
      ProgramError::InvalidInstructionData,
   );

   // weight > FRAC_WEIGHT_DENOM (10_001) rejected.
   let si_over = encode_start_island(20_000, &[0], Some(&[FRAC_WEIGHT_DENOM + 1]));
   assert_program_err(
      &env.run_ix(start_island_raw_instruction(mm_admin(), &mm, &si_over)),
      ProgramError::InvalidInstructionData,
   );

   // dead row rejected.
   let si_dead = encode_start_island(20_000, &[1], None);
   assert_program_err(
      &env.run_ix(start_island_raw_instruction(mm_admin(), &mm, &si_dead)),
      ProgramError::InvalidInstructionData,
   );

   // duplicate row in same start_island rejected.
   let si_dup = encode_start_island(20_000, &[0, 0], None);
   assert_program_err(
      &env.run_ix(start_island_raw_instruction(mm_admin(), &mm, &si_dup)),
      ProgramError::InvalidInstructionData,
   );

   // Under-cover row 0 with 9_999 bps, finish island via LeafSum, finalize MUST fail.
   let si_under = encode_start_island(20_000, &[0], Some(&[9_999]));
   assert!(
      env.run_ix(start_island_raw_instruction(mm_admin(), &mm, &si_under))
         .program_result
         .is_ok()
   );
   assert!(
      env.run_ix(step_verify_tree_raw_instruction(
         mm_admin(),
         &mm,
         &[TREE_OP_LEAF_SUM],
      ))
      .program_result
      .is_ok()
   );
   let r_fin = env.run_ix(finalize_proof_session_instruction(mm_admin(), mm_admin(), &mm));
   assert_spamm_err(&r_fin, SpammError::ProofCoverageIncomplete);

   // Cover another 9_999 bps (total saturates cleanly without overflow) -> finalize now succeeds.
   assert!(
      env.run_ix(start_island_raw_instruction(mm_admin(), &mm, &si_under))
         .program_result
         .is_ok()
   );
   assert!(
      env.run_ix(step_verify_tree_raw_instruction(
         mm_admin(),
         &mm,
         &[TREE_OP_LEAF_SUM],
      ))
      .program_result
      .is_ok()
   );
   let r_fin_ok = env.run_ix(finalize_proof_session_instruction(mm_admin(), mm_admin(), &mm));
   assert!(r_fin_ok.program_result.is_ok(), "saturated coverage finalize failed: {:?}", r_fin_ok);
}

#[test]
fn prover_island_cache_attacks_rejected() {
   let mut env = Env::new();
   let mm = MmKeys::default_mm();
   env.bootstrap_mm_with_markets(&[]);
   enable_mode(&mut env, &mm, PORTFOLIO_MODE_STREAMING);

   let (mut r0, l0) = single_soccer_row(0, 1_000, 1_000);
   let (mut r1, l1) = single_soccer_row(1, 1_000, 1_000);
   r0.island_id = 0;
   r1.island_id = 1;
   seed_locked_book_and_session(
      &mut env,
      &mm,
      &[r0, r1],
      &[l0, l1],
      4,
      [0x44; 32],
      mm_admin(),
   );

   // Use real SBF instructions to cache row 0 into slot 0 as VALID (via finalize),
   // then re-open a session and cache row 1 into slot 1 as PENDING.
   let si_r0 = encode_start_island(2_000, &[0], None);
   assert!(
      env.run_ix(start_island_raw_instruction(mm_admin(), &mm, &si_r0))
         .program_result
         .is_ok()
   );
   assert!(
      env.run_ix(step_verify_tree_raw_instruction(
         mm_admin(),
         &mm,
         &[TREE_OP_LEAF_SUM],
      ))
      .program_result
      .is_ok()
   );
   assert!(
      env.run_ix(cache_last_island_instruction(mm_admin(), &mm, Some(0)))
         .program_result
         .is_ok()
   );
   // Carrying a PENDING slot must fail.
   assert_spamm_err(
      &env.run_ix(carry_clean_islands_instruction(mm_admin(), &mm, 0, &[0])),
      SpammError::ProofSessionMismatch,
   );
   // Cover row 1 (not cached yet) so finalize promotes slot 0 from PENDING -> VALID.
   let si_r1 = encode_start_island(2_000, &[1], None);
   assert!(
      env.run_ix(start_island_raw_instruction(mm_admin(), &mm, &si_r1))
         .program_result
         .is_ok()
   );
   assert!(
      env.run_ix(step_verify_tree_raw_instruction(
         mm_admin(),
         &mm,
         &[TREE_OP_LEAF_SUM],
      ))
      .program_result
      .is_ok()
   );
   assert!(
      env.run_ix(finalize_proof_session_instruction(mm_admin(), mm_admin(), &mm))
         .program_result
         .is_ok()
   );

   // Start a second session with the same snapshot so slot 0 is VALID.
   {
      let mut book_acc = env.get_account(&mm.active_book_rows()).unwrap().clone();
      let hdr = unsafe {
         ActiveBookHeader::view_unchecked_mut(&mut book_acc.data[..ACTIVE_BOOK_HEADER_LEN])
      };
      hdr.set_session_locked(BOOK_LOCK_PROOF_SESSION).unwrap();
      env.upsert(mm.active_book_rows(), book_acc);

      let (_, ps_bump) = Pubkey::find_program_address(
         &[b"proof_session", mm.program_id.as_ref(), mint_pubkey().as_ref()],
         &agg_program_id(),
      );
      let mut ps_data = vec![0u8; proof_session_len_for_rows(2)];
      ProofSessionPdaData::activate_in_place(
         &mut ps_data,
         ps_bump,
         &Address::new_from_array(mm_admin().to_bytes()),
         100,
         100,
         4,
         2,
      )
      .unwrap();
      env.upsert(mm.proof_session(), pda_account(ps_data));
   }

   // Mismatched rows_hash (pass row 1 instead of row 0).
   assert_spamm_err(
      &env.run_ix(carry_clean_islands_instruction(mm_admin(), &mm, 0, &[1])),
      SpammError::ProofSessionMismatch,
   );

   // Unapprove operator -> carry rejected with OperatorNotNettingApproved.
   env.approve_netting_operator(market_operator(), false);
   assert_spamm_err(
      &env.run_ix(carry_clean_islands_instruction(mm_admin(), &mm, 0, &[0])),
      SpammError::OperatorNotNettingApproved,
   );
   env.approve_netting_operator(market_operator(), true);

   // Valid carry succeeds once, duplicate carry in same session fails.
   assert!(
      env.run_ix(carry_clean_islands_instruction(mm_admin(), &mm, 0, &[0]))
         .program_result
         .is_ok()
   );
   assert_spamm_err(
      &env.run_ix(carry_clean_islands_instruction(mm_admin(), &mm, 0, &[0])),
      SpammError::ProofSessionMismatch,
   );

   // Fractional island (< 10_000 bps) cannot be cached.
   let si_frac = encode_start_island(2_000, &[1], Some(&[5_000]));
   assert!(
      env.run_ix(start_island_raw_instruction(mm_admin(), &mm, &si_frac))
         .program_result
         .is_ok()
   );
   assert!(
      env.run_ix(step_verify_tree_raw_instruction(
         mm_admin(),
         &mm,
         &[TREE_OP_LEAF_SUM],
      ))
      .program_result
      .is_ok()
   );
   assert_spamm_err(
      &env.run_ix(cache_last_island_instruction(mm_admin(), &mm, Some(1))),
      SpammError::ProofSessionMismatch,
   );

   // Mark slot 1 DIRTY and test carrying a DIRTY slot is rejected.
   {
      let mut book_acc = env.get_account(&mm.active_book_rows()).unwrap().clone();
      write_cached_island(
         &mut book_acc.data,
         1,
         &CachedIsland {
            cap_c: 2_000,
            op_mask: 1,
            live_rows: 1,
            flags: ISLAND_FLAG_DIRTY,
            _pad: 0,
            rows_hash: [0x99; 32],
         },
      )
      .unwrap();
      env.upsert(mm.active_book_rows(), book_acc);
   }
   assert_spamm_err(
      &env.run_ix(carry_clean_islands_instruction(mm_admin(), &mm, 1, &[1])),
      SpammError::ProofSessionMismatch,
   );
   // MUT-08 regression: VALID | DIRTY bitmask (produced by mark_cached_island_dirty) must be rejected.
   {
      let mut book_acc = env.get_account(&mm.active_book_rows()).unwrap().clone();
      write_cached_island(
         &mut book_acc.data,
         1,
         &CachedIsland {
            cap_c: 2_000,
            op_mask: 1,
            live_rows: 1,
            flags: ISLAND_FLAG_VALID | ISLAND_FLAG_DIRTY,
            _pad: 0,
            rows_hash: [0x99; 32],
         },
      )
      .unwrap();
      env.upsert(mm.active_book_rows(), book_acc);
   }
   assert_spamm_err(
      &env.run_ix(carry_clean_islands_instruction(mm_admin(), &mm, 1, &[1])),
      SpammError::ProofSessionMismatch,
   );
   // Full-weight row 1 into protected VALID slot 0 fails with ProofSessionActive.
   let si_row1_full = encode_start_island(2_000, &[1], None);
   assert!(
      env.run_ix(start_island_raw_instruction(mm_admin(), &mm, &si_row1_full))
         .program_result
         .is_ok()
   );
   assert!(
      env.run_ix(step_verify_tree_raw_instruction(
         mm_admin(),
         &mm,
         &[TREE_OP_LEAF_SUM],
      ))
      .program_result
      .is_ok()
   );
   assert_spamm_err(
      &env.run_ix(cache_last_island_instruction(mm_admin(), &mm, Some(0))),
      SpammError::ProofSessionActive,
   );
   // Caching row 1 into slot 1 succeeds as PENDING; re-caching into PENDING slot 1 fails.
   assert!(
      env.run_ix(cache_last_island_instruction(mm_admin(), &mm, Some(1)))
         .program_result
         .is_ok()
   );
   assert!(
      env.run_ix(start_island_raw_instruction(mm_admin(), &mm, &si_row1_full))
         .program_result
         .is_ok()
   );
   assert!(
      env.run_ix(step_verify_tree_raw_instruction(
         mm_admin(),
         &mm,
         &[TREE_OP_LEAF_SUM],
      ))
      .program_result
      .is_ok()
   );
   assert_spamm_err(
      &env.run_ix(cache_last_island_instruction(mm_admin(), &mm, Some(1))),
      SpammError::ProofSessionActive,
   );
}

#[test]
fn prover_unauthorized_and_wrong_payer_rejected() {
   let mut env = Env::new();
   let mm = MmKeys::default_mm();
   env.bootstrap_mm_with_markets(&[]);
   enable_mode(&mut env, &mm, PORTFOLIO_MODE_STREAMING);

   let (r0, l0) = single_soccer_row(0, 1_000, 1_000);
   seed_locked_book_and_session(
      &mut env,
      &mm,
      &[r0],
      &[l0],
      5,
      [0x55; 32],
      mm_admin(),
   );

   // Wrong signer (not session.payer) on start_island.
   let si = encode_start_island(2_000, &[0], None);
   assert_program_err(
      &env.run_ix(start_island_raw_instruction(wrong_signer(), &mm, &si)),
      ProgramError::IncorrectAuthority,
   );
   // config.authority is NOT session.payer here -> rejected on start_island too.
   assert_program_err(
      &env.run_ix(start_island_raw_instruction(admin(), &mm, &si)),
      ProgramError::IncorrectAuthority,
   );

   // Authorized prover starts island.
   assert!(
      env.run_ix(start_island_raw_instruction(mm_admin(), &mm, &si))
         .program_result
         .is_ok()
   );

   // Wrong signer on step_verify_tree.
   assert_program_err(
      &env.run_ix(step_verify_tree_raw_instruction(
         wrong_signer(),
         &mm,
         &[TREE_OP_LEAF_SUM],
      )),
      ProgramError::IncorrectAuthority,
   );
   assert!(
      env.run_ix(step_verify_tree_raw_instruction(
         mm_admin(),
         &mm,
         &[TREE_OP_LEAF_SUM],
      ))
      .program_result
      .is_ok()
   );

   // Wrong signer on cache_last_island and carry_clean_islands.
   assert_program_err(
      &env.run_ix(cache_last_island_instruction(wrong_signer(), &mm, Some(0))),
      ProgramError::IncorrectAuthority,
   );
   assert_program_err(
      &env.run_ix(carry_clean_islands_instruction(wrong_signer(), &mm, 0, &[0])),
      ProgramError::IncorrectAuthority,
   );

   // Wrong signer / wrong payer on finalize_proof_session.
   assert_program_err(
      &env.run_ix(finalize_proof_session_instruction(wrong_signer(), mm_admin(), &mm)),
      ProgramError::IncorrectAuthority,
   );
   assert_program_err(
      &env.run_ix(finalize_proof_session_instruction(mm_admin(), wrong_signer(), &mm)),
      ProgramError::InvalidAccountData,
   );

   // Wrong signer / wrong payer on abort_proof_session.
   assert_program_err(
      &env.run_ix(abort_proof_session_instruction(wrong_signer(), mm_admin(), &mm)),
      ProgramError::IncorrectAuthority,
   );
   assert_program_err(
      &env.run_ix(abort_proof_session_instruction(mm_admin(), wrong_signer(), &mm)),
      ProgramError::InvalidAccountData,
   );

   // Valid abort -> second abort on idle session rejected.
   assert!(
      env.run_ix(abort_proof_session_instruction(mm_admin(), mm_admin(), &mm))
         .program_result
         .is_ok()
   );
   assert_spamm_err(
      &env.run_ix(abort_proof_session_instruction(mm_admin(), mm_admin(), &mm)),
      SpammError::ProofSessionMismatch,
   );
}

// ============================================================================
// Category 2: Legacy & Core Account-Substitution / Authority / Replay Attacks
// ============================================================================

#[test]
fn withdraw_adversarial_account_substitution_and_bounds() {
   let mut env = Env::new();
   env.bootstrap_default_mm_spread();
   let mm2 = MmKeys::extra(1);
   let mid = market_spread_pregame(event_id_soccer());
   let body = oracle_body_two_outcome(20_000, 20_000);
   env.bootstrap_extra_mm(&mm2, &[(mid, body.as_slice())]);

   let bet = bet_pda_for(&user(), 70_001);
   env.upsert(bet, system_owned_empty());
   let fill = FillBetIxData {
      bet_id: 70_001,
      market_id: mid,
      side: 0,
      amount: 5_000_000,
      min_odds_scaled: 15_000,
      event_state_sequence: 1,
      event_game_state: EventGameState::zeroed(),
   };
   assert!(
      env.run_ix(fill_bet_instruction(
         &fill,
         bet,
         &mid,
         fill_bet_netting_placeholder(),
      ))
      .program_result
      .is_ok()
   );

   let liab = liability_token_ata();
   let enc = encumbrance_pda();
   env.patch_spl_token_balance(liab, read_token_balance(&env, &liab) + 10_000_000);
   let enc_val = read_encumbrance(&env, &enc).max(0) as u64;
   let free = read_token_balance(&env, &liab).saturating_sub(enc_val);

   // Unauthorized signer.
   assert_program_err(
      &env.run_ix(withdraw_ix(
         wrong_signer(),
         mm_program_id(),
         mm_config_pda(),
         enc,
         liab,
         mm_collateral_ata(),
         free,
      )),
      ProgramError::IncorrectAuthority,
   );

   // Wrong MM's liability ATA.
   assert_program_err(
      &env.run_ix(withdraw_ix(
         mm_admin(),
         mm_program_id(),
         mm_config_pda(),
         enc,
         mm2.liability_ata(),
         mm_collateral_ata(),
         1,
      )),
      ProgramError::IncorrectAuthority,
   );

   // Duplicate account trick: liability ATA passed as both source and destination.
   assert_program_err(
      &env.run_ix(withdraw_ix(
         mm_admin(),
         mm_program_id(),
         mm_config_pda(),
         enc,
         liab,
         liab,
         1,
      )),
      ProgramError::IncorrectAuthority,
   );

   // 1 atom above free balance.
   assert_program_err(
      &env.run_ix(withdraw_ix(
         mm_admin(),
         mm_program_id(),
         mm_config_pda(),
         enc,
         liab,
         mm_collateral_ata(),
         free + 1,
      )),
      ProgramError::InvalidInstructionData,
   );

   // 0 amount.
   assert_program_err(
      &env.run_ix(withdraw_ix(
         mm_admin(),
         mm_program_id(),
         mm_config_pda(),
         enc,
         liab,
         mm_collateral_ata(),
         0,
      )),
      ProgramError::InvalidInstructionData,
   );
}

#[test]
fn settle_bet_and_parlay_account_substitution_and_replay() {
   let mut env = Env::new();
   let m1 = market_spread_pregame(event_id_soccer());
   let m2 = market_soccer_ft_pregame(event_id_soccer_b());
   let b1 = oracle_body_two_outcome(20_000, 20_000);
   let b2 = oracle_body_three_outcome(20_000, 20_000, 20_000);
   env.bootstrap_mm_with_markets(&[(m1, b1.as_slice()), (m2, b2.as_slice())]);
   env.upsert(user_b(), rich_signer_account());
   env.patch_spl_token_balance(user_b_collateral_ata(), 1_000_000);

   // Fill single bet.
   let bet_id = 70_101u64;
   let bet = bet_pda_for(&user(), bet_id);
   env.upsert(bet, system_owned_empty());
   let fill = FillBetIxData {
      bet_id,
      market_id: m1,
      side: 0,
      amount: 4_000_000,
      min_odds_scaled: 15_000,
      event_state_sequence: 1,
      event_game_state: EventGameState::zeroed(),
   };
   assert!(
      env.run_ix(fill_bet_instruction(
         &fill,
         bet,
         &m1,
         fill_bet_netting_placeholder(),
      ))
      .program_result
      .is_ok()
   );

   // Settling before result posted fails.
   let r_early = env.run_ix(settle_bet_instruction_with_result(
      bet,
      bet_id,
      event_result_pda(&m1.event_id, &m1.operator, m1.period),
   ));
   assert_spamm_err(&r_early, SpammError::ResultNotPosted);

   // Post result for m2 (wrong event) and try settling bet on m1.
   let wrong_er = post_result_for_market(&mut env, &m2, 0, BetResult::Won);
   let r_wrong_er = env.run_ix(settle_bet_instruction_with_result(bet, bet_id, wrong_er));
   assert_program_err(&r_wrong_er, ProgramError::InvalidSeeds);

   // Post correct result for m1.
   let ok_er = post_result_for_market(&mut env, &m1, 0, BetResult::Won);

   // Wrong bettor ATA.
   let mut bad_ata_metas =
      settle_bet_metas_with_result_and_netting(bet, bet_id, ok_er, system_program::ID);
   bad_ata_metas[4] = AccountMeta::new(user_b_collateral_ata(), false);
   assert_program_err(
      &env.run_ix(Instruction::new_with_bytes(
         agg_program_id(),
         &[spamm_aggregator::instructions::SETTLE_BET_IX_DISCRIMINATOR],
         bad_ata_metas,
      )),
      ProgramError::IncorrectAuthority,
   );

   // Wrong MM liability ATA.
   let mm2 = MmKeys::extra(1);
   env.bootstrap_extra_mm(&mm2, &[(m1, b1.as_slice())]);
   let mut bad_liab_metas =
      settle_bet_metas_with_result_and_netting(bet, bet_id, ok_er, system_program::ID);
   bad_liab_metas[16] = AccountMeta::new(mm2.liability_ata(), false);
   assert_program_err(
      &env.run_ix(Instruction::new_with_bytes(
         agg_program_id(),
         &[spamm_aggregator::instructions::SETTLE_BET_IX_DISCRIMINATOR],
         bad_liab_metas,
      )),
      ProgramError::IncorrectAuthority,
   );

   // Valid settle succeeds, double-settle fails.
   assert!(
      env.run_ix(settle_bet_instruction_with_result(bet, bet_id, ok_er))
         .program_result
         .is_ok()
   );
   assert_program_err(
      &env.run_ix(settle_bet_instruction_with_result(bet, bet_id, ok_er)),
      ProgramError::InvalidAccountOwner,
   );

   // Parlay: wrong bettor ATA and premature settle.
   let pid = 70_102u64;
   let pbet = parlay_bet_pda_for(&user(), pid);
   env.upsert(pbet, system_owned_empty());
   let pfill = FillParlayIxData {
      is_negated: false,
      bet_id: pid,
      amount: 3_000_000,
      min_odds_scaled: 20_000,
      num_legs: 2,
      legs: parlay_legs_fill(&[
         parlay_leg(m1, 0, 1, EventGameState::zeroed()),
         parlay_leg(m2, 0, 1, EventGameState::zeroed()),
      ]),
   };
   assert!(
      env.run_ix(crate::common::fill_parlay_instruction(
         &pfill,
         pbet,
         &[m1, m2],
      ))
      .program_result
      .is_ok()
   );
   let mm = MmKeys::default_mm();
   assert_spamm_err(
      &env.run_ix(settle_parlay_instruction_for(
         &mm,
         pbet,
         pid,
         system_program::ID,
         system_program::ID,
         None,
      )),
      SpammError::BetNotGraded,
   );
   crate::common::grade_parlay_via_results(
      &mut env,
      pbet,
      &[(m1, 0, BetResult::Won), (m2, 0, BetResult::Won)],
   );
   let mut p_bad_ata = settle_parlay_metas_for(&mm, pbet, pid, system_program::ID, system_program::ID);
   p_bad_ata[4] = AccountMeta::new(user_b_collateral_ata(), false);
   assert_program_err(
      &env.run_ix(Instruction::new_with_bytes(
         agg_program_id(),
         &[spamm_aggregator::instructions::SETTLE_PARLAY_IX_DISCRIMINATOR],
         p_bad_ata,
      )),
      ProgramError::IncorrectAuthority,
   );
}

#[test]
fn fill_bet_and_rfq_bet_security_checks() {
   let mut env = Env::new();
   env.bootstrap_default_mm_spread();
   let mid = market_spread_pregame(event_id_soccer());
   env.set_clock_unix_timestamp(500);

   // Expired RFQ.
   let bet_exp = bet_pda_for(&user(), 70_201);
   env.upsert(bet_exp, system_owned_empty());
   let sig_exp = sign_rfq_bet_quote(
      &user(),
      70_201,
      &mid,
      &EventGameState::zeroed(),
      1,
      0,
      10_000_000,
      20_000,
      499,
   );
   let data_exp = FillRfqBetIxData {
      bet_id: 70_201,
      market_id: mid,
      side: 0,
      amount: 2_000_000,
      odds_scaled: 20_000,
      event_state_sequence: 1,
      event_game_state: EventGameState::zeroed(),
      max_stake: 10_000_000,
      offer_expiry: 499,
      maker_salt: RFQ_MAKER_SALT,
   };
   assert_spamm_err(
      &env.run_ix(fill_rfq_bet_instruction(
         &data_exp,
         &sig_exp,
         bet_exp,
         &mid,
         fill_bet_netting_placeholder(),
      )),
      SpammError::QuoteExpired,
   );

   // Tampered RFQ odds / side / amount (> max_stake).
   let bet_tam = bet_pda_for(&user(), 70_202);
   env.upsert(bet_tam, system_owned_empty());
   let sig_ok = sign_rfq_bet_quote_with_salt(
      &user(),
      &MmKeys::default_mm().program_id,
      70_202,
      &mid,
      &EventGameState::zeroed(),
      1,
      0,
      5_000_000,
      20_000,
      RFQ_OFFER_EXPIRY,
      42,
   );
   let mut data_odds = FillRfqBetIxData {
      bet_id: 70_202,
      market_id: mid,
      side: 0,
      amount: 2_000_000,
      odds_scaled: 25_000,
      event_state_sequence: 1,
      event_game_state: EventGameState::zeroed(),
      max_stake: 5_000_000,
      offer_expiry: RFQ_OFFER_EXPIRY,
      maker_salt: 42,
   };
   assert_spamm_err(
      &env.run_ix(fill_rfq_bet_instruction(
         &data_odds,
         &sig_ok,
         bet_tam,
         &mid,
         fill_bet_netting_placeholder(),
      )),
      SpammError::InvalidRfqSignature,
   );
   data_odds.odds_scaled = 20_000;
   data_odds.side = 1;
   assert_spamm_err(
      &env.run_ix(fill_rfq_bet_instruction(
         &data_odds,
         &sig_ok,
         bet_tam,
         &mid,
         fill_bet_netting_placeholder(),
      )),
      SpammError::InvalidRfqSignature,
   );
   data_odds.side = 0;
   data_odds.amount = 6_000_000;
   assert_spamm_err(
      &env.run_ix(fill_rfq_bet_instruction(
         &data_odds,
         &sig_ok,
         bet_tam,
         &mid,
         fill_bet_netting_placeholder(),
      )),
      SpammError::StakeExceedsMaxStake,
   );

   // Blacklisted MM.
   assert!(
      env.run_ix(env.agg_ix(
         SET_MM_BLACKLIST_IX_DISCRIMINATOR,
         vec![1u8],
         vec![
            AccountMeta::new_readonly(admin(), true),
            AccountMeta::new_readonly(config_pda(), false),
            AccountMeta::new_readonly(mm_program_id(), false),
            AccountMeta::new(mm_info_pda(), false),
         ],
      ))
      .program_result
      .is_ok()
   );
   data_odds.amount = 2_000_000;
   assert_spamm_err(
      &env.run_ix(fill_rfq_bet_instruction(
         &data_odds,
         &sig_ok,
         bet_tam,
         &mid,
         fill_bet_netting_placeholder(),
      )),
      SpammError::MmBlacklisted,
   );

   // Paused config.
   assert!(
      env.run_ix(env.agg_ix(
         CHANGE_CONFIG_STATUS_IX_DISCRIMINATOR,
         vec![0u8],
         vec![
            AccountMeta::new(admin(), true),
            AccountMeta::new(config_pda(), false),
            AccountMeta::new_readonly(system_program::ID, false),
         ],
      ))
      .program_result
      .is_ok()
   );
   let bet_p = bet_pda_for(&user(), 70_203);
   env.upsert(bet_p, system_owned_empty());
   let fill_p = FillBetIxData {
      bet_id: 70_203,
      market_id: mid,
      side: 0,
      amount: 1_000_000,
      min_odds_scaled: 15_000,
      event_state_sequence: 1,
      event_game_state: EventGameState::zeroed(),
   };
   assert_spamm_err(
      &env.run_ix(fill_bet_instruction(
         &fill_p,
         bet_p,
         &mid,
         fill_bet_netting_placeholder(),
      )),
      SpammError::ProgramPaused,
   );
}

#[test]
fn post_event_and_market_result_security_checks() {
   let mut env = Env::new();
   env.bootstrap_agg_only();
   let eid = event_id_soccer();
   let er = event_result_pda(&eid, &market_operator(), 1);
   env.upsert(er, system_owned_empty());

   // Unauthorized operator on post_event_result.
   assert_program_err(
      &env.run_ix(post_event_result_instruction(
         wrong_signer(),
         &eid,
         market_operator(),
         1,
         EventResultStatus::Final,
         1,
         0,
      )),
      ProgramError::IncorrectAuthority,
   );

   // Valid post_event_result, then double-post rejected (write-once).
   assert!(
      env.run_ix(post_event_result_instruction(
         market_operator(),
         &eid,
         market_operator(),
         1,
         EventResultStatus::Final,
         1,
         0,
      ))
      .program_result
      .is_ok()
   );
   assert_spamm_err(
      &env.run_ix(post_event_result_instruction(
         market_operator(),
         &eid,
         market_operator(),
         1,
         EventResultStatus::Final,
         2,
         0,
      )),
      SpammError::ResultAlreadyPosted,
   );

   // MarketResultPda checks on a player prop market (generic sport routes to MarketResultPda).
   // mkt = 11000 (Anytime Scorer) has split_market_info.has_push == false.
   let prop_mid = MarketId {
      event_id: EventId {
         event: 99_500,
         league: 1,
         sport: 99,
      },
      player: 7,
      mkt: 11000,
      period: 0,
      mint: mint_pubkey(),
      operator: market_operator(),
   };
   let mr = crate::common::market_result_pda(&prop_mid);
   env.upsert(mr, system_owned_empty());

   // Unauthorized operator on post_market_result.
   assert_program_err(
      &env.run_ix(post_market_result_instruction(
         wrong_signer(),
         &prop_mid,
         MarketResultStatus::Resolved,
         0,
      )),
      ProgramError::IncorrectAuthority,
   );

   // HalfWin on non-quarter-ball market rejected.
   assert_program_err(
      &env.run_ix(post_market_result_instruction(
         market_operator(),
         &prop_mid,
         MarketResultStatus::HalfWin,
         0,
      )),
      ProgramError::InvalidInstructionData,
   );

   // Push on market with split_market_info.has_push == false rejected.
   assert_program_err(
      &env.run_ix(post_market_result_instruction(
         market_operator(),
         &prop_mid,
         MarketResultStatus::Push,
         0,
      )),
      ProgramError::InvalidInstructionData,
   );

   // Note: mkt = 4 with player = 0 has split_market_info.has_push == false -> Push rejected.
   let btts_prop = MarketId {
      event_id: EventId {
         event: 99_501,
         league: 1,
         sport: 99,
      },
      player: 0,
      mkt: 4,
      period: 0,
      mint: mint_pubkey(),
      operator: market_operator(),
   };
   let mr_btts = crate::common::market_result_pda(&btts_prop);
   env.upsert(mr_btts, system_owned_empty());
   assert_program_err(
      &env.run_ix(post_market_result_instruction(
         market_operator(),
         &btts_prop,
         MarketResultStatus::Push,
         0,
      )),
      ProgramError::InvalidInstructionData,
   );

   // Note: player != 0 with mkt = 1001 returns split_market_info == None, so `.unwrap_or(true)`
   // currently allows posting `Push`.
   let unknown_prop = MarketId {
      event_id: EventId {
         event: 99_502,
         league: 1,
         sport: 99,
      },
      player: 7,
      mkt: 1001,
      period: 0,
      mint: mint_pubkey(),
      operator: market_operator(),
   };
   let mr_unknown = crate::common::market_result_pda(&unknown_prop);
   env.upsert(mr_unknown, system_owned_empty());
   let r_unknown_push = env.run_ix(post_market_result_instruction(
      market_operator(),
      &unknown_prop,
      MarketResultStatus::Push,
      0,
   ));
   assert!(
      r_unknown_push.program_result.is_ok(),
      "documents current unwrap_or(true) Push behavior when split_market_info is None: {:?}",
      r_unknown_push
   );

   // Double-post on MarketResultPda rejected.
   assert_spamm_err(
      &env.run_ix(post_market_result_instruction(
         market_operator(),
         &unknown_prop,
         MarketResultStatus::Resolved,
         0,
      )),
      SpammError::ResultAlreadyPosted,
   );
}

#[test]
fn cashout_escrow_and_revert_security_checks() {
   let mut env = Env::new();
   let mut mid = market_spread_pregame(event_id_soccer());
   let body = oracle_body_two_outcome(20_000, 20_000);
   let mm = MmKeys::default_mm();
   let mm2 = MmKeys::extra(1);
   env.bootstrap_mm_with_markets(&[(mid, body.as_slice())]);
   env.bootstrap_extra_mm(&mm2, &[(mid, body.as_slice())]);
   env.approve_netting_operator(market_operator(), true);
   env.patch_event_state_sequence(&event_id_soccer(), 2);
   env.patch_event_state_sequence_at(&mm2, &event_id_soccer(), 2);
   assert!(
      env.run_ix(env.agg_ix(
         SET_LIVE_CASHOUT_DELAY_IX_DISCRIMINATOR,
         30u32.to_le_bytes().to_vec(),
         vec![
            AccountMeta::new_readonly(admin(), true),
            AccountMeta::new(config_pda(), false),
            AccountMeta::new_readonly(system_program::ID, false),
         ],
      ))
      .program_result
      .is_ok()
   );

   let bet_id = 70_301u64;
   let stake = 4_000_000u64;
   let bet = bet_pda_for(&user(), bet_id);
   env.upsert(bet, system_owned_empty());
   env.set_clock_unix_timestamp(1_000);
   let fill = FillBetIxData {
      bet_id,
      market_id: mid,
      side: 0,
      amount: stake,
      min_odds_scaled: 15_000,
      event_state_sequence: 2,
      event_game_state: EventGameState::zeroed(),
   };
   assert!(
      env.run_ix(fill_bet_instruction(
         &fill,
         bet,
         &mid,
         fill_bet_netting_placeholder(),
      ))
      .program_result
      .is_ok()
   );

   let co = cashout_pda_for(&mm.program_id, 70_301);
   let escrow = cashout_escrow_pda_for(&user(), bet_id, false);
   let escrow_ata = bet_token_ata(&escrow);
   upsert_cashout_accounts(&mut env, co, escrow);
   let co_data = FillCashoutIxData {
      orig_bet_id: bet_id,
      cashout_id: 70_301,
      amount: stake,
      min_payout: 1,
      event_state_sequence: 2,
      event_game_state: EventGameState::zeroed(),
   };
   assert!(
      env.run_ix(fill_cashout_instruction(
         &co_data,
         bet,
         co,
         escrow,
         escrow_ata,
         &mid,
      ))
      .program_result
      .is_ok()
   );

   let es = event_seq_pda(&mid.event_id, &mid.operator);
   env.upsert(es, system_owned_empty());

   // Claiming before live delay -> CashoutDelayNotElapsed.
   env.set_clock_unix_timestamp(1_015);
   assert_spamm_err(
      &env.run_ix(claim_cashout_escrow_instruction_with_event_seqs(
         escrow,
         escrow_ata,
         bet,
         co,
         &[es],
      )),
      SpammError::CashoutDelayNotElapsed,
   );

   // Wrong escrow/bet pair on claim_cashout_escrow.
   let wrong_bet = bet_pda_for(&user(), 70_399);
   env.upsert(wrong_bet, system_owned_empty());
   env.set_clock_unix_timestamp(1_050);
   assert_spamm_err(
      &env.run_ix(claim_cashout_escrow_instruction_with_event_seqs(
         escrow,
         escrow_ata,
         wrong_bet,
         co,
         &[es],
      )),
      SpammError::InvalidCashout,
   );

   // Roll back co, then test wrong MM liability ATA on revert_cashout.
   assert!(
      env.run_ix(rollback_bet_instruction(admin(), co, &[]))
         .program_result
         .is_ok()
   );
   let mut bad_rev = revert_cashout_instruction(bet, co, escrow, escrow_ata);
   bad_rev.accounts[11] = AccountMeta::new(mm2.liability_ata(), false);
   assert_program_err(&env.run_ix(bad_rev), ProgramError::IncorrectAuthority);

   // H-01 style check: Mode 0 cranked live bet cashed out, rolled back, and reverted cleanly.
   let mut env2 = Env::new();
   env2.set_clock_unix_timestamp(1_000);
   let eid = event_id_soccer();
   let mid_ou = MarketId {
      event_id: eid,
      player: 0,
      mkt: 51,
      period: 1,
      operator: market_operator(),
      mint: mint_pubkey(),
   };
   env2.bootstrap_mm_with_markets(&[(mid_ou, body.as_slice())]);
   env2.patch_event_state_sequence(&eid, 2);
   env2.approve_netting_operator(market_operator(), true);
   let np = netting_pda_for_scope(&mm.program_id, &eid, 1, &market_operator(), &mint_pubkey());
   env2.upsert(np, system_owned_empty());
   assert!(
      env2.run_ix(create_netting_account_instruction(
         &mm,
         &eid,
         1,
         market_operator(),
         mint_pubkey(),
         NettingKind::FixedScorelineGrid,
      ))
      .program_result
      .is_ok()
   );
   let b_id = 70_401u64;
   let b_pda = bet_pda_for(&user(), b_id);
   env2.upsert(b_pda, system_owned_empty());
   let f_ou = FillBetIxData {
      bet_id: b_id,
      market_id: mid_ou,
      side: 0,
      amount: 2_000_000,
      min_odds_scaled: 15_000,
      event_state_sequence: 2,
      event_game_state: EventGameState::zeroed(),
   };
   assert!(
      env2.run_ix(fill_bet_instruction(&f_ou, b_pda, &mid_ou, np))
         .program_result
         .is_ok()
   );
   let deadline = ConfigPdaData::compute_rollback_deadline(1_000, DEFAULT_LIVE_ROLLBACK_BUCKET_SECS);
   env2.set_clock_unix_timestamp((deadline + 1) as i64);
   let crank_ix = Instruction {
      program_id: agg_program_id(),
      accounts: vec![
         AccountMeta::new(b_pda, false),
         AccountMeta::new_readonly(clock_sysvar_pubkey(), false),
         AccountMeta::new_readonly(mm.program_id, false),
         AccountMeta::new(mm.encumbrance(), false),
         AccountMeta::new(np, false),
      ],
      data: vec![CRANK_LIVE_NETTING_IX_DISCRIMINATOR],
   };
   assert!(env2.run_ix(crank_ix).program_result.is_ok());
   assert!(decode_bet(&env2, &b_pda).mode0_live_cranked);

   // Rollback with mismatched netting PDA (system program) fails or leaves state safe.
   let r_bad_rb = env2.run_ix(Instruction {
      program_id: agg_program_id(),
      accounts: vec![
         AccountMeta::new_readonly(admin(), true),
         AccountMeta::new_readonly(config_pda(), false),
         AccountMeta::new_readonly(agg_program_id(), false),
         AccountMeta::new(b_pda, false),
         AccountMeta::new_readonly(clock_sysvar_pubkey(), false),
         AccountMeta::new_readonly(system_program::ID, false),
         AccountMeta::new_readonly(mm.program_id, false),
         AccountMeta::new(mm.encumbrance(), false),
         AccountMeta::new_readonly(mm.liability_ata(), false),
         AccountMeta::new_readonly(system_program::ID, false),
      ],
      data: vec![ROLLBACK_BET_IX_DISCRIMINATOR],
   });
   assert_program_err(&r_bad_rb, ProgramError::InvalidAccountData);
}

// ============================================================================
// Category 3: Missing Coverage & Mode 2 / Negated Parlay Edges
// ============================================================================

#[test]
fn negated_parlay_freebet_boost_cashout_and_mode2_edges() {
   let m1 = market_spread_pregame(event_id_soccer());
   let m2 = market_soccer_ft_pregame(event_id_soccer_b());
   let b1 = oracle_body_two_outcome(20_000, 20_000);
   let b2 = oracle_body_three_outcome(20_000, 20_000, 20_000);

   // 1. freebet_fill_parlay with is_negated = true.
   let mut env_fb = Env::new();
   env_fb.bootstrap_mm_with_markets(&[(m1, b1.as_slice()), (m2, b2.as_slice())]);
   bootstrap_issued_freebet(&mut env_fb, FREEBET_ID_BASIC, 5_000_000, 10_000, 100_000, 2, &[], &[]);
   let fb_bet = parlay_bet_pda_for(&user(), 71_001);
   env_fb.upsert(fb_bet, system_owned_empty());
   let fb_payload = FillParlayIxData {
      is_negated: true,
      bet_id: 71_001,
      amount: 5_000_000,
      min_odds_scaled: 10_001,
      num_legs: 2,
      legs: parlay_legs_fill(&[
         parlay_leg(m1, 0, 1, EventGameState::zeroed()),
         parlay_leg(m2, 0, 1, EventGameState::zeroed()),
      ]),
   };
   let r_fb = env_fb.run_ix(freebet_fill_parlay_instruction(
      FREEBET_ID_BASIC,
      &fb_payload,
      fb_bet,
      &[m1, m2],
   ));
   assert!(r_fb.program_result.is_ok(), "freebet_fill_parlay negated: {:?}", r_fb);
   assert!(decode_parlay_bet(&env_fb, &fb_bet).is_negated);

   // 2. freebet_fill_rfq_parlay with is_negated = true.
   let mut env_fbr = Env::new();
   env_fbr.bootstrap_mm_with_markets(&[(m1, b1.as_slice()), (m2, b2.as_slice())]);
   bootstrap_issued_freebet(&mut env_fbr, FREEBET_ID_BASIC, 5_000_000, 10_000, 100_000, 2, &[], &[]);
   let fbr_legs = [
      parlay_leg(m1, 0, 1, EventGameState::zeroed()).with_odds(0),
      parlay_leg(m2, 0, 1, EventGameState::zeroed()).with_odds(0),
   ];
   let fbr_table = parlay_legs_rfq(&fbr_legs);
   let fbr_sig = sign_negated_rfq_parlay(71_002, &fbr_legs, 10_000_000, 13_333, RFQ_OFFER_EXPIRY, 11);
   let fbr_bet = parlay_bet_pda_for(&user(), 71_002);
   env_fbr.upsert(fbr_bet, system_owned_empty());
   let fbr_data = FillRfqParlayIxData {
      is_negated: true,
      bet_id: 71_002,
      amount: 5_000_000,
      max_stake: 10_000_000,
      odds_scaled: 13_333,
      offer_expiry: RFQ_OFFER_EXPIRY,
      maker_salt: 11,
      num_legs: 2,
      legs: Box::new(fbr_table),
   };
   let r_fbr = env_fbr.run_ix(freebet_fill_rfq_parlay_instruction(
      FREEBET_ID_BASIC,
      &fbr_data,
      &fbr_sig,
      fbr_bet,
   ));
   assert!(r_fbr.program_result.is_ok(), "freebet_fill_rfq_parlay negated: {:?}", r_fbr);
   assert!(decode_parlay_bet(&env_fbr, &fbr_bet).is_negated);

   // 3. boosted_fill_rfq_parlay with is_negated = true.
   let mut env_br = Env::new();
   env_br.bootstrap_mm_with_markets(&[(m1, b1.as_slice()), (m2, b2.as_slice())]);
   bootstrap_boost_for(&mut env_br, ADV_BOOST_ID, 2);
   let br_sig = sign_negated_rfq_parlay(71_003, &fbr_legs, 10_000_000, 13_333, RFQ_OFFER_EXPIRY, 12);
   let br_bet = parlay_bet_pda_for(&user(), 71_003);
   env_br.upsert(br_bet, system_owned_empty());
   let br_data = FillRfqParlayIxData {
      is_negated: true,
      bet_id: 71_003,
      amount: 5_000_000,
      max_stake: 10_000_000,
      odds_scaled: 13_333,
      offer_expiry: RFQ_OFFER_EXPIRY,
      maker_salt: 12,
      num_legs: 2,
      legs: Box::new(fbr_table),
   };
   let mut br_wire = vec![0u8; FillRfqParlayIxData::wire_len(2)];
   br_data.write_wire_with_signature(&br_sig, &mut br_wire).unwrap();
   let mut br_buf = vec![BOOSTED_FILL_RFQ_PARLAY_IX_DISCRIMINATOR];
   br_buf.extend_from_slice(&ADV_BOOST_ID.to_le_bytes());
   br_buf.extend_from_slice(&br_wire);
   let mut br_metas = fill_rfq_parlay_metas_for(&MmKeys::default_mm(), br_bet, system_program::ID);
   br_metas.splice(
      4..4,
      [
         AccountMeta::new_readonly(issuer_pda(), false),
         AccountMeta::new_readonly(issuer_ata(), false),
         AccountMeta::new(boost_pda_for(ADV_BOOST_ID), false),
      ],
   );
   let r_br = env_br.run_ix(Instruction::new_with_bytes(agg_program_id(), &br_buf, br_metas));
   assert!(r_br.program_result.is_ok(), "boosted_fill_rfq_parlay negated: {:?}", r_br);
   assert!(decode_parlay_bet(&env_br, &br_bet).is_negated);

   // 4. On-chain quote cashout_parlay on a negated parlay.
   let mut env_co = Env::new();
   env_co.bootstrap_mm_with_markets(&[(m1, b1.as_slice()), (m2, b2.as_slice())]);
   let co_bet_id = 71_004u64;
   let co_bet = parlay_bet_pda_for(&user(), co_bet_id);
   env_co.upsert(co_bet, system_owned_empty());
   let fill_neg = FillParlayIxData {
      is_negated: true,
      bet_id: co_bet_id,
      amount: 6_000_000,
      min_odds_scaled: 10_001,
      num_legs: 2,
      legs: parlay_legs_fill(&[
         parlay_leg(m1, 0, 1, EventGameState::zeroed()),
         parlay_leg(m2, 0, 1, EventGameState::zeroed()),
      ]),
   };
   assert!(
      env_co
         .run_ix(crate::common::fill_parlay_instruction(
            &fill_neg,
            co_bet,
            &[m1, m2],
         ))
         .program_result
         .is_ok()
   );
   let co_pda = cashout_parlay_pda_for(&mm_program_id(), 71_004);
   env_co.upsert(co_pda, system_owned_empty());
   let co_data = FillParlayCashoutIxData {
      orig_bet_id: co_bet_id,
      cashout_id: 71_004,
      amount: 6_000_000,
      min_payout: 1,
      num_legs: 2,
      snapshots: parlay_cashout_snapshots(2, 1),
   };
   let r_co = env_co.run_ix(fill_parlay_cashout_instruction(
      &co_data,
      co_bet,
      co_pda,
      cashout_escrow_placeholder(),
      cashout_escrow_placeholder(),
      &[m1, m2],
   ));
   assert!(r_co.program_result.is_ok(), "cashout_parlay negated failed: {:?}", r_co);

   // 5. Mode 2 negated live parlay fill -> rollback -> settle clean.
   let mut env_m2 = Env::new();
   let mm = MmKeys::default_mm();
   let mut m1_live = m1;
   env_m2.bootstrap_mm_with_markets(&[(m1_live, b1.as_slice()), (m2, b2.as_slice())]);
   env_m2.patch_event_state_sequence(&m1_live.event_id, 2);
   enable_mode(&mut env_m2, &mm, PORTFOLIO_MODE_HYBRID);
   let m2_legs = [
      parlay_leg(m1_live, 0, 2, EventGameState::zeroed()).with_odds(0),
      parlay_leg(m2, 0, 1, EventGameState::zeroed()).with_odds(0),
   ];
   let m2_table = parlay_legs_rfq(&m2_legs);
   let m2_sig = sign_negated_rfq_parlay(71_005, &m2_legs, 10_000_000, 13_333, RFQ_OFFER_EXPIRY, 13);
   let m2_bet = parlay_bet_pda_for(&user(), 71_005);
   env_m2.upsert(m2_bet, system_owned_empty());
   let m2_data = FillRfqParlayIxData {
      is_negated: true,
      bet_id: 71_005,
      amount: 4_000_000,
      max_stake: 10_000_000,
      odds_scaled: 13_333,
      offer_expiry: RFQ_OFFER_EXPIRY,
      maker_salt: 13,
      num_legs: 2,
      legs: Box::new(m2_table),
   };
   assert!(
      env_m2
         .run_ix(fill_rfq_parlay_instruction_for(
            &mm,
            &m2_data,
            &m2_sig,
            m2_bet,
            system_program::ID,
         ))
         .program_result
         .is_ok()
   );
   assert!(
      env_m2
         .run_ix(rollback_bet_instruction(admin(), m2_bet, &[0]))
         .program_result
         .is_ok()
   );
   assert!(
      env_m2
         .run_ix(settle_parlay_instruction_for(
            &mm,
            m2_bet,
            71_005,
            system_program::ID,
            system_program::ID,
            None,
         ))
         .program_result
         .is_ok()
   );
}

#[test]
fn set_vault_portfolio_mode_all_transitions_and_guards() {
   let mut env = Env::new();
   let mm = MmKeys::default_mm();
   env.bootstrap_mm_with_markets(&[]);
   env.upsert(mm.active_book_rows(), system_owned_empty());

   // Invalid mode bytes.
   assert_program_err(
      &env.run_ix(set_vault_portfolio_mode_instruction(&mm, 3)),
      ProgramError::InvalidInstructionData,
   );
   assert_program_err(
      &env.run_ix(set_vault_portfolio_mode_instruction(&mm, 255)),
      ProgramError::InvalidInstructionData,
   );

   // Valid transitions: 0 -> 1 -> 2 -> 0 -> 2 -> 1 -> 0.
   for mode in [
      PORTFOLIO_MODE_STREAMING,
      PORTFOLIO_MODE_HYBRID,
      PORTFOLIO_MODE_GRIDS,
      PORTFOLIO_MODE_HYBRID,
      PORTFOLIO_MODE_STREAMING,
      PORTFOLIO_MODE_GRIDS,
   ] {
      assert!(
         env.run_ix(set_vault_portfolio_mode_instruction(&mm, mode))
            .program_result
            .is_ok()
      );
      assert_eq!(read_encumbrance_mode(&env, &mm.encumbrance()), mode);
   }

   // Guard: encumbrance_mode0 != 0.
   let clean_enc = env.get_account(&mm.encumbrance()).unwrap().clone();
   let mut enc0 = clean_enc.clone();
   MmEncumbrancePdaData::view_checked_mut(&mut enc0.data)
      .unwrap()
      .set_encumbrance_mode0(1)
      .unwrap();
   env.upsert(mm.encumbrance(), enc0);
   assert_spamm_err(
      &env.run_ix(set_vault_portfolio_mode_instruction(&mm, PORTFOLIO_MODE_STREAMING)),
      SpammError::PortfolioBookNotEmpty,
   );

   // Guard: encumbrance_mode1 != 0.
   let mut enc1 = clean_enc.clone();
   MmEncumbrancePdaData::view_checked_mut(&mut enc1.data)
      .unwrap()
      .set_encumbrance_mode1(1)
      .unwrap();
   env.upsert(mm.encumbrance(), enc1);
   assert_spamm_err(
      &env.run_ix(set_vault_portfolio_mode_instruction(&mm, PORTFOLIO_MODE_HYBRID)),
      SpammError::PortfolioBookNotEmpty,
   );

   // Guard: open_total_payout_mode1 != 0.
   let mut enc_open = clean_enc.clone();
   MmEncumbrancePdaData::view_checked_mut(&mut enc_open.data)
      .unwrap()
      .set_open_total_payout_mode1(1)
      .unwrap();
   env.upsert(mm.encumbrance(), enc_open);
   assert_spamm_err(
      &env.run_ix(set_vault_portfolio_mode_instruction(&mm, PORTFOLIO_MODE_STREAMING)),
      SpammError::PortfolioBookNotEmpty,
   );

   // Guard: open_cashout_tickets != 0.
   let mut enc_co = clean_enc.clone();
   MmEncumbrancePdaData::view_checked_mut(&mut enc_co.data)
      .unwrap()
      .set_open_cashout_tickets(1)
      .unwrap();
   env.upsert(mm.encumbrance(), enc_co);
   assert_spamm_err(
      &env.run_ix(set_vault_portfolio_mode_instruction(&mm, PORTFOLIO_MODE_STREAMING)),
      SpammError::PortfolioBookNotEmpty,
   );

   // Guard: active_book_rows_pda still open.
   env.upsert(mm.encumbrance(), clean_enc);
   env.upsert(mm.active_book_rows(), pda_account(vec![0u8; ACTIVE_BOOK_HEADER_LEN]));
   assert_spamm_err(
      &env.run_ix(set_vault_portfolio_mode_instruction(&mm, PORTFOLIO_MODE_STREAMING)),
      SpammError::PortfolioBookNotEmpty,
   );
}

#[test]
fn emit_mode1_log_positive_inner_ix_and_negative_direct_caller() {
   let mut env = Env::new();
   let mm = MmKeys::default_mm();
   let mid = market_spread_pregame(event_id_soccer());
   let body = oracle_body_two_outcome(20_000, 20_000);
   env.bootstrap_mm_with_markets(&[(mid, body.as_slice())]);
   enable_mode(&mut env, &mm, PORTFOLIO_MODE_STREAMING);

   // Negative direct caller checks.
   assert_program_err(
      &env.run_ix(Instruction::new_with_bytes(
         agg_program_id(),
         &[EMIT_MODE1_LOG_IX_DISCRIMINATOR],
         vec![AccountMeta::new_readonly(config_pda(), false)],
      )),
      ProgramError::MissingRequiredSignature,
   );
   assert_program_err(
      &env.run_ix(Instruction::new_with_bytes(
         agg_program_id(),
         &[EMIT_MODE1_LOG_IX_DISCRIMINATOR],
         vec![AccountMeta::new_readonly(wrong_signer(), true)],
      )),
      ProgramError::InvalidAccountData,
   );

   // Positive: Mode 1 fill emits NV1L self-CPI inner instruction.
   let bet_id = 72_001u64;
   let bet = bet_pda_for(&user(), bet_id);
   env.upsert(bet, system_owned_empty());
   let fill = FillBetIxData {
      bet_id,
      market_id: mid,
      side: 0,
      amount: 4_000_000,
      min_odds_scaled: 15_000,
      event_state_sequence: 1,
      event_game_state: EventGameState::zeroed(),
   };
   let (r_fill, inner_fill) = env.run_ix_with_inner_instructions(fill_bet_instruction(
      &fill,
      bet,
      &mid,
      fill_bet_netting_placeholder(),
   ));
   assert!(r_fill.program_result.is_ok(), "mode1 fill failed: {:?}", r_fill);
   let agg_addr = Address::new_from_array(agg_program_id().to_bytes());
   let enc_addr = Address::new_from_array(encumbrance_pda().to_bytes());
   let parsed_fill = parse_NV1L_from_inner_instructions(&inner_fill, &agg_addr, Some(&enc_addr));
   assert_eq!(parsed_fill.len(), 1, "expected 1 NV1L record from Mode 1 fill");

   // Positive: run proof cycle and settle -> emits NV1L record for settle.
   let mut mirror = BookMirror::new();
   let ev = delta_add_single(&mid, 0, 4_000_000, 4_000_000);
   let _ = run_mode1_proof_cycle(&mut env, mm_admin(), &mm, &mut mirror, &[ev], false);
   let er = post_result_for_market(&mut env, &mid, 0, BetResult::Won);
   let (r_settle, inner_settle) =
      env.run_ix_with_inner_instructions(settle_bet_instruction_with_result(bet, bet_id, er));
   assert!(r_settle.program_result.is_ok(), "mode1 settle failed: {:?}", r_settle);
   let parsed_settle =
      parse_NV1L_from_inner_instructions(&inner_settle, &agg_addr, Some(&enc_addr));
   assert_eq!(parsed_settle.len(), 1, "expected 1 NV1L record from Mode 1 settle");
}

#[test]
fn set_netting_route_freeze_negative_checks() {
   let mut env = Env::new();
   let mm = MmKeys::default_mm();
   let eid = event_id_soccer();
   env.bootstrap_mm_with_markets(&[]);
   env.approve_netting_operator(market_operator(), true);

   // Mode 0 vault rejected.
   let np = netting_pda_for_scope(&mm.program_id, &eid, 1, &market_operator(), &mint_pubkey());
   env.upsert(np, system_owned_empty());
   assert_program_err(
      &env.run_ix(set_netting_route_freeze_ix_bad_len(&mm, 1)),
      ProgramError::InvalidInstructionData,
   );
   assert_program_err(
      &env.run_ix(set_freeze_ix(
         &mm,
         mm_admin(),
         &eid,
         1,
         market_operator(),
         mint_pubkey(),
         2,
      )),
      ProgramError::InvalidInstructionData,
   );
   assert_spamm_err(
      &env.run_ix(set_freeze_ix(
         &mm,
         mm_admin(),
         &eid,
         1,
         market_operator(),
         mint_pubkey(),
         0,
      )),
      SpammError::PortfolioModeMismatch,
   );

   // Mode 1 vault rejected.
   enable_mode(&mut env, &mm, PORTFOLIO_MODE_STREAMING);
   assert_spamm_err(
      &env.run_ix(set_freeze_ix(
         &mm,
         mm_admin(),
         &eid,
         1,
         market_operator(),
         mint_pubkey(),
         1,
      )),
      SpammError::PortfolioModeMismatch,
   );

   // Switch to Mode 2 -> unauthorized signer rejected.
   env.upsert(mm.active_book_rows(), system_owned_empty());
   assert!(
      env.run_ix(set_vault_portfolio_mode_instruction(&mm, PORTFOLIO_MODE_HYBRID))
         .program_result
         .is_ok()
   );
   assert!(
      env.run_ix(create_netting_account_instruction(
         &mm,
         &eid,
         1,
         market_operator(),
         mint_pubkey(),
         NettingKind::FixedScorelineGrid,
      ))
      .program_result
      .is_ok()
   );
   assert_program_err(
      &env.run_ix(set_freeze_ix(
         &mm,
         wrong_signer(),
         &eid,
         1,
         market_operator(),
         mint_pubkey(),
         1,
      )),
      ProgramError::IncorrectAuthority,
   );
   assert_program_err(
      &env.run_ix(set_freeze_ix(
         &mm,
         mm_admin(),
         &eid,
         1,
         market_operator(),
         mint_pubkey(),
         255,
      )),
      ProgramError::InvalidInstructionData,
   );
}

fn set_netting_route_freeze_ix_bad_len(mm: &MmKeys, extra: u8) -> Instruction {
   Instruction {
      program_id: agg_program_id(),
      accounts: vec![
         AccountMeta::new_readonly(mm_admin(), true),
         AccountMeta::new_readonly(config_pda(), false),
         AccountMeta::new_readonly(mm.program_id, false),
         AccountMeta::new_readonly(mm.config, false),
         AccountMeta::new_readonly(mm.encumbrance(), false),
         AccountMeta::new(system_program::ID, false),
      ],
      data: vec![SET_NETTING_ROUTE_FREEZE_IX_DISCRIMINATOR, extra],
   }
}

#[test]
fn partial_parlay_cashout_low_odds_negated_zero_profit_slice() {
   let mut env = Env::new();
   let mm = MmKeys::default_mm();
   let m1 = market_spread_pregame(event_id_soccer());
   let m2 = market_soccer_ft_pregame(event_id_soccer_b());
   let b1 = oracle_body_two_outcome(20_000, 20_000);
   let b2 = oracle_body_three_outcome(20_000, 20_000, 20_000);
   env.bootstrap_mm_with_markets(&[(m1, b1.as_slice()), (m2, b2.as_slice())]);
   enable_mode(&mut env, &mm, PORTFOLIO_MODE_STREAMING);

   // Low-odds negated parlay (odds_scaled = 10_001 -> profit = 1 atom per 10_000 stake).
   let bet_id = 73_001u64;
   let stake = 10_000_000u64;
   let low_odds = 10_001u32;
   let legs = [
      parlay_leg(m1, 0, 1, EventGameState::zeroed()).with_odds(0),
      parlay_leg(m2, 0, 1, EventGameState::zeroed()).with_odds(0),
   ];
   let table = parlay_legs_rfq(&legs);
   let sig = sign_negated_rfq_parlay(bet_id, &legs, stake * 2, low_odds, RFQ_OFFER_EXPIRY, 21);
   let bet = parlay_bet_pda_for(&user(), bet_id);
   env.upsert(bet, system_owned_empty());
   let fill = FillRfqParlayIxData {
      is_negated: true,
      bet_id,
      amount: stake,
      max_stake: stake * 2,
      odds_scaled: low_odds,
      offer_expiry: RFQ_OFFER_EXPIRY,
      maker_salt: 21,
      num_legs: 2,
      legs: Box::new(table),
   };
   assert!(
      env.run_ix(fill_rfq_parlay_instruction_for(
         &mm,
         &fill,
         &sig,
         bet,
         system_program::ID,
      ))
      .program_result
      .is_ok()
   );

   // Tiny partial cashout slice (1_000 atoms at 10_001 odds -> floor profit = 0 atoms).
   let co = cashout_parlay_pda_for(&mm.program_id, 73_001);
   env.upsert(co, system_owned_empty());
   let co_data = FillParlayCashoutIxData {
      orig_bet_id: bet_id,
      cashout_id: 73_001,
      amount: 1_000,
      min_payout: 1,
      num_legs: 2,
      snapshots: parlay_cashout_snapshots(2, 1),
   };
   let r_co = env.run_ix(fill_parlay_cashout_instruction(
      &co_data,
      bet,
      co,
      cashout_escrow_placeholder(),
      cashout_escrow_placeholder(),
      &[m1, m2],
   ));
   // Zero-profit dust slice cashout (1_000 atoms at 10_001 odds -> floor profit = 0 atoms)
   // is rejected cleanly with InvalidCashout and maintains vault solvency.
   assert_spamm_err(&r_co, SpammError::InvalidCashout);
   assert!(
      read_token_balance(&env, &mm.liability_ata()) >= read_encumbrance(&env, &mm.encumbrance()) as u64,
      "vault insolvent after dust slice cashout"
   );
}

#[test]
fn prover_pending_dirty_island_not_promoted_to_valid() {
   let mut env = Env::new();
   let mm = MmKeys::default_mm();
   env.bootstrap_mm_with_markets(&[]);
   enable_mode(&mut env, &mm, PORTFOLIO_MODE_STREAMING);

   let (r0, l0) = single_soccer_row(0, 1_000, 1_000);
   seed_locked_book_and_session(
      &mut env,
      &mm,
      &[r0],
      &[l0],
      7,
      [0x77; 32],
      mm_admin(),
   );

   // Prove [row 0] and cache into slot 0 -> PENDING.
   let si = encode_start_island(2_000, &[0], None);
   assert!(
      env.run_ix(start_island_raw_instruction(mm_admin(), &mm, &si))
         .program_result
         .is_ok()
   );
   assert!(
      env.run_ix(step_verify_tree_raw_instruction(
         mm_admin(),
         &mm,
         &[TREE_OP_LEAF_SUM],
      ))
      .program_result
      .is_ok()
   );
   assert!(
      env.run_ix(cache_last_island_instruction(mm_admin(), &mm, Some(0)))
         .program_result
         .is_ok()
   );

   // Prove [row 0] again and cache into slot 1 -> marks slot 0 as PENDING | DIRTY.
   assert!(
      env.run_ix(start_island_raw_instruction(mm_admin(), &mm, &si))
         .program_result
         .is_ok()
   );
   assert!(
      env.run_ix(step_verify_tree_raw_instruction(
         mm_admin(),
         &mm,
         &[TREE_OP_LEAF_SUM],
      ))
      .program_result
      .is_ok()
   );
   assert!(
      env.run_ix(cache_last_island_instruction(mm_admin(), &mm, Some(1)))
         .program_result
         .is_ok()
   );

   let mid_data = &env.get_account(&mm.active_book_rows()).unwrap().data;
   let s0_mid = read_cached_island(mid_data, 0).unwrap();
   assert_eq!(s0_mid.flags & ISLAND_FLAG_PENDING, ISLAND_FLAG_PENDING);
   assert_eq!(s0_mid.flags & ISLAND_FLAG_DIRTY, ISLAND_FLAG_DIRTY);

   // Regression [M-01]: auto-pick (`None`) must NOT overwrite the `PENDING | DIRTY` slot 0;
   // it must allocate the next free slot (slot 2).
   assert!(
      env.run_ix(start_island_raw_instruction(mm_admin(), &mm, &si))
         .program_result
         .is_ok()
   );
   assert!(
      env.run_ix(step_verify_tree_raw_instruction(
         mm_admin(),
         &mm,
         &[TREE_OP_LEAF_SUM],
      ))
      .program_result
      .is_ok()
   );
   assert!(
      env.run_ix(cache_last_island_instruction(mm_admin(), &mm, None))
         .program_result
         .is_ok()
   );
   let mid2_data = &env.get_account(&mm.active_book_rows()).unwrap().data;
   let s0_mid2 = read_cached_island(mid2_data, 0).unwrap();
   let s2_mid2 = read_cached_island(mid2_data, 2).unwrap();
   assert_eq!(s0_mid2.flags & ISLAND_FLAG_DIRTY, ISLAND_FLAG_DIRTY);
   assert_eq!(s2_mid2.flags, ISLAND_FLAG_PENDING);

   // Finalize must promote slot 2 to VALID and MUST NOT promote dirty slot 0 or slot 1 to VALID.
   assert!(
      env.run_ix(finalize_proof_session_instruction(mm_admin(), mm_admin(), &mm))
         .program_result
         .is_ok()
   );

   let post_data = &env.get_account(&mm.active_book_rows()).unwrap().data;
   let s0_post = read_cached_island(post_data, 0).unwrap();
   let s1_post = read_cached_island(post_data, 1).unwrap();
   let s2_post = read_cached_island(post_data, 2).unwrap();
   assert_ne!(
      s0_post.flags, ISLAND_FLAG_VALID,
      "dirty pending slot 0 must not be promoted to VALID"
   );
   assert_eq!(
      s0_post.flags & ISLAND_FLAG_DIRTY,
      ISLAND_FLAG_DIRTY,
      "slot 0 must stay DIRTY/reusable"
   );
   assert_eq!(
      s1_post.flags & ISLAND_FLAG_DIRTY,
      ISLAND_FLAG_DIRTY,
      "slot 1 must stay DIRTY after slot 2 superseded row 0"
   );
   assert_eq!(
      s2_post.flags, ISLAND_FLAG_VALID,
      "clean auto-picked pending slot 2 must be promoted to VALID"
   );
}

#[test]
fn revert_cashout_c04_cranked_live_without_mode0_buffer_records_deficit() {
   let mut env = Env::new();
   env.set_clock_unix_timestamp(1_000);
   let eid = event_id_soccer();
   let mid_pre = market_soccer_ft_pregame(eid);
   let mut mid = mid_pre;
   let body = oracle_body_three_outcome(20_000, 30_000, 30_000);
   let mm0 = MmKeys::default_mm();
   let mm1 = MmKeys::extra(1);
   env.bootstrap_mm_with_markets(&[(mid_pre, body.as_slice()), (mid, body.as_slice())]);
   env.bootstrap_extra_mm(&mm1, &[(mid_pre, body.as_slice()), (mid, body.as_slice())]);
   env.approve_netting_operator(market_operator(), true);

   assert!(
      env.run_ix(env.agg_ix(
         SET_LIVE_CASHOUT_DELAY_IX_DISCRIMINATOR,
         30u32.to_le_bytes().to_vec(),
         vec![
            AccountMeta::new_readonly(admin(), true),
            AccountMeta::new(config_pda(), false),
            AccountMeta::new_readonly(system_program::ID, false),
         ],
      ))
      .program_result
      .is_ok()
   );

   let np = netting_pda_for_scope(&mm0.program_id, &eid, 1, &market_operator(), &mint_pubkey());
   env.upsert(np, system_owned_empty());
   assert!(
      env.run_ix(create_netting_account_instruction(
         &mm0,
         &eid,
         1,
         market_operator(),
         mint_pubkey(),
         NettingKind::FixedScorelineGrid,
      ))
      .program_result
      .is_ok()
   );

   // Fill an opposing pregame bet on Away (side 1, 10M @ 3.0x = 30M) so live Home's
   // rollback reserve pushes the Away-win cell to 40M (peak drops 5M when cashout cranks).
   let bet_away_id = 74_000u64;
   let bet_away = bet_pda_for(&user(), bet_away_id);
   env.upsert(bet_away, system_owned_empty());
   let fill_away = FillBetIxData {
      bet_id: bet_away_id,
      market_id: mid_pre,
      side: 1,
      amount: 10_000_000,
      min_odds_scaled: 15_000,
      event_state_sequence: 1,
      event_game_state: EventGameState::zeroed(),
   };
   assert!(
      env.run_ix(fill_bet_instruction(&fill_away, bet_away, &mid_pre, np))
         .program_result
         .is_ok()
   );

   // Transition event to live (sequence = 2) and fill live Home bet on mm0 (10M @ 2.0x).
   env.patch_event_state_sequence(&eid, 2);
   env.patch_event_state_sequence_at(&mm1, &eid, 2);
   let bet_id = 74_001u64;
   let stake = 10_000_000u64;
   let bet = bet_pda_for(&user(), bet_id);
   env.upsert(bet, system_owned_empty());
   let fill = FillBetIxData {
      bet_id,
      market_id: mid,
      side: 0,
      amount: stake,
      min_odds_scaled: 15_000,
      event_state_sequence: 2,
      event_game_state: EventGameState::zeroed(),
   };
   assert!(
      env.run_ix(fill_bet_instruction(&fill, bet, &mid, np))
         .program_result
         .is_ok()
   );

   // Advance clock past rollback_deadline and crank bet BEFORE partial cashout so both
   // orig and the cashout slice inherit `mode0_live_cranked = true`.
   let deadline =
      ConfigPdaData::compute_rollback_deadline(1_000, DEFAULT_LIVE_ROLLBACK_BUCKET_SECS);
   env.set_clock_unix_timestamp((deadline + 10) as i64);
   let crank_orig_ix = Instruction {
      program_id: agg_program_id(),
      accounts: vec![
         AccountMeta::new(bet, false),
         AccountMeta::new_readonly(clock_sysvar_pubkey(), false),
         AccountMeta::new_readonly(mm0.program_id, false),
         AccountMeta::new(mm0.encumbrance(), false),
         AccountMeta::new(np, false),
      ],
      data: vec![CRANK_LIVE_NETTING_IX_DISCRIMINATOR],
   };
   let r_crank_orig = env.run_ix(crank_orig_ix);
   assert!(r_crank_orig.program_result.is_ok(), "crank orig failed: {:?}", r_crank_orig);

   // 50% partial live cashout filled by mm1 (splits into orig + cashout with live escrow,
   // both inheriting `mode0_live_cranked = true`).
   let cashout_id = 74_001u64;
   let co = cashout_pda_for(&mm1.program_id, cashout_id);
   let escrow = cashout_escrow_pda_for(&user(), bet_id, false);
   let escrow_ata = bet_token_ata(&escrow);
   upsert_cashout_accounts(&mut env, co, escrow);
   let co_data = FillCashoutIxData {
      orig_bet_id: bet_id,
      cashout_id,
      amount: stake / 2,
      min_payout: 1,
      event_state_sequence: 2,
      event_game_state: EventGameState::zeroed(),
   };
   let mut co_buf = vec![FILL_CASHOUT_IX_DISCRIMINATOR];
   let mut co_payload = [0u8; FILL_CASHOUT_IX_DATA_LEN];
   co_data.write_wire(&mut co_payload).unwrap();
   co_buf.extend_from_slice(&co_payload);
   let mut co_metas = fill_cashout_metas_one_mm(bet, co, escrow, escrow_ata, &mid);
   co_metas[17] = AccountMeta::new_readonly(mm1.program_id, false);
   co_metas[18] = AccountMeta::new(mm1.config, false);
   co_metas[19] = AccountMeta::new(mm1.event_state(&eid), false);
   co_metas[20] = AccountMeta::new(mm1.market_data(&mid), false);
   co_metas[21] = AccountMeta::new(mm1.encumbrance(), false);
   co_metas[22] = AccountMeta::new(mm1.liability_ata(), false);
   co_metas[23] = AccountMeta::new(mm1.collateral_ata(), false);
   co_metas[24] = AccountMeta::new(mm1.mm_info(), false);
   assert!(
      env.run_ix(Instruction::new_with_bytes(
         agg_program_id(),
         &co_buf,
         co_metas,
      ))
      .program_result
      .is_ok()
   );

   // [C-06]: cranking co while live CashoutEscrow is open must fail with InvalidCashout.
   let crank_co_ix = Instruction {
      program_id: agg_program_id(),
      accounts: vec![
         AccountMeta::new(co, false),
         AccountMeta::new_readonly(clock_sysvar_pubkey(), false),
         AccountMeta::new_readonly(mm0.program_id, false),
         AccountMeta::new(mm0.encumbrance(), false),
         AccountMeta::new(np, false),
      ],
      data: vec![CRANK_LIVE_NETTING_IX_DISCRIMINATOR],
   };
   assert_spamm_err(&env.run_ix(crank_co_ix), SpammError::InvalidCashout);

   // Late-rollback orig (restores orig slice's live reserve, clears orig.mode0_live_cranked,
   // pins orig.rollback_deadline = u64::MAX, while co.mode0_live_cranked remains true).
   let mut rb_orig_ix = rollback_bet_instruction(admin(), bet, &[]);
   rb_orig_ix.accounts[9] = AccountMeta::new(np, false);
   let r_rb_orig = env.run_ix(rb_orig_ix);
   assert!(
      r_rb_orig.program_result.is_ok(),
      "late rollback orig failed: {:?}",
      r_rb_orig
   );

   // Drain all free collateral from mm0 liability ATA so balance == encumbrance_mode0 exactly.
   let enc0 = read_encumbrance(&env, &mm0.encumbrance()).max(0) as u64;
   let bal0 = read_token_balance(&env, &mm0.liability_ata());
   if bal0 > enc0 {
      assert!(
         env.run_ix(withdraw_ix(
            mm0.admin,
            mm0.program_id,
            mm0.config,
            mm0.encumbrance(),
            mm0.liability_ata(),
            mm0.collateral_ata(),
            bal0 - enc0,
         ))
         .program_result
         .is_ok()
      );
   }
   assert_eq!(read_token_balance(&env, &mm0.liability_ata()), enc0);

   // [C-04]: revert_cashout restores cranked co's live reserve without Mode 0 buffer,
   // recording a temporary deficit (enc > bal) rather than bricking with
   // LateRollbackInsufficientBuffer.
   let mut rev_ix = revert_cashout_instruction_with_fillers(
      bet,
      co,
      escrow,
      escrow_ata,
      &[
         AccountMeta::new_readonly(mm0.program_id, false),
         AccountMeta::new(mm0.encumbrance(), false),
         AccountMeta::new_readonly(mm0.liability_ata(), false),
         AccountMeta::new(np, false),
      ],
   );
   rev_ix.accounts[8] = AccountMeta::new_readonly(mm1.program_id, false);
   rev_ix.accounts[9] = AccountMeta::new_readonly(mm1.config, false);
   rev_ix.accounts[10] = AccountMeta::new(mm1.encumbrance(), false);
   rev_ix.accounts[11] = AccountMeta::new(mm1.liability_ata(), false);
   let r_rev = env.run_ix(rev_ix);
   assert!(
      r_rev.program_result.is_ok(),
      "revert_cashout without Mode 0 buffer should succeed and record deficit: {:?}",
      r_rev.program_result
   );
   let enc_after = read_encumbrance(&env, &mm0.encumbrance()).max(0) as u64;
   let bal_after = read_token_balance(&env, &mm0.liability_ata());
   assert!(
      enc_after > bal_after,
      "expected temporary Mode 0 deficit after late rollback restore (enc={enc_after}, bal={bal_after})"
   );
}
