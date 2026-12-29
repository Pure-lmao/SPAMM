//! `settle_freebet_parlay` coverage.

use spamm_aggregator::instructions::FillParlayIxData;
use spamm_aggregator::state::account_bet::BetResult;
use spamm_aggregator::state::{EventGameState, MarketId};

use crate::common::{
   assert_ok_record_cu, bootstrap_issued_freebet, decode_freebet, decode_issuer, encumbrance_pda,
   event_id_soccer, event_id_soccer_b, freebet_fill_parlay_instruction, grade_parlay_via_results,
   liability_token_ata, market_soccer_ft_pregame, market_spread_pregame, mm_collateral_ata,
   oracle_body_three_outcome, oracle_body_two_outcome, parlay_bet_pda_for, parlay_leg,
   parlay_legs_fill, read_encumbrance, read_token_balance, settle_freebet_parlay_instruction,
   system_owned_empty, user, Env, FREEBET_ID_BASIC,
};

const STAKE: u64 = 5_000_000;

fn two_leg_setup() -> (Env, MarketId, MarketId) {
   let mut env = Env::new();
   let m1 = market_spread_pregame(event_id_soccer());
   let m2 = market_soccer_ft_pregame(event_id_soccer_b());
   let b1 = oracle_body_two_outcome(20_000, 20_000);
   let b2 = oracle_body_three_outcome(20_000, 20_000, 20_000);
   let _ = env.bootstrap_mm_with_markets(&[(m1, b1.as_slice()), (m2, b2.as_slice())]);
   (env, m1, m2)
}

#[test]
fn settle_freebet_parlay_won_consumes() {
   let (mut env, m1, m2) = two_leg_setup();
   bootstrap_issued_freebet(&mut env, FREEBET_ID_BASIC, STAKE, 10_000, 200_000, 2, &[], &[]);
   let bet_id = 911u64;
   let bet = parlay_bet_pda_for(&user(), bet_id);
   env.upsert(bet, system_owned_empty());
   let l0 = parlay_leg(m1, 0, 1, EventGameState::zeroed());
   let l1 = parlay_leg(m2, 1, 1, EventGameState::zeroed());
   let payload = FillParlayIxData {
      is_negated: false,
      bet_id,
      amount: STAKE,
      min_odds_scaled: 15_000,
      num_legs: 2,
      legs: parlay_legs_fill(&[l0, l1]),
   };
   assert!(env
      .run_ix(freebet_fill_parlay_instruction(
         FREEBET_ID_BASIC,
         &payload,
         bet,
         &[m1, m2],
      ))
      .program_result
      .is_ok());
   grade_parlay_via_results(
      &mut env,
      bet,
      &[(m1, 0, BetResult::Won), (m2, 1, BetResult::Won)],
   );
   let r = env.run_ix(settle_freebet_parlay_instruction(bet, bet_id, FREEBET_ID_BASIC));
   assert_ok_record_cu("settle_freebet_parlay/won", &r);
   assert_eq!(decode_issuer(&env).open_count, 0);
   assert_eq!(read_encumbrance(&env, &encumbrance_pda()), 0);
   assert!(read_token_balance(&env, &liability_token_ata()) >= read_encumbrance(&env, &encumbrance_pda()) as u64);
}

fn fill_grade_freebet_parlay(
   env: &mut Env,
   m1: MarketId,
   m2: MarketId,
   bet_id: u64,
   grades: &[BetResult; 2],
) {
   bootstrap_issued_freebet(env, FREEBET_ID_BASIC, STAKE, 10_000, 200_000, 2, &[], &[]);
   let bet = parlay_bet_pda_for(&user(), bet_id);
   env.upsert(bet, system_owned_empty());
   let l0 = parlay_leg(m1, 0, 1, EventGameState::zeroed());
   let l1 = parlay_leg(m2, 1, 1, EventGameState::zeroed());
   let payload = FillParlayIxData {
      is_negated: false,
      bet_id,
      amount: STAKE,
      min_odds_scaled: 15_000,
      num_legs: 2,
      legs: parlay_legs_fill(&[l0, l1]),
   };
   assert!(env
      .run_ix(freebet_fill_parlay_instruction(
         FREEBET_ID_BASIC,
         &payload,
         bet,
         &[m1, m2],
      ))
      .program_result
      .is_ok());
   grade_parlay_via_results(env, bet, &[(m1, 0, grades[0]), (m2, 1, grades[1])]);
}

#[test]
fn settle_freebet_parlay_lost_consumes() {
   let (mut env, m1, m2) = two_leg_setup();
   fill_grade_freebet_parlay(
      &mut env,
      m1,
      m2,
      889,
      &[BetResult::Lost, BetResult::Lost],
   );
   let bet = parlay_bet_pda_for(&user(), 889);
   let pre_mm = read_token_balance(&env, &mm_collateral_ata());
   let pre_l = read_token_balance(&env, &liability_token_ata());
   let r = env.run_ix(settle_freebet_parlay_instruction(bet, 889, FREEBET_ID_BASIC));
   assert_ok_record_cu("settle_freebet_parlay/lost", &r);
   assert_eq!(decode_issuer(&env).open_count, 0);
   assert_eq!(read_token_balance(&env, &mm_collateral_ata()), pre_mm);
   assert!(read_token_balance(&env, &liability_token_ata()) >= pre_l);
}

#[test]
fn settle_freebet_parlay_cancelled_reinstates() {
   let (mut env, m1, m2) = two_leg_setup();
   fill_grade_freebet_parlay(
      &mut env,
      m1,
      m2,
      890,
      &[BetResult::Cancelled, BetResult::Cancelled],
   );
   let bet = parlay_bet_pda_for(&user(), 890);
   let r = env.run_ix(settle_freebet_parlay_instruction(bet, 890, FREEBET_ID_BASIC));
   assert_ok_record_cu("settle_freebet_parlay/cancelled_reinstates", &r);
   assert_eq!(decode_issuer(&env).open_count, 1);
   assert!(matches!(
      decode_freebet(&env, FREEBET_ID_BASIC).state,
      spamm_aggregator::state::PromoState::Available
   ));
}

#[test]
fn settle_freebet_negated_parlay_won_and_lost() {
   // Negated parlay wins when at least one leg loses.
   let (mut env, m1, m2) = two_leg_setup();
   bootstrap_issued_freebet(&mut env, FREEBET_ID_BASIC, STAKE, 10_000, 200_000, 2, &[], &[]);
   let bet_id = 912u64;
   let bet = parlay_bet_pda_for(&user(), bet_id);
   env.upsert(bet, system_owned_empty());
   let l0 = parlay_leg(m1, 0, 1, EventGameState::zeroed());
   let l1 = parlay_leg(m2, 1, 1, EventGameState::zeroed());
   let payload = FillParlayIxData {
      is_negated: true,
      bet_id,
      amount: STAKE,
      min_odds_scaled: 10_100,
      num_legs: 2,
      legs: parlay_legs_fill(&[l0, l1]),
   };
   let r_fill = env.run_ix(freebet_fill_parlay_instruction(
      FREEBET_ID_BASIC,
      &payload,
      bet,
      &[m1, m2],
   ));
   assert!(r_fill.program_result.is_ok(), "freebet negated parlay fill failed: {:?}", r_fill);
   grade_parlay_via_results(
      &mut env,
      bet,
      &[(m1, 0, BetResult::Lost), (m2, 1, BetResult::Won)],
   );
   let r = env.run_ix(settle_freebet_parlay_instruction(bet, bet_id, FREEBET_ID_BASIC));
   assert_ok_record_cu("settle_freebet_parlay/negated_won", &r);
   assert_eq!(decode_issuer(&env).open_count, 0);

   // Negated parlay loses when all legs win.
   let (mut env2, m1b, m2b) = two_leg_setup();
   bootstrap_issued_freebet(&mut env2, FREEBET_ID_BASIC, STAKE, 10_000, 200_000, 2, &[], &[]);
   let bet_id2 = 913u64;
   let bet2 = parlay_bet_pda_for(&user(), bet_id2);
   env2.upsert(bet2, system_owned_empty());
   let payload2 = FillParlayIxData {
      is_negated: true,
      bet_id: bet_id2,
      amount: STAKE,
      min_odds_scaled: 10_100,
      num_legs: 2,
      legs: parlay_legs_fill(&[
         parlay_leg(m1b, 0, 1, EventGameState::zeroed()),
         parlay_leg(m2b, 1, 1, EventGameState::zeroed()),
      ]),
   };
   assert!(env2
      .run_ix(freebet_fill_parlay_instruction(
         FREEBET_ID_BASIC,
         &payload2,
         bet2,
         &[m1b, m2b],
      ))
      .program_result
      .is_ok());
   grade_parlay_via_results(
      &mut env2,
      bet2,
      &[(m1b, 0, BetResult::Won), (m2b, 1, BetResult::Won)],
   );
   let r2 = env2.run_ix(settle_freebet_parlay_instruction(bet2, bet_id2, FREEBET_ID_BASIC));
   assert_ok_record_cu("settle_freebet_parlay/negated_lost", &r2);
   assert_eq!(decode_issuer(&env2).open_count, 0);
}
