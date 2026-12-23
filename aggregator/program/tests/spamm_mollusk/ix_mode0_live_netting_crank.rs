//! Mode 0 live-bet netting crank (`CRANK_LIVE_NETTING_IX_DISCRIMINATOR = 131`) tests:
//! - `HalfLost` reserves `2 * stake` while live-rollbackable (matching Mode 1)
//! - Crank after `now > rollback_deadline` subtracts `2 * stake` from `Lost` cells and
//!   `1 * stake` from `HalfLost` cells (`2x` half-atoms), leaves `cancel_payout` unchanged,
//!   drops `encumbrance`, and sets `rollback_deadline = 0` to prevent re-crank
//! - Settling after crank uses `rollback_deadline != 0` and unwinds to exact zero
//! - Late `rollback_bet` after crank restores the reserve, bumps encumbrance, enforces
//!   `LateRollbackInsufficientBuffer`, and pins `rollback_deadline = u64::MAX`

use solana_instruction::{AccountMeta, Instruction};
use solana_pubkey::Pubkey;

use spamm_aggregator::constants::DEFAULT_LIVE_ROLLBACK_BUCKET_SECS;
use spamm_aggregator::errors::SpammError;
use spamm_aggregator::instructions::{
   CRANK_LIVE_NETTING_IX_DISCRIMINATOR, FillBetIxData, ROLLBACK_BET_IX_DISCRIMINATOR,
};
use spamm_aggregator::state::netting::account_netting::{
   FIXED_GRID_CELLS_OFFSET, FIXED_GRID_PEAK_OFFSET,
};
use spamm_aggregator::state::netting::netting_grids::NettingKind;
use spamm_aggregator::state::{
   BetAccountData, ConfigPdaData, EventGameState, EventId, EventResultStatus, MarketId,
};

use crate::common::{
   admin, agg_program_id, assert_spamm_err, bet_pda_for, clock_sysvar_pubkey,
   close_netting_account_instruction, config_pda, create_netting_account_instruction,
   encumbrance_pda, event_result_pda, event_seq_pda, fill_bet_instruction, liability_token_ata,
   market_operator, mint_pubkey, netting_pda_for_scope, oracle_body_two_outcome,
   post_event_result_instruction, read_encumbrance, read_netting_cancel_payout,
   read_token_balance, rollback_bet_instruction, settle_bet_instruction_with_result_seq_and_netting,
   system_owned_empty, user, Env, MmKeys,
};

const FILL_TS: u64 = 1_000;
const DEADLINE: u64 =
   ConfigPdaData::compute_rollback_deadline(FILL_TS, DEFAULT_LIVE_ROLLBACK_BUCKET_SECS);

fn event_id_soccer() -> EventId {
   EventId { event: 88_100, league: 1, sport: 1 }
}

fn live_ou025(eid: EventId) -> MarketId {
   MarketId {
      event_id: eid,
      player: 0,
      mkt: 51, // soccer O/U 0.25 (quarter-ball: 0-0 is HalfLost for Over / HalfWon for Under)
      period: 1,
      is_pregame: false,
      operator: market_operator(),
      mint: mint_pubkey(),
   }
}

fn read_bet_cranked(env: &Env, bet: &Pubkey) -> bool {
   let acc = env.get_account(bet).expect("bet account");
   BetAccountData::decode_header(&acc.data)
      .expect("decode bet header")
      .mode0_live_cranked
}

fn read_bet_deadline(env: &Env, bet: &Pubkey) -> u64 {
   let acc = env.get_account(bet).expect("bet account");
   BetAccountData::decode_header(&acc.data)
      .expect("decode bet header")
      .rollback_deadline
}

fn read_netting_peak(env: &Env, np: &Pubkey) -> u64 {
   let acc = env.get_account(np).expect("netting pda");
   u64::from_le_bytes(acc.data[FIXED_GRID_PEAK_OFFSET..FIXED_GRID_PEAK_OFFSET + 8].try_into().unwrap())
}

fn read_fixed_cell(env: &Env, np: &Pubkey, idx: usize) -> u64 {
   let acc = env.get_account(np).expect("netting pda");
   let off = FIXED_GRID_CELLS_OFFSET + idx * 8;
   u64::from_le_bytes(acc.data[off..off + 8].try_into().unwrap())
}

fn crank_live_netting_ix(ticket: Pubkey, fillers: &[(Pubkey, Pubkey, Pubkey)]) -> Instruction {
   let mut accounts = vec![
      AccountMeta::new(ticket, false),
      AccountMeta::new_readonly(clock_sysvar_pubkey(), false),
   ];
   for &(mm_prog, mm_enc, mm_net) in fillers {
      accounts.push(AccountMeta::new_readonly(mm_prog, false));
      accounts.push(AccountMeta::new(mm_enc, false));
      accounts.push(AccountMeta::new(mm_net, false));
   }
   Instruction {
      program_id: agg_program_id(),
      accounts,
      data: vec![CRANK_LIVE_NETTING_IX_DISCRIMINATOR],
   }
}

fn rollback_bet_with_netting_ix(
   ticket: Pubkey,
   mm_prog: Pubkey,
   mm_enc: Pubkey,
   mm_liab: Pubkey,
   mm_net: Pubkey,
) -> Instruction {
   Instruction {
      program_id: agg_program_id(),
      accounts: vec![
         AccountMeta::new_readonly(admin(), true),
         AccountMeta::new_readonly(config_pda(), false),
         AccountMeta::new(ticket, false),
         AccountMeta::new_readonly(clock_sysvar_pubkey(), false),
         AccountMeta::new_readonly(mm_prog, false),
         AccountMeta::new(mm_enc, false),
         AccountMeta::new_readonly(mm_liab, false),
         AccountMeta::new(mm_net, false),
      ],
      data: vec![ROLLBACK_BET_IX_DISCRIMINATOR],
   }
}

fn fill_live_netted(
   env: &mut Env,
   bet_id: u64,
   mid: MarketId,
   side: u8,
   amount: u64,
   np: Pubkey,
) -> Pubkey {
   let bet = bet_pda_for(&user(), bet_id);
   env.upsert(bet, system_owned_empty());
   let data = FillBetIxData {
      bet_id,
      market_id: mid,
      side,
      amount,
      min_odds_scaled: 15_000,
      event_state_sequence: 2,
      event_game_state: EventGameState::zeroed(),
   };
   let r = env.run_ix(fill_bet_instruction(&data, bet, &mid, np));
   assert!(r.program_result.is_ok(), "fill_live_netted failed: {:?}", r);
   bet
}

fn settle_live_netted(
   env: &mut Env,
   bet_pda: Pubkey,
   bet_id: u64,
   result_pda: Pubkey,
   eid: &EventId,
   np: Pubkey,
) {
   let eseq = event_seq_pda(eid, &market_operator());
   if env.get_account(&eseq).is_none() {
      env.upsert(eseq, system_owned_empty());
   }
   let r = env.run_ix(settle_bet_instruction_with_result_seq_and_netting(
      bet_pda, bet_id, result_pda, eseq, np,
   ));
   assert!(r.program_result.is_ok(), "settle_live_netted {bet_id} failed: {:?}", r);
}

fn setup_live_pair() -> (Env, MmKeys, EventId, MarketId, Pubkey, Pubkey, Pubkey) {
   let mut env = Env::new();
   env.set_clock_unix_timestamp(FILL_TS as i64);
   let eid = event_id_soccer();
   let mid = live_ou025(eid);
   let b2 = oracle_body_two_outcome(20_000, 20_000);
   env.bootstrap_mm_with_markets(&[(mid, b2.as_slice())]);
   env.patch_event_state_sequence(&eid, 2);
   env.approve_netting_operator(market_operator(), true);

   let mm = MmKeys::default_mm();
   let np = netting_pda_for_scope(&mm.program_id, &eid, 1, &market_operator(), &mint_pubkey());
   env.upsert(np, system_owned_empty());
   let r = env.run_ix(create_netting_account_instruction(
      &mm,
      &eid,
      1,
      market_operator(),
      mint_pubkey(),
      NettingKind::FixedScorelineGrid,
   ));
   assert!(r.program_result.is_ok(), "create netting failed: {:?}", r);

   // Bet A: Over 0.25, stake = 1M, profit = 1M
   let bet_a = fill_live_netted(&mut env, 7101, mid, 0, 1_000_000, np);
   // Bet B: Under 0.25, stake = 1M, profit = 1M
   let bet_b = fill_live_netted(&mut env, 7102, mid, 1, 1_000_000, np);
   (env, mm, eid, mid, np, bet_a, bet_b)
}

#[test]
fn mode0_live_crank_drops_lost_and_halflost_and_settles_to_zero() {
   let (mut env, mm, eid, _mid, np, bet_a, bet_b) = setup_live_pair();
   let deadline = read_bet_deadline(&env, &bet_a);
   assert!(deadline > 0 && deadline < u64::MAX);
   assert_eq!(read_bet_deadline(&env, &bet_b), deadline);

   // FixedScorelineGrid index 0 is (0, 0): A=HalfLost (2*S=2M), B=HalfWon (2*S+P=3M) => 5M (2.5M atoms).
   // Index 1 is (1, 0): A=Won (2*(S+P)=4M), B=Lost (2*S=2M) => 6M (3.0M atoms).
   assert_eq!(read_fixed_cell(&env, &np, 0), 5_000_000);
   assert_eq!(read_fixed_cell(&env, &np, 1), 6_000_000);
   assert_eq!(read_netting_cancel_payout(&env, &np), 2_000_000);
   assert_eq!(read_netting_peak(&env, &np), 3_000_000);
   assert_eq!(read_encumbrance(&env, &encumbrance_pda()), 3_000_000);

   // Cannot crank at now == deadline (must be strictly past deadline).
   env.set_clock_unix_timestamp(deadline as i64);
   let r_early = env.run_ix(crank_live_netting_ix(
      bet_a,
      &[(mm.program_id, mm.encumbrance(), np)],
   ));
   assert!(r_early.program_result.is_err(), "crank at deadline must fail");

   // Advance past deadline and crank Bet A (Over 0.25):
   // HalfLost cell (0,0) drops by 1*stake (5M -> 4M); Won cell (1,0) unchanged (6M).
   env.set_clock_unix_timestamp((deadline + 1) as i64);
   let r_a = env.run_ix(crank_live_netting_ix(
      bet_a,
      &[(mm.program_id, mm.encumbrance(), np)],
   ));
   assert!(r_a.program_result.is_ok(), "crank bet_a failed: {:?}", r_a);
   assert!(read_bet_cranked(&env, &bet_a));
   assert_eq!(read_bet_deadline(&env, &bet_a), deadline);
   assert_eq!(read_fixed_cell(&env, &np, 0), 4_000_000);
   assert_eq!(read_fixed_cell(&env, &np, 1), 6_000_000);
   assert_eq!(read_netting_cancel_payout(&env, &np), 2_000_000);
   assert_eq!(read_netting_peak(&env, &np), 3_000_000);

   // Re-cranking Bet A must fail.
   let r_re = env.run_ix(crank_live_netting_ix(
      bet_a,
      &[(mm.program_id, mm.encumbrance(), np)],
   ));
   assert!(r_re.program_result.is_err(), "re-crank must fail");

   // Crank Bet B (Under 0.25):
   // Lost cell (1,0) drops by 2*stake (6M -> 4M); HalfWon cell (0,0) unchanged (4M).
   let r_b = env.run_ix(crank_live_netting_ix(
      bet_b,
      &[(mm.program_id, mm.encumbrance(), np)],
   ));
   assert!(r_b.program_result.is_ok(), "crank bet_b failed: {:?}", r_b);
   assert!(read_bet_cranked(&env, &bet_b));
   assert_eq!(read_bet_deadline(&env, &bet_b), deadline);
   assert_eq!(read_fixed_cell(&env, &np, 0), 4_000_000);
   assert_eq!(read_fixed_cell(&env, &np, 1), 4_000_000);
   assert_eq!(read_netting_cancel_payout(&env, &np), 2_000_000);
   assert_eq!(read_netting_peak(&env, &np), 2_000_000);
   assert_eq!(read_encumbrance(&env, &encumbrance_pda()), 2_000_000);

   // Settle both bets (final score 1-0: A wins 2M, B loses 0) -> exact zero!
   let er = event_result_pda(&eid, &market_operator(), 1);
   env.upsert(er, system_owned_empty());
   let r_post = env.run_ix(post_event_result_instruction(
      market_operator(),
      &eid,
      market_operator(),
      1,
      EventResultStatus::Final,
      1,
      0,
   ));
   assert!(r_post.program_result.is_ok(), "post_event_result failed: {:?}", r_post);

   settle_live_netted(&mut env, bet_a, 7101, er, &eid, np);
   settle_live_netted(&mut env, bet_b, 7102, er, &eid, np);

   assert_eq!(read_netting_cancel_payout(&env, &np), 0);
   assert_eq!(read_netting_peak(&env, &np), 0);
   assert_eq!(read_encumbrance(&env, &encumbrance_pda()), 0);

   let r_close = env.run_ix(close_netting_account_instruction(
      &mm,
      &eid,
      1,
      market_operator(),
      mint_pubkey(),
   ));
   assert!(r_close.program_result.is_ok(), "close netting failed: {:?}", r_close);
}

#[test]
fn mode0_late_rollback_after_crank_restores_reserve_and_checks_buffer() {
   let (mut env, mm, eid, _mid, np, bet_a, bet_b) = setup_live_pair();
   env.set_clock_unix_timestamp((DEADLINE + 1) as i64);

   // Crank both tickets -> peak & encumbrance drop from 3M to 2M.
   assert!(env
      .run_ix(crank_live_netting_ix(
         bet_a,
         &[(mm.program_id, mm.encumbrance(), np)],
      ))
      .program_result
      .is_ok());
   assert!(env
      .run_ix(crank_live_netting_ix(
         bet_b,
         &[(mm.program_id, mm.encumbrance(), np)],
      ))
      .program_result
      .is_ok());
   assert_eq!(read_encumbrance(&env, &encumbrance_pda()), 2_000_000);

   // Shrink MM liability ATA balance to exactly 2M (no buffer for late rollback).
   let liab = liability_token_ata();
   let orig_bal = read_token_balance(&env, &liab);
   let mut liab_acc = env.get_account(&liab).expect("liab ata").clone();
   liab_acc.data[64..72].copy_from_slice(&2_000_000u64.to_le_bytes());
   env.upsert(liab, liab_acc);

   // Late rollback on Bet B must fail with LateRollbackInsufficientBuffer because restoring
   // Bet B's Lost cell bumps score (1,0) from 4M -> 6M (peak 2M -> 3M).
   let r_short = env.run_ix(rollback_bet_with_netting_ix(
      bet_b,
      mm.program_id,
      mm.encumbrance(),
      liab,
      np,
   ));
   assert_spamm_err(&r_short, SpammError::LateRollbackInsufficientBuffer);

   // Restore liability balance and retry -> succeeds, bumps enc to 3M, pins deadline to u64::MAX.
   let mut liab_acc = env.get_account(&liab).expect("liab ata").clone();
   liab_acc.data[64..72].copy_from_slice(&orig_bal.max(3_000_000).to_le_bytes());
   env.upsert(liab, liab_acc);
   let r_ok = env.run_ix(rollback_bet_with_netting_ix(
      bet_b,
      mm.program_id,
      mm.encumbrance(),
      liab,
      np,
   ));
   assert!(r_ok.program_result.is_ok(), "late rollback failed: {:?}", r_ok);
   assert!(!read_bet_cranked(&env, &bet_b));
   assert_eq!(read_bet_deadline(&env, &bet_b), u64::MAX);
   assert_eq!(read_fixed_cell(&env, &np, 1), 6_000_000);
   assert_eq!(read_netting_peak(&env, &np), 3_000_000);
   assert_eq!(read_encumbrance(&env, &encumbrance_pda()), 3_000_000);

   // Cannot crank a rolled-back ticket.
   let r_crank_rb = env.run_ix(crank_live_netting_ix(
      bet_b,
      &[(mm.program_id, mm.encumbrance(), np)],
   ));
   assert!(r_crank_rb.program_result.is_err());

   // Settle both bets (A=Won 2M, B=RolledBack 1M) -> exact zero!
   let er = event_result_pda(&eid, &market_operator(), 1);
   env.upsert(er, system_owned_empty());
   assert!(env
      .run_ix(post_event_result_instruction(
         market_operator(),
         &eid,
         market_operator(),
         1,
         EventResultStatus::Final,
         1,
         0,
      ))
      .program_result
      .is_ok());
   settle_live_netted(&mut env, bet_a, 7101, er, &eid, np);
   settle_live_netted(&mut env, bet_b, 7102, er, &eid, np);

   assert_eq!(read_netting_cancel_payout(&env, &np), 0);
   assert_eq!(read_netting_peak(&env, &np), 0);
   assert_eq!(read_encumbrance(&env, &encumbrance_pda()), 0);
}

#[test]
fn mode0_ontime_rollback_pins_deadline_and_blocks_later_crank() {
   let (mut env, mm, _eid, _mid, np, bet_a, _bet_b) = setup_live_pair();
   // On-time rollback (now == FILL_TS <= DEADLINE) with standard 3-account filler triple.
   let r_rb = env.run_ix(rollback_bet_instruction(admin(), bet_a, &[]));
   assert!(r_rb.program_result.is_ok(), "on-time rollback failed: {:?}", r_rb);
   assert_eq!(read_bet_deadline(&env, &bet_a), u64::MAX);

   // After deadline passes, crank MUST be rejected.
   env.set_clock_unix_timestamp((DEADLINE + 1) as i64);
   let r_crank = env.run_ix(crank_live_netting_ix(
      bet_a,
      &[(mm.program_id, mm.encumbrance(), np)],
   ));
   assert!(r_crank.program_result.is_err(), "crank on rolled-back ticket must fail");
}

#[test]
fn mode0_pregame_crank_rejected() {
   let mut env = Env::new();
   let eid = event_id_soccer();
   let mid = MarketId {
      event_id: eid,
      player: 0,
      mkt: 51,
      period: 1,
      is_pregame: true,
      operator: market_operator(),
      mint: mint_pubkey(),
   };
   let b2 = oracle_body_two_outcome(20_000, 20_000);
   env.bootstrap_mm_with_markets(&[(mid, b2.as_slice())]);
   env.approve_netting_operator(market_operator(), true);

   let mm = MmKeys::default_mm();
   let np = netting_pda_for_scope(&mm.program_id, &eid, 1, &market_operator(), &mint_pubkey());
   env.upsert(np, system_owned_empty());
   assert!(env
      .run_ix(create_netting_account_instruction(
         &mm,
         &eid,
         1,
         market_operator(),
         mint_pubkey(),
         NettingKind::FixedScorelineGrid,
      ))
      .program_result
      .is_ok());

   let bet = bet_pda_for(&user(), 7201);
   env.upsert(bet, system_owned_empty());
   let data = FillBetIxData {
      bet_id: 7201,
      market_id: mid,
      side: 0,
      amount: 1_000_000,
      min_odds_scaled: 15_000,
      event_state_sequence: 1,
      event_game_state: EventGameState::zeroed(),
   };
   assert!(env.run_ix(fill_bet_instruction(&data, bet, &mid, np)).program_result.is_ok());

   env.set_clock_unix_timestamp(10_000);
   let r_crank = env.run_ix(crank_live_netting_ix(
      bet,
      &[(mm.program_id, mm.encumbrance(), np)],
   ));
   assert!(r_crank.program_result.is_err(), "pregame crank must fail");
}

#[test]
fn mode0_dyn2d_live_crank_and_settle_to_zero() {
   let mut env = Env::new();
   env.set_clock_unix_timestamp(FILL_TS as i64);
   let eid = EventId { event: 88_200, league: 1, sport: 2 }; // basketball
   let m_spread = MarketId {
      event_id: eid,
      player: 0,
      mkt: 201, // basketball spread
      period: 0,
      is_pregame: false,
      operator: market_operator(),
      mint: mint_pubkey(),
   };
   let b2 = oracle_body_two_outcome(20_000, 20_000);
   env.bootstrap_mm_with_markets(&[(m_spread, b2.as_slice())]);
   env.patch_event_state_sequence(&eid, 2);
   env.approve_netting_operator(market_operator(), true);

   let mm = MmKeys::default_mm();
   let np = netting_pda_for_scope(&mm.program_id, &eid, 0, &market_operator(), &mint_pubkey());
   env.upsert(np, system_owned_empty());
   assert!(env
      .run_ix(create_netting_account_instruction(
         &mm,
         &eid,
         0,
         market_operator(),
         mint_pubkey(),
         NettingKind::Dynamic2DStaircase,
      ))
      .program_result
      .is_ok());

   let bet_a = fill_live_netted(&mut env, 7301, m_spread, 0, 1_000_000, np);
   let bet_b = fill_live_netted(&mut env, 7302, m_spread, 1, 1_000_000, np);
   let enc_before = read_encumbrance(&env, &encumbrance_pda());
   // Opposing spread sides both reserve Lost=2*S while live => peak = (2*(S+P) + 2*S)/2 = 3M.
   assert_eq!(enc_before, 3_000_000);

   let deadline = read_bet_deadline(&env, &bet_a);
   env.set_clock_unix_timestamp((deadline + 1) as i64);
   assert!(env
      .run_ix(crank_live_netting_ix(
         bet_a,
         &[(mm.program_id, mm.encumbrance(), np)],
      ))
      .program_result
      .is_ok());
   assert!(env
      .run_ix(crank_live_netting_ix(
         bet_b,
         &[(mm.program_id, mm.encumbrance(), np)],
      ))
      .program_result
      .is_ok());
   // After cranking both, Lost cells drop to 0 => max cell = 2M (equal to cancel floor 2M).
   assert_eq!(read_encumbrance(&env, &encumbrance_pda()), 2_000_000);
   assert_eq!(read_netting_cancel_payout(&env, &np), 2_000_000);

   let er = event_result_pda(&eid, &market_operator(), 0);
   env.upsert(er, system_owned_empty());
   assert!(env
      .run_ix(post_event_result_instruction(
         market_operator(),
         &eid,
         market_operator(),
         0,
         EventResultStatus::Final,
         105,
         100,
      ))
      .program_result
      .is_ok());
   settle_live_netted(&mut env, bet_a, 7301, er, &eid, np);
   settle_live_netted(&mut env, bet_b, 7302, er, &eid, np);
   assert_eq!(read_netting_cancel_payout(&env, &np), 0);
   assert_eq!(read_encumbrance(&env, &encumbrance_pda()), 0);
}

#[test]
fn mode0_sep1d_live_crank_and_settle_to_zero() {
   let mut env = Env::new();
   env.set_clock_unix_timestamp(FILL_TS as i64);
   let eid = EventId { event: 88_300, league: 1, sport: 2 }; // basketball
   let m_total = MarketId {
      event_id: eid,
      player: 0,
      mkt: 1401, // basketball total 200.5
      period: 0,
      is_pregame: false,
      operator: market_operator(),
      mint: mint_pubkey(),
   };
   let b2 = oracle_body_two_outcome(20_000, 20_000);
   env.bootstrap_mm_with_markets(&[(m_total, b2.as_slice())]);
   env.patch_event_state_sequence(&eid, 2);
   env.approve_netting_operator(market_operator(), true);

   let mm = MmKeys::default_mm();
   let np = netting_pda_for_scope(&mm.program_id, &eid, 0, &market_operator(), &mint_pubkey());
   env.upsert(np, system_owned_empty());
   assert!(env
      .run_ix(create_netting_account_instruction(
         &mm,
         &eid,
         0,
         market_operator(),
         mint_pubkey(),
         NettingKind::Separate1DStaircases,
      ))
      .program_result
      .is_ok());

   let bet_a = fill_live_netted(&mut env, 7401, m_total, 0, 1_000_000, np);
   let bet_b = fill_live_netted(&mut env, 7402, m_total, 1, 1_000_000, np);
   assert_eq!(read_encumbrance(&env, &encumbrance_pda()), 3_000_000);

   let deadline = read_bet_deadline(&env, &bet_a);
   env.set_clock_unix_timestamp((deadline + 1) as i64);
   assert!(env
      .run_ix(crank_live_netting_ix(
         bet_a,
         &[(mm.program_id, mm.encumbrance(), np)],
      ))
      .program_result
      .is_ok());
   assert!(env
      .run_ix(crank_live_netting_ix(
         bet_b,
         &[(mm.program_id, mm.encumbrance(), np)],
      ))
      .program_result
      .is_ok());
   assert_eq!(read_encumbrance(&env, &encumbrance_pda()), 2_000_000);

   let er = event_result_pda(&eid, &market_operator(), 0);
   env.upsert(er, system_owned_empty());
   assert!(env
      .run_ix(post_event_result_instruction(
         market_operator(),
         &eid,
         market_operator(),
         0,
         EventResultStatus::Final,
         110,
         100,
      ))
      .program_result
      .is_ok());
   settle_live_netted(&mut env, bet_a, 7401, er, &eid, np);
   settle_live_netted(&mut env, bet_b, 7402, er, &eid, np);
   assert_eq!(read_netting_cancel_payout(&env, &np), 0);
   assert_eq!(read_encumbrance(&env, &encumbrance_pda()), 0);
}

#[test]
fn mode0_fight_grid_live_crank_and_settle_to_zero() {
   let mut env = Env::new();
   env.set_clock_unix_timestamp(FILL_TS as i64);
   let eid = EventId { event: 88_400, league: 1, sport: 10 }; // MMA
   let m_ml = MarketId {
      event_id: eid,
      player: 0,
      mkt: 1, // fight moneyline
      period: 0,
      is_pregame: false,
      operator: market_operator(),
      mint: mint_pubkey(),
   };
   let b2 = oracle_body_two_outcome(20_000, 20_000);
   env.bootstrap_mm_with_markets(&[(m_ml, b2.as_slice())]);
   env.patch_event_state_sequence(&eid, 2);
   env.approve_netting_operator(market_operator(), true);

   let mm = MmKeys::default_mm();
   let np = netting_pda_for_scope(&mm.program_id, &eid, 0, &market_operator(), &mint_pubkey());
   env.upsert(np, system_owned_empty());
   assert!(env
      .run_ix(create_netting_account_instruction(
         &mm,
         &eid,
         0,
         market_operator(),
         mint_pubkey(),
         NettingKind::FightGrid,
      ))
      .program_result
      .is_ok());

   let bet_a = fill_live_netted(&mut env, 7501, m_ml, 0, 1_000_000, np);
   let bet_b = fill_live_netted(&mut env, 7502, m_ml, 1, 1_000_000, np);
   assert_eq!(read_encumbrance(&env, &encumbrance_pda()), 3_000_000);

   let deadline = read_bet_deadline(&env, &bet_a);
   env.set_clock_unix_timestamp((deadline + 1) as i64);
   assert!(env
      .run_ix(crank_live_netting_ix(
         bet_a,
         &[(mm.program_id, mm.encumbrance(), np)],
      ))
      .program_result
      .is_ok());
   assert!(env
      .run_ix(crank_live_netting_ix(
         bet_b,
         &[(mm.program_id, mm.encumbrance(), np)],
      ))
      .program_result
      .is_ok());
   assert_eq!(read_encumbrance(&env, &encumbrance_pda()), 2_000_000);

   let er = event_result_pda(&eid, &market_operator(), 0);
   env.upsert(er, system_owned_empty());
   let (mh, ma) = spamm_aggregator::state::grading::account_result::pack_fight_outcome(
      spamm_aggregator::state::grading::account_result::FIGHT_WINNER_A,
      spamm_aggregator::state::grading::account_result::FIGHT_METHOD_KO_TKO,
      2,
      1,
   );
   assert!(env
      .run_ix(post_event_result_instruction(
         admin(),
         &eid,
         market_operator(),
         0,
         EventResultStatus::Final,
         mh,
         ma,
      ))
      .program_result
      .is_ok());
   settle_live_netted(&mut env, bet_a, 7501, er, &eid, np);
   settle_live_netted(&mut env, bet_b, 7502, er, &eid, np);
   assert_eq!(read_netting_cancel_payout(&env, &np), 0);
   assert_eq!(read_encumbrance(&env, &encumbrance_pda()), 0);
}

#[test]
fn crank_live_netting_rejects_unnetted_and_mode1_tickets() {
   let mut env = Env::new();
   env.set_clock_unix_timestamp(FILL_TS as i64);
   let eid = event_id_soccer();
   let mid = live_ou025(eid);
   let b2 = oracle_body_two_outcome(20_000, 20_000);
   env.bootstrap_mm_with_markets(&[(mid, b2.as_slice())]);
   env.patch_event_state_sequence(&eid, 2);

   // Fill live bet without Mode 0 netting (same filler shape as Mode 1: is_potentially_netted = false).
   let bet = fill_live_netted(&mut env, 7601, mid, 0, 1_000_000, solana_pubkey::Pubkey::default());
   let deadline = read_bet_deadline(&env, &bet);
   assert!(deadline > 0 && deadline < u64::MAX);

   env.set_clock_unix_timestamp((deadline + 1) as i64);
   let r_crank = env.run_ix(crank_live_netting_ix(bet, &[]));
   assert!(r_crank.program_result.is_err(), "crank must reject ticket with zero Mode 0 netted fillers");
   assert_eq!(read_bet_deadline(&env, &bet), deadline, "deadline must remain intact");
   assert!(!read_bet_cranked(&env, &bet));
}
