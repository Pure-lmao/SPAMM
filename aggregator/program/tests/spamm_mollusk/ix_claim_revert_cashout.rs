//! `claim_cashout_escrow` + `revert_cashout` Mollusk coverage.
//! Also: cashout → grade_bets → settle_bet pays the filling MM.

use mollusk_svm_programs_token::token;
use solana_instruction::AccountMeta;
use solana_program_error::ProgramError;
use solana_sdk_ids::system_program;

use spamm_aggregator::errors::SpammError;
use spamm_aggregator::instructions::{
   CLAIM_CASHOUT_ESCROW_IX_DISCRIMINATOR, FILL_CASHOUT_IX_DATA_LEN, FILL_CASHOUT_IX_DISCRIMINATOR,
   FillBetIxData, FillCashoutIxData, FillRfqCashoutIxData, ROLLBACK_BET_IX_DISCRIMINATOR,
   SET_LIVE_CASHOUT_DELAY_IX_DISCRIMINATOR, SET_LIVE_ROLLBACK_BUCKET_SECS_IX_DISCRIMINATOR,
   SETTLE_BET_IX_DISCRIMINATOR,
};
use spamm_aggregator::state::account_bet::BetResult;
use spamm_aggregator::state::{EventGameState, PORTFOLIO_MODE_STREAMING};

use crate::common::{
   admin, agg_program_id, assert_account_closed_or_system_empty, assert_ok_record_cu,
   assert_program_err, assert_spamm_err, bet_feepayer, bet_pda_for, bet_token_ata, cashout_escrow_pda_for,
   cashout_pda_for, claim_cashout_escrow_instruction_with_event_seqs,
   claim_cashout_escrow_metas_with_event_seqs, clock_sysvar_pubkey, config_pda, decode_bet,
   encumbrance_pda, event_id_soccer, event_id_soccer_b, event_seq_pda,
   fill_bet_instruction, fill_bet_netting_placeholder, fill_cashout_instruction,
   fill_rfq_cashout_instruction, liability_token_ata, market_operator,
   market_spread_pregame, mint_pubkey, mm_collateral_ata, mm_program_id, oracle_body_two_outcome,
   post_event_seq_instruction, post_result_for_market, read_encumbrance, read_open_total_payout,
   read_token_balance, revert_cashout_instruction,
   revert_cashout_instruction_with_event_seq, revert_cashout_instruction_with_fillers,
   rollback_bet_instruction,
   set_vault_portfolio_mode_instruction, settle_bet_instruction_with_result_and_seq,
   sign_rfq_cashout_quote, system_owned_empty, upsert_cashout_accounts, user,
   Env, MmKeys, RFQ_OFFER_EXPIRY,
};

const TEST_LIVE_CASHOUT_DELAY: u32 = 30;

fn fill_live_full_cashout(env: &mut Env, bet_id: u64, cashout_id: u64, stake: u64) {
   let mut mid = market_spread_pregame(event_id_soccer());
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

fn live_soccer_event_seq(env: &mut Env) -> solana_pubkey::Pubkey {
   let mid = market_spread_pregame(event_id_soccer());
   let es = event_seq_pda(&mid.event_id, &mid.operator);
   env.upsert(es, system_owned_empty());
   es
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
   let es = live_soccer_event_seq(&mut env);
   env.set_clock_unix_timestamp((1_000 + TEST_LIVE_CASHOUT_DELAY + 1) as i64);
   let r = env.run_ix(claim_cashout_escrow_instruction_with_event_seqs(
      escrow,
      bet_token_ata(&escrow),
      bet,
      co,
      &[es],
   ));
   assert_ok_record_cu("claim_cashout_escrow/after_delay", &r);
   assert_account_closed_or_system_empty(&env, &escrow);
   assert_account_closed_or_system_empty(&env, &bet);
   assert_account_closed_or_system_empty(&env, &co);
   assert_eq!(
      crate::common::read_encumbrance(&env, &crate::common::encumbrance_pda()),
      0
   );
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
   let es = live_soccer_event_seq(&mut env);
   // Timestamp on escrow was ~1000; leave clock at 1000 → delay not elapsed.
   env.set_clock_unix_timestamp(1_000);
   let r = env.run_ix(claim_cashout_escrow_instruction_with_event_seqs(
      escrow,
      bet_token_ata(&escrow),
      bet,
      co,
      &[es],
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
   let es = live_soccer_event_seq(&mut env);

   rollback_ticket(&mut env, co);
   env.set_clock_unix_timestamp((1_000 + TEST_LIVE_CASHOUT_DELAY + 1) as i64);
   let claim = env.run_ix(claim_cashout_escrow_instruction_with_event_seqs(
      escrow,
      escrow_ata,
      bet,
      co,
      &[es],
   ));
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

   let _ = post_result_for_market(&mut env, &mid, 0, BetResult::Won);
   assert_account_closed_or_system_empty(&env, &bet);
   assert_account_closed_or_system_empty(&env, &co);
   assert_eq!(
      crate::common::read_encumbrance(&env, &crate::common::encumbrance_pda()),
      0
   );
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

   let es = live_soccer_event_seq(&mut env);
   // At t = 1009 (9s elapsed): still blocked
   env.set_clock_unix_timestamp(1_009);
   let early = env.run_ix(claim_cashout_escrow_instruction_with_event_seqs(
      escrow,
      bet_token_ata(&escrow),
      bet,
      co,
      &[es],
   ));
   assert_spamm_err(&early, SpammError::CashoutDelayNotElapsed);

   // At t = 1010 (10s elapsed): succeeds
   env.set_clock_unix_timestamp(1_010);
   let ok = env.run_ix(claim_cashout_escrow_instruction_with_event_seqs(
      escrow,
      bet_token_ata(&escrow),
      bet,
      co,
      &[es],
   ));
   assert!(ok.program_result.is_ok(), "{:?}", ok);
   assert_account_closed_or_system_empty(&env, &escrow);
}

/// Regression (Fix 4 + Fix 7):
/// 1) `claim_cashout_escrow` checks `EventSeqPDA` on both `(orig_seq, orig_ts)` and
///    `(cashout_seq, cashout_ts)`, returning `CashoutMustRevert` when either is invalidated.
/// 2) `revert_cashout` with trailing `[event_seq_pda]` reverts directly without `rollback_bet`.
/// 3) `settle_bet` on a claimed live `CashoutAccount` checks `(orig_seq, orig_ts)` (not cashout's).
#[test]
fn fix4_claim_and_settle_enforce_event_seq_on_orig_and_cashout() {
   let mut env = Env::new();
   let mut mid = market_spread_pregame(event_id_soccer());
   let body = oracle_body_two_outcome(20_000, 20_000);
   let mm1 = MmKeys::default_mm();
   let mm2 = MmKeys::extra(1);
   env.bootstrap_mm_with_markets(&[(mid, body.as_slice())]);
   env.bootstrap_extra_mm(&mm2, &[(mid, body.as_slice())]);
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

   // Fill bet1 at t = 1_000, seq = 2 with mm1.
   env.patch_event_state_sequence(&event_id_soccer(), 2);
   env.patch_event_state_sequence_at(&mm2, &event_id_soccer(), 2);
   env.set_clock_unix_timestamp(1_000);
   let bet1 = bet_pda_for(&user(), 8401);
   env.upsert(bet1, system_owned_empty());
   let fill1 = FillBetIxData {
      bet_id: 8401,
      market_id: mid,
      side: 0,
      amount: 4_000_000,
      min_odds_scaled: 15_000,
      event_state_sequence: 2,
      event_game_state: EventGameState::zeroed(),
   };
   assert!(env
      .run_ix(fill_bet_instruction(
         &fill1,
         bet1,
         &mid,
         fill_bet_netting_placeholder(),
      ))
      .program_result
      .is_ok());

   // Cash out bet1 live at t = 1_010, seq = 3 with mm1.
   env.patch_event_state_sequence(&event_id_soccer(), 3);
   env.set_clock_unix_timestamp(1_010);
   let co1 = cashout_pda_for(&mm1.program_id, 8401);
   let esc1 = cashout_escrow_pda_for(&user(), 8401, false);
   upsert_cashout_accounts(&mut env, co1, esc1);
   let co_data1 = FillCashoutIxData {
      orig_bet_id: 8401,
      cashout_id: 8401,
      amount: 4_000_000,
      min_payout: 1,
      event_state_sequence: 3,
      event_game_state: EventGameState::zeroed(),
   };
   assert!(env
      .run_ix(fill_cashout_instruction(
         &co_data1,
         bet1,
         co1,
         esc1,
         bet_token_ata(&esc1),
         &mid,
      ))
      .program_result
      .is_ok());

   // Post EventSeqPDA keeping seq=2 valid at ts=1_000, but invalidating seq=3 at ts=1_010 (max=1_005).
   let es = event_seq_pda(&mid.event_id, &mid.operator);
   env.upsert(es, system_owned_empty());
   assert!(env
      .run_ix(post_event_seq_instruction(
         admin(),
         &mid.event_id,
         mid.operator,
         &[(2, 1_000), (3, 1_005)],
      ))
      .program_result
      .is_ok());

   // Claim after delay MUST fail with CashoutMustRevert because cashout seq=3 is invalidated!
   env.set_clock_unix_timestamp(1_050);
   let r_claim = env.run_ix(claim_cashout_escrow_instruction_with_event_seqs(
      esc1,
      bet_token_ata(&esc1),
      bet1,
      co1,
      &[es],
   ));
   assert_spamm_err(&r_claim, SpammError::CashoutMustRevert);

   // Revert directly with EventSeqPDA in fixed slot 17 (no rollback_bet needed) restores orig to Pending!
   let r_rev = env.run_ix(revert_cashout_instruction_with_event_seq(
      bet1,
      co1,
      esc1,
      bet_token_ata(&esc1),
      es,
   ));
   assert!(r_rev.program_result.is_ok(), "EventSeqPDA revert failed: {:?}", r_rev);
   let restored = decode_bet(&env, &bet1);
   assert!(matches!(restored.result, BetResult::Pending));
   assert_eq!(restored.amount, 4_000_000);

   // Part 2: New event where bet2 (orig seq=2, ts=1_000) is cashed out by mm2 at (seq=3, ts=1_010),
   // claimed cleanly before EventSeqPDA is posted, then EventSeqPDA invalidates orig (seq=2 max=999)
   // while keeping cashout (seq=3 max=2_000) valid -> settle_bet(co2) MUST fail with BetOutsideValidSeqRange!
   let eid2 = event_id_soccer_b();
   let mut mid2 = market_spread_pregame(eid2);
   let mut env2 = Env::new();
   env2.bootstrap_mm_with_markets(&[(mid2, body.as_slice())]);
   env2.bootstrap_extra_mm(&mm2, &[(mid2, body.as_slice())]);
   assert!(env2
      .run_ix(env2.agg_ix(
         SET_LIVE_CASHOUT_DELAY_IX_DISCRIMINATOR,
         TEST_LIVE_CASHOUT_DELAY.to_le_bytes().to_vec(),
         vec![
            AccountMeta::new_readonly(admin(), true),
            AccountMeta::new(config_pda(), false),
            AccountMeta::new_readonly(system_program::ID, false),
         ],
      ))
      .program_result
      .is_ok());
   env2.patch_event_state_sequence(&eid2, 2);
   env2.patch_event_state_sequence_at(&mm2, &eid2, 3);
   env2.set_clock_unix_timestamp(1_000);
   let bet2 = bet_pda_for(&user(), 8402);
   env2.upsert(bet2, system_owned_empty());
   let fill2 = FillBetIxData {
      bet_id: 8402,
      market_id: mid2,
      side: 0,
      amount: 4_000_000,
      min_odds_scaled: 15_000,
      event_state_sequence: 2,
      event_game_state: EventGameState::zeroed(),
   };
   assert!(env2
      .run_ix(fill_bet_instruction(
         &fill2,
         bet2,
         &mid2,
         fill_bet_netting_placeholder(),
      ))
      .program_result
      .is_ok());

   // Cashout filled by mm2 (non-self-fill so co2 stays open after claim!).
   env2.set_clock_unix_timestamp(1_010);
   let co2 = cashout_pda_for(&mm2.program_id, 8402);
   let esc2 = cashout_escrow_pda_for(&user(), 8402, false);
   upsert_cashout_accounts(&mut env2, co2, esc2);
   let co_data2 = FillCashoutIxData {
      orig_bet_id: 8402,
      cashout_id: 8402,
      amount: 4_000_000,
      min_payout: 1,
      event_state_sequence: 3,
      event_game_state: EventGameState::zeroed(),
   };
   let mut co_buf = vec![FILL_CASHOUT_IX_DISCRIMINATOR];
   let mut payload = [0u8; FILL_CASHOUT_IX_DATA_LEN];
   co_data2.write_wire(&mut payload).unwrap();
   co_buf.extend_from_slice(&payload);
   let mut co_metas = crate::common::fill_cashout_metas_one_mm(
      bet2,
      co2,
      esc2,
      bet_token_ata(&esc2),
      &mid2,
   );
   co_metas[17] = AccountMeta::new_readonly(mm2.program_id, false);
   co_metas[18] = AccountMeta::new(mm2.config, false);
   co_metas[19] = AccountMeta::new(mm2.event_state(&eid2), false);
   co_metas[20] = AccountMeta::new(mm2.market_data(&mid2), false);
   co_metas[21] = AccountMeta::new(mm2.encumbrance(), false);
   co_metas[22] = AccountMeta::new(mm2.liability_ata(), false);
   co_metas[23] = AccountMeta::new(mm2.collateral_ata(), false);
   co_metas[24] = AccountMeta::new(mm2.mm_info(), false);
   let fill_co_mm2 = solana_instruction::Instruction::new_with_bytes(
      agg_program_id(),
      &co_buf,
      co_metas,
   );
   assert!(env2.run_ix(fill_co_mm2).program_result.is_ok());

   let es2 = event_seq_pda(&mid2.event_id, &mid2.operator);
   env2.upsert(es2, system_owned_empty());
   env2.set_clock_unix_timestamp(1_050);
   let mut claim_metas = claim_cashout_escrow_metas_with_event_seqs(
      esc2,
      bet_token_ata(&esc2),
      bet2,
      co2,
      &[es2],
   );
   claim_metas[15] = AccountMeta::new(mm2.encumbrance(), false);
   assert!(env2
      .run_ix(solana_instruction::Instruction::new_with_bytes(
         agg_program_id(),
         &[CLAIM_CASHOUT_ESCROW_IX_DISCRIMINATOR],
         claim_metas,
      ))
      .program_result
      .is_ok());

   // Post result + EventSeqPDA invalidating orig (seq=2 max=999) while cashout (seq=3 max=2_000) is valid.
   let rpda2 = post_result_for_market(&mut env2, &mid2, 0, BetResult::Won);
   assert!(env2
      .run_ix(post_event_seq_instruction(
         admin(),
         &mid2.event_id,
         mid2.operator,
         &[(2, 999), (3, 2_000)],
      ))
      .program_result
      .is_ok());

   let settle_co2 = solana_instruction::Instruction::new_with_bytes(
      agg_program_id(),
      &[SETTLE_BET_IX_DISCRIMINATOR],
      vec![
         AccountMeta::new(user(), true),
         AccountMeta::new(co2, false),
         AccountMeta::new(bet_feepayer(), false),
         AccountMeta::new_readonly(mm2.program_id, false),
         AccountMeta::new(mm2.liability_ata(), false),
         AccountMeta::new_readonly(config_pda(), false),
         AccountMeta::new_readonly(agg_program_id(), false),
         AccountMeta::new_readonly(mint_pubkey(), false),
         AccountMeta::new_readonly(token::ID, false),
         AccountMeta::new_readonly(esc2, false),
         AccountMeta::new(mm2.encumbrance(), false),
         AccountMeta::new_readonly(rpda2, false),
         AccountMeta::new_readonly(es2, false),
         AccountMeta::new_readonly(mm1.program_id, false),
         AccountMeta::new_readonly(mm1.config, false),
         AccountMeta::new(mm1.encumbrance(), false),
         AccountMeta::new(mm1.liability_ata(), false),
         AccountMeta::new_readonly(system_program::ID, false),
      ],
   );
   let r_settle = env2.run_ix(settle_co2);
   assert_spamm_err(&r_settle, SpammError::BetOutsideValidSeqRange);
}

/// Regression (Fix 5): A pregame bet cashed out live (`cashout_event_state_sequence >= 2`) can be
/// rolled back via `rollback_bet(co, [live_escrow])`, blocking claim with `CashoutMustRevert`,
/// and `revert_cashout` restores the pregame `orig` ticket as `Pending` (not `RolledBack`).
#[test]
fn fix5_pregame_bet_live_cashout_rollback_and_revert_restores_pending() {
   let mut env = Env::new();
   let mid = market_spread_pregame(event_id_soccer());
   let body = oracle_body_two_outcome(20_000, 20_000);
   env.bootstrap_mm_with_markets(&[(mid, body.as_slice())]);
   assert!(env
      .run_ix(env.agg_ix(
         SET_LIVE_CASHOUT_DELAY_IX_DISCRIMINATOR,
         TEST_LIVE_CASHOUT_DELAY.to_le_bytes().to_vec(),
         vec![
            AccountMeta::new_readonly(admin(), true),
            AccountMeta::new(config_pda(), false),
            AccountMeta::new_readonly(system_program::ID, false),
         ],
      ))
      .program_result
      .is_ok());

   let bet_id = 8501u64;
   let stake = 4_000_000u64;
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

   // Event goes live (seq = 2); user cashes out pregame bet live via RFQ -> opens CashoutEscrow.
   env.patch_event_state_sequence(&event_id_soccer(), 2);
   let orig_hdr = decode_bet(&env, &bet);
   let co = cashout_pda_for(&mm_program_id(), 8501);
   let escrow = cashout_escrow_pda_for(&user(), bet_id, false);
   let escrow_ata = bet_token_ata(&escrow);
   upsert_cashout_accounts(&mut env, co, escrow);
   env.set_clock_unix_timestamp(1_000);
   let gs = EventGameState::zeroed();
   let max_payment = stake;
   let sig = sign_rfq_cashout_quote(
      &user(),
      bet_id,
      8501,
      stake,
      max_payment,
      RFQ_OFFER_EXPIRY,
      2,
      &gs,
      &mid,
      0,
      orig_hdr.amount,
      orig_hdr.payout,
      orig_hdr.timestamp,
   );
   let co_data = FillRfqCashoutIxData {
      orig_bet_id: bet_id,
      cashout_id: 8501,
      amount: stake,
      min_payout: 1,
      max_payment,
      offer_expiry: RFQ_OFFER_EXPIRY,
      maker_salt: 1,
      event_state_sequence: 2,
      event_game_state: gs,
   };
   let r_fill_co = env.run_ix(fill_rfq_cashout_instruction(
      &co_data,
      &sig,
      bet,
      co,
      escrow,
      escrow_ata,
      &mid,
   ));
   assert!(r_fill_co.program_result.is_ok(), "rfq live cashout of pregame bet failed: {:?}", r_fill_co);

   // Rollback on pregame orig bet itself must still be rejected.
   assert_program_err(
      &env.run_ix(rollback_bet_instruction(admin(), bet, &[])),
      ProgramError::InvalidInstructionData,
   );

   // Rollback on live cashout of pregame bet WITH live escrow PDA succeeds!
   let rb_co = solana_instruction::Instruction::new_with_bytes(
      agg_program_id(),
      &[ROLLBACK_BET_IX_DISCRIMINATOR],
      vec![
         AccountMeta::new_readonly(admin(), true),
         AccountMeta::new_readonly(config_pda(), false),
         AccountMeta::new_readonly(agg_program_id(), false),
         AccountMeta::new(co, false),
         AccountMeta::new_readonly(clock_sysvar_pubkey(), false),
         AccountMeta::new_readonly(escrow, false),
      ],
   );
   let r_rb = env.run_ix(rb_co);
   assert!(r_rb.program_result.is_ok(), "pregame live-cashout rollback failed: {:?}", r_rb);

   // Claim after delay is blocked with CashoutMustRevert.
   let es = live_soccer_event_seq(&mut env);
   env.set_clock_unix_timestamp(1_050);
   let r_claim = env.run_ix(claim_cashout_escrow_instruction_with_event_seqs(
      escrow,
      escrow_ata,
      bet,
      co,
      &[es],
   ));
   assert_spamm_err(&r_claim, SpammError::CashoutMustRevert);

   // Revert cashout restores the pregame orig ticket as Pending (NOT RolledBack)!
   let r_rev = env.run_ix(revert_cashout_instruction(bet, co, escrow, escrow_ata));
   assert!(r_rev.program_result.is_ok(), "revert_cashout failed: {:?}", r_rev);
   let restored = decode_bet(&env, &bet);
   assert!(
      matches!(restored.result, BetResult::Pending),
      "pregame bet must be restored as Pending"
   );
   assert_eq!(restored.amount, stake);
}

/// Regression (Fix 6): When `live_rollback_bucket_secs == 0` (`rollback_deadline == u64::MAX`),
/// rolling back `cashout_pda` on a PARTIAL live cashout and calling `revert_cashout` must preserve
/// `BetResult::RolledBack` on `orig` instead of silently erasing it.
#[test]
fn fix6_partial_live_cashout_zero_bucket_preserves_rolled_back() {
   let mut env = Env::new();
   let mut mid = market_spread_pregame(event_id_soccer());
   let body = oracle_body_two_outcome(20_000, 20_000);
   env.bootstrap_mm_with_markets(&[(mid, body.as_slice())]);
   assert!(env
      .run_ix(env.agg_ix(
         SET_LIVE_CASHOUT_DELAY_IX_DISCRIMINATOR,
         TEST_LIVE_CASHOUT_DELAY.to_le_bytes().to_vec(),
         vec![
            AccountMeta::new_readonly(admin(), true),
            AccountMeta::new(config_pda(), false),
            AccountMeta::new_readonly(system_program::ID, false),
         ],
      ))
      .program_result
      .is_ok());
   // Disable bucket expiry so rollback_deadline = u64::MAX on both slices.
   assert!(env
      .run_ix(env.agg_ix(
         SET_LIVE_ROLLBACK_BUCKET_SECS_IX_DISCRIMINATOR,
         0u32.to_le_bytes().to_vec(),
         vec![
            AccountMeta::new_readonly(admin(), true),
            AccountMeta::new(config_pda(), false),
            AccountMeta::new_readonly(system_program::ID, false),
         ],
      ))
      .program_result
      .is_ok());
   env.patch_event_state_sequence(&event_id_soccer(), 2);

   let bet_id = 8601u64;
   let stake = 4_000_000u64;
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
   assert_eq!(decode_bet(&env, &bet).rollback_deadline, u64::MAX);

   // 50% partial live cashout.
   let co = cashout_pda_for(&mm_program_id(), 8601);
   let escrow = cashout_escrow_pda_for(&user(), bet_id, false);
   let escrow_ata = bet_token_ata(&escrow);
   upsert_cashout_accounts(&mut env, co, escrow);
   env.set_clock_unix_timestamp(1_000);
   let co_data = FillCashoutIxData {
      orig_bet_id: bet_id,
      cashout_id: 8601,
      amount: stake / 2,
      min_payout: 1,
      event_state_sequence: 2,
      event_game_state: EventGameState::zeroed(),
   };
   assert!(env
      .run_ix(fill_cashout_instruction(&co_data, bet, co, escrow, escrow_ata, &mid))
      .program_result
      .is_ok());

   // Roll back ONLY cashout_pda, then revert_cashout -> orig MUST become RolledBack!
   rollback_ticket(&mut env, co);
   let r_rev = env.run_ix(revert_cashout_instruction(bet, co, escrow, escrow_ata));
   assert!(r_rev.program_result.is_ok(), "revert_cashout failed: {:?}", r_rev);
   let restored = decode_bet(&env, &bet);
   assert!(
      matches!(restored.result, BetResult::RolledBack),
      "partial live cashout revert must preserve RolledBack on orig"
   );
   assert_eq!(restored.amount, stake);
}

/// Regression (Fix 7): On a finite-deadline partial live cashout, rolling back ONLY `orig`
/// leaves `(orig.rollback_deadline = u64::MAX, co.rollback_deadline = D)`. Permissionless
/// `revert_cashout` with trailing `[clock_sysvar, mm_prog, mm_enc, mm_liab]` reconciles the
/// sibling slice (emitting Mode 1 `LOG_OP_ROLLBACK`) and merges cleanly.
#[test]
fn fix7_partial_live_cashout_single_slice_rollback_reconciles_on_revert() {
   let mut env = Env::new();
   let mut mid = market_spread_pregame(event_id_soccer());
   let body = oracle_body_two_outcome(20_000, 20_000);
   let mm = MmKeys::default_mm();
   env.bootstrap_mm_with_markets(&[(mid, body.as_slice())]);
   env.approve_netting_operator(market_operator(), true);
   env.upsert(mm.active_book_rows(), system_owned_empty());
   assert!(env
      .run_ix(set_vault_portfolio_mode_instruction(
         &mm,
         PORTFOLIO_MODE_STREAMING,
      ))
      .program_result
      .is_ok());
   assert!(env
      .run_ix(env.agg_ix(
         SET_LIVE_CASHOUT_DELAY_IX_DISCRIMINATOR,
         TEST_LIVE_CASHOUT_DELAY.to_le_bytes().to_vec(),
         vec![
            AccountMeta::new_readonly(admin(), true),
            AccountMeta::new(config_pda(), false),
            AccountMeta::new_readonly(system_program::ID, false),
         ],
      ))
      .program_result
      .is_ok());
   env.patch_event_state_sequence(&event_id_soccer(), 2);
   env.set_clock_unix_timestamp(1_000);

   let bet_id = 8701u64;
   let stake = 4_000_000u64;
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
   let finite_deadline = decode_bet(&env, &bet).rollback_deadline;
   assert!(finite_deadline > 0 && finite_deadline < u64::MAX);

   // 50% partial live cashout.
   let co = cashout_pda_for(&mm.program_id, 8701);
   let escrow = cashout_escrow_pda_for(&user(), bet_id, false);
   let escrow_ata = bet_token_ata(&escrow);
   upsert_cashout_accounts(&mut env, co, escrow);
   let co_data = FillCashoutIxData {
      orig_bet_id: bet_id,
      cashout_id: 8701,
      amount: stake / 2,
      min_payout: 1,
      event_state_sequence: 2,
      event_game_state: EventGameState::zeroed(),
   };
   assert!(env
      .run_ix(fill_cashout_instruction(&co_data, bet, co, escrow, escrow_ata, &mid))
      .program_result
      .is_ok());

   // Roll back ONLY orig (pins orig.rollback_deadline = u64::MAX, leaving co at finite_deadline).
   rollback_ticket(&mut env, bet);
   assert_eq!(decode_bet(&env, &bet).rollback_deadline, u64::MAX);

   // Plain 16-account revert_cashout fails because sibling co still has finite_deadline.
   let r_plain = env.run_ix(revert_cashout_instruction(bet, co, escrow, escrow_ata));
   assert_spamm_err(&r_plain, SpammError::InvalidCashout);

   // Permissionless revert_cashout with 4-account filler group reconciles co and merges!
   let r_reconcile = env.run_ix(revert_cashout_instruction_with_fillers(
      bet,
      co,
      escrow,
      escrow_ata,
      &[
         AccountMeta::new_readonly(mm.program_id, false),
         AccountMeta::new(mm.encumbrance(), false),
         AccountMeta::new_readonly(mm.liability_ata(), false),
         AccountMeta::new_readonly(system_program::ID, false),
      ],
   ));
   assert!(
      r_reconcile.program_result.is_ok(),
      "reconciled revert_cashout failed: {:?}",
      r_reconcile
   );
   let merged = decode_bet(&env, &bet);
   assert!(matches!(merged.result, BetResult::RolledBack));
   assert_eq!(merged.rollback_deadline, u64::MAX);
   assert_eq!(merged.amount, stake);

   // Settle merged RolledBack ticket -> Mode 1 open_total_payout & encumbrance return to 0!
   let es = live_soccer_event_seq(&mut env);
   let r_settle = env.run_ix(settle_bet_instruction_with_result_and_seq(
      bet,
      bet_id,
      system_program::ID,
      es,
   ));
   assert!(r_settle.program_result.is_ok(), "settle merged rolled-back failed: {:?}", r_settle);
   assert_eq!(read_open_total_payout(&env, &encumbrance_pda()), 0);
   assert_eq!(read_encumbrance(&env, &encumbrance_pda()), 0);
}
