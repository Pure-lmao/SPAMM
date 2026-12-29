//! Dedicated Mollusk coverage for cashout self-fill netting:
//! - Mode 0 `FixedScorelineGrid` full pregame self-fill unwind + close
//! - Multi-filler single bet pregame zero-slot-in-place + settle remaining filler
//! - Multi-filler single bet live deferred unwind in `claim_cashout_escrow` + settle remaining filler
//! - Live parlay self-fill deferred unwind in `claim_cashout_escrow`
//! - Live Mode 1 single self-fill deferred unwind in `claim_cashout_escrow` (empty-book fast path)

use solana_instruction::AccountMeta;
use solana_sdk_ids::system_program;

use spamm_aggregator::helpers::calc_potential_payout;
use spamm_aggregator::instructions::{
   FillBetIxData, FillCashoutIxData, FillParlayCashoutIxData, FillParlayIxData,
   SET_LIVE_CASHOUT_DELAY_IX_DISCRIMINATOR,
};
use spamm_aggregator::state::account_bet::BetResult;
use spamm_aggregator::state::netting::netting_grids::NettingKind;
use spamm_aggregator::state::account_bet::BetFiller;
use spamm_aggregator::state::{
   CashoutAccountData, CashoutAccountHeader, EventGameState, MarketId, MmEncumbrancePdaData,
   PORTFOLIO_MODE_STREAMING,
};

use crate::common::{
   admin, assert_account_closed_or_system_empty, assert_ok_record_cu, bet_pda_for, bet_token_ata,
   cashout_escrow_pda_for, cashout_escrow_placeholder, cashout_parlay_pda_for, cashout_pda_for,
   claim_cashout_escrow_metas_with_event_seqs, close_netting_account_instruction, config_pda,
   create_netting_account_instruction, decode_bet, decode_cashout, event_id_soccer,
   event_id_soccer_b, fill_bet_instruction, fill_bet_instruction_mms,
   fill_bet_netting_placeholder, fill_cashout_instruction, fill_parlay_cashout_instruction,
   fill_parlay_instruction, liability_token_ata, market_operator, market_soccer_ft_pregame,
   market_spread_pregame, mint_pubkey, mm_collateral_ata, netting_pda_for_scope,
   oracle_body_three_outcome, oracle_body_two_outcome, parlay_bet_pda_for,
   parlay_cashout_snapshots, parlay_leg, parlay_legs_fill, post_result_for_market,
   read_encumbrance, read_netting_kind_and_peak, read_open_total_payout, read_token_balance,
   set_vault_portfolio_mode_instruction, system_owned_empty,
   upsert_cashout_accounts, user, user_collateral_ata, Env, MmKeys,
   FILL_CASHOUT_MM_GROUP_OFFSET,
};
use spamm_aggregator::instructions::CLAIM_CASHOUT_ESCROW_IX_DISCRIMINATOR;

const TEST_LIVE_CASHOUT_DELAY: u32 = 30;

struct DecodedCashoutFull {
   header: CashoutAccountHeader,
   fillers: Vec<BetFiller>,
}

fn decode_cashout_full(env: &Env, pda: &solana_pubkey::Pubkey) -> DecodedCashoutFull {
   let acct = env.get_account(pda).expect("cashout account");
   let header = CashoutAccountData::decode_header(&acct.data).expect("cashout header");
   let n = header.num_fillers as usize;
   let mut buf = [const { core::mem::MaybeUninit::<BetFiller>::uninit() };
      spamm_aggregator::constants::MAX_NUMBER_OF_MMS];
   CashoutAccountData::decode_fillers_into(&acct.data, n, &mut buf).expect("cashout fillers");
   let fillers = (0..n).map(|i| unsafe { buf[i].assume_init() }).collect();
   DecodedCashoutFull { header, fillers }
}

fn read_open_cashout_tickets(env: &Env, enc_pda: &solana_pubkey::Pubkey) -> u32 {
   let acct = env.get_account(enc_pda).expect("encumbrance account");
   MmEncumbrancePdaData::read_open_cashout_tickets(&acct.data).expect("open_cashout_tickets")
}

fn read_seq_and_verified(env: &Env, enc_pda: &solana_pubkey::Pubkey) -> (u64, u64) {
   let acct = env.get_account(enc_pda).expect("encumbrance account");
   let v = MmEncumbrancePdaData::view_checked(&acct.data).expect("enc view");
   (v.seq(), v.verified_seq())
}

fn settle_cashout_multi_ix(
   owner_mm: &MmKeys,
   cashout_pda: solana_pubkey::Pubkey,
   orig_bet_id: u64,
   result_pda: solana_pubkey::Pubkey,
   event_seq_pda: solana_pubkey::Pubkey,
   groups: &[(&MmKeys, solana_pubkey::Pubkey)],
) -> solana_instruction::Instruction {
   let sys = system_program::ID;
   let mut metas = vec![
      AccountMeta::new(user(), true),
      AccountMeta::new(cashout_pda, false),
      AccountMeta::new(crate::common::bet_feepayer(), false),
      AccountMeta::new_readonly(owner_mm.program_id, false),
      AccountMeta::new(owner_mm.liability_ata(), false),
      AccountMeta::new_readonly(config_pda(), false),
      AccountMeta::new_readonly(crate::common::agg_program_id(), false),
      AccountMeta::new_readonly(mint_pubkey(), false),
      AccountMeta::new_readonly(mollusk_svm_programs_token::token::ID, false),
      AccountMeta::new_readonly(cashout_escrow_pda_for(&user(), orig_bet_id, false), false),
      AccountMeta::new(owner_mm.encumbrance(), false),
      AccountMeta::new_readonly(result_pda, false),
      AccountMeta::new_readonly(event_seq_pda, false),
   ];
   for (keys, netting) in groups {
      let netting_meta = if *netting == sys {
         AccountMeta::new_readonly(sys, false)
      } else {
         AccountMeta::new(*netting, false)
      };
      metas.extend([
         AccountMeta::new_readonly(keys.program_id, false),
         AccountMeta::new_readonly(keys.config, false),
         AccountMeta::new(keys.encumbrance(), false),
         AccountMeta::new(keys.liability_ata(), false),
         netting_meta,
      ]);
   }
   solana_instruction::Instruction::new_with_bytes(
      crate::common::agg_program_id(),
      &[spamm_aggregator::instructions::SETTLE_BET_IX_DISCRIMINATOR],
      metas,
   )
}

fn set_live_cashout_delay(env: &mut Env, delay: u32) {
   let ix = env.agg_ix(
      SET_LIVE_CASHOUT_DELAY_IX_DISCRIMINATOR,
      delay.to_le_bytes().to_vec(),
      vec![
         AccountMeta::new_readonly(admin(), true),
         AccountMeta::new(config_pda(), false),
         AccountMeta::new_readonly(system_program::ID, false),
      ],
   );
   assert!(env.run_ix(ix).program_result.is_ok(), "set_live_cashout_delay");
}

fn mkt_soccer_ou025(eid: spamm_aggregator::state::EventId, _is_pregame: bool) -> MarketId {
   MarketId {
      event_id: eid,
      player: 0,
      mkt: 51,
      period: 1,
      operator: pinocchio::Address::new_from_array(*market_operator().as_array()),
      mint: pinocchio::Address::new_from_array(*mint_pubkey().as_array()),
   }
}

#[test]
fn pregame_mode0_grid_self_fill_unwinds_and_closes_netting_pda() {
   let mut env = Env::new();
   let eid = event_id_soccer();
   let mid = mkt_soccer_ou025(eid, true);
   let body = oracle_body_two_outcome(20_000, 20_000);
   env.bootstrap_mm_with_markets(&[(mid, body.as_slice())]);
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

   let bet_id = 4101u64;
   let stake = 1_000_000u64;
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
      .run_ix(fill_bet_instruction(&fill, bet, &mid, np))
      .program_result
      .is_ok());
   assert!(read_netting_kind_and_peak(&env, &np).1 > 0);

   let co = cashout_pda_for(&mm.program_id, 9101);
   upsert_cashout_accounts(&mut env, co, cashout_escrow_placeholder());
   let pre_u = read_token_balance(&env, &user_collateral_ata());
   let pre_liab = read_token_balance(&env, &liability_token_ata());
   let pre_mm = read_token_balance(&env, &mm_collateral_ata());

   let co_data = FillCashoutIxData {
      orig_bet_id: bet_id,
      cashout_id: 9101,
      amount: stake,
      min_payout: 1,
      event_state_sequence: 1,
      event_game_state: EventGameState::zeroed(),
   };
   let mut co_ix = fill_cashout_instruction(
      &co_data,
      bet,
      co,
      cashout_escrow_placeholder(),
      cashout_escrow_placeholder(),
      &mid,
   );
   co_ix.accounts[FILL_CASHOUT_MM_GROUP_OFFSET + 8] = AccountMeta::new(np, false);
   let r = env.run_ix(co_ix);
   assert_ok_record_cu("self_fill/pregame_mode0_grid", &r);

   assert_account_closed_or_system_empty(&env, &bet);
   assert_account_closed_or_system_empty(&env, &co);
   assert_eq!(read_netting_kind_and_peak(&env, &np).1, 0);
   assert_eq!(read_encumbrance(&env, &mm.encumbrance()), 0);
   assert_eq!(read_open_cashout_tickets(&env, &mm.encumbrance()), 0);
   let paid = read_token_balance(&env, &user_collateral_ata()) - pre_u;
   assert!(paid > 0);
   assert_eq!(read_token_balance(&env, &liability_token_ata()), pre_liab - paid);
   assert_eq!(read_token_balance(&env, &mm_collateral_ata()), pre_mm);

   let close_r = env.run_ix(close_netting_account_instruction(
      &mm,
      &eid,
      1,
      market_operator(),
      mint_pubkey(),
   ));
   assert!(close_r.program_result.is_ok(), "close_netting {:?}", close_r);
}

#[test]
fn pregame_multi_filler_zeroes_self_fill_slot_in_place_and_settles_other() {
   let mut env = Env::new();
   env.bootstrap_default_mm_spread();
   let mid = market_spread_pregame(event_id_soccer());
   let mm1 = MmKeys::default_mm();
   let mm2 = MmKeys::extra(1);
   let body2 = oracle_body_two_outcome(22_000, 18_000);
   env.bootstrap_extra_mm(&mm2, &[(mid, body2.as_slice())]);

   let bet_id = 4201u64;
   let stake = 150_000_000u64;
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
   let r_fill = env.run_ix(fill_bet_instruction_mms(
      &fill,
      bet,
      &[
         (&mm1, fill_bet_netting_placeholder()),
         (&mm2, fill_bet_netting_placeholder()),
      ],
      &mid,
   ));
   assert!(r_fill.program_result.is_ok(), "2-mm fill {:?}", r_fill);
   let bd = decode_bet(&env, &bet);
   assert_eq!(bd.header.num_fillers, 2);

   let mm1_slot = bd
      .fillers
      .iter()
      .position(|f| f.mm_address.as_ref() == mm1.program_id.as_ref())
      .expect("mm1 filler");
   let mm2_slot = 1 - mm1_slot;
   let mm2_amt = bd.fillers[mm2_slot].amount;
   let mm2_payout = calc_potential_payout(mm2_amt, bd.fillers[mm2_slot].odds_scaled).unwrap();
   let mm2_enc_before = read_encumbrance(&env, &mm2.encumbrance());

   let co_id = 9201u64;
   let co = cashout_pda_for(&mm1.program_id, co_id);
   upsert_cashout_accounts(&mut env, co, cashout_escrow_placeholder());
   let co_data = FillCashoutIxData {
      orig_bet_id: bet_id,
      cashout_id: co_id,
      amount: stake,
      min_payout: 1,
      event_state_sequence: 1,
      event_game_state: EventGameState::zeroed(),
   };
   let r_co = env.run_ix(fill_cashout_instruction(
      &co_data,
      bet,
      co,
      cashout_escrow_placeholder(),
      cashout_escrow_placeholder(),
      &mid,
   ));
   assert_ok_record_cu("self_fill/pregame_multi_filler", &r_co);

   assert_account_closed_or_system_empty(&env, &bet);
   let co_full = decode_cashout_full(&env, &co);
   assert_eq!(co_full.header.num_fillers, 2, "num_fillers stays 2");
   assert_eq!(co_full.fillers[mm1_slot].amount, 0, "mm1 slot zeroed");
   assert_eq!(co_full.fillers[mm1_slot].reserved_profit, 0, "mm1 profit zeroed");
   assert_eq!(co_full.fillers[mm2_slot].amount, mm2_amt, "mm2 slot intact");
   assert_eq!(co_full.header.amount, mm2_amt);
   assert_eq!(co_full.header.payout, mm2_payout);
   assert_eq!(read_encumbrance(&env, &mm1.encumbrance()), 0);
   assert_eq!(read_open_cashout_tickets(&env, &mm1.encumbrance()), 1);
   assert_eq!(read_encumbrance(&env, &mm2.encumbrance()), mm2_enc_before);

   let rpda = post_result_for_market(&mut env, &mid, 0, BetResult::Won);
   let mut settle_fillers = Vec::new();
   for f in &co_full.fillers {
      let keys = if f.mm_address.as_ref() == mm1.program_id.as_ref() {
         &mm1
      } else {
         &mm2
      };
      settle_fillers.push((keys, fill_bet_netting_placeholder()));
   }
   let r_settle = env.run_ix(settle_cashout_multi_ix(
      &mm1,
      co,
      bet_id,
      rpda,
      system_program::ID,
      &settle_fillers,
   ));
   assert_ok_record_cu("self_fill/pregame_multi_filler_settle", &r_settle);
   assert_account_closed_or_system_empty(&env, &co);
   assert_eq!(read_open_cashout_tickets(&env, &mm1.encumbrance()), 0);
   assert_eq!(read_encumbrance(&env, &mm2.encumbrance()), 0);
}

#[test]
fn live_multi_filler_defers_unwind_to_claim_escrow_and_zeroes_in_place() {
   let mut env = Env::new();
   let mut mid = market_spread_pregame(event_id_soccer());
   let body1 = oracle_body_two_outcome(20_000, 20_000);
   let body2 = oracle_body_two_outcome(22_000, 18_000);
   let mm1 = MmKeys::default_mm();
   let mm2 = MmKeys::extra(1);
   env.bootstrap_mm_with_markets(&[(mid, body1.as_slice())]);
   env.bootstrap_extra_mm(&mm2, &[(mid, body2.as_slice())]);
   set_live_cashout_delay(&mut env, TEST_LIVE_CASHOUT_DELAY);
   env.patch_event_state_sequence(&event_id_soccer(), 2);
   env.patch_event_state_sequence_at(&mm2, &event_id_soccer(), 2);

   let bet_id = 4301u64;
   let stake = 150_000_000u64;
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
      .run_ix(fill_bet_instruction_mms(
         &fill,
         bet,
         &[
            (&mm1, fill_bet_netting_placeholder()),
            (&mm2, fill_bet_netting_placeholder()),
         ],
         &mid,
      ))
      .program_result
      .is_ok());
   let bd = decode_bet(&env, &bet);
   assert_eq!(bd.header.num_fillers, 2, "must split across mm2 and mm1");
   let mm1_slot = bd
      .fillers
      .iter()
      .position(|f| f.mm_address.as_ref() == mm1.program_id.as_ref())
      .expect("mm1 filler");
   let mm2_slot = 1 - mm1_slot;
   let mm2_amt = bd.fillers[mm2_slot].amount;
   let mm2_payout = calc_potential_payout(mm2_amt, bd.fillers[mm2_slot].odds_scaled).unwrap();
   let mm1_enc_before = read_encumbrance(&env, &mm1.encumbrance());

   let co_id = 9301u64;
   let co = cashout_pda_for(&mm1.program_id, co_id);
   let escrow = cashout_escrow_pda_for(&user(), bet_id, false);
   let escrow_ata = bet_token_ata(&escrow);
   upsert_cashout_accounts(&mut env, co, escrow);
   env.set_clock_unix_timestamp(1_000);

   let co_data = FillCashoutIxData {
      orig_bet_id: bet_id,
      cashout_id: co_id,
      amount: stake,
      min_payout: 1,
      event_state_sequence: 2,
      event_game_state: EventGameState::zeroed(),
   };
   let r_co = env.run_ix(fill_cashout_instruction(&co_data, bet, co, escrow, escrow_ata, &mid));
   assert!(r_co.program_result.is_ok(), "live multi-filler co {:?}", r_co);

   // Live fill must NOT unwind mm1 yet.
   assert_eq!(read_encumbrance(&env, &mm1.encumbrance()), mm1_enc_before);
   assert_eq!(read_open_cashout_tickets(&env, &mm1.encumbrance()), 1);
   let co_mid = decode_cashout(&env, &co);
   assert_eq!(co_mid.amount, stake);

   // After delay, claim_cashout_escrow unwinds mm1 and zeroes its slot in place.
   let eseq_claim = crate::common::event_seq_pda(&mid.event_id, &mid.operator);
   env.upsert(eseq_claim, system_owned_empty());
   env.set_clock_unix_timestamp((1_000 + TEST_LIVE_CASHOUT_DELAY + 1) as i64);
   let claim_ix = solana_instruction::Instruction::new_with_bytes(
      crate::common::agg_program_id(),
      &[CLAIM_CASHOUT_ESCROW_IX_DISCRIMINATOR],
      claim_cashout_escrow_metas_with_event_seqs(escrow, escrow_ata, bet, co, &[eseq_claim]),
   );
   let r_claim = env.run_ix(claim_ix);
   assert_ok_record_cu("self_fill/live_multi_filler_claim", &r_claim);

   assert_account_closed_or_system_empty(&env, &escrow);
   assert_account_closed_or_system_empty(&env, &bet);
   let co_after = decode_cashout_full(&env, &co);
   assert_eq!(co_after.header.num_fillers, 2);
   assert_eq!(co_after.fillers[mm1_slot].amount, 0);
   assert_eq!(co_after.fillers[mm1_slot].reserved_profit, 0);
   assert_eq!(co_after.fillers[mm2_slot].amount, mm2_amt);
   assert_eq!(co_after.header.amount, mm2_amt);
   assert_eq!(co_after.header.payout, mm2_payout);
   assert_eq!(read_encumbrance(&env, &mm1.encumbrance()), 0);
   assert_eq!(read_open_cashout_tickets(&env, &mm1.encumbrance()), 1);

   // Settle remaining mm2 slice cleanly.
   let rpda = post_result_for_market(&mut env, &mid, 0, BetResult::Won);
   let mut settle_fillers = Vec::new();
   for f in &co_after.fillers {
      let keys = if f.mm_address.as_ref() == mm1.program_id.as_ref() {
         &mm1
      } else {
         &mm2
      };
      settle_fillers.push((keys, fill_bet_netting_placeholder()));
   }
   let eseq = crate::common::event_seq_pda(&mid.event_id, &mid.operator);
   env.upsert(eseq, system_owned_empty());
   assert!(env
      .run_ix(crate::common::post_event_seq_instruction(
         admin(),
         &mid.event_id,
         mid.operator,
         &[(2, u64::MAX)],
      ))
      .program_result
      .is_ok());
   let r_settle = env.run_ix(settle_cashout_multi_ix(
      &mm1,
      co,
      bet_id,
      rpda,
      eseq,
      &settle_fillers,
   ));
   assert!(r_settle.program_result.is_ok(), "settle remaining {:?}", r_settle);
   assert_account_closed_or_system_empty(&env, &co);
   assert_eq!(read_open_cashout_tickets(&env, &mm1.encumbrance()), 0);
   assert_eq!(read_encumbrance(&env, &mm2.encumbrance()), 0);
}

#[test]
fn live_parlay_self_fill_defers_unwind_to_claim_escrow() {
   let mut env = Env::new();
   let mut m1 = market_spread_pregame(event_id_soccer());
   let mut m2 = market_soccer_ft_pregame(event_id_soccer_b());
   let b1 = oracle_body_two_outcome(20_000, 20_000);
   let b2 = oracle_body_three_outcome(20_000, 20_000, 20_000);
   let mm = MmKeys::default_mm();
   env.bootstrap_mm_with_markets(&[(m1, b1.as_slice()), (m2, b2.as_slice())]);
   set_live_cashout_delay(&mut env, TEST_LIVE_CASHOUT_DELAY);
   env.patch_event_state_sequence(&event_id_soccer(), 2);
   env.patch_event_state_sequence(&event_id_soccer_b(), 2);

   let bet_id = 4401u64;
   let stake = 5_000_000u64;
   let bet = parlay_bet_pda_for(&user(), bet_id);
   env.upsert(bet, system_owned_empty());
   let l0 = parlay_leg(m1, 0, 2, EventGameState::zeroed());
   let l1 = parlay_leg(m2, 1, 2, EventGameState::zeroed());
   let fill = FillParlayIxData {
      is_negated: false,
      bet_id,
      amount: stake,
      min_odds_scaled: 15_000,
      num_legs: 2,
      legs: parlay_legs_fill(&[l0, l1]),
   };
   assert!(env
      .run_ix(fill_parlay_instruction(&fill, bet, &[m1, m2]))
      .program_result
      .is_ok());
   let enc_after_fill = read_encumbrance(&env, &mm.encumbrance());
   assert!(enc_after_fill > 0);

   let co_id = 9401u64;
   let co = cashout_parlay_pda_for(&mm.program_id, co_id);
   let escrow = cashout_escrow_pda_for(&user(), bet_id, true);
   let escrow_ata = bet_token_ata(&escrow);
   upsert_cashout_accounts(&mut env, co, escrow);
   env.set_clock_unix_timestamp(1_000);
   let co_data = FillParlayCashoutIxData {
      orig_bet_id: bet_id,
      cashout_id: co_id,
      amount: stake,
      min_payout: 1,
      num_legs: 2,
      snapshots: parlay_cashout_snapshots(2, 2),
   };
   let r_co = env.run_ix(fill_parlay_cashout_instruction(
      &co_data,
      bet,
      co,
      escrow,
      escrow_ata,
      &[m1, m2],
   ));
   assert!(r_co.program_result.is_ok(), "live parlay co {:?}", r_co);
   assert_eq!(read_encumbrance(&env, &mm.encumbrance()), enc_after_fill);
   assert_eq!(read_open_cashout_tickets(&env, &mm.encumbrance()), 1);

   let es1 = crate::common::event_seq_pda(&m1.event_id, &m1.operator);
   let es2 = crate::common::event_seq_pda(&m2.event_id, &m2.operator);
   env.upsert(es1, system_owned_empty());
   env.upsert(es2, system_owned_empty());
   env.set_clock_unix_timestamp((1_000 + TEST_LIVE_CASHOUT_DELAY + 1) as i64);
   let claim_ix = solana_instruction::Instruction::new_with_bytes(
      crate::common::agg_program_id(),
      &[CLAIM_CASHOUT_ESCROW_IX_DISCRIMINATOR],
      claim_cashout_escrow_metas_with_event_seqs(escrow, escrow_ata, bet, co, &[es1, es2]),
   );
   let r_claim = env.run_ix(claim_ix);
   assert_ok_record_cu("self_fill/live_parlay_claim", &r_claim);

   assert_account_closed_or_system_empty(&env, &escrow);
   assert_account_closed_or_system_empty(&env, &bet);
   assert_account_closed_or_system_empty(&env, &co);
   assert_eq!(read_encumbrance(&env, &mm.encumbrance()), 0);
   assert_eq!(read_open_cashout_tickets(&env, &mm.encumbrance()), 0);
}

#[test]
fn live_mode1_single_self_fill_claim_emits_remove_and_clears_book() {
   let mut env = Env::new();
   let mut mid = market_spread_pregame(event_id_soccer());
   let body = oracle_body_two_outcome(20_000, 20_000);
   let mm = MmKeys::default_mm();
   env.bootstrap_mm_with_markets(&[(mid, body.as_slice())]);
   assert!(env
      .run_ix(set_vault_portfolio_mode_instruction(
         &mm,
         PORTFOLIO_MODE_STREAMING,
      ))
      .program_result
      .is_ok());
   set_live_cashout_delay(&mut env, TEST_LIVE_CASHOUT_DELAY);
   env.patch_event_state_sequence(&event_id_soccer(), 2);

   let bet_id = 4501u64;
   let stake = 5_000_000u64;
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
   let open_after_fill = read_open_total_payout(&env, &mm.encumbrance());
   let enc_after_fill = read_encumbrance(&env, &mm.encumbrance());
   assert!(open_after_fill > 0);
   assert_eq!(enc_after_fill, open_after_fill as i64);

   let co_id = 9501u64;
   let co = cashout_pda_for(&mm.program_id, co_id);
   let escrow = cashout_escrow_pda_for(&user(), bet_id, false);
   let escrow_ata = bet_token_ata(&escrow);
   upsert_cashout_accounts(&mut env, co, escrow);
   env.set_clock_unix_timestamp(1_000);
   let co_data = FillCashoutIxData {
      orig_bet_id: bet_id,
      cashout_id: co_id,
      amount: stake,
      min_payout: 1,
      event_state_sequence: 2,
      event_game_state: EventGameState::zeroed(),
   };
   assert!(env
      .run_ix(fill_cashout_instruction(&co_data, bet, co, escrow, escrow_ata, &mid))
      .program_result
      .is_ok());
   // Deferred: Mode 1 book stays untouched during live delay.
   assert_eq!(read_open_total_payout(&env, &mm.encumbrance()), open_after_fill);
   assert_eq!(read_encumbrance(&env, &mm.encumbrance()), enc_after_fill);
   assert_eq!(read_open_cashout_tickets(&env, &mm.encumbrance()), 1);

   let es_mode1 = crate::common::event_seq_pda(&mid.event_id, &mid.operator);
   env.upsert(es_mode1, system_owned_empty());
   env.set_clock_unix_timestamp((1_000 + TEST_LIVE_CASHOUT_DELAY + 1) as i64);
   let claim_ix = solana_instruction::Instruction::new_with_bytes(
      crate::common::agg_program_id(),
      &[CLAIM_CASHOUT_ESCROW_IX_DISCRIMINATOR],
      claim_cashout_escrow_metas_with_event_seqs(escrow, escrow_ata, bet, co, &[es_mode1]),
   );
   let r_claim = env.run_ix(claim_ix);
   assert_ok_record_cu("self_fill/live_mode1_claim", &r_claim);

   assert_account_closed_or_system_empty(&env, &escrow);
   assert_account_closed_or_system_empty(&env, &bet);
   assert_account_closed_or_system_empty(&env, &co);
   assert_eq!(read_open_total_payout(&env, &mm.encumbrance()), 0);
   assert_eq!(read_encumbrance(&env, &mm.encumbrance()), 0);
   assert_eq!(read_open_cashout_tickets(&env, &mm.encumbrance()), 0);
   let (seq, vseq) = read_seq_and_verified(&env, &mm.encumbrance());
   assert_eq!(seq, vseq, "empty-book fast path must advance verified_seq == seq");
   assert_eq!(seq, 2, "ADD (seq 1) + REMOVE (seq 2)");
}

#[test]
fn pregame_mode1_unnetted_self_fill_caps_encumbrance_and_burns() {
   let mut env = Env::new();
   let mid = market_spread_pregame(event_id_soccer());
   let body = oracle_body_two_outcome(20_000, 20_000);
   let mm = MmKeys::default_mm();
   env.bootstrap_mm_with_markets(&[(mid, body.as_slice())]);
   assert!(env
      .run_ix(set_vault_portfolio_mode_instruction(
         &mm,
         PORTFOLIO_MODE_STREAMING,
      ))
      .program_result
      .is_ok());

   let bet_id = 4601u64;
   let stake = 10_000_000u64;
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

   let co_id = 9601u64;
   let co = cashout_pda_for(&mm.program_id, co_id);
   upsert_cashout_accounts(&mut env, co, cashout_escrow_placeholder());
   let co_data = FillCashoutIxData {
      orig_bet_id: bet_id,
      cashout_id: co_id,
      amount: stake,
      min_payout: 1,
      event_state_sequence: 1,
      event_game_state: EventGameState::zeroed(),
   };
   let r = env.run_ix(fill_cashout_instruction(
      &co_data,
      bet,
      co,
      cashout_escrow_placeholder(),
      cashout_escrow_placeholder(),
      &mid,
   ));
   assert_ok_record_cu("self_fill/pregame_mode1_full", &r);
   assert_account_closed_or_system_empty(&env, &bet);
   assert_account_closed_or_system_empty(&env, &co);
   assert_eq!(read_open_total_payout(&env, &mm.encumbrance()), 0);
   assert_eq!(read_encumbrance(&env, &mm.encumbrance()), 0);
   assert_eq!(read_open_cashout_tickets(&env, &mm.encumbrance()), 0);
   let (seq, vseq) = read_seq_and_verified(&env, &mm.encumbrance());
   assert_eq!(seq, vseq);
   assert_eq!(seq, 2);
}
