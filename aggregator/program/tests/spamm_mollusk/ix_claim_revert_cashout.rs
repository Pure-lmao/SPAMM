//! `claim_cashout_escrow` + `revert_cashout` Mollusk coverage.
//! Also: cashout → grade_bets → settle_bet pays the filling MM.

use solana_instruction::AccountMeta;
use solana_sdk_ids::system_program;

use spamm_aggregator::errors::SpammError;
use spamm_aggregator::instructions::{
   FillBetIxData, FillCashoutIxData, SET_LIVE_CASHOUT_DELAY_IX_DISCRIMINATOR,
};
use spamm_aggregator::state::account_bet::BetResult;
use spamm_aggregator::state::EventGameState;

use crate::common::{
   admin, assert_account_closed_or_system_empty, assert_ok_record_cu, assert_spamm_err,
   bet_pda_for, bet_token_ata, cashout_escrow_pda_for, cashout_pda_for,
   claim_cashout_escrow_instruction, config_pda, decode_bet, event_id_soccer,
   fill_bet_instruction, fill_bet_netting_placeholder, fill_cashout_instruction,
   liability_token_ata, market_spread_pregame, mm_collateral_ata, mm_program_id,
   oracle_body_two_outcome, post_result_for_market, read_token_balance, revert_cashout_instruction,
   rollback_bet_instruction, settle_cashout_instruction_with_result, system_owned_empty,
   upsert_cashout_accounts, user, Env,
};

const TEST_LIVE_CASHOUT_DELAY: u32 = 30;

fn fill_live_full_cashout(env: &mut Env, bet_id: u64, cashout_id: u64, stake: u64) {
   let mut mid = market_spread_pregame(event_id_soccer());
   mid.is_pregame = false;
   let body = oracle_body_two_outcome(20_000, 20_000);
   let _ = env.bootstrap_mm_with_markets(&[(mid, body.as_slice())]);
   let set_delay_ix = env.agg_ix(
      SET_LIVE_CASHOUT_DELAY_IX_DISCRIMINATOR,
      TEST_LIVE_CASHOUT_DELAY.to_le_bytes().to_vec(),
      vec![
         AccountMeta::new_readonly(admin(), true),
         AccountMeta::new(config_pda(), false),
         AccountMeta::new_readonly(system_program::ID, false),
      ],
   );
   assert!(env.run_ix(set_delay_ix).program_result.is_ok());
   env.patch_event_state_sequence(&event_id_soccer(), 2);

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
   assert!(env
      .run_ix(fill_bet_instruction(
         &fill,
         bet,
         &mid,
         fill_bet_netting_placeholder(),
      ))
      .program_result
      .is_ok());

   let co = cashout_pda_for(&mm_program_id(), cashout_id);
   let escrow = cashout_escrow_pda_for(&user(), bet_id, false);
   upsert_cashout_accounts(env, co, escrow);
   env.set_clock_unix_timestamp(1_000);
   let data = FillCashoutIxData {
      orig_bet_id: bet_id,
      cashout_id,
      amount: stake,
      min_payout: 1,
      event_state_sequence: 2,
      event_game_state: EventGameState::zeroed(),
   };
   let r = env.run_ix(fill_cashout_instruction(
      &data,
      bet,
      co,
      escrow,
      bet_token_ata(&escrow),
      &mid,
   ));
   assert!(r.program_result.is_ok(), "fill_cashout live {:?}", r);
   let after = decode_bet(env, &bet);
   assert!(matches!(after.result, BetResult::CashedOut));
   assert_eq!(after.amount, 0, "delayed full cashout must zero remaining stake");
}

fn rollback_ticket(env: &mut Env, ticket_pda: solana_pubkey::Pubkey) {
   assert!(
      env.run_ix(rollback_bet_instruction(admin(), ticket_pda, &[]))
         .program_result
         .is_ok(),
      "rollback ticket"
   );
}

#[test]
fn claim_cashout_escrow_after_delay_closes_original() {
   let mut env = Env::new();
   let bet_id = 1801u64;
   let cashout_id = 9401u64;
   fill_live_full_cashout(&mut env, bet_id, cashout_id, 4_000_000);
   let bet = bet_pda_for(&user(), bet_id);
   let co = cashout_pda_for(&mm_program_id(), cashout_id);
   let escrow = cashout_escrow_pda_for(&user(), bet_id, false);
   env.set_clock_unix_timestamp((1_000 + TEST_LIVE_CASHOUT_DELAY + 1) as i64);
   let r = env.run_ix(claim_cashout_escrow_instruction(
      escrow,
      bet_token_ata(&escrow),
      bet,
      co,
   ));
   assert_ok_record_cu("claim_cashout_escrow/after_delay", &r);
   assert_account_closed_or_system_empty(&env, &escrow);
   assert_account_closed_or_system_empty(&env, &bet);
}

#[test]
fn claim_cashout_escrow_delay_not_elapsed() {
   let mut env = Env::new();
   let bet_id = 1802u64;
   let cashout_id = 9402u64;
   fill_live_full_cashout(&mut env, bet_id, cashout_id, 4_000_000);
   let bet = bet_pda_for(&user(), bet_id);
   let co = cashout_pda_for(&mm_program_id(), cashout_id);
   let escrow = cashout_escrow_pda_for(&user(), bet_id, false);
   // Timestamp on escrow was ~1000; leave clock at 1000 → delay not elapsed.
   env.set_clock_unix_timestamp(1_000);
   let r = env.run_ix(claim_cashout_escrow_instruction(
      escrow,
      bet_token_ata(&escrow),
      bet,
      co,
   ));
   assert_spamm_err(&r, SpammError::CashoutDelayNotElapsed);
}

#[test]
fn claim_blocked_when_rolled_back_then_revert_restores() {
   let mut env = Env::new();
   let bet_id = 1803u64;
   let cashout_id = 9403u64;
   let stake = 4_000_000u64;
   fill_live_full_cashout(&mut env, bet_id, cashout_id, stake);
   let bet = bet_pda_for(&user(), bet_id);
   let co = cashout_pda_for(&mm_program_id(), cashout_id);
   let escrow = cashout_escrow_pda_for(&user(), bet_id, false);
   let escrow_ata = bet_token_ata(&escrow);

   rollback_ticket(&mut env, co);
   env.set_clock_unix_timestamp((1_000 + TEST_LIVE_CASHOUT_DELAY + 1) as i64);
   let claim = env.run_ix(claim_cashout_escrow_instruction(escrow, escrow_ata, bet, co));
   assert_spamm_err(&claim, SpammError::CashoutMustRevert);

   let escrowed = read_token_balance(&env, &escrow_ata);
   let pre_liab = read_token_balance(&env, &liability_token_ata());
   let pre_mm = read_token_balance(&env, &mm_collateral_ata());
   let r = env.run_ix(revert_cashout_instruction(bet, co, escrow, escrow_ata));
   assert_ok_record_cu("revert_cashout/rolled_back", &r);
   let rem = decode_bet(&env, &bet);
   assert!(matches!(rem.result, BetResult::RolledBack));
   assert_eq!(rem.amount, stake);
   assert_account_closed_or_system_empty(&env, &co);
   assert_account_closed_or_system_empty(&env, &escrow);
   assert_eq!(
      read_token_balance(&env, &liability_token_ata()),
      pre_liab + escrowed
   );
   assert_eq!(read_token_balance(&env, &mm_collateral_ata()), pre_mm);
}

#[test]
fn rollback_rejected_on_cashed_out_orig_must_rollback_cashout_first() {
   let mut env = Env::new();
   let bet_id = 1805u64;
   let cashout_id = 9405u64;
   let stake = 4_000_000u64;
   fill_live_full_cashout(&mut env, bet_id, cashout_id, stake);
   let bet = bet_pda_for(&user(), bet_id);
   let co = cashout_pda_for(&mm_program_id(), cashout_id);
   let escrow = cashout_escrow_pda_for(&user(), bet_id, false);
   let escrow_ata = bet_token_ata(&escrow);

   let bad = env.run_ix(rollback_bet_instruction(admin(), bet, &[]));
   assert_spamm_err(&bad, SpammError::InvalidCashout);

   rollback_ticket(&mut env, co);
   let r = env.run_ix(revert_cashout_instruction(bet, co, escrow, escrow_ata));
   assert_ok_record_cu("revert_cashout/orig_rolled_back", &r);
   let rem = decode_bet(&env, &bet);
   assert!(matches!(rem.result, BetResult::RolledBack));
   assert_eq!(rem.amount, stake);

   rollback_ticket(&mut env, bet);
   let after = decode_bet(&env, &bet);
   assert!(matches!(after.result, BetResult::RolledBack));
   assert_eq!(after.amount, stake);
}

#[test]
fn cashout_grade_settle_pays_filling_mm() {
   let mut env = Env::new();
   env.bootstrap_default_mm_spread();
   let bet_id = 1804u64;
   let stake = 6_000_000u64;
   let mid = market_spread_pregame(event_id_soccer());
   let bet = bet_pda_for(&user(), bet_id);
   env.upsert(bet, system_owned_empty());
   let fill = FillBetIxData {
      bet_id,
      market_id: mid,
      side: 0,
      amount: stake,
      min_odds_scaled: 15_000,
      event_state_sequence: 1,
      event_game_state: EventGameState::zeroed(),
   };
   assert!(env
      .run_ix(fill_bet_instruction(
         &fill,
         bet,
         &mid,
         fill_bet_netting_placeholder(),
      ))
      .program_result
      .is_ok());

   let cashout_id = 9404u64;
   let co = cashout_pda_for(&mm_program_id(), cashout_id);
   upsert_cashout_accounts(&mut env, co, crate::common::cashout_escrow_placeholder());
   let data = FillCashoutIxData {
      orig_bet_id: bet_id,
      cashout_id,
      amount: stake,
      min_payout: 1,
      event_state_sequence: 1,
      event_game_state: EventGameState::zeroed(),
   };
   assert!(env
      .run_ix(fill_cashout_instruction(
         &data,
         bet,
         co,
         crate::common::cashout_escrow_placeholder(),
         crate::common::cashout_escrow_placeholder(),
         &mid,
      ))
      .program_result
      .is_ok());

   let rpda = post_result_for_market(&mut env, &mid, 0, BetResult::Won);
   let pre_liab = read_token_balance(&env, &liability_token_ata());
   let pre_enc = crate::common::read_encumbrance(&env, &crate::common::encumbrance_pda());
   let r = env.run_ix(settle_cashout_instruction_with_result(co, bet_id, rpda));
   assert_ok_record_cu("settle_bet/cashout_won", &r);
   assert_account_closed_or_system_empty(&env, &co);
   // The filling MM is also the payout destination here, and the pooled stake already sits in its
   // liability ATA, so settle moves no tokens; it only releases the cashout ticket's reservation.
   assert_eq!(read_token_balance(&env, &liability_token_ata()), pre_liab);
   assert!(crate::common::read_encumbrance(&env, &crate::common::encumbrance_pda()) < pre_enc);
}

#[test]
fn claim_cashout_escrow_respects_updated_config_delay() {
   let mut env = Env::new();
   let bet_id = 1805u64;
   let cashout_id = 9405u64;
   fill_live_full_cashout(&mut env, bet_id, cashout_id, 4_000_000);
   let bet = bet_pda_for(&user(), bet_id);
   let co = cashout_pda_for(&mm_program_id(), cashout_id);
   let escrow = cashout_escrow_pda_for(&user(), bet_id, false);

   // Lower delay from 30s to 10s
   let set_delay_ix = env.agg_ix(
      SET_LIVE_CASHOUT_DELAY_IX_DISCRIMINATOR,
      10u32.to_le_bytes().to_vec(),
      vec![
         AccountMeta::new_readonly(admin(), true),
         AccountMeta::new(config_pda(), false),
         AccountMeta::new_readonly(system_program::ID, false),
      ],
   );
   assert!(env.run_ix(set_delay_ix).program_result.is_ok());

   // At t = 1009 (9s elapsed): still blocked
   env.set_clock_unix_timestamp(1_009);
   let early = env.run_ix(claim_cashout_escrow_instruction(
      escrow,
      bet_token_ata(&escrow),
      bet,
      co,
   ));
   assert_spamm_err(&early, SpammError::CashoutDelayNotElapsed);

   // At t = 1010 (10s elapsed): succeeds
   env.set_clock_unix_timestamp(1_010);
   let ok = env.run_ix(claim_cashout_escrow_instruction(
      escrow,
      bet_token_ata(&escrow),
      bet,
      co,
   ));
   assert!(ok.program_result.is_ok(), "{:?}", ok);
   assert_account_closed_or_system_empty(&env, &escrow);
}
