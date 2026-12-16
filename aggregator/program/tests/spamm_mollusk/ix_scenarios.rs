//! End-to-end sequences (CU ledger keys use the instruction being measured: `settle_bet/…`, `fill_bet/…`).

use solana_instruction::AccountMeta;
use solana_program_error::ProgramError;
use mollusk_svm_programs_token::token;

use spamm_aggregator::helpers::calc_potential_profit;
use spamm_aggregator::instructions::{FillBetIxData, FillParlayIxData};
use spamm_aggregator::state::{EventGameState, MarketId};
use spamm_aggregator::state::account_bet::BetResult;

use crate::common::{
   assert_account_closed_or_system_empty, assert_bet_after_fill, assert_ok_record_cu,
   assert_parlay_after_fill, assert_program_err, bet_pda_for, config_pda,
   decode_bet, decode_parlay_bet, encumbrance_pda, event_id_basketball, event_id_soccer,
   event_id_soccer_b, fill_bet_instruction, fill_bet_netting_placeholder, fill_parlay_instruction,
   grade_parlay_via_results, liability_token_ata, market_ml_pregame, market_soccer_ft_pregame,
   market_spread_pregame, mint_pubkey, mm_admin, mm_collateral_ata, mm_config_pda, mm_program_id,
   netting_pda_for_event, netting_pda_for_event_period, oracle_body_three_outcome,
   oracle_body_two_outcome, parlay_bet_pda_for, parlay_leg, parlay_legs_fill,
   post_result_for_market, read_encumbrance, read_netting_cancel_payout, read_netting_effective_peak,
   read_netting_kind_and_peak, read_token_balance,
   settle_bet_instruction_with_result, settle_bet_instruction_with_result_and_netting,
   settle_parlay_instruction, system_owned_empty, uniform_parlay_combined_odds, user,
   user_collateral_ata, Env, LIABILITY_9_USDC, ODDS_1_9_SCALED, STAKE_10_USDC,
};

#[test]
fn scenario_single_leg_fill_grade_settle_won() {
   let mut env = Env::new();
   env.bootstrap_default_mm_spread();
   let mid = market_spread_pregame(event_id_soccer());
   let bet_id = 900u64;
   let bet = bet_pda_for(&user(), bet_id);
   env.upsert(bet, system_owned_empty());
   let data = FillBetIxData {
      bet_id,
      market_id: mid,
      side: 0,
      amount: 6_000_000,
      min_odds_scaled: 15_000,
      event_state_sequence: 1,
      event_game_state: EventGameState::zeroed(),
   };
   let fill = env.run_ix(fill_bet_instruction(
      &data,
      bet,
      &mid,
      fill_bet_netting_placeholder(),
   ));
   assert!(fill.program_result.is_ok());
   assert_bet_after_fill(&env, &bet, 6_000_000, 0);
   let rpda = post_result_for_market(&mut env, &mid, 0, BetResult::Won);

   let pre_u = read_token_balance(&env, &user_collateral_ata());
   let pre_e = read_encumbrance(&env, &encumbrance_pda());
   let bd = decode_bet(&env, &bet);
   let st = env.run_ix(settle_bet_instruction_with_result(bet, bet_id, rpda));
   assert_ok_record_cu("settle_bet/e2e_single_leg_won", &st);
   assert_account_closed_or_system_empty(&env, &bet);
   let profit = calc_potential_profit(bd.fillers[0].amount, bd.fillers[0].odds_scaled).unwrap();
   assert_eq!(
      read_token_balance(&env, &user_collateral_ata()),
      pre_u.saturating_add(bd.amount).saturating_add(profit)
   );
   assert_eq!(
      read_encumbrance(&env, &encumbrance_pda()),
      pre_e - (bd.fillers[0].amount + profit) as i64,
      "settle unwinds the full reserved payout (stake + profit)"
   );
}

#[test]
fn scenario_netting_create_add_fill_m4() {
   let mut env = Env::new();
   let eid = event_id_soccer();
   let mid = spamm_aggregator::state::MarketId {
      event_id: eid,
      player: 0,
      mkt: 4,
      period: 1,
      is_pregame: true,
      operator: crate::common::fixtures::market_operator(),
      mint: crate::common::fixtures::mint_pubkey(),
   };
   let body = crate::common::oracle_body_two_outcome(20_000, 20_000);
   let _ = env.bootstrap_mm_with_markets(&[(mid, body.as_slice())]);
   env.create_netting_for_soccer_event();

   let bet = bet_pda_for(&user(), 901);
   env.upsert(bet, system_owned_empty());
   let enc_pre = read_encumbrance(&env, &encumbrance_pda());
   let data = FillBetIxData {
      bet_id: 901,
      market_id: mid,
      side: 0,
      amount: 2_000_000,
      min_odds_scaled: 15_000,
      event_state_sequence: 1,
      event_game_state: EventGameState::zeroed(),
   };
   let r = env.run_ix(fill_bet_instruction(
      &data,
      bet,
      &mid,
      netting_pda_for_event(&eid),
   ));
   assert_ok_record_cu("fill_bet/e2e_netting_m4", &r);
   assert_bet_after_fill(&env, &bet, 2_000_000, 0);
   let np = netting_pda_for_event(&eid);
   let p = 2_000_000 + calc_potential_profit(2_000_000, 20_000).unwrap();
   assert_eq!(read_netting_kind_and_peak(&env, &np).1, p);
   assert_eq!(read_netting_cancel_payout(&env, &np), 2_000_000);
   let b = decode_bet(&env, &bet);
   assert!(b.fillers[0].is_potentially_netted);
   assert_eq!(read_encumbrance(&env, &encumbrance_pda()), enc_pre + p as i64);
}

/// Two-outcome ML (`period` 0, `mkt` 0) at 1.9 / 1.9: each side pays $19; once both $10 stakes are in,
/// the event-cancel refund ($20) is the effective peak. Pooled stakes cover the hedge, so the MM is
/// only pulled for the first fill's $9 profit.
#[test]
fn scenario_ml_p0_m0_opposing_stakes_net_liability_deposit() {
   let mut env = Env::new();
   let eid = event_id_basketball();
   let mid = market_ml_pregame(eid);
   let body = oracle_body_two_outcome(ODDS_1_9_SCALED, ODDS_1_9_SCALED);
   let _ = env.bootstrap_mm_with_markets(&[(mid, body.as_slice())]);
   env.create_netting_for_event(&eid);
   let np = netting_pda_for_event_period(&eid, 0);

   let liab0 = read_token_balance(&env, &liability_token_ata());
   assert_eq!(liab0, 0, "liability ATA starts empty after register_mm");

   let bet0 = bet_pda_for(&user(), 920);
   env.upsert(bet0, system_owned_empty());
   let fill0 = FillBetIxData {
      bet_id: 920,
      market_id: mid,
      side: 0,
      amount: STAKE_10_USDC,
      min_odds_scaled: ODDS_1_9_SCALED,
      event_state_sequence: 1,
      event_game_state: EventGameState::zeroed(),
   };
   let r0 = env.run_ix(fill_bet_instruction(&fill0, bet0, &mid, np));
   assert_ok_record_cu("fill_bet/e2e_ml_p0_m0_net_side0", &r0);
   assert_bet_after_fill(&env, &bet0, STAKE_10_USDC, 0);
   let b0 = decode_bet(&env, &bet0);
   assert!(b0.fillers[0].is_potentially_netted);
   let payout_19 = STAKE_10_USDC + LIABILITY_9_USDC;
   assert_eq!(
      read_token_balance(&env, &liability_token_ata()),
      payout_19,
      "stake pooled + $9 MM top-up"
   );
   assert_eq!(read_encumbrance(&env, &encumbrance_pda()), payout_19 as i64);

   let bet1 = bet_pda_for(&user(), 921);
   env.upsert(bet1, system_owned_empty());
   let fill1 = FillBetIxData {
      bet_id: 921,
      market_id: mid,
      side: 1,
      amount: STAKE_10_USDC,
      min_odds_scaled: ODDS_1_9_SCALED,
      event_state_sequence: 1,
      event_game_state: EventGameState::zeroed(),
   };
   let r1 = env.run_ix(fill_bet_instruction(&fill1, bet1, &mid, np));
   assert_ok_record_cu("fill_bet/e2e_ml_p0_m0_net_side1", &r1);
   assert_bet_after_fill(&env, &bet1, STAKE_10_USDC, 1);
   let b1 = decode_bet(&env, &bet1);
   assert!(b1.fillers[0].is_potentially_netted);
   assert_eq!(
      read_token_balance(&env, &liability_token_ata()),
      payout_19 + STAKE_10_USDC,
      "hedge Δpeak ($1) is covered by the pooled stake; no MM tokens pulled"
   );
   assert_eq!(
      read_encumbrance(&env, &encumbrance_pda()),
      (2 * STAKE_10_USDC) as i64,
      "reserved follows max(grid peak $19, cancel refund $20), not the sum of payouts"
   );
   assert_eq!(read_netting_effective_peak(&env, &np), 2 * STAKE_10_USDC);
   let free = read_token_balance(&env, &liability_token_ata())
      - read_encumbrance(&env, &encumbrance_pda()) as u64;

   let wd = env.agg_ix(
      150,
      (free + 1).to_le_bytes().to_vec(),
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
   );
   assert_program_err(&env.run_ix(wd), ProgramError::InvalidInstructionData);

   let rpda = post_result_for_market(&mut env, &mid, 1, BetResult::Lost);
   let st = env.run_ix(settle_bet_instruction_with_result_and_netting(bet1, 921, rpda, np));
   assert!(st.program_result.is_ok(), "{:?}", st);
   assert_eq!(
      read_encumbrance(&env, &encumbrance_pda()),
      payout_19 as i64,
      "loser-first settle keeps the open winner's full payout reserved (only the cancel bucket drops)"
   );
   assert_eq!(
      read_token_balance(&env, &liability_token_ata()),
      payout_19 + STAKE_10_USDC,
      "lost stake already sits in the liability ATA"
   );

   let profit = calc_potential_profit(STAKE_10_USDC, ODDS_1_9_SCALED).unwrap();
   assert_eq!(read_netting_kind_and_peak(&env, &np).1, STAKE_10_USDC + profit);
   assert_eq!(read_netting_cancel_payout(&env, &np), STAKE_10_USDC);
}

/// Soccer `mkt` 0 is not a netting market — even with a netting PDA, each fill reserves its full
/// $19 payout ($10 pooled stake + $9 MM top-up).
#[test]
fn scenario_soccer_mkt0_no_netting_double_liability_deposit() {
   let mut env = Env::new();
   let eid = event_id_soccer();
   let mid = MarketId {
      event_id: eid,
      player: 0,
      mkt: 0,
      period: 0,
      is_pregame: true,
      operator: crate::common::fixtures::market_operator(),
      mint: crate::common::fixtures::mint_pubkey(),
   };
   let body = oracle_body_two_outcome(ODDS_1_9_SCALED, ODDS_1_9_SCALED);
   let _ = env.bootstrap_mm_with_markets(&[(mid, body.as_slice())]);
   let np = env.create_netting_for_event_kind(
      &crate::common::MmKeys::default_mm(),
      &eid,
      0,
      spamm_aggregator::state::NettingKind::FixedScorelineGrid,
   );

   for (bet_id, side) in [(930u64, 0u8), (931, 1u8)] {
      let bet = bet_pda_for(&user(), bet_id);
      env.upsert(bet, system_owned_empty());
      let data = FillBetIxData {
         bet_id,
         market_id: mid,
         side,
         amount: STAKE_10_USDC,
         min_odds_scaled: ODDS_1_9_SCALED,
         event_state_sequence: 1,
         event_game_state: EventGameState::zeroed(),
      };
      assert!(env.run_ix(fill_bet_instruction(&data, bet, &mid, np)).program_result.is_ok());
      let b = decode_bet(&env, &bet);
      assert!(!b.fillers[0].is_potentially_netted);
   }
   assert_eq!(
      read_token_balance(&env, &liability_token_ata()),
      (STAKE_10_USDC + LIABILITY_9_USDC) * 2,
      "soccer mkt 0 does not participate in calculate_netting"
   );
   assert_eq!(
      read_encumbrance(&env, &encumbrance_pda()),
      ((STAKE_10_USDC + LIABILITY_9_USDC) * 2) as i64
   );
}

#[test]
fn scenario_two_independent_hedges_reserve_sum_of_peaks() {
   let mut env = Env::new();
   let eid_a = event_id_soccer();
   let eid_b = event_id_soccer_b();
   let mid_a = market_soccer_ft_pregame(eid_a);
   let mid_b = market_soccer_ft_pregame(eid_b);
   let body = oracle_body_three_outcome(ODDS_1_9_SCALED, ODDS_1_9_SCALED, ODDS_1_9_SCALED);
   let _ = env.bootstrap_mm_with_markets(&[(mid_a, body.as_slice()), (mid_b, body.as_slice())]);
   env.create_netting_for_event(&eid_a);
   env.create_netting_for_event(&eid_b);
   let np_a = netting_pda_for_event(&eid_a);
   let np_b = netting_pda_for_event(&eid_b);

   let mut bet_id = 940u64;
   for (mid, np) in [(mid_a, np_a), (mid_b, np_b)] {
      for side in [0u8, 1u8] {
         let bet = bet_pda_for(&user(), bet_id);
         env.upsert(bet, system_owned_empty());
         let data = FillBetIxData {
            bet_id,
            market_id: mid,
            side,
            amount: STAKE_10_USDC,
            min_odds_scaled: ODDS_1_9_SCALED,
            event_state_sequence: 1,
            event_game_state: EventGameState::zeroed(),
         };
         assert!(
            env.run_ix(fill_bet_instruction(&data, bet, &mid, np))
               .program_result
               .is_ok()
         );
         bet_id += 1;
      }
   }
   // Per event: home/away pay $19 each, draw pays 0, cancel refunds $20 -> peak $20.
   // Only the very first fill needs an MM top-up ($9); every later Δ is covered by pooled stakes.
   assert_eq!(
      read_token_balance(&env, &liability_token_ata()),
      4 * STAKE_10_USDC + LIABILITY_9_USDC
   );
   assert_eq!(
      read_encumbrance(&env, &encumbrance_pda()),
      (2 * 2 * STAKE_10_USDC) as i64,
      "two independent hedges reserve two peaks"
   );
   assert_eq!(read_netting_effective_peak(&env, &np_a), 2 * STAKE_10_USDC);
   assert_eq!(read_netting_effective_peak(&env, &np_b), 2 * STAKE_10_USDC);
}

#[test]
fn scenario_unbalanced_10_then_20_posts_extra_peak() {
   let mut env = Env::new();
   let eid = event_id_basketball();
   let mid = market_ml_pregame(eid);
   let body = oracle_body_two_outcome(ODDS_1_9_SCALED, ODDS_1_9_SCALED);
   let _ = env.bootstrap_mm_with_markets(&[(mid, body.as_slice())]);
   env.create_netting_for_event(&eid);
   let np = netting_pda_for_event_period(&eid, 0);

   let stake_20 = STAKE_10_USDC * 2;
   let payout_19 = STAKE_10_USDC + LIABILITY_9_USDC;
   let payout_38 = payout_19 * 2;

   let bet0 = bet_pda_for(&user(), 950);
   env.upsert(bet0, system_owned_empty());
   let fill0 = FillBetIxData {
      bet_id: 950,
      market_id: mid,
      side: 1,
      amount: STAKE_10_USDC,
      min_odds_scaled: ODDS_1_9_SCALED,
      event_state_sequence: 1,
      event_game_state: EventGameState::zeroed(),
   };
   assert!(env.run_ix(fill_bet_instruction(&fill0, bet0, &mid, np)).program_result.is_ok());
   assert_eq!(read_token_balance(&env, &liability_token_ata()), payout_19);

   let bet1 = bet_pda_for(&user(), 951);
   env.upsert(bet1, system_owned_empty());
   let fill1 = FillBetIxData {
      bet_id: 951,
      market_id: mid,
      side: 0,
      amount: stake_20,
      min_odds_scaled: ODDS_1_9_SCALED,
      event_state_sequence: 1,
      event_game_state: EventGameState::zeroed(),
   };
   assert!(env.run_ix(fill_bet_instruction(&fill1, bet1, &mid, np)).program_result.is_ok());
   assert_eq!(
      read_encumbrance(&env, &encumbrance_pda()),
      payout_38 as i64,
      "unbalanced 10 then 20 at 1.9 raises peak from 19 to 38"
   );
   assert_eq!(
      read_token_balance(&env, &liability_token_ata()),
      payout_19 + stake_20,
      "the $19 Δpeak is covered by the pooled $20 stake; no MM tokens pulled"
   );
}

#[test]
fn scenario_prefunded_liability_does_not_pull() {
   let mut env = Env::new();
   let eid = event_id_basketball();
   let mid = market_ml_pregame(eid);
   let body = oracle_body_two_outcome(ODDS_1_9_SCALED, ODDS_1_9_SCALED);
   let _ = env.bootstrap_mm_with_markets(&[(mid, body.as_slice())]);
   env.create_netting_for_event(&eid);
   let np = netting_pda_for_event_period(&eid, 0);
   let prefunded = 20_000_000u64;
   env.patch_spl_token_balance(liability_token_ata(), prefunded);

   for (bet_id, side) in [(960u64, 0u8), (961, 1u8)] {
      let bet = bet_pda_for(&user(), bet_id);
      env.upsert(bet, system_owned_empty());
      let data = FillBetIxData {
         bet_id,
         market_id: mid,
         side,
         amount: STAKE_10_USDC,
         min_odds_scaled: ODDS_1_9_SCALED,
         event_state_sequence: 1,
         event_game_state: EventGameState::zeroed(),
      };
      assert!(env.run_ix(fill_bet_instruction(&data, bet, &mid, np)).program_result.is_ok());
   }
   assert_eq!(
      read_token_balance(&env, &liability_token_ata()),
      prefunded + 2 * STAKE_10_USDC,
      "prefunded 20 + pooled stakes cover peak 20; nothing pulled from the MM"
   );
   assert_eq!(read_encumbrance(&env, &encumbrance_pda()), (2 * STAKE_10_USDC) as i64);
}

#[test]
fn scenario_parlay_fill_grade_settle_won() {
   let mut env = Env::new();
   let m1 = market_spread_pregame(event_id_soccer());
   let m2 = market_soccer_ft_pregame(event_id_soccer_b());
   let b1 = oracle_body_two_outcome(20_000, 20_000);
   let b2 = oracle_body_three_outcome(20_000, 20_000, 20_000);
   let _ = env.bootstrap_mm_with_markets(&[(m1, b1.as_slice()), (m2, b2.as_slice())]);

   let bet_id = 902u64;
   let bet = parlay_bet_pda_for(&user(), bet_id);
   env.upsert(bet, system_owned_empty());
   let l0 = parlay_leg(m1, 0, 1, EventGameState::zeroed());
   let l1 = parlay_leg(m2, 1, 1, EventGameState::zeroed());
   let payload = FillParlayIxData {
      bet_id,
      amount: 4_000_000,
      min_odds_scaled: 15_000,
      num_legs: 2,
      legs: parlay_legs_fill(&[l0, l1]),
   };
   let enc_before = read_encumbrance(&env, &encumbrance_pda());
   let fill = env.run_ix(fill_parlay_instruction(&payload, bet, &[m1, m2]));
   assert!(fill.program_result.is_ok(), "{:?}", fill);
   assert_parlay_after_fill(
      &env,
      &bet,
      &encumbrance_pda(),
      enc_before,
      4_000_000,
      2,
      uniform_parlay_combined_odds(20_000, 2),
   );

   grade_parlay_via_results(
      &mut env,
      bet,
      &[(m1, 0, BetResult::Won), (m2, 1, BetResult::Won)],
   );

   let pd = decode_parlay_bet(&env, &bet);
   let pre_u = read_token_balance(&env, &user_collateral_ata());
   let pre_e = read_encumbrance(&env, &encumbrance_pda());
   let st = env.run_ix(settle_parlay_instruction(bet, bet_id));
   assert_ok_record_cu("settle_parlay/e2e_won", &st);
   assert_account_closed_or_system_empty(&env, &bet);
   assert_eq!(
      read_token_balance(&env, &user_collateral_ata()),
      pre_u.saturating_add(pd.payout)
   );
   assert_eq!(
      read_encumbrance(&env, &encumbrance_pda()),
      pre_e - pd.payout as i64,
      "settle unwinds the full reserved payout (stake + profit)"
   );
}
