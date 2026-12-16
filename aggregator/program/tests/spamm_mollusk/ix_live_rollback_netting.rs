//! Mode 1 live rollback & staircase tests: bucketed expiry, Option 2 late rollback
//! (buffer success + `LateRollbackInsufficientBuffer`), and `LeafEventStaircase` cross-line netting.

use mollusk_svm_programs_token::token;
use solana_instruction::{AccountMeta, Instruction};
use solana_program_error::ProgramError;
use solana_pubkey::Pubkey;
use solana_sdk_ids::system_program;

use portfolio_prover::{FinderConfig, find_portfolio_proof_with_config};
use spamm_aggregator::constants::DEFAULT_LIVE_ROLLBACK_BUCKET_SECS;
use spamm_aggregator::errors::SpammError;
use spamm_aggregator::helpers::calc_potential_profit;
use spamm_aggregator::instructions::{FillRfqBetIxData, FillRfqParlayIxData};
use spamm_aggregator::state::{
   ConfigPdaData, EventGameState, EventId, EventResultStatus, MarketId, PORTFOLIO_MODE_STREAMING,
   TICKET_KIND_SINGLE,
};

use crate::common::portfolio_finder::{BookMirror, DeltaEvent, FinderTreeOp, PortfolioProofPlan};
use crate::common::{
   admin, approved_operators_set, assert_ok_record_cu, assert_program_err,
   assert_spamm_err, bet_pda_for, config_pda, delta_add_parlay, delta_add_single_at,
   delta_remove_single_at, encumbrance_pda, ensure_book_grown_for_events, event_result_pda,
   fill_bet_netting_placeholder, fill_rfq_bet_instruction, fill_rfq_parlay_instruction,
   finalize_proof_session_instruction, leg_input_from_market_at, liability_token_ata,
   market_operator, mint_pubkey, mm_admin, mm_collateral_ata, mm_config_pda, mm_program_id,
   oracle_body_two_outcome, parlay_bet_pda_for, parlay_leg, parlay_legs_rfq,
   post_event_result_instruction, read_encumbrance, read_encumbrance_mode,
   read_open_total_payout, read_token_balance, rollback_bet_instruction,
   rollback_bet_instruction_no_fillers, set_vault_portfolio_mode_instruction,
   settle_bet_instruction_with_result, sign_rfq_bet_quote_with_salt,
   sign_rfq_parlay_quote_with_salt, snapshot_portfolio_instruction,
   start_island_raw_instruction, start_proof_session_instruction,
   step_verify_tree_raw_instruction, sync_mode1_deltas, system_owned_empty, user,
   user_collateral_ata, Env, MmKeys, RFQ_OFFER_EXPIRY,
};

const FILL_TS: u32 = 1_000;
const DEADLINE: u32 =
   ConfigPdaData::compute_rollback_deadline(FILL_TS, DEFAULT_LIVE_ROLLBACK_BUCKET_SECS);

fn enable_mode1(env: &mut Env, mm: &MmKeys) {
   env.approve_netting_operator(market_operator(), true);
   env.upsert(mm.active_book_rows(), system_owned_empty());
   let r = env.run_ix(set_vault_portfolio_mode_instruction(mm, PORTFOLIO_MODE_STREAMING));
   assert_ok_record_cu("set_vault_portfolio_mode", &r);
   assert_eq!(read_encumbrance_mode(env, &mm.encumbrance()), PORTFOLIO_MODE_STREAMING);
}

fn mkt(eid: EventId, mkt: u16, is_pregame: bool) -> MarketId {
   MarketId {
      event_id: eid,
      player: 0,
      mkt,
      period: 0,
      is_pregame,
      operator: market_operator(),
      mint: mint_pubkey(),
   }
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
   let seq = if mid.is_pregame { 1 } else { 2 };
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
      .map(|(m, s, o)| parlay_leg(*m, *s, if m.is_pregame { 1 } else { 2 }, gs).with_odds(*o))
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
   session_ts: u32,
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

/// Single-leg `ADD` with `rollback_deadline = u32::MAX` (what a late rollback re-emits).
fn delta_add_single_rolled_back(m: &MarketId, side: u8, stake: u64, profit: u64) -> DeltaEvent {
   let mut leg = leg_input_from_market_at(m, side, 0, FILL_TS);
   leg.rollback_deadline = u32::MAX;
   DeltaEvent::Add { kind: TICKET_KIND_SINGLE, stake, reserved_profit: profit, legs: vec![leg] }
}

struct LivePair {
   env: Env,
   mm: MmKeys,
   mirror: BookMirror,
   m: MarketId,
   home: Pubkey,
   away: Pubkey,
   profit: u64,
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
   LivePair { env, mm, mirror, m, home, away, profit }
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

   // Late rollback of the away single: encumbrance bumps by its 100M stake.
   let r = p.env.run_ix(rollback_bet_instruction(admin(), p.away, &[]));
   assert!(r.program_result.is_ok(), "late rollback {:?}", r);
   assert_eq!(read_encumbrance(&p.env, &encumbrance_pda()), 300_000_000);

   // The program re-emitted REMOVE(old deadline) + ADD(u32::MAX); the mirror follows and the
   // next proof keeps the refund reserved.
   let events = vec![
      delta_remove_single_at(&p.m, 1, 100_000_000, p.profit, FILL_TS),
      delta_add_single_rolled_back(&p.m, 1, 100_000_000, p.profit),
   ];
   p.env.set_clock_unix_timestamp((DEADLINE + 100) as i64);
   let (plan, _) = prove_at(&mut p.env, &p.mm, &mut p.mirror, &events, DEADLINE + 100);
   assert_eq!(plan.total_c, 300_000_000);
   assert_eq!(read_encumbrance(&p.env, &encumbrance_pda()), 300_000_000);

   // Home wins 2-0: home is paid 200M, the rolled-back away single is refunded 100M.
   let er = post_final(&mut p.env, soccer_live_event(), 2, 0);
   let pre_u = read_token_balance(&p.env, &user_collateral_ata());
   assert!(p.env.run_ix(settle_bet_instruction_with_result(p.home, 7_001, er)).program_result.is_ok());
   assert!(p
      .env
      .run_ix(settle_bet_instruction_with_result(p.away, 7_002, system_program::ID))
      .program_result
      .is_ok());
   assert_eq!(read_token_balance(&p.env, &user_collateral_ata()), pre_u + 300_000_000);
   assert_eq!(read_token_balance(&p.env, &liability_token_ata()), liab0 - 300_000_000);
   assert_eq!(read_open_total_payout(&p.env, &encumbrance_pda()), 0);
   assert_eq!(read_encumbrance(&p.env, &encumbrance_pda()), 0);
}

#[test]
fn late_rollback_fails_when_mm_withdrew_to_the_line() {
   let mut p = live_pair_proved_in_window();
   expire_and_prove(&mut p);
   let excess = read_token_balance(&p.env, &liability_token_ata()) - 200_000_000;
   assert!(p.env.run_ix(withdraw_ix(&p.env, excess)).program_result.is_ok());
   assert_eq!(read_token_balance(&p.env, &liability_token_ata()), 200_000_000);

   let r = p.env.run_ix(rollback_bet_instruction(admin(), p.away, &[]));
   assert_spamm_err(&r, SpammError::LateRollbackInsufficientBuffer);
   assert_eq!(read_encumbrance(&p.env, &encumbrance_pda()), 200_000_000);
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
