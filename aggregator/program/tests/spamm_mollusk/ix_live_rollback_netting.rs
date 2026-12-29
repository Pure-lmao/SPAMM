//! Mode 1 live rollback, `LOG_OP_ROLLBACK`, `finalize_proof_session` shortfall pull,
//! `EventSeqPDA` settle gating, and `LeafEventStaircase` cross-line netting tests.

use mollusk_svm_programs_token::token;
use solana_instruction::{AccountMeta, Instruction};
use solana_program_error::ProgramError;
use solana_pubkey::Pubkey;
use solana_sdk_ids::system_program;
use zeropod::ZeroPod;

use portfolio_prover::{
   FinderConfig, InnerInstructionEvent, find_portfolio_proof_with_config, order_and_verify_log_gap,
   parse_NV1L_from_inner_instructions,
};
use spamm_aggregator::constants::{
   DEFAULT_LIVE_ROLLBACK_BUCKET_SECS, RESULT_PDA_HOLD_OPEN_SECS,
};
use spamm_aggregator::errors::SpammError;
use spamm_aggregator::helpers::calc_potential_profit;
use spamm_aggregator::instructions::{FillRfqBetIxData, FillRfqParlayIxData};
use spamm_aggregator::state::{
   ConfigPdaData, EventGameState, EventId, EventResultStatus, LOG_OP_ROLLBACK, MarketId,
   MmEncumbrancePdaData, PORTFOLIO_MODE_STREAMING,
};

use crate::common::portfolio_finder::{BookMirror, DeltaEvent, FinderTreeOp, PortfolioProofPlan};
use crate::common::{
   Env, MmKeys, RFQ_OFFER_EXPIRY, admin, agg_program_id, apply_results_to_parlay_instruction,
   approved_operators_set, assert_ok_record_cu, assert_program_err, assert_spamm_err, bet_pda_for,
   close_old_event_seq_instruction, commit_staged_deltas_instruction, config_pda, delta_add_parlay,
   delta_add_single_at, encumbrance_pda, ensure_book_grown_for_events, event_result_pda,
   event_seq_pda, fill_bet_netting_placeholder, fill_rfq_bet_instruction,
   fill_rfq_parlay_instruction, finalize_proof_session_instruction, leg_input_from_market_at,
   liability_token_ata, market_operator, mint_pubkey, mm_admin, mm_collateral_ata, mm_config_pda,
   mm_program_id, oracle_body_two_outcome, parlay_bet_pda_for, parlay_leg, parlay_legs_rfq,
   post_event_result_instruction, post_event_seq_instruction, read_encumbrance,
   read_encumbrance_mode, read_open_total_payout, read_token_balance, rollback_bet_instruction,
   rollback_bet_instruction_no_fillers, set_vault_portfolio_mode_instruction,
   settle_bet_instruction_with_result, settle_bet_instruction_with_result_and_seq,
   settle_parlay_instruction_for_with_seqs, sign_rfq_bet_quote_with_salt,
   sign_rfq_parlay_quote_with_salt, snapshot_portfolio_instruction, stage_log_delta_instruction,
   start_island_raw_instruction, start_proof_session_instruction,
   step_verify_tree_raw_instruction, sync_mode1_deltas, system_owned_empty, user,
   user_collateral_ata,
};

const FILL_TS: u64 = 1_000;
const DEADLINE: u64 =
   ConfigPdaData::compute_rollback_deadline(FILL_TS, DEFAULT_LIVE_ROLLBACK_BUCKET_SECS);

fn enable_mode1(env: &mut Env, mm: &MmKeys) {
   env.approve_netting_operator(market_operator(), true);
   env.upsert(mm.active_book_rows(), system_owned_empty());
   let r = env.run_ix(set_vault_portfolio_mode_instruction(mm, PORTFOLIO_MODE_STREAMING));
   assert_ok_record_cu("set_vault_portfolio_mode", &r);
   assert_eq!(read_encumbrance_mode(env, &mm.encumbrance()), PORTFOLIO_MODE_STREAMING);
}

fn mkt(eid: EventId, mkt: u16, is_pregame: bool) -> MarketId {
   let m = MarketId {
      event_id: eid,
      player: 0,
      mkt,
      period: 0,
      operator: market_operator(),
      mint: mint_pubkey(),
   };
   crate::common::set_test_market_pregame(&m, is_pregame);
   m
}

fn soccer_live_event() -> EventId {
   EventId { event: 7_001, league: 100, sport: 1 }
}

fn nfl_event() -> EventId {
   EventId { event: 7_101, league: 30, sport: 2 }
}

fn fill_single(
   env: &mut Env,
   bet_id: u64,
   mid: MarketId,
   side: u8,
   stake: u64,
   odds: u32,
) -> (Pubkey, u64) {
   let seq = if crate::common::test_market_is_pregame(&mid) { 1 } else { 2 };
   fill_single_at_seq(env, bet_id, mid, side, stake, odds, seq)
}

fn fill_single_at_seq(
   env: &mut Env,
   bet_id: u64,
   mid: MarketId,
   side: u8,
   stake: u64,
   odds: u32,
   seq: u16,
) -> (Pubkey, u64) {
   let gs = EventGameState::zeroed();
   let sig = sign_rfq_bet_quote_with_salt(
      &user(),
      &mm_program_id(),
      bet_id,
      &mid,
      &gs,
      seq,
      side,
      stake * 2,
      odds,
      RFQ_OFFER_EXPIRY,
      bet_id,
   );
   let bet = bet_pda_for(&user(), bet_id);
   env.upsert(bet, system_owned_empty());
   let data = FillRfqBetIxData {
      bet_id,
      market_id: mid,
      side,
      amount: stake,
      event_state_sequence: seq,
      event_game_state: gs,
      max_stake: stake * 2,
      odds_scaled: odds,
      offer_expiry: RFQ_OFFER_EXPIRY,
      maker_salt: bet_id,
   };
   let r = env.run_ix(fill_rfq_bet_instruction(
      &data,
      &sig,
      bet,
      &mid,
      fill_bet_netting_placeholder(),
   ));
   assert!(r.program_result.is_ok(), "fill_single {bet_id} {:?}", r);
   (bet, calc_potential_profit(stake, odds).unwrap())
}

fn fill_parlay(
   env: &mut Env,
   bet_id: u64,
   legs_in: &[(MarketId, u8, u32)],
   stake: u64,
   combined: u32,
) -> (Pubkey, u64) {
   let gs = EventGameState::zeroed();
   let quoted: Vec<_> = legs_in
      .iter()
      .map(|(m, s, o)| parlay_leg(*m, *s, if crate::common::test_market_is_pregame(m) { 1 } else { 2 }, gs).with_odds(*o))
      .collect();
   let table = parlay_legs_rfq(&quoted);
   let n = legs_in.len() as u8;
   let sig = sign_rfq_parlay_quote_with_salt(
      &user(),
      &mm_program_id(),
      bet_id,
      n,
      &table[..legs_in.len()],
      stake * 2,
      combined,
      RFQ_OFFER_EXPIRY,
      bet_id,
   );
   let bet = parlay_bet_pda_for(&user(), bet_id);
   env.upsert(bet, system_owned_empty());
   let data = FillRfqParlayIxData {
      is_negated: false,
      bet_id,
      amount: stake,
      max_stake: stake * 2,
      odds_scaled: combined,
      offer_expiry: RFQ_OFFER_EXPIRY,
      maker_salt: bet_id,
      num_legs: n,
      legs: Box::new(table),
   };
   let r = env.run_ix(fill_rfq_parlay_instruction(&data, &sig, bet));
   assert!(r.program_result.is_ok(), "fill_parlay {bet_id} {:?}", r);
   (bet, calc_potential_profit(stake, combined).unwrap())
}

fn withdraw_ix(env: &Env, amount: u64) -> Instruction {
   env.agg_ix(
      150,
      amount.to_le_bytes().to_vec(),
      vec![
         AccountMeta::new(mm_admin(), true),
         AccountMeta::new_readonly(mm_program_id(), false),
         AccountMeta::new(mm_config_pda(), false),
         AccountMeta::new(encumbrance_pda(), false),
         AccountMeta::new(liability_token_ata(), false),
         AccountMeta::new(mm_collateral_ata(), false),
         AccountMeta::new_readonly(config_pda(), false),
         AccountMeta::new_readonly(mint_pubkey(), false),
         AccountMeta::new_readonly(token::ID, false),
      ],
   )
}

fn post_final(
   env: &mut Env,
   eid: EventId,
   h: u16,
   a: u16,
) -> Pubkey {
   let er = event_result_pda(&eid, &market_operator(), 0);
   env.upsert(er, system_owned_empty());
   let r = env.run_ix(post_event_result_instruction(
      admin(),
      &eid,
      market_operator(),
      0,
      EventResultStatus::Final,
      h,
      a,
   ));
   assert!(r.program_result.is_ok(), "post_final {:?}", r);
   er
}

/// Full Mode 1 proof cycle whose finder evaluates live rollback windows at `session_ts`.
fn prove_at(
   env: &mut Env,
   mm: &MmKeys,
   mirror: &mut BookMirror,
   events: &[DeltaEvent],
   session_ts: u64,
) -> (PortfolioProofPlan, u64) {
   let payer = mm_admin();
   ensure_book_grown_for_events(env, payer, mm, mirror, events, false);
   let r = env.run_ix(snapshot_portfolio_instruction(payer, mm));
   assert!(r.program_result.is_ok(), "snapshot_portfolio {:?}", r);
   let delta_chunks = mirror.apply_events_and_encode_deltas(events, 700);
   sync_mode1_deltas(env, payer, mm, &delta_chunks, events.len(), false);
   let approved = approved_operators_set(env, mm);
   let plan = find_portfolio_proof_with_config(mirror, &approved, &FinderConfig::exact(256).with_session_ts(session_ts));
   env.upsert(mm.proof_session(), system_owned_empty());
   let r = env.run_ix(start_proof_session_instruction(payer, mm));
   assert!(r.program_result.is_ok(), "start_proof_session {:?}", r);
   let mut max_cu = 0u64;
   for island in &plan.islands {
      let r = env.run_ix(start_island_raw_instruction(payer, mm, &island.encode_start_island()));
      assert!(r.program_result.is_ok(), "start_island {:?}", r);
      for chunk in island.encode_step_chunks(12) {
         let r = env.run_ix(step_verify_tree_raw_instruction(payer, mm, &chunk));
         assert!(r.program_result.is_ok(), "step_verify_tree {:?}", r);
         max_cu = max_cu.max(r.compute_units_consumed);
      }
   }
   let r = env.run_ix(finalize_proof_session_instruction(payer, payer, mm));
   assert!(r.program_result.is_ok(), "finalize_proof_session {:?}", r);
   (plan, max_cu)
}

fn parse_single_rollback_delta(
   env: &Env,
   inner_ixs: &[InnerInstructionEvent],
   mirror: &BookMirror,
) -> DeltaEvent {
   let agg_target = pinocchio::Address::new_from_array(agg_program_id().to_bytes());
   let enc_target = pinocchio::Address::new_from_array(encumbrance_pda().to_bytes());
   let parsed = parse_NV1L_from_inner_instructions(inner_ixs, &agg_target, Some(&enc_target));
   assert_eq!(parsed.len(), 1, "expected exactly 1 NV1L LOG_OP_ROLLBACK record");
   assert_eq!(parsed[0].op, LOG_OP_ROLLBACK);
   let (onchain_seq, onchain_hash): (u64, [u8; 32]) = {
      let acct = env.get_account(&encumbrance_pda()).unwrap();
      let v = MmEncumbrancePdaData::view_checked(&acct.data).unwrap();
      (v.seq(), ZeroPod::own(v.log_hash()))
   };
   let ordered = order_and_verify_log_gap(
      parsed,
      mirror.synced_seq,
      mirror.synced_log_hash,
      onchain_seq,
      onchain_hash,
   )
   .expect("NV1L LOG_OP_ROLLBACK rolling log hash must match on-chain MmEncumbrancePda");
   DeltaEvent::from_NV1L(&ordered[0]).unwrap()
}

struct LivePair {
   env: Env,
   mm: MmKeys,
   mirror: BookMirror,
   home: Pubkey,
   away: Pubkey,
}

/// Two opposing live AH -0.5 singles, 100M each @ 2.0 (payout 200M each), filled at `FILL_TS`,
/// then a proof inside the rollback window.
fn live_pair_proved_in_window() -> LivePair {
   let mut env = Env::new();
   let g = soccer_live_event();
   let m = mkt(g, 199, false);
   let b2 = oracle_body_two_outcome(20_000, 20_000);
   env.bootstrap_mm_with_markets(&[(m, b2.as_slice())]);
   env.patch_event_state_sequence(&g, 2);
   let mm = MmKeys::default_mm();
   enable_mode1(&mut env, &mm);
   env.set_clock_unix_timestamp(FILL_TS as i64);

   let (home, profit) = fill_single(&mut env, 7_001, m, 0, 100_000_000, 20_000);
   let (away, _) = fill_single(&mut env, 7_002, m, 1, 100_000_000, 20_000);
   assert_eq!(profit, 100_000_000);
   // Fill-time reservation is total payout: 2 x 200M.
   assert_eq!(read_encumbrance(&env, &encumbrance_pda()), 400_000_000);

   let mut mirror = BookMirror::new();
   let events = vec![
      delta_add_single_at(&m, 0, 100_000_000, profit, FILL_TS),
      delta_add_single_at(&m, 1, 100_000_000, profit, FILL_TS),
   ];
   env.set_clock_unix_timestamp((FILL_TS + 60) as i64);
   let (plan, _) = prove_at(&mut env, &mm, &mut mirror, &events, FILL_TS + 60);
   // Inside the window the losing side may still be rolled back, so it keeps its 100M stake:
   // winner 200M + rollbackable loser 100M = 300M (never credited as 0).
   assert_eq!(plan.total_c, 300_000_000);
   assert_eq!(read_encumbrance(&env, &encumbrance_pda()), 300_000_000);
   LivePair { env, mm, mirror, home, away }
}

/// Clock past the deadline: the next proof drops the rollback reserve automatically.
fn expire_and_prove(p: &mut LivePair) {
   p.env.set_clock_unix_timestamp((DEADLINE + 1) as i64);
   let (plan, _) = prove_at(&mut p.env, &p.mm, &mut p.mirror, &[], DEADLINE + 1);
   assert_eq!(plan.total_c, 200_000_000);
   assert_eq!(read_encumbrance(&p.env, &encumbrance_pda()), 200_000_000);
}

#[test]
fn bucketed_live_rollback_expiry_drops_reserve_and_requires_filler_accounts() {
   let mut p = live_pair_proved_in_window();
   expire_and_prove(&mut p);

   // A finite-deadline Mode 1 ticket cannot be rolled back without the filler triple.
   let r = p.env.run_ix(rollback_bet_instruction_no_fillers(admin(), p.away, &[]));
   assert_program_err(&r, ProgramError::NotEnoughAccountKeys);
   assert_eq!(read_encumbrance(&p.env, &encumbrance_pda()), 200_000_000);
}

#[test]
fn late_rollback_with_buffer_rekeys_and_next_proof_stays_solvent() {
   let mut p = live_pair_proved_in_window();
   expire_and_prove(&mut p);
   let liab0 = read_token_balance(&p.env, &liability_token_ata());
   assert!(liab0 >= 300_000_000, "liability {liab0} must hold the late-rollback buffer");

   // Late rollback of the away single: encumbrance bumps by its 100M stake and emits LOG_OP_ROLLBACK.
   let (r, rb_logs) = p.env.run_ix_with_inner_instructions(rollback_bet_instruction(admin(), p.away, &[]));
   assert!(r.program_result.is_ok(), "late rollback {:?}", r);
   assert_eq!(read_encumbrance(&p.env, &encumbrance_pda()), 300_000_000);

   // Parse the real NV1L LOG_OP_ROLLBACK record from SBF logs and replay via DELTA_OP_ROLLBACK_NEW.
   let rb_event = parse_single_rollback_delta(&p.env, &rb_logs, &p.mirror);
   p.env.set_clock_unix_timestamp((DEADLINE + 100) as i64);
   let (plan, _) = prove_at(&mut p.env, &p.mm, &mut p.mirror, &[rb_event], DEADLINE + 100);
   assert_eq!(plan.total_c, 300_000_000);
   assert_eq!(read_encumbrance(&p.env, &encumbrance_pda()), 300_000_000);

   // Home wins 2-0: home is paid 200M (open-ended EventSeqPDA), away refunded 100M.
   let er = post_final(&mut p.env, soccer_live_event(), 2, 0);
   let eseq = event_seq_pda(&soccer_live_event(), &market_operator());
   p.env.upsert(eseq, system_owned_empty());
   assert!(
      p.env
         .run_ix(post_event_seq_instruction(
            admin(),
            &soccer_live_event(),
            market_operator(),
            &[(2, u64::MAX)],
         ))
         .program_result
         .is_ok()
   );
   let pre_u = read_token_balance(&p.env, &user_collateral_ata());
   assert!(
      p.env
         .run_ix(settle_bet_instruction_with_result_and_seq(p.home, 7_001, er, eseq))
         .program_result
         .is_ok()
   );
   assert!(
      p.env
         .run_ix(settle_bet_instruction_with_result(p.away, 7_002, system_program::ID))
         .program_result
         .is_ok()
   );
   assert_eq!(read_token_balance(&p.env, &user_collateral_ata()), pre_u + 300_000_000);
   assert_eq!(read_token_balance(&p.env, &liability_token_ata()), liab0 - 300_000_000);
   assert_eq!(read_open_total_payout(&p.env, &encumbrance_pda()), 0);
   assert_eq!(read_encumbrance(&p.env, &encumbrance_pda()), 0);
}

#[test]
fn late_rollback_when_mm_withdrew_to_line_pulls_shortfall_on_finalize() {
   let mut p = live_pair_proved_in_window();
   expire_and_prove(&mut p);
   let excess = read_token_balance(&p.env, &liability_token_ata()) - 200_000_000;
   assert!(p.env.run_ix(withdraw_ix(&p.env, excess)).program_result.is_ok());
   assert_eq!(read_token_balance(&p.env, &liability_token_ata()), 200_000_000);
   let mm_coll_before = read_token_balance(&p.env, &mm_collateral_ata());

   // Post-deadline rollback now SUCCEEDS even when the MM withdrew to the line:
   // encumbrance jumps to 300M (100M above liability ATA), blocking withdrawals immediately.
   let (r, rb_logs) = p.env.run_ix_with_inner_instructions(rollback_bet_instruction(admin(), p.away, &[]));
   assert!(r.program_result.is_ok(), "post-deadline rollback {:?}", r);
   assert_eq!(read_encumbrance(&p.env, &encumbrance_pda()), 300_000_000);
   assert_eq!(read_token_balance(&p.env, &liability_token_ata()), 200_000_000);

   // Any withdrawal while underwater is blocked by LiabilityUnderwater.
   let r_wd = p.env.run_ix(withdraw_ix(&p.env, 1));
   assert_spamm_err(&r_wd, SpammError::LiabilityUnderwater);

   // Prover ingests the real NV1L LOG_OP_ROLLBACK record, runs the next proof, and
   // `finalize_proof_session` pulls the exact 100M shortfall from `mm_collateral_ata`!
   let rb_event = parse_single_rollback_delta(&p.env, &rb_logs, &p.mirror);
   p.env.set_clock_unix_timestamp((DEADLINE + 100) as i64);
   let (plan, _) = prove_at(&mut p.env, &p.mm, &mut p.mirror, &[rb_event], DEADLINE + 100);
   assert_eq!(plan.total_c, 300_000_000);
   assert_eq!(read_encumbrance(&p.env, &encumbrance_pda()), 300_000_000);
   assert_eq!(read_token_balance(&p.env, &liability_token_ata()), 300_000_000);
   assert_eq!(read_token_balance(&p.env, &mm_collateral_ata()), mm_coll_before - 100_000_000);

   // Both bets settle cleanly: home paid 200M, away refunded 100M, liability & encumbrance hit 0.
   let er = post_final(&mut p.env, soccer_live_event(), 2, 0);
   let eseq = event_seq_pda(&soccer_live_event(), &market_operator());
   p.env.upsert(eseq, system_owned_empty());
   assert!(
      p.env
         .run_ix(post_event_seq_instruction(
            admin(),
            &soccer_live_event(),
            market_operator(),
            &[(2, u64::MAX)],
         ))
         .program_result
         .is_ok()
   );
   let pre_u = read_token_balance(&p.env, &user_collateral_ata());
   assert!(
      p.env
         .run_ix(settle_bet_instruction_with_result_and_seq(p.home, 7_001, er, eseq))
         .program_result
         .is_ok()
   );
   assert!(
      p.env
         .run_ix(settle_bet_instruction_with_result(p.away, 7_002, system_program::ID))
         .program_result
         .is_ok()
   );
   assert_eq!(read_token_balance(&p.env, &user_collateral_ata()), pre_u + 300_000_000);
   assert_eq!(read_token_balance(&p.env, &liability_token_ata()), 0);
   assert_eq!(read_open_total_payout(&p.env, &encumbrance_pda()), 0);
   assert_eq!(read_encumbrance(&p.env, &encumbrance_pda()), 0);
}

// ---------------------------------------------------------------------------------------------
// LeafEventStaircase / SplitMarket cross-line implications
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Copy)]
enum Outcome {
   Won,
   Push,
   Lost,
}

/// Grades FT markets used below: ML (`0`, push on tie), AH x.5 / integer (`200 + 2L`), OU (`1000 + 2L`).
fn grade(mkt: u16, side: u8, h: i32, a: i32) -> Outcome {
   let diff = match mkt {
      0 => h - a,
      100..=299 => 2 * (h - a) + (mkt as i32 - 200),
      1000..=1999 => 2 * (h + a) - (mkt as i32 - 1000),
      _ => panic!("unsupported mkt {mkt}"),
   };
   let diff = if side == 0 { diff } else { -diff };
   if diff > 0 {
      Outcome::Won
   } else if diff == 0 {
      Outcome::Push
   } else {
      Outcome::Lost
   }
}

#[test]
fn leaf_event_staircase_multi_line_nfl_nets_in_one_op() {
   let mut env = Env::new();
   let g = nfl_event();
   let m_ml = mkt(g, 0, true);
   let m_35 = mkt(g, 193, true); // -3.5
   let m_30 = mkt(g, 194, true); // -3.0 (integer push line)
   let m_65 = mkt(g, 187, true); // -6.5
   let m_445 = mkt(g, 1089, true); // 44.5
   let m_475 = mkt(g, 1095, true); // 47.5
   let b2 = oracle_body_two_outcome(19_100, 19_100);
   let all = [m_ml, m_35, m_30, m_65, m_445, m_475];
   let reg: Vec<(MarketId, &[u8])> = all.iter().map(|m| (*m, b2.as_slice())).collect();
   env.bootstrap_mm_with_markets(&reg);
   let mm = MmKeys::default_mm();
   enable_mode1(&mut env, &mm);

   // (market, side, stake, odds)
   let singles: [(MarketId, u8, u64, u32); 12] = [
      (m_ml, 0, 220_000_000, 16_000),
      (m_ml, 1, 160_000_000, 24_500),
      (m_35, 0, 200_000_000, 19_100),
      (m_35, 1, 180_000_000, 19_100),
      (m_30, 0, 120_000_000, 18_500),
      (m_30, 1, 110_000_000, 19_800),
      (m_65, 0, 90_000_000, 26_000),
      (m_65, 1, 70_000_000, 15_000),
      (m_445, 0, 150_000_000, 19_100),
      (m_445, 1, 140_000_000, 19_100),
      (m_475, 0, 80_000_000, 19_100),
      (m_475, 1, 95_000_000, 19_100),
   ];
   // SGPs on half-point lines (no push legs): spread x total combinations.
   let sgps: [(Vec<(MarketId, u8, u32)>, u64); 3] = [
      (vec![(m_35, 0, 19_100), (m_475, 0, 19_100)], 40_000_000),
      (vec![(m_65, 1, 15_000), (m_445, 1, 19_100)], 30_000_000),
      (vec![(m_35, 1, 19_100), (m_445, 0, 19_100)], 25_000_000),
   ];

   // (legs as (mkt, side), stake, payout)
   let mut book: Vec<(Vec<(u16, u8)>, u64, u64)> = Vec::new();
   let mut events = Vec::new();
   let mut bid = 7_200u64;
   for &(m, s, stake, odds) in &singles {
      let (_, profit) = fill_single(&mut env, bid, m, s, stake, odds);
      bid += 1;
      events.push(delta_add_single_at(&m, s, stake, profit, 0));
      book.push((vec![(m.mkt, s)], stake, stake + profit));
   }
   for (legs, stake) in &sgps {
      let combined = legs.iter().fold(10_000u128, |p, (_, _, o)| p * *o as u128 / 10_000) as u32;
      let (_, profit) = fill_parlay(&mut env, bid, legs, *stake, combined);
      bid += 1;
      events.push(delta_add_parlay(
         legs.iter().map(|(m, s, o)| leg_input_from_market_at(m, *s, *o, 0)).collect(),
         *stake,
         profit,
      ));
      book.push((legs.iter().map(|(m, s, _)| (m.mkt, *s)).collect(), *stake, stake + profit));
   }

   // Brute-force exact worst case over FT scores, plus the event-cancel refund.
   let cancel: u64 = book.iter().map(|(_, s, _)| *s).sum();
   let mut worst = cancel;
   for h in 0..=70 {
      for a in 0..=70 {
         let mut tot = 0u64;
         for (legs, stake, payout) in &book {
            let res: Vec<Outcome> = legs.iter().map(|&(mk, sd)| grade(mk, sd, h, a)).collect();
            if legs.len() == 1 {
               tot += match res[0] {
                  Outcome::Won => *payout,
                  Outcome::Push => *stake,
                  Outcome::Lost => 0,
               };
            } else if res.iter().all(|r| matches!(r, Outcome::Won)) {
               tot += *payout;
            }
         }
         worst = worst.max(tot);
      }
   }
   let gross: u64 = book.iter().map(|(_, _, p)| *p).sum();

   let mut mirror = BookMirror::new();
   let (plan, max_cu) = prove_at(&mut env, &mm, &mut mirror, &events, 0);
   let ops: Vec<String> = plan.islands.iter().flat_map(|i| i.ops.iter().map(|o| format!("{o:?}"))).collect();
   println!(
      "[staircase] gross={gross} worst={worst} proved={} islands={} ops={:?} max_step_cu={max_cu}",
      plan.total_c,
      plan.islands.len(),
      ops
   );
   assert_eq!(plan.islands.len(), 1);
   assert_eq!(plan.islands[0].ops.len(), 1, "expected a single tree op, got {ops:?}");
   assert!(matches!(plan.islands[0].ops[0], FinderTreeOp::LeafEventStaircase { .. }));
   assert_eq!(plan.total_c, worst, "staircase must net to the exact worst case");
   assert_eq!(read_encumbrance(&env, &encumbrance_pda()) as u64, worst);
   assert!(worst < gross);
   assert!(max_cu < 400_000, "step_verify_tree used {max_cu} CU");
}

/// Regression: snapshot taken at t <= deadline, on-time rollback (bump = 0), then start_proof_session
/// at t > deadline MUST still treat the live bet as rollbackable via `snap_ts`.
#[test]
fn mode1_snap_ts_prevents_on_time_rollback_drop() {
   let mut env = Env::new();
   let eid = soccer_live_event();
   let m_live = mkt(eid, 199, false);
   let b2 = oracle_body_two_outcome(20_000, 20_000);
   env.bootstrap_mm_with_markets(&[(m_live, b2.as_slice())]);
   env.patch_event_state_sequence(&eid, 2);
   let mm = MmKeys::default_mm();
   enable_mode1(&mut env, &mm);

   env.set_clock_unix_timestamp(FILL_TS as i64);
   let (bet_h, p_h) = fill_single(&mut env, 9101, m_live, 0, 100_000_000, 20_000);
   let (_bet_a, p_a) = fill_single(&mut env, 9102, m_live, 1, 100_000_000, 20_000);
   let events = vec![
      delta_add_single_at(&m_live, 0, 100_000_000, p_h, FILL_TS),
      delta_add_single_at(&m_live, 1, 100_000_000, p_a, FILL_TS),
   ];

   // Snapshot at t = DEADLINE - 10 (inside rollback window).
   env.set_clock_unix_timestamp((DEADLINE - 10) as i64);
   let mut mirror = BookMirror::new();
   ensure_book_grown_for_events(&mut env, mm_admin(), &mm, &mut mirror, &events, false);
   assert!(env
      .run_ix(snapshot_portfolio_instruction(mm_admin(), &mm))
      .program_result
      .is_ok());
   let delta_chunks = mirror.apply_events_and_encode_deltas(&events, 700);
   sync_mode1_deltas(&mut env, mm_admin(), &mm, &delta_chunks, events.len(), false);

   // On-time rollback at t = DEADLINE - 5 (bump = 0).
   env.set_clock_unix_timestamp((DEADLINE - 5) as i64);
   assert!(env
      .run_ix(rollback_bet_instruction(admin(), bet_h, &[]))
      .program_result
      .is_ok());

   // Advance past DEADLINE, then start_proof_session against the t = DEADLINE - 10 snapshot.
   env.set_clock_unix_timestamp((DEADLINE + 50) as i64);
   env.upsert(mm.proof_session(), system_owned_empty());
   assert!(env
      .run_ix(start_proof_session_instruction(mm_admin(), &mm))
      .program_result
      .is_ok());

   // Claiming 200M (treating live bets as expired/killable) MUST fail because snap_ts <= DEADLINE (needs 300M).
   let mut start_data = Vec::new();
   start_data.extend_from_slice(&200_000_000u64.to_le_bytes());
   start_data.extend_from_slice(&2u16.to_le_bytes());
   start_data.extend_from_slice(&0u16.to_le_bytes());
   start_data.extend_from_slice(&1u16.to_le_bytes());
   assert!(env
      .run_ix(start_island_raw_instruction(mm_admin(), &mm, &start_data))
      .program_result
      .is_ok());
   let mut op_bytes = Vec::new();
   for op in [
      FinderTreeOp::SplitMarket { local_row: 0, leg_idx: 0 },
      FinderTreeOp::LeafSum,
      FinderTreeOp::LeafSum,
      FinderTreeOp::LeafSum,
      FinderTreeOp::LeafSum,
   ] {
      op.encode(&mut op_bytes);
   }
   let r = env.run_ix(step_verify_tree_raw_instruction(mm_admin(), &mm, &op_bytes));
   assert_spamm_err(&r, SpammError::ProofLeafCapExceeded);
}

#[test]
fn event_seq_pda_blocks_out_of_range_single_and_parlay_settle_until_rolled_back() {
   let mut env = Env::new();
   let g1 = EventId { event: 7_301, league: 100, sport: 1 };
   let g2 = EventId { event: 7_302, league: 100, sport: 1 };
   let m1 = mkt(g1, 199, false); // live soccer AH -0.5 on event 1
   let m2 = mkt(g2, 199, false); // live soccer AH -0.5 on event 2
   let b2 = oracle_body_two_outcome(20_000, 20_000);
   env.bootstrap_mm_with_markets(&[(m1, b2.as_slice()), (m2, b2.as_slice())]);
   env.patch_event_state_sequence(&g1, 2);
   env.patch_event_state_sequence(&g2, 2);
   let mm = MmKeys::default_mm();
   enable_mode1(&mut env, &mm);

   // 1. Place valid live single (ts = 1_000) and invalid live single (ts = 1_040) on g1 at seq = 2,
   //    plus 2-leg live parlay (g1 Home + g2 Home) at ts = 1_040,
   //    plus 2-leg live parlay (g1 Away + g2 Home) at ts = 1_040 to test early-loss fast path.
   env.set_clock_unix_timestamp(1_000);
   let (bet_valid, _) = fill_single(&mut env, 7_301, m1, 0, 100_000_000, 20_000);

   env.set_clock_unix_timestamp(1_040);
   let (bet_invalid, _) = fill_single(&mut env, 7_302, m1, 0, 100_000_000, 20_000);
   let (parlay_win, _) = fill_parlay(
      &mut env,
      7_303,
      &[(m1, 0, 20_000), (m2, 0, 20_000)],
      50_000_000,
      40_000,
   );
   let (parlay_early_loss, _) = fill_parlay(
      &mut env,
      7_304,
      &[(m1, 1, 20_000), (m2, 0, 20_000)],
      50_000_000,
      40_000,
   );

   // Also place a bet at seq = 3 (which will be skipped/invalid in EventSeqPDA).
   env.patch_event_state_sequence(&g1, 3);
   env.set_clock_unix_timestamp(1_000);
   let (bet_skipped_seq, _) = fill_single_at_seq(&mut env, 7_305, m1, 0, 100_000_000, 20_000, 3);

   // 2. Post EventSeqPDA for g1 (append-only, skipping invalid seq 3):
   //    create with [(1, 500)], then append [(2, 1_020), (4, 1_500)].
   //    Also verify out-of-order / duplicate seq appends are rejected.
   let eseq1 = event_seq_pda(&g1, &market_operator());
   let eseq2 = event_seq_pda(&g2, &market_operator());
   env.upsert(eseq1, system_owned_empty());
   env.upsert(eseq2, system_owned_empty());

   let er1 = post_final(&mut env, g1, 2, 0);
   let er2 = post_final(&mut env, g2, 1, 0);

   // Uninitialized EventSeqPDA MUST fail with ResultNotPosted.
   let r_uninit_seq =
      env.run_ix(settle_bet_instruction_with_result_and_seq(bet_valid, 7_301, er1, eseq1));
   assert_spamm_err(&r_uninit_seq, SpammError::ResultNotPosted);

   env.set_clock_unix_timestamp(1_100);
   assert!(
      env.run_ix(post_event_seq_instruction(admin(), &g1, market_operator(), &[(1, 500)]))
         .program_result
         .is_ok()
   );
   assert!(
      env.run_ix(post_event_seq_instruction(
         admin(),
         &g1,
         market_operator(),
         &[(2, 1_020), (4, 1_500)],
      ))
      .program_result
      .is_ok()
   );
   assert_program_err(
      &env.run_ix(post_event_seq_instruction(admin(), &g1, market_operator(), &[(4, 1_600)])),
      ProgramError::InvalidInstructionData,
   );

   // 3. Unbypassable check: passing system_program::ID or a wrong empty PDA MUST fail!
   let r_bypass_sys = env.run_ix(settle_bet_instruction_with_result(bet_valid, 7_301, er1));
   assert_program_err(&r_bypass_sys, ProgramError::InvalidAccountOwner);
   let r_bypass_wrong_pda =
      env.run_ix(settle_bet_instruction_with_result_and_seq(bet_valid, 7_301, er1, eseq2));
   assert_program_err(&r_bypass_wrong_pda, ProgramError::InvalidSeeds);

   // Valid live single (ts = 1_000 <= 1_020) settles cleanly and pays 200M.
   let pre_u = read_token_balance(&env, &user_collateral_ata());
   assert!(
      env.run_ix(settle_bet_instruction_with_result_and_seq(bet_valid, 7_301, er1, eseq1))
         .program_result
         .is_ok()
   );
   assert_eq!(read_token_balance(&env, &user_collateral_ata()), pre_u + 200_000_000);

   // Invalid live single (ts = 1_040 > 1_020) is REJECTED at settle with BetOutsideValidSeqRange!
   let r_bad =
      env.run_ix(settle_bet_instruction_with_result_and_seq(bet_invalid, 7_302, er1, eseq1));
   assert_spamm_err(&r_bad, SpammError::BetOutsideValidSeqRange);

   // Bet at skipped seq = 3 (between 2 and 4) is also REJECTED with BetOutsideValidSeqRange!
   let r_skipped =
      env.run_ix(settle_bet_instruction_with_result_and_seq(bet_skipped_seq, 7_305, er1, eseq1));
   assert_spamm_err(&r_skipped, SpammError::BetOutsideValidSeqRange);

   // Roll back bet_invalid post-deadline, then settle refund (100M) cleanly.
   env.set_clock_unix_timestamp((DEADLINE + 50) as i64);
   assert!(env.run_ix(rollback_bet_instruction(admin(), bet_invalid, &[])).program_result.is_ok());
   let pre_u = read_token_balance(&env, &user_collateral_ata());
   assert!(
      env.run_ix(settle_bet_instruction_with_result(bet_invalid, 7_302, system_program::ID))
         .program_result
         .is_ok()
   );
   assert_eq!(read_token_balance(&env, &user_collateral_ata()), pre_u + 100_000_000);

   // 4. Parlay grading & "settle is final check":
   //    Grade parlay_win via apply_results_to_parlay (both legs Won), then settle MUST STILL REJECT
   //    because leg 0 (g1) is outside EventSeqPDA valid range!
   assert!(
      env.run_ix(apply_results_to_parlay_instruction(parlay_win, &[0, 1], &[er1, er2]))
         .program_result
         .is_ok()
   );
   let r_p_bad = env.run_ix(settle_parlay_instruction_for_with_seqs(
      &mm,
      parlay_win,
      7_303,
      system_program::ID,
      system_program::ID,
      None,
      &[eseq1, eseq2],
   ));
   assert_spamm_err(&r_p_bad, SpammError::BetOutsideValidSeqRange);

   // Early-loss fast path on invalid leg 0 of parlay_early_loss MUST ALSO REJECT!
   let r_p_early = env.run_ix(settle_parlay_instruction_for_with_seqs(
      &mm,
      parlay_early_loss,
      7_304,
      system_program::ID,
      er1,
      Some(0),
      &[eseq1],
   ));
   assert_spamm_err(&r_p_early, SpammError::BetOutsideValidSeqRange);

   // Roll back leg 0 on both parlays -> parlay_win becomes ModifiedWin (leg 1 @ 2.0 -> 100M payout),
   // parlay_early_loss also becomes ModifiedWin (leg 1 @ 2.0 -> 100M payout) once leg 1 is stamped!
   assert!(env.run_ix(rollback_bet_instruction(admin(), parlay_win, &[0])).program_result.is_ok());
   assert!(
      env.run_ix(post_event_seq_instruction(admin(), &g2, market_operator(), &[(2, 2_000)]))
         .program_result
         .is_ok()
   );
   let pre_u = read_token_balance(&env, &user_collateral_ata());
   // Now only leg 1 (g2) is live non-RolledBack, so settle takes [eseq2]!
   assert!(
      env.run_ix(settle_parlay_instruction_for_with_seqs(
         &mm,
         parlay_win,
         7_303,
         system_program::ID,
         system_program::ID,
         None,
         &[eseq2],
      ))
      .program_result
      .is_ok()
   );
   assert_eq!(read_token_balance(&env, &user_collateral_ata()), pre_u + 100_000_000);

   assert!(
      env.run_ix(rollback_bet_instruction(admin(), parlay_early_loss, &[0]))
         .program_result
         .is_ok()
   );
   assert!(
      env.run_ix(apply_results_to_parlay_instruction(parlay_early_loss, &[1], &[er2]))
         .program_result
         .is_ok()
   );
   let pre_u = read_token_balance(&env, &user_collateral_ata());
   assert!(
      env.run_ix(settle_parlay_instruction_for_with_seqs(
         &mm,
         parlay_early_loss,
         7_304,
         system_program::ID,
         system_program::ID,
         None,
         &[eseq2],
      ))
      .program_result
      .is_ok()
   );
   assert_eq!(read_token_balance(&env, &user_collateral_ata()), pre_u + 100_000_000);

   // 5. EventSeqPDA cleanup via close_old_result: rejected before hold-open cooldown, allowed after!
   env.set_clock_unix_timestamp(1_100 + RESULT_PDA_HOLD_OPEN_SECS as i64 - 1);
   let r_early_close = env.run_ix(close_old_event_seq_instruction(admin(), eseq1, &g1));
   assert_program_err(&r_early_close, ProgramError::InvalidInstructionData);

   env.set_clock_unix_timestamp(1_100 + RESULT_PDA_HOLD_OPEN_SECS as i64);
   assert!(env.run_ix(close_old_event_seq_instruction(admin(), eseq1, &g1)).program_result.is_ok());
}

#[test]
fn time_batching_preserved_with_partial_rollback_and_staged_rollback_existing() {
   let mut env = Env::new();
   let g = EventId { event: 7_401, league: 100, sport: 1 };
   let m = mkt(g, 199, false);
   let b2 = oracle_body_two_outcome(20_000, 20_000);
   env.bootstrap_mm_with_markets(&[(m, b2.as_slice())]);
   env.patch_event_state_sequence(&g, 2);
   let mm = MmKeys::default_mm();
   enable_mode1(&mut env, &mm);

   // Fill 3 identical live Home singles in the SAME rollback time bucket (ts = 1_000, 1_010, 1_040)
   // plus 1 opposing live Away single (300M @ 2.0) at ts = 1_000.
   let mut all_logs = Vec::new();
   env.set_clock_unix_timestamp(1_000);
   let (b1, profit) = fill_single(&mut env, 7_401, m, 0, 100_000_000, 20_000);
   let (b_away, away_profit) = fill_single(&mut env, 7_404, m, 1, 300_000_000, 20_000);
   env.set_clock_unix_timestamp(1_010);
   let (b2_bet, _) = fill_single(&mut env, 7_402, m, 0, 100_000_000, 20_000);
   env.set_clock_unix_timestamp(1_040);
   let (b3_bet, _) = fill_single(&mut env, 7_403, m, 0, 100_000_000, 20_000);

   // Initial proof after deadline: all 3 Home bets coalesce into 1 time-batched BookRow (300M stake),
   // netting 100% against the 300M Away bet -> 600M total cap!
   let mut mirror = BookMirror::new();
   let init_events = vec![
      delta_add_single_at(&m, 0, 100_000_000, profit, 1_000),
      delta_add_single_at(&m, 1, 300_000_000, away_profit, 1_000),
      delta_add_single_at(&m, 0, 100_000_000, profit, 1_010),
      delta_add_single_at(&m, 0, 100_000_000, profit, 1_040),
   ];
   env.set_clock_unix_timestamp((DEADLINE + 10) as i64);
   let (plan0, _) = prove_at(&mut env, &mm, &mut mirror, &init_events, DEADLINE + 10);
   assert_eq!(mirror.rows.len(), 2, "3 Home bets must share 1 time-batched BookRow + 1 Away row");
   assert_eq!(mirror.rows[0].stake, 300_000_000);
   assert_eq!(plan0.total_c, 600_000_000); // Home wins: 600M, Away wins: 600M

   // Now roll back b2_bet and b3_bet post-deadline -> 2 LOG_OP_ROLLBACK records:
   // - 1st becomes DELTA_OP_ROLLBACK_NEW (row 0 -> new row 2)
   // - 2nd becomes DELTA_OP_ROLLBACK_EXISTING (row 0 -> existing row 2)
   // while b1 stays time-batched in row 0!
   let (r1, l1) = env.run_ix_with_inner_instructions(rollback_bet_instruction(admin(), b2_bet, &[]));
   assert!(r1.program_result.is_ok(), "rb b2 {:?}", r1);
   let (r2, l2) = env.run_ix_with_inner_instructions(rollback_bet_instruction(admin(), b3_bet, &[]));
   assert!(r2.program_result.is_ok(), "rb b3 {:?}", r2);
   all_logs.extend(l1);
   all_logs.extend(l2);

   let agg_target = pinocchio::Address::new_from_array(agg_program_id().to_bytes());
   let enc_target = pinocchio::Address::new_from_array(encumbrance_pda().to_bytes());
   let parsed = parse_NV1L_from_inner_instructions(&all_logs, &agg_target, Some(&enc_target));
   assert_eq!(parsed.len(), 2);
   assert!(parsed.iter().all(|e| e.op == LOG_OP_ROLLBACK));
   let (onchain_seq, onchain_hash): (u64, [u8; 32]) = {
      let acct = env.get_account(&encumbrance_pda()).unwrap();
      let v = MmEncumbrancePdaData::view_checked(&acct.data).unwrap();
      (v.seq(), ZeroPod::own(v.log_hash()))
   };
   let ordered = order_and_verify_log_gap(
      parsed,
      mirror.synced_seq,
      mirror.synced_log_hash,
      onchain_seq,
      onchain_hash,
   )
   .unwrap();
   let rb_events: Vec<DeltaEvent> = ordered
      .iter()
      .map(|ev| DeltaEvent::from_NV1L(ev).unwrap())
      .collect();

   // Force multi-tx staging (`stage_log_delta` + `commit_staged_deltas`) with max_chunk_bytes = 90
   // so chunk 0 carries DELTA_OP_ROLLBACK_NEW (84B) and chunk 1 carries DELTA_OP_ROLLBACK_EXISTING (21B)!
   ensure_book_grown_for_events(&mut env, mm_admin(), &mm, &mut mirror, &rb_events, false);
   assert!(env.run_ix(snapshot_portfolio_instruction(mm_admin(), &mm)).program_result.is_ok());
   let chunks = mirror.apply_events_and_encode_deltas(&rb_events, 90);
   assert_eq!(chunks.len(), 2, "expected 2 staged chunks (ROLLBACK_NEW + ROLLBACK_EXISTING)");
   env.upsert(mm.delta_stage(), system_owned_empty());
   for chunk in &chunks {
      assert!(
         env.run_ix(stage_log_delta_instruction(mm_admin(), &mm, chunk))
            .program_result
            .is_ok()
      );
   }
   assert!(
      env.run_ix(commit_staged_deltas_instruction(mm_admin(), mm_admin(), &mm, 0))
         .program_result
         .is_ok()
   );

   // Row 0 still holds b1 (100M stake), row 2 holds b2+b3 (200M rolled-back stake).
   assert_eq!(mirror.rows.len(), 3);
   assert_eq!(mirror.rows[0].stake, 100_000_000);
   assert_eq!(mirror.rows[2].stake, 200_000_000);

   // Next proof after staged commit:
   // Home wins: b1 (200M) + row2 (400M) = 600M; Away wins: b_away (600M) + row2_rb (200M) = 800M!
   env.set_clock_unix_timestamp((DEADLINE + 100) as i64);
   let (plan1, _) = prove_at(&mut env, &mm, &mut mirror, &[], DEADLINE + 100);
   assert_eq!(plan1.total_c, 800_000_000);
   assert_eq!(read_encumbrance(&env, &encumbrance_pda()), 800_000_000);

   // Settle all 4 tickets cleanly with EventSeqPDA cutoff = 1_005 (allows b1 & b_away at ts = 1_000).
   let eseq = event_seq_pda(&g, &market_operator());
   env.upsert(eseq, system_owned_empty());
   assert!(
      env.run_ix(post_event_seq_instruction(admin(), &g, market_operator(), &[(2, 1_005)]))
         .program_result
         .is_ok()
   );
   let er = post_final(&mut env, g, 2, 0);
   assert!(
      env.run_ix(settle_bet_instruction_with_result_and_seq(b1, 7_401, er, eseq))
         .program_result
         .is_ok()
   );
   assert!(
      env.run_ix(settle_bet_instruction_with_result_and_seq(b_away, 7_404, er, eseq))
         .program_result
         .is_ok()
   );
   assert!(
      env.run_ix(settle_bet_instruction_with_result(b2_bet, 7_402, system_program::ID))
         .program_result
         .is_ok()
   );
   assert!(
      env.run_ix(settle_bet_instruction_with_result(b3_bet, 7_403, system_program::ID))
         .program_result
         .is_ok()
   );
   assert_eq!(read_encumbrance(&env, &encumbrance_pda()), 0);
   assert_eq!(read_open_total_payout(&env, &encumbrance_pda()), 0);
}

#[test]
fn negated_parlay_live_rollback_emits_log_op_rollback() {
   let mut env = Env::new();
   let mm = MmKeys::default_mm();
   let g = soccer_live_event();
   let g2 = nfl_event();
   let m1 = mkt(g, 1, false);
   let m2 = mkt(g2, 1, true);
   let b = oracle_body_two_outcome(20_000, 20_000);
   env.bootstrap_mm_with_markets(&[(m1, b.as_slice()), (m2, b.as_slice())]);
   env.set_clock_unix_timestamp(FILL_TS as i64);
   enable_mode1(&mut env, &mm);

   let bet_id = 7_901u64;
   let stake = 5_000_000u64;
   let odds = 13_333u32;
   let gs = EventGameState::zeroed();
   let quoted = [
      parlay_leg(m1, 0, 2, gs).with_odds(0),
      parlay_leg(m2, 0, 1, gs).with_odds(0),
   ];
   let table = parlay_legs_rfq(&quoted);
   let mut msg = vec![0u8; spamm_aggregator::state::rfq_parlay_message_len(2)];
   let user_addr = pinocchio::Address::new_from_array(user().to_bytes());
   let mm_addr = pinocchio::Address::new_from_array(mm.program_id.to_bytes());
   spamm_aggregator::state::build_rfq_parlay_message(
      &mut msg,
      &user_addr,
      bet_id,
      true,
      2,
      &table[..2],
      stake * 2,
      odds,
      RFQ_OFFER_EXPIRY,
      bet_id,
      &mm_addr,
   )
   .unwrap();
   let sig = crate::common::rfq::sign_rfq_message(&msg);
   let bet = parlay_bet_pda_for(&user(), bet_id);
   env.upsert(bet, system_owned_empty());
   let data = FillRfqParlayIxData {
      is_negated: true,
      bet_id,
      amount: stake,
      max_stake: stake * 2,
      odds_scaled: odds,
      offer_expiry: RFQ_OFFER_EXPIRY,
      maker_salt: bet_id,
      num_legs: 2,
      legs: Box::new(table),
   };
   let r_fill = env.run_ix(fill_rfq_parlay_instruction(&data, &sig, bet));
   assert!(r_fill.program_result.is_ok(), "negated live fill failed: {:?}", r_fill);
   let seq_after_fill = {
      let raw = &env.get_account(&mm.encumbrance()).unwrap().data;
      MmEncumbrancePdaData::view_checked(raw).unwrap().seq()
   };
   assert_eq!(seq_after_fill, 1);

   let (r_rb, inner) = env.run_ix_with_inner_instructions(rollback_bet_instruction(admin(), bet, &[0]));
   assert!(r_rb.program_result.is_ok(), "negated live rollback failed: {:?}", r_rb);
   let seq_after_rb = {
      let raw = &env.get_account(&mm.encumbrance()).unwrap().data;
      MmEncumbrancePdaData::view_checked(raw).unwrap().seq()
   };
   assert_eq!(seq_after_rb, 2);

   let agg_target = pinocchio::Address::new_from_array(agg_program_id().to_bytes());
   let enc_target = pinocchio::Address::new_from_array(encumbrance_pda().to_bytes());
   let evs = parse_NV1L_from_inner_instructions(&inner, &agg_target, Some(&enc_target));
   assert!(!evs.is_empty(), "expected NV1L event for LOG_OP_ROLLBACK");
   assert!(
      evs.iter().any(|e| e.op == LOG_OP_ROLLBACK),
      "expected LOG_OP_ROLLBACK event, got: {:?}",
      evs.iter().map(|e| e.op).collect::<Vec<_>>()
   );
}
