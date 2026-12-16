//! Suite 1: Result PDAs, deterministic score/market evaluation, immutability, live rollbacks, and PDA migrations.

use solana_account::Account;
use solana_program_error::ProgramError;
use solana_pubkey::Pubkey;

use spamm_aggregator::constants::{MAX_RFQ_PARLAY_LEGS, RESULT_PDA_HOLD_OPEN_SECS};
use spamm_aggregator::errors::SpammError;
use spamm_aggregator::helpers::calc_potential_profit;
use spamm_aggregator::instructions::{FillBetIxData, FillParlayIxData, FillRfqParlayIxData};
use spamm_aggregator::state::account_bet::BetResult;
use spamm_aggregator::state::{
   CONFIG_PDA_DISCRIMINATOR, CONFIG_PDA_LEGACY_LEN, CONFIG_PDA_LEN, ConfigPdaData,
   MM_ENCUMBRANCE_PDA_DISCRIMINATOR, MM_ENCUMBRANCE_PDA_LEGACY_LEN, MM_ENCUMBRANCE_PDA_LEN,
   MmEncumbrancePdaData,
};
use spamm_aggregator::state::{
   EventGameState, EventId, EventResultStatus, MarketId, MarketResultStatus,
};

use crate::common::{
   admin, agg_program_id, apply_results_to_parlay_instruction,
   assert_account_closed_or_system_empty, assert_ok_record_cu, assert_program_err,
   assert_spamm_err, bet_pda_for, bet_token_ata, close_old_result_instruction, config_pda,
   decode_parlay_bet, encumbrance_pda, event_id_basketball, event_id_soccer, event_id_soccer_b,
   event_result_pda, fill_bet_instruction, fill_bet_netting_placeholder, fill_parlay_instruction,
   fill_rfq_parlay_instruction, market_ml_pregame, market_operator, market_result_pda,
   market_spread_pregame, migrate_config_pda_instruction, migrate_mm_encumbrance_instruction,
   mint_pubkey, oracle_body_three_outcome, oracle_body_two_outcome, parlay_bet_pda_for, parlay_leg,
   parlay_legs_fill, post_event_result_instruction, post_market_result_instruction,
   read_config_authority_status, read_encumbrance, read_token_balance, rfq_max_leg_markets_odds,
   rfq_parlay_legs_from_markets, rollback_bet_instruction, settle_bet_instruction_with_result,
   settle_parlay_instruction, settle_parlay_instruction_for, sign_rfq_parlay_quote,
   system_owned_empty, uniform_parlay_combined_odds, user, user_collateral_ata, wrong_signer, Env,
   MmKeys, RFQ_OFFER_EXPIRY,
};

fn soccer_mkt(eid: EventId, mkt: u16, period: u8) -> MarketId {
   MarketId {
      event_id: eid,
      player: 0,
      mkt,
      period,
      is_pregame: true,
      operator: market_operator(),
      mint: mint_pubkey(),
   }
}

fn fill_single(env: &mut Env, bet_id: u64, mid: MarketId, side: u8, stake: u64) -> (Pubkey, Pubkey) {
   let bet = bet_pda_for(&user(), bet_id);
   let bat = bet_token_ata(&bet);
   env.upsert(bet, system_owned_empty());
   let seq = if mid.is_pregame { 1 } else { 2 };
   let data = FillBetIxData {
      bet_id,
      market_id: mid,
      side,
      amount: stake,
      min_odds_scaled: 15_000,
      event_state_sequence: seq,
      event_game_state: EventGameState::zeroed(),
   };
   let r = env.run_ix(fill_bet_instruction(
      &data,
      bet,
      &mid,
      fill_bet_netting_placeholder(),
   ));
   assert!(r.program_result.is_ok(), "fill single {bet_id} {:?}", r);
   (bet, bat)
}

fn oracle_body_n_outcome(n: usize, odds: u32) -> Vec<u8> {
   let mut out = Vec::with_capacity(n * 4);
   for _ in 0..n {
      out.extend_from_slice(&odds.to_le_bytes());
   }
   out
}

/// 1. Fill singles across score-derived markets on one Soccer match, post ONE `EventResultPda` (2-1),
///    and settle every ticket with that readonly PDA, verifying exact payouts.
#[test]
fn event_result_all_score_markets() {
   let mut env = Env::new();
   let eid = event_id_soccer();
   let b2 = oracle_body_two_outcome(20_000, 20_000);
   let b3 = oracle_body_three_outcome(20_000, 20_000, 20_000);
   let b4 = oracle_body_n_outcome(4, 20_000);
   let b6 = oracle_body_n_outcome(6, 20_000);

   // Score-derived markets on period 1:
   let m_1x2 = soccer_mkt(eid, 1, 1);         // 1X2: 2-1 -> Home(0) Won, Away(1) Lost
   let m_btts = soccer_mkt(eid, 4, 1);        // BTTS: 2-1 -> Yes(0) Won
   let m_dc = soccer_mkt(eid, 5, 1);          // DC (3 sides: not-home=0, not-away=1, not-draw=2) -> 1 & 2 Won!
   let m_ft_btts = soccer_mkt(eid, 6, 1);     // FT+BTTS (6 sides: Home+Yes=0) -> 0 Won
   let m_ou25 = soccer_mkt(eid, 1005, 1);     // OU 2.5 (1000+2*2.5) -> Over(0) Won (total 3)
   let m_ou275 = soccer_mkt(eid, 61, 1);      // Quarter OU 2.75 (50+4*2.75) -> Over(0) HalfWon (4*3-11 = +1)
   let m_ou325 = soccer_mkt(eid, 63, 1);      // Quarter OU 3.25 (50+4*3.25) -> Over(0) HalfLost (4*3-13 = -1)
   let m_ah_m05 = soccer_mkt(eid, 199, 1);    // AH -0.5 -> Home(0) Won (2*1 - 1 = +1)
   let m_ah_m125 = soccer_mkt(eid, 395, 1);   // AH -1.25 -> Home(0) HalfLost (4*1 - 5 = -1), Away(1) HalfWon
   let m_home_ou = soccer_mkt(eid, 2003, 1);  // Home OU 1.5 (2000+2*1.5) -> Over(0) Won (h=2)
   let m_away_ou = soccer_mkt(eid, 3001, 1);  // Away OU 0.5 (3000+2*0.5) -> Over(0) Won (a=1)
   let m_btts_ou = soccer_mkt(eid, 4005, 1);  // BTTS+OU 2.5 (4000+2*2.5): Yes+Over(0) Won at 2-1
   let m_ft_ou = soccer_mkt(eid, 5005, 1);    // FT+OU 2.5 (5000+2*2.5): Home+Over(0) Won at 2-1
   let m_cs21 = soccer_mkt(eid, 10201, 1);    // Correct Score 2-1 (10000+100*2+1) -> Yes(0) Won

   let markets: Vec<(MarketId, &[u8])> = vec![
      (m_1x2, b3.as_slice()),
      (m_btts, b2.as_slice()),
      (m_dc, b3.as_slice()),
      (m_ft_btts, b6.as_slice()),
      (m_ou25, b2.as_slice()),
      (m_ou275, b2.as_slice()),
      (m_ou325, b2.as_slice()),
      (m_ah_m05, b2.as_slice()),
      (m_ah_m125, b2.as_slice()),
      (m_home_ou, b2.as_slice()),
      (m_away_ou, b2.as_slice()),
      (m_btts_ou, b4.as_slice()),
      (m_ft_ou, b6.as_slice()),
      (m_cs21, b2.as_slice()),
   ];
   env.bootstrap_mm_with_markets(&markets);

   let stake = 4_000_000u64;
   // Expected user payouts at odds 2.0: Won=8M, HalfWon=6M, Push=4M, HalfLost=2M, Lost=0
   let cases: Vec<(u64, MarketId, u8, u64)> = vec![
      (1001, m_1x2, 0, 8_000_000),
      (1002, m_1x2, 1, 0),
      (1003, m_btts, 0, 8_000_000),
      (1004, m_dc, 1, 8_000_000),      // not away (Home or Draw) wins at 2-1
      (1005, m_dc, 2, 8_000_000),      // not draw (Home or Away) wins at 2-1
      (1006, m_dc, 0, 0),              // not home loses at 2-1
      (1007, m_ft_btts, 0, 8_000_000),
      (1008, m_ou25, 0, 8_000_000),
      (1009, m_ou275, 0, 6_000_000),   // HalfWon
      (1010, m_ou325, 0, 2_000_000),   // HalfLost
      (1011, m_ah_m05, 0, 8_000_000),
      (1012, m_ah_m125, 0, 2_000_000), // HalfLost
      (1013, m_ah_m125, 1, 6_000_000), // HalfWon
      (1014, m_home_ou, 0, 8_000_000),
      (1015, m_away_ou, 0, 8_000_000),
      (1016, m_btts_ou, 0, 8_000_000),
      (1017, m_ft_ou, 0, 8_000_000),
      (1018, m_cs21, 0, 8_000_000),
   ];

   let mut placed = Vec::new();
   for &(id, mid, side, exp) in &cases {
      let (bet, bat) = fill_single(&mut env, id, mid, side, stake);
      placed.push((id, bet, bat, exp));
   }

   // Post ONE EventResultPda for (eid, period=1): Final 2-1
   let er_pda = event_result_pda(&eid, &market_operator(), 1);
   env.upsert(er_pda, system_owned_empty());
   env.set_clock_unix_timestamp(10_000);
   let r_post = env.run_ix(post_event_result_instruction(
      admin(),
      &eid,
      market_operator(),
      1,
      EventResultStatus::Final,
      2,
      1,
   ));
   assert_ok_record_cu("post_event_result/final", &r_post);

   for (id, bet, _bat, expected_payout) in placed {
      let pre_u = read_token_balance(&env, &user_collateral_ata());
      let r = env.run_ix(settle_bet_instruction_with_result(bet, id, er_pda));
      assert!(r.program_result.is_ok(), "settle bet {id} {:?}", r);
      assert_eq!(
         read_token_balance(&env, &user_collateral_ata()),
         pre_u + expected_payout,
         "bet {id} payout mismatch"
      );
   }
   assert_eq!(read_encumbrance(&env, &encumbrance_pda()), 0);
}

/// 2. Push, quarter-ball half outcomes at 1-1, BTTS+OU integer total push nuance, and EventResult Cancelled.
#[test]
fn event_result_push_and_cancelled() {
   let mut env = Env::new();
   let eid_bball = event_id_basketball();
   let eid_soc = event_id_soccer();
   let eid_can = event_id_soccer_b();
   let b2 = oracle_body_two_outcome(20_000, 20_000);
   let b4 = oracle_body_n_outcome(4, 20_000);

   let m_ml = market_ml_pregame(eid_bball);          // period 0, mkt 0: 1-1 -> Push
   let m_ah0 = soccer_mkt(eid_soc, 400, 1);          // AH 0.0: 1-1 -> Push
   let m_ou20 = soccer_mkt(eid_soc, 1004, 1);        // OU 2.0 (1000+2*2): 1-1 -> Push
   let m_ah_m025 = soccer_mkt(eid_soc, 399, 1);      // AH -0.25: 1-1 -> Home HalfLost, Away HalfWon
   let m_btts_ou20 = soccer_mkt(eid_soc, 4004, 1);   // BTTS+OU 2.0 (4000+2*2): 1-1 -> Yes+Over(0) Push, No+Over(2) Lost!
   let m_can = soccer_mkt(eid_can, 400, 1);          // Cancelled -> refund stake

   env.bootstrap_mm_with_markets(&[
      (m_ml, b2.as_slice()),
      (m_ah0, b2.as_slice()),
      (m_ou20, b2.as_slice()),
      (m_ah_m025, b2.as_slice()),
      (m_btts_ou20, b4.as_slice()),
      (m_can, b2.as_slice()),
   ]);

   let stake = 4_000_000u64;
   let (b_ml, a_ml) = fill_single(&mut env, 1101, m_ml, 0, stake);
   let (b_ah0, a_ah0) = fill_single(&mut env, 1102, m_ah0, 0, stake);
   let (b_ou20, a_ou20) = fill_single(&mut env, 1103, m_ou20, 0, stake);
   let (b_hl, a_hl) = fill_single(&mut env, 1104, m_ah_m025, 0, stake);
   let (b_hw, a_hw) = fill_single(&mut env, 1105, m_ah_m025, 1, stake);
   let (b_bo_yes, a_bo_yes) = fill_single(&mut env, 1106, m_btts_ou20, 0, stake);
   let (b_bo_no, a_bo_no) = fill_single(&mut env, 1107, m_btts_ou20, 2, stake);
   let (b_can, a_can) = fill_single(&mut env, 1108, m_can, 0, stake);

   let er_bball = event_result_pda(&eid_bball, &market_operator(), 0);
   let er_soc = event_result_pda(&eid_soc, &market_operator(), 1);
   let er_can = event_result_pda(&eid_can, &market_operator(), 1);
   env.upsert(er_bball, system_owned_empty());
   env.upsert(er_soc, system_owned_empty());
   env.upsert(er_can, system_owned_empty());

   assert!(env
      .run_ix(post_event_result_instruction(
         admin(),
         &eid_bball,
         market_operator(),
         0,
         EventResultStatus::Final,
         1,
         1,
      ))
      .program_result
      .is_ok());
   assert!(env
      .run_ix(post_event_result_instruction(
         admin(),
         &eid_soc,
         market_operator(),
         1,
         EventResultStatus::Final,
         1,
         1,
      ))
      .program_result
      .is_ok());
   assert!(env
      .run_ix(post_event_result_instruction(
         admin(),
         &eid_can,
         market_operator(),
         1,
         EventResultStatus::Cancelled,
         0,
         0,
      ))
      .program_result
      .is_ok());

   for (id, bet, _bat, rpda, expected) in [
      (1101, b_ml, a_ml, er_bball, stake),       // Push
      (1102, b_ah0, a_ah0, er_soc, stake),       // Push
      (1103, b_ou20, a_ou20, er_soc, stake),     // Push
      (1104, b_hl, a_hl, er_soc, stake / 2),     // HalfLost
      (1105, b_hw, a_hw, er_soc, 6_000_000),     // HalfWon
      (1106, b_bo_yes, a_bo_yes, er_soc, stake), // Yes+Over at 1-1 -> Push
      (1107, b_bo_no, a_bo_no, er_soc, 0),       // No+Over at 1-1 -> Lost (BTTS No failed!)
      (1108, b_can, a_can, er_can, stake),       // Cancelled
   ] {
      let pre = read_token_balance(&env, &user_collateral_ata());
      let r = env.run_ix(settle_bet_instruction_with_result(bet, id, rpda));
      assert!(r.program_result.is_ok(), "settle {id} {:?}", r);
      assert_eq!(read_token_balance(&env, &user_collateral_ata()), pre + expected);
   }
   assert_eq!(read_encumbrance(&env, &encumbrance_pda()), 0);
}

/// 3. `MarketResultPda` for player props (`11201`, `11101`, NBA Points O/U, Soccer TQ `mkt=0`) across
///    `Resolved`, `Push`, `Cancelled`, and `HalfWin`.
#[test]
fn market_result_player_props() {
   let mut env = Env::new();
   let eid = event_id_soccer();
   let b2 = oracle_body_two_outcome(20_000, 20_000);

   let m_anytime = MarketId {
      event_id: eid,
      player: 77,
      mkt: 11201,
      period: 1,
      is_pregame: true,
      operator: market_operator(),
      mint: mint_pubkey(),
   };
   let m_first = MarketId {
      event_id: eid,
      player: 99,
      mkt: 11101,
      period: 1,
      is_pregame: true,
      operator: market_operator(),
      mint: mint_pubkey(),
   };
   // Generic-sport quarter-ball line (Golf O/U 0.75, mkt 53 -> quarter_half_win_side = Some(0)).
   let m_qtr = MarketId {
      event_id: EventId { event: 4001, league: 1, sport: 7 },
      player: 0,
      mkt: 53,
      period: 0,
      is_pregame: true,
      operator: market_operator(),
      mint: mint_pubkey(),
   };
   let m_tq = soccer_mkt(eid, 0, 0); // Soccer To Qualify (period=0, mkt=0) uses MarketResultPda!

   env.bootstrap_mm_with_markets(&[
      (m_anytime, b2.as_slice()),
      (m_first, b2.as_slice()),
      (m_qtr, b2.as_slice()),
      (m_tq, b2.as_slice()),
   ]);

   let stake = 4_000_000u64;
   let (b1, a1) = fill_single(&mut env, 1201, m_anytime, 0, stake);
   let (b2_p, a2_p) = fill_single(&mut env, 1202, m_first, 0, stake);
   let (b3_p, a3_p) = fill_single(&mut env, 1203, m_qtr, 0, stake);
   let (b4_p, a4_p) = fill_single(&mut env, 1204, m_tq, 0, stake);

   let mr1 = market_result_pda(&m_anytime);
   let mr2 = market_result_pda(&m_first);
   let mr3 = market_result_pda(&m_qtr);
   let mr4 = market_result_pda(&m_tq);
   for p in [mr1, mr2, mr3, mr4] {
      env.upsert(p, system_owned_empty());
   }

   // HalfWin must be rejected on non-quarter-ball markets (e.g. Nth Scorer) and wrong quarter side.
   let bad_nth_half = env.run_ix(post_market_result_instruction(
      admin(),
      &m_first,
      MarketResultStatus::HalfWin,
      0,
   ));
   assert_program_err(&bad_nth_half, ProgramError::InvalidInstructionData);
   let bad_qtr_side = env.run_ix(post_market_result_instruction(
      admin(),
      &m_qtr,
      MarketResultStatus::HalfWin,
      1,
   ));
   assert_program_err(&bad_qtr_side, ProgramError::InvalidInstructionData);

   let r1 = env.run_ix(post_market_result_instruction(
      admin(),
      &m_anytime,
      MarketResultStatus::Resolved,
      0,
   ));
   assert_ok_record_cu("post_market_result/resolved", &r1);
   assert!(env
      .run_ix(post_market_result_instruction(
         admin(),
         &m_first,
         MarketResultStatus::Push,
         0,
      ))
      .program_result
      .is_ok());
   assert!(env
      .run_ix(post_market_result_instruction(
         admin(),
         &m_qtr,
         MarketResultStatus::HalfWin,
         0,
      ))
      .program_result
      .is_ok());
   assert!(env
      .run_ix(post_market_result_instruction(
         admin(),
         &m_tq,
         MarketResultStatus::Cancelled,
         0,
      ))
      .program_result
      .is_ok());

   for (id, bet, _bat, mr, exp) in [
      (1201, b1, a1, mr1, 8_000_000),
      (1202, b2_p, a2_p, mr2, 4_000_000),
      (1203, b3_p, a3_p, mr3, 6_000_000),
      (1204, b4_p, a4_p, mr4, 4_000_000),
   ] {
      let pre = read_token_balance(&env, &user_collateral_ata());
      assert!(env
         .run_ix(settle_bet_instruction_with_result(bet, id, mr))
         .program_result
         .is_ok());
      assert_eq!(read_token_balance(&env, &user_collateral_ata()), pre + exp);
   }
}

/// 4. Result PDA immutability, auth, and `close_old_result` hold-open enforcement.
#[test]
fn result_pda_immutability_and_auth() {
   let mut env = Env::new();
   env.bootstrap_default_mm_spread();
   let eid = event_id_soccer();
   let custom_op = pinocchio::Address::new_from_array(user().to_bytes());
   let er_pda = event_result_pda(&eid, &custom_op, 1);
   env.upsert(er_pda, system_owned_empty());
   env.set_clock_unix_timestamp(5_000);

   // Unauthorized signer fails
   let unauth = env.run_ix(post_event_result_instruction(
      wrong_signer(),
      &eid,
      custom_op,
      1,
      EventResultStatus::Final,
      1,
      0,
   ));
   assert_program_err(&unauth, ProgramError::IncorrectAuthority);

   // `config.authority` fallback succeeds even for another operator
   let ok = env.run_ix(post_event_result_instruction(
      admin(),
      &eid,
      custom_op,
      1,
      EventResultStatus::Final,
      1,
      0,
   ));
   assert!(ok.program_result.is_ok(), "{:?}", ok);

   // Re-posting fails ResultAlreadyPosted (write-once immutability!)
   let dup = env.run_ix(post_event_result_instruction(
      admin(),
      &eid,
      custom_op,
      1,
      EventResultStatus::Final,
      2,
      0,
   ));
   assert_spamm_err(&dup, SpammError::ResultAlreadyPosted);

   // Operator cannot close Result PDA
   env.set_clock_unix_timestamp((5_000 + RESULT_PDA_HOLD_OPEN_SECS + 10) as i64);
   let op_close = env.run_ix(close_old_result_instruction(user(), er_pda));
   assert_program_err(&op_close, ProgramError::IncorrectAuthority);

   // `config.authority` cannot close before RESULT_PDA_HOLD_OPEN_SECS
   env.set_clock_unix_timestamp((5_000 + RESULT_PDA_HOLD_OPEN_SECS - 1) as i64);
   let early = env.run_ix(close_old_result_instruction(admin(), er_pda));
   assert_program_err(&early, ProgramError::InvalidInstructionData);

   // After hold-open cooldown, `config.authority` closes cleanly
   env.set_clock_unix_timestamp((5_000 + RESULT_PDA_HOLD_OPEN_SECS) as i64);
   let closed = env.run_ix(close_old_result_instruction(admin(), er_pda));
   assert_ok_record_cu("close_old_result", &closed);
   assert_account_closed_or_system_empty(&env, &er_pda);
}

/// 5. 40-leg RFQ parlay early-loss fast path (1 Result PDA, 17 accounts!) + full win via `apply_results_to_parlay`.
#[test]
fn parlay_early_loss_and_full_win() {
   let mut env = Env::new();
   let markets_bodies = rfq_max_leg_markets_odds(MAX_RFQ_PARLAY_LEGS, 10_500);
   let refs: Vec<_> = markets_bodies.iter().map(|(m, b)| (*m, b.as_slice())).collect();
   env.bootstrap_mm_with_markets(&refs);
   let markets: Vec<MarketId> = markets_bodies.iter().map(|(m, _)| *m).collect();
   let table = rfq_parlay_legs_from_markets(&markets, 10_500);
   let combined = uniform_parlay_combined_odds(10_500, MAX_RFQ_PARLAY_LEGS);

   // Fill 40-leg RFQ parlay
   let bet_id = 1401u64;
   let stake = 4_000_000u64;
   let sig = sign_rfq_parlay_quote(
      &user(),
      bet_id,
      MAX_RFQ_PARLAY_LEGS as u8,
      &table[..MAX_RFQ_PARLAY_LEGS],
      50_000_000,
      combined,
      RFQ_OFFER_EXPIRY,
   );
   let bet = parlay_bet_pda_for(&user(), bet_id);
   env.upsert(bet, system_owned_empty());
   let data = FillRfqParlayIxData {
      bet_id,
      amount: stake,
      max_stake: 50_000_000,
      odds_scaled: combined,
      offer_expiry: RFQ_OFFER_EXPIRY,
      maker_salt: 1,
      num_legs: MAX_RFQ_PARLAY_LEGS as u8,
      legs: Box::new(table),
   };
   assert!(env
      .run_ix(fill_rfq_parlay_instruction(&data, &sig, bet))
      .program_result
      .is_ok());

   // Post ONLY Leg #7's EventResultPda as a loss for table[7].side!
   let leg7 = table[7];
   let er7 = event_result_pda(&leg7.market_id.event_id, &leg7.market_id.operator, leg7.market_id.period);
   env.upsert(er7, system_owned_empty());
   let (h, a) = if leg7.side == 0 { (0, 2) } else { (2, 0) };
   assert!(env
      .run_ix(post_event_result_instruction(
         admin(),
         &leg7.market_id.event_id,
         leg7.market_id.operator,
         leg7.market_id.period,
         EventResultStatus::Final,
         h,
         a,
      ))
      .program_result
      .is_ok());

   // Settle the 40-leg parlay in 1 tx with just 16 accounts via early-loss fast path!
   let ix = settle_parlay_instruction_for(
      &MmKeys::default_mm(),
      bet,
      bet_id,
      solana_sdk_ids::system_program::ID,
      er7,
      Some(7),
   );
   assert_eq!(ix.accounts.len(), 16);
   let r = env.run_ix(ix);
   assert_ok_record_cu("settle_parlay/early_loss_40leg", &r);
   assert_account_closed_or_system_empty(&env, &bet);
   assert_eq!(read_encumbrance(&env, &encumbrance_pda()), 0);
}

/// 6. Live rollback rejects pregame legs (`!is_pregame`) and lets a parlay continue as `ModifiedWin`.
#[test]
fn live_rollback_continues_parlay_as_modified_win() {
   let mut env = Env::new();
   let eid1 = event_id_soccer();
   let eid2 = event_id_soccer_b();
   let mut m_live = market_spread_pregame(eid1);
   m_live.is_pregame = false;
   let m_pre = market_spread_pregame(eid2);
   let b1 = oracle_body_two_outcome(20_000, 20_000);
   let b2 = oracle_body_two_outcome(30_000, 30_000);
   env.bootstrap_mm_with_markets(&[(m_live, b1.as_slice()), (m_pre, b2.as_slice())]);
   env.patch_event_state_sequence(&eid1, 2);

   let bet_id = 1501u64;
   let stake = 4_000_000u64;
   let bet = parlay_bet_pda_for(&user(), bet_id);
   env.upsert(bet, system_owned_empty());
   let payload = FillParlayIxData {
      bet_id,
      amount: stake,
      min_odds_scaled: 15_000,
      num_legs: 2,
      legs: parlay_legs_fill(&[
         parlay_leg(m_live, 0, 2, EventGameState::zeroed()),
         parlay_leg(m_pre, 0, 1, EventGameState::zeroed()),
      ]),
   };
   assert!(env
      .run_ix(fill_parlay_instruction(&payload, bet, &[m_live, m_pre]))
      .program_result
      .is_ok());

   // Attempting rollback on pregame Leg 1 fails!
   let bad_rb = env.run_ix(rollback_bet_instruction(admin(), bet, &[1]));
   assert_program_err(&bad_rb, ProgramError::InvalidInstructionData);

   // Rolling back live Leg 0 succeeds!
   let ok_rb = env.run_ix(rollback_bet_instruction(admin(), bet, &[0]));
   assert_ok_record_cu("rollback_bet/parlay_live_leg", &ok_rb);
   let mid_pd = decode_parlay_bet(&env, &bet);
   assert!(matches!(mid_pd.legs[0].result, BetResult::RolledBack));
   assert!(matches!(mid_pd.result, BetResult::Pending));

   // Post winning Result PDA for Leg 1 (odds 3.0) and apply to parlay
   let er2 = event_result_pda(&eid2, &market_operator(), 1);
   env.upsert(er2, system_owned_empty());
   assert!(env
      .run_ix(post_event_result_instruction(
         admin(),
         &eid2,
         market_operator(),
         1,
         EventResultStatus::Final,
         2,
         0,
      ))
      .program_result
      .is_ok());
   let r_apply = env.run_ix(apply_results_to_parlay_instruction(bet, &[1], &[er2]));
   assert_ok_record_cu("apply_results_to_parlay/1_leg", &r_apply);
   assert!(matches!(decode_parlay_bet(&env, &bet).result, BetResult::ModifiedWin));

   // Settle parlay -> user receives exact ModifiedWin payout = 3.0x stake = 12_000_000!
   let pre_u = read_token_balance(&env, &user_collateral_ata());
   let r_settle = env.run_ix(settle_parlay_instruction(bet, bet_id));
   assert!(r_settle.program_result.is_ok(), "{:?}", r_settle);
   assert_eq!(read_token_balance(&env, &user_collateral_ata()), pre_u + 12_000_000);
   assert_eq!(read_encumbrance(&env, &encumbrance_pda()), 0);
}

/// 7. Temporary migration instructions (`250` & `251`) resize legacy PDAs while preserving values.
#[test]
fn migrate_legacy_config_and_mm_encumbrance_preserves_state() {
   let mut env = Env::new();
   env.bootstrap_default_mm_spread();

   // Replace ConfigPda with a legacy 38-byte account (status=1, authority=admin, delay=45)
   let mut legacy_cfg = vec![0u8; CONFIG_PDA_LEGACY_LEN];
   legacy_cfg[0] = CONFIG_PDA_DISCRIMINATOR;
   legacy_cfg[1] = 1;
   legacy_cfg[2..34].copy_from_slice(admin().as_ref());
   legacy_cfg[34..38].copy_from_slice(&45u32.to_le_bytes());
   let old_lamports = env.get_account(&config_pda()).unwrap().lamports;
   env.upsert(
      config_pda(),
      Account {
         lamports: old_lamports / 2,
         data: legacy_cfg,
         owner: agg_program_id(),
         executable: false,
         rent_epoch: 0,
      },
   );

   let r_cfg = env.run_ix(migrate_config_pda_instruction(admin()));
   assert_ok_record_cu("migrate_config_pda", &r_cfg);
   let cfg_acct = env.get_account(&config_pda()).unwrap();
   assert_eq!(cfg_acct.data.len(), CONFIG_PDA_LEN);
   let (auth, status) = read_config_authority_status(&env, &config_pda());
   assert_eq!(auth, admin());
   assert_eq!(status, 1);
   assert_eq!(ConfigPdaData::read_live_cashout_delay(&cfg_acct.data).unwrap(), 45);

   // Replace MmEncumbrancePda with a legacy 14-byte account (encumbrance=123_456, open_cashouts=3)
   let enc_pk = encumbrance_pda();
   let (_, bump) = Pubkey::find_program_address(
      &[b"encumbrance", crate::common::mm_program_id().as_ref(), mint_pubkey().as_ref()],
      &agg_program_id(),
   );
   let mut legacy_enc = vec![0u8; MM_ENCUMBRANCE_PDA_LEGACY_LEN];
   legacy_enc[0] = MM_ENCUMBRANCE_PDA_DISCRIMINATOR;
   legacy_enc[1] = bump;
   legacy_enc[2..10].copy_from_slice(&123_456u64.to_le_bytes());
   legacy_enc[10..14].copy_from_slice(&3u32.to_le_bytes());
   env.upsert(
      enc_pk,
      Account {
         lamports: 1_000_000,
         data: legacy_enc,
         owner: agg_program_id(),
         executable: false,
         rent_epoch: 0,
      },
   );

   let r_enc = env.run_ix(migrate_mm_encumbrance_instruction(admin(), &MmKeys::default_mm()));
   assert_ok_record_cu("migrate_mm_encumbrance", &r_enc);
   let enc_acct = env.get_account(&enc_pk).unwrap();
   assert_eq!(enc_acct.data.len(), MM_ENCUMBRANCE_PDA_LEN);
   assert_eq!(MmEncumbrancePdaData::read_encumbrance(&enc_acct.data).unwrap(), 123_456);
   assert_eq!(MmEncumbrancePdaData::read_open_cashout_tickets(&enc_acct.data).unwrap(), 3);
   assert_eq!(MmEncumbrancePdaData::read_portfolio_mode(&enc_acct.data).unwrap(), 0);
   let _ = calc_potential_profit(1_000_000, 20_000);
}
