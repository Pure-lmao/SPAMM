//! `fill_bet` coverage (success + representative failures).

use solana_instruction::AccountMeta;
use solana_program_error::ProgramError;
use solana_program_option::COption;
use mollusk_svm_programs_token::token;
use solana_pubkey::Pubkey;
use spl_associated_token_account_interface::address::get_associated_token_address_with_program_id;
use spl_token_interface::state::{Account as SplTokenAccount, AccountState, Mint};

use spamm_aggregator::constants::{MAX_NUMBER_OF_MMS, ODDS_SCALE};
use spamm_aggregator::errors::SpammError;
use spamm_aggregator::helpers::calc_potential_profit;
use spamm_aggregator::instructions::{
   FillBetIxData, FillParlayIxData, FillRfqBetIxData, FillRfqParlayIxData,
   FILL_BET_IX_DISCRIMINATOR,
};
use spamm_aggregator::state::{EventGameState, MarketId};
use crate::common::{
   admin, assert_bet_after_fill, assert_fill_bet_single_mm_economics, assert_ok_record_cu,
   assert_program_err, assert_spamm_err, bet_pda_for, config_pda, decode_bet, decode_parlay_bet,
   encumbrance_pda, event_id_soccer, event_id_soccer_n, fill_bet_instruction,
   fill_bet_metas_one_mm, fill_bet_netting_placeholder, fill_parlay_instruction,
   fill_rfq_bet_instruction, fill_rfq_parlay_instruction, FILL_BET_MM_ACCOUNTS,
   FILL_MM_GROUP_OFFSET, market_spread_pregame, mm_program_id, netting_pda_for_event,
   oracle_body_three_outcome, oracle_body_two_outcome, parlay_bet_pda_for, parlay_leg,
   parlay_legs_fill, parlay_legs_rfq, read_encumbrance, read_netting_kind_and_peak,
   read_token_balance, sign_rfq_bet_quote_with_salt, sign_rfq_parlay_quote_with_salt,
   system_owned_empty, user, user_collateral_ata, Env, MmKeys, RFQ_OFFER_EXPIRY,
};

fn run_fill_bet(
   env: &mut Env,
   bet_id: u64,
   market: spamm_aggregator::state::MarketId,
   side: u8,
   amount: u64,
   min_odds: u32,
   mm_netting: solana_pubkey::Pubkey,
) -> mollusk_svm::result::InstructionResult {
   let bet = bet_pda_for(&user(), bet_id);
   env.upsert(bet, system_owned_empty());
   let data = FillBetIxData {
      bet_id,
      market_id: market,
      side,
      amount,
      min_odds_scaled: min_odds,
      event_state_sequence: 1,
      event_game_state: EventGameState::zeroed(),
   };
   let ix = fill_bet_instruction(&data, bet, &market, mm_netting);
   env.run_ix(ix)
}

#[test]
fn fill_bet_one_mm_spread_success() {
   let mut env = Env::new();
   env.bootstrap_default_mm_spread();
   let mid = market_spread_pregame(event_id_soccer());
   let enc_pre = read_encumbrance(&env, &encumbrance_pda());
   let pre_u = read_token_balance(&env, &user_collateral_ata());
   let r = run_fill_bet(
      &mut env,
      crate::common::BET_ID_BASIC,
      mid,
      0,
      10_000_000,
      15_000,
      fill_bet_netting_placeholder(),
   );
   assert_ok_record_cu("fill_bet/1_mm/no_netting", &r);
   let bet = bet_pda_for(&user(), crate::common::BET_ID_BASIC);
   assert_bet_after_fill(&env, &bet, 10_000_000, 0);
   let odds_scaled = 20_000u32;
   assert_fill_bet_single_mm_economics(
      &env,
      &bet,
      mid,
      pre_u,
      enc_pre,
      odds_scaled,
   );
}

#[test]
fn fill_bet_aggregator_paused() {
   let mut env = Env::new();
   env.bootstrap_default_mm_spread();
   let pause = env.agg_ix(
      1,
      vec![0u8],
      vec![
         AccountMeta::new(admin(), true),
         AccountMeta::new(config_pda(), false),
         AccountMeta::new_readonly(solana_sdk_ids::system_program::ID, false),
      ],
   );
   assert!(env.run_ix(pause).program_result.is_ok());
   let mid = market_spread_pregame(event_id_soccer());
   let r = run_fill_bet(&mut env, 99, mid, 0, 10_000_000, 15_000, fill_bet_netting_placeholder());
   assert_spamm_err(&r, SpammError::ProgramPaused);
}

/// MM quotes below `min_odds_scaled`: every MM iteration `continue`s → `filled_amount == 0` → `NoQuotesAvailable`.
#[test]
fn fill_bet_min_odds_too_high_no_fill() {
   let mut env = Env::new();
   env.bootstrap_default_mm_spread();
   let mid = market_spread_pregame(event_id_soccer());
   let r = run_fill_bet(&mut env, 101, mid, 0, 10_000_000, 500_000_000, fill_bet_netting_placeholder());
   assert_spamm_err(&r, SpammError::NoQuotesAvailable);
}

#[test]
fn fill_bet_wrong_user_signer() {
   let mut env = Env::new();
   env.bootstrap_default_mm_spread();
   let mid = market_spread_pregame(event_id_soccer());
   let bet = bet_pda_for(&user(), 102);
   env.upsert(bet, system_owned_empty());
   let data = FillBetIxData {
      bet_id: 102,
      market_id: mid,
      side: 0,
      amount: 10_000_000,
      min_odds_scaled: 15_000,
      event_state_sequence: 1,
      event_game_state: EventGameState::zeroed(),
   };
   let mut metas = fill_bet_metas_one_mm(bet, &mid, fill_bet_netting_placeholder());
   metas[2] = AccountMeta::new_readonly(crate::common::wrong_signer(), true);
   let mut buf = vec![FILL_BET_IX_DISCRIMINATOR];
   let mut pay = [0u8; spamm_aggregator::instructions::FILL_BET_IX_DATA_LEN];
   data.write_wire(&mut pay).unwrap();
   buf.extend_from_slice(&pay);
   let ix = solana_instruction::Instruction::new_with_bytes(crate::common::agg_program_id(), &buf, metas);
   let r = env.run_ix(ix);
   assert_program_err(&r, ProgramError::IncorrectAuthority);
}

#[test]
fn fill_bet_invalid_sport_wire_byte_rejected() {
   let mut env = Env::new();
   env.bootstrap_default_mm_spread();
   let mid = market_spread_pregame(event_id_soccer());
   let bet = bet_pda_for(&user(), 818);
   env.upsert(bet, system_owned_empty());
   let data = FillBetIxData {
      bet_id: 818,
      market_id: mid,
      side: 0,
      amount: 1_000_000,
      min_odds_scaled: 15_000,
      event_state_sequence: 1,
      event_game_state: EventGameState::zeroed(),
   };
   let mut pay = [0u8; spamm_aggregator::instructions::FILL_BET_IX_DATA_LEN];
   data.write_wire(&mut pay).unwrap();
   // `EventId.sport` wire byte inside `MarketId` (after `bet_id` + `event` + `league`).
   pay[18] = 99;
   let mut buf = vec![FILL_BET_IX_DISCRIMINATOR];
   buf.extend_from_slice(&pay);
   let ix = solana_instruction::Instruction::new_with_bytes(
      crate::common::agg_program_id(),
      &buf,
      fill_bet_metas_one_mm(bet, &mid, fill_bet_netting_placeholder()),
   );
   let r = env.run_ix(ix);
   assert_spamm_err(&r, SpammError::NoQuotesAvailable);
}

#[test]
fn fill_bet_live_market_sequence_two_success() {
   let mut env = Env::new();
   let mut mid_live = market_spread_pregame(event_id_soccer());
   mid_live.is_pregame = false;
   let body = oracle_body_two_outcome(20_000, 20_000);
   let _ = env.bootstrap_mm_with_markets(&[(mid_live, body.as_slice())]);
   env.patch_event_state_sequence(&event_id_soccer(), 2);

   let enc_pre = read_encumbrance(&env, &encumbrance_pda());
   let pre_u = read_token_balance(&env, &user_collateral_ata());
   let bet = bet_pda_for(&user(), 920);
   env.upsert(bet, system_owned_empty());
   let data = FillBetIxData {
      bet_id: 920,
      market_id: mid_live,
      side: 0,
      amount: 3_000_000,
      min_odds_scaled: 15_000,
      event_state_sequence: 2,
      event_game_state: EventGameState::zeroed(),
   };
   let ix = fill_bet_instruction(&data, bet, &mid_live, fill_bet_netting_placeholder());
   let r = env.run_ix(ix);
   assert_ok_record_cu("fill_bet/1_mm/live_sequence_ok", &r);
   assert_bet_after_fill(&env, &bet, 3_000_000, 0);
   assert_fill_bet_single_mm_economics(
      &env,
      &bet,
      mid_live,
      pre_u,
      enc_pre,
      20_000u32,
   );
}

#[test]
fn fill_bet_live_spread_nets() {
   let mut env = Env::new();
   let eid = event_id_soccer();
   let mut mid_live = market_spread_pregame(eid);
   mid_live.is_pregame = false;
   let body = oracle_body_two_outcome(20_000, 20_000);
   let _ = env.bootstrap_mm_with_markets(&[(mid_live, body.as_slice())]);
   env.create_netting_for_soccer_event();
   env.patch_event_state_sequence(&eid, 2);
   let np = netting_pda_for_event(&eid);
   let enc_pre = read_encumbrance(&env, &encumbrance_pda());
   let bet = bet_pda_for(&user(), 921);
   env.upsert(bet, system_owned_empty());
   let data = FillBetIxData {
      bet_id: 921,
      market_id: mid_live,
      side: 0,
      amount: 3_000_000,
      min_odds_scaled: 15_000,
      event_state_sequence: 2,
      event_game_state: EventGameState::zeroed(),
   };
   let r = env.run_ix(fill_bet_instruction(&data, bet, &mid_live, np));
   assert_ok_record_cu("fill_bet/1_mm/live_nets", &r);
   let b = decode_bet(&env, &bet);
   assert!(b.fillers[0].is_potentially_netted);
   // Live (rollbackable) leg: every cell reserves at least the stake; the winning cell holds the
   // full payout, so the peak is stake + profit.
   let payout = 3_000_000 + calc_potential_profit(3_000_000, 20_000).unwrap();
   assert_eq!(read_encumbrance(&env, &encumbrance_pda()), enc_pre + payout as i64);
   assert_eq!(read_netting_kind_and_peak(&env, &np).1, payout);
}

#[test]
fn fill_bet_mm_accounts_not_multiple_of_nine() {
   let mut env = Env::new();
   env.bootstrap_default_mm_spread();
   let mid = market_spread_pregame(event_id_soccer());
   let bet = bet_pda_for(&user(), 103);
   env.upsert(bet, system_owned_empty());
   let data = FillBetIxData {
      bet_id: 103,
      market_id: mid,
      side: 0,
      amount: 10_000_000,
      min_odds_scaled: 15_000,
      event_state_sequence: 1,
      event_game_state: EventGameState::zeroed(),
   };
   let mut metas = fill_bet_metas_one_mm(bet, &mid, fill_bet_netting_placeholder());
   metas.pop();
   let mut buf = vec![FILL_BET_IX_DISCRIMINATOR];
   let mut pay = [0u8; spamm_aggregator::instructions::FILL_BET_IX_DATA_LEN];
   data.write_wire(&mut pay).unwrap();
   buf.extend_from_slice(&pay);
   let ix = solana_instruction::Instruction::new_with_bytes(crate::common::agg_program_id(), &buf, metas);
   let r = env.run_ix(ix);
   assert_program_err(&r, ProgramError::NotEnoughAccountKeys);
}

#[test]
fn fill_bet_duplicate_mm_program_in_tail() {
   let mut env = Env::new();
   env.bootstrap_default_mm_spread();
   let mid = market_spread_pregame(event_id_soccer());
   let bet = bet_pda_for(&user(), 104);
   env.upsert(bet, system_owned_empty());
   let data = FillBetIxData {
      bet_id: 104,
      market_id: mid,
      side: 0,
      amount: 10_000_000,
      min_odds_scaled: 15_000,
      event_state_sequence: 1,
      event_game_state: EventGameState::zeroed(),
   };
   let mut metas = fill_bet_metas_one_mm(bet, &mid, fill_bet_netting_placeholder());
   let tail = metas[FILL_MM_GROUP_OFFSET..].to_vec();
   metas.extend(tail);
   let mut buf = vec![FILL_BET_IX_DISCRIMINATOR];
   let mut pay = [0u8; spamm_aggregator::instructions::FILL_BET_IX_DATA_LEN];
   data.write_wire(&mut pay).unwrap();
   buf.extend_from_slice(&pay);
   let ix = solana_instruction::Instruction::new_with_bytes(crate::common::agg_program_id(), &buf, metas);
   let r = env.run_ix(ix);
   assert_program_err(&r, ProgramError::InvalidInstructionData);
}

#[test]
fn fill_bet_pregame_sequence_mismatch() {
   let mut env = Env::new();
   env.bootstrap_default_mm_spread();
   let mid = market_spread_pregame(event_id_soccer());
   let bet = bet_pda_for(&user(), 105);
   env.upsert(bet, system_owned_empty());
   let data = FillBetIxData {
      bet_id: 105,
      market_id: mid,
      side: 0,
      amount: 10_000_000,
      min_odds_scaled: 15_000,
      event_state_sequence: 2,
      event_game_state: EventGameState::zeroed(),
   };
   let ix = fill_bet_instruction(&data, bet, &mid, fill_bet_netting_placeholder());
   let r = env.run_ix(ix);
   assert_program_err(&r, ProgramError::InvalidInstructionData);
}

#[test]
fn fill_bet_wrong_user_collateral_owner() {
   let mut env = Env::new();
   env.bootstrap_default_mm_spread();
   let mid = market_spread_pregame(event_id_soccer());
   let bet = bet_pda_for(&user(), 106);
   env.upsert(bet, system_owned_empty());
   let data = FillBetIxData {
      bet_id: 106,
      market_id: mid,
      side: 0,
      amount: 10_000_000,
      min_odds_scaled: 15_000,
      event_state_sequence: 1,
      event_game_state: EventGameState::zeroed(),
   };
   let mut metas = fill_bet_metas_one_mm(bet, &mid, fill_bet_netting_placeholder());
   let bad_ata = crate::common::mm_collateral_ata();
   metas[3] = AccountMeta::new(bad_ata, false);
   let mut buf = vec![FILL_BET_IX_DISCRIMINATOR];
   let mut pay = [0u8; spamm_aggregator::instructions::FILL_BET_IX_DATA_LEN];
   data.write_wire(&mut pay).unwrap();
   buf.extend_from_slice(&pay);
   let ix = solana_instruction::Instruction::new_with_bytes(crate::common::agg_program_id(), &buf, metas);
   let r = env.run_ix(ix);
   assert_program_err(&r, ProgramError::IncorrectAuthority);
}

#[test]
fn fill_bet_wrong_user_collateral_mint() {
   let mut env = Env::new();
   env.bootstrap_default_mm_spread();
   let mid = market_spread_pregame(event_id_soccer());
   let wrong_mint_key = Pubkey::new_unique();
   let wrong_mint_acct = token::create_account_for_mint(Mint {
      mint_authority: COption::Some(admin()),
      supply: 0,
      decimals: 6,
      is_initialized: true,
      freeze_authority: COption::None,
   });
   env.upsert(wrong_mint_key, wrong_mint_acct);
   let wrong_ata = get_associated_token_address_with_program_id(&user(), &wrong_mint_key, &token::ID);
   let wrong_tok_acct = token::create_account_for_token_account(SplTokenAccount {
      mint: wrong_mint_key,
      owner: user(),
      amount: 50_000_000_000_000,
      delegate: COption::None,
      state: AccountState::Initialized,
      is_native: COption::None,
      delegated_amount: 0,
      close_authority: COption::None,
   });
   env.upsert(wrong_ata, wrong_tok_acct);

   let bet = bet_pda_for(&user(), 816);
   env.upsert(bet, system_owned_empty());
   let data = FillBetIxData {
      bet_id: 816,
      market_id: mid,
      side: 0,
      amount: 10_000_000,
      min_odds_scaled: 15_000,
      event_state_sequence: 1,
      event_game_state: EventGameState::zeroed(),
   };
   let mut metas = fill_bet_metas_one_mm(bet, &mid, fill_bet_netting_placeholder());
   metas[3] = AccountMeta::new(wrong_ata, false);
   let mut buf = vec![FILL_BET_IX_DISCRIMINATOR];
   let mut pay = [0u8; spamm_aggregator::instructions::FILL_BET_IX_DATA_LEN];
   data.write_wire(&mut pay).unwrap();
   buf.extend_from_slice(&pay);
   let ix = solana_instruction::Instruction::new_with_bytes(crate::common::agg_program_id(), &buf, metas);
   let r = env.run_ix(ix);
   assert_program_err(&r, ProgramError::InvalidAccountData);
}

#[test]
fn fill_bet_with_netting_line_m4() {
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
   let np = netting_pda_for_event(&eid);
   let odds = 20_000u32;

   let enc0 = read_encumbrance(&env, &encumbrance_pda());
   let r = run_fill_bet(
      &mut env,
      crate::common::BET_ID_NET_A,
      mid,
      0,
      8_000_000,
      15_000,
      np,
   );
   assert_ok_record_cu("fill_bet/1_mm/netting_m4", &r);
   assert_bet_after_fill(&env, &bet_pda_for(&user(), crate::common::BET_ID_NET_A), 8_000_000, 0);
   let b1 = decode_bet(&env, &bet_pda_for(&user(), crate::common::BET_ID_NET_A));
   assert!(b1.fillers[0].is_potentially_netted);
   let p8 = 8_000_000 + calc_potential_profit(8_000_000, odds).unwrap();
   assert_eq!(read_encumbrance(&env, &encumbrance_pda()), enc0 + p8 as i64);
   assert_eq!(read_netting_kind_and_peak(&env, &np).1, p8);

   let enc1 = read_encumbrance(&env, &encumbrance_pda());
   let r2 = run_fill_bet(
      &mut env,
      crate::common::BET_ID_NET_B,
      mid,
      0,
      6_000_000,
      15_000,
      np,
   );
   assert_ok_record_cu("fill_bet/1_mm/netting_m4_accumulate", &r2);
   assert_bet_after_fill(&env, &bet_pda_for(&user(), crate::common::BET_ID_NET_B), 6_000_000, 0);
   let b2 = decode_bet(&env, &bet_pda_for(&user(), crate::common::BET_ID_NET_B));
   assert!(b2.fillers[0].is_potentially_netted);
   let p6 = 6_000_000 + calc_potential_profit(6_000_000, odds).unwrap();
   assert_eq!(read_encumbrance(&env, &encumbrance_pda()), enc1 + p6 as i64);
   assert_eq!(read_netting_kind_and_peak(&env, &np).1, p8 + p6);
}

#[test]
fn fill_bet_netting_m4_offset_opposing_sides() {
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

   let np = netting_pda_for_event(&eid);
   let odds = 20_000u32;
   let enc0 = read_encumbrance(&env, &encumbrance_pda());

   let r1 = run_fill_bet(&mut env, 710, mid, 0, 5_000_000, 15_000, np);
   assert!(r1.program_result.is_ok(), "{:?}", r1);
   assert_bet_after_fill(&env, &bet_pda_for(&user(), 710), 5_000_000, 0);
   let b1 = decode_bet(&env, &bet_pda_for(&user(), 710));
   let p5 = 5_000_000 + calc_potential_profit(5_000_000, odds).unwrap();
   assert_eq!(read_encumbrance(&env, &encumbrance_pda()), enc0 + p5 as i64);
   assert_eq!(read_netting_kind_and_peak(&env, &np).1, p5);
   assert!(b1.fillers[0].is_potentially_netted);

   let r2 = run_fill_bet(&mut env, 711, mid, 1, 4_000_000, 15_000, np);
   assert_ok_record_cu("fill_bet/1_mm/netting_m4_offset", &r2);
   assert_bet_after_fill(&env, &bet_pda_for(&user(), 711), 4_000_000, 1);
   let b2 = decode_bet(&env, &bet_pda_for(&user(), 711));
   assert_eq!(
      read_encumbrance(&env, &encumbrance_pda()),
      enc0 + p5 as i64,
      "hedge does not raise peak: side-1 payout (8M) and cancel refund (9M) stay below side-0 payout"
   );
   assert_eq!(read_netting_kind_and_peak(&env, &np).1, p5);
   assert!(b2.fillers[0].is_potentially_netted);
}

#[test]
fn fill_bet_netting_rejects_mismatched_period_pda() {
   let mut env = Env::new();
   let eid = event_id_soccer();
   let mid = MarketId {
      event_id: eid,
      player: 0,
      mkt: 1,
      period: 2,
      is_pregame: true,
      operator: crate::common::fixtures::market_operator(),
      mint: crate::common::fixtures::mint_pubkey(),
   };
   let body = oracle_body_three_outcome(20_000, 20_000, 20_000);
   let _ = env.bootstrap_mm_with_markets(&[(mid, body.as_slice())]);
   env.create_netting_for_soccer_event();
   let r = run_fill_bet(&mut env, 720, mid, 0, 5_000_000, 15_000, netting_pda_for_event(&eid));
   assert_spamm_err(&r, SpammError::NoQuotesAvailable);
}

#[test]
fn fill_bet_netting_first_half_ah() {
   let mut env = Env::new();
   let eid = event_id_soccer();
   let mid = MarketId {
      event_id: eid,
      player: 0,
      mkt: 400,
      period: 2,
      is_pregame: true,
      operator: crate::common::fixtures::market_operator(),
      mint: crate::common::fixtures::mint_pubkey(),
   };
   let body = oracle_body_two_outcome(20_000, 20_000);
   let _ = env.bootstrap_mm_with_markets(&[(mid, body.as_slice())]);
   let np = env.create_netting_for_event_kind(
      &MmKeys::default_mm(),
      &eid,
      2,
      spamm_aggregator::state::NettingKind::FixedScorelineGrid,
   );
   let enc0 = read_encumbrance(&env, &encumbrance_pda());
   let r = run_fill_bet(&mut env, 722, mid, 0, 5_000_000, 15_000, np);
   assert!(r.program_result.is_ok(), "{:?}", r);
   let b = decode_bet(&env, &bet_pda_for(&user(), 722));
   assert!(b.fillers[0].is_potentially_netted);
   let p = 5_000_000 + calc_potential_profit(5_000_000, 20_000).unwrap();
   assert_eq!(read_encumbrance(&env, &encumbrance_pda()), enc0 + p as i64);
   assert_eq!(read_netting_kind_and_peak(&env, &np).1, p);
}

#[test]
fn fill_bet_netting_skips_player_market() {
   let mut env = Env::new();
   let eid = event_id_soccer();
   let mid = MarketId {
      event_id: eid,
      player: 1,
      mkt: 200,
      period: 1,
      is_pregame: true,
      operator: crate::common::fixtures::market_operator(),
      mint: crate::common::fixtures::mint_pubkey(),
   };
   let body = oracle_body_two_outcome(20_000, 20_000);
   let _ = env.bootstrap_mm_with_markets(&[(mid, body.as_slice())]);
   env.create_netting_for_soccer_event();
   let enc0 = read_encumbrance(&env, &encumbrance_pda());
   let r = run_fill_bet(&mut env, 721, mid, 0, 5_000_000, 15_000, netting_pda_for_event(&eid));
   assert!(r.program_result.is_ok(), "{:?}", r);
   let b = decode_bet(&env, &bet_pda_for(&user(), 721));
   assert!(!b.fillers[0].is_potentially_netted);
   let payout = (5_000_000 + calc_potential_profit(5_000_000, 20_000).unwrap()) as i64;
   assert_eq!(read_encumbrance(&env, &encumbrance_pda()), enc0 + payout);
}

#[test]
fn fill_bet_amount_zero_rejected() {
   let mut env = Env::new();
   env.bootstrap_default_mm_spread();
   let mid = market_spread_pregame(event_id_soccer());
   let r = run_fill_bet(&mut env, 800, mid, 0, 0, 15_000, fill_bet_netting_placeholder());
   assert_program_err(&r, ProgramError::InvalidInstructionData);
}

#[test]
fn fill_bet_amount_below_min_rejected() {
   let mut env = Env::new();
   env.bootstrap_default_mm_spread();
   let mid = market_spread_pregame(event_id_soccer());
   let r = run_fill_bet(
      &mut env,
      803,
      mid,
      0,
      99_999,
      15_000,
      fill_bet_netting_placeholder(),
   );
   assert_program_err(&r, ProgramError::InvalidInstructionData);
}

#[test]
fn fill_bet_min_odds_at_scale_rejected() {
   let mut env = Env::new();
   env.bootstrap_default_mm_spread();
   let mid = market_spread_pregame(event_id_soccer());
   let r = run_fill_bet(
      &mut env,
      801,
      mid,
      0,
      1_000_000,
      ODDS_SCALE as u32,
      fill_bet_netting_placeholder(),
   );
   assert_program_err(&r, ProgramError::InvalidInstructionData);
}

#[test]
fn fill_bet_side_invalid_rejected() {
   let mut env = Env::new();
   env.bootstrap_default_mm_spread();
   let mid = market_spread_pregame(event_id_soccer());
   let r = run_fill_bet(&mut env, 802, mid, 3, 1_000_000, 15_000, fill_bet_netting_placeholder());
   assert_program_err(&r, ProgramError::InvalidInstructionData);
}

#[test]
fn fill_bet_side_two_wrong_mkt_rejected() {
   let mut env = Env::new();
   env.bootstrap_default_mm_spread();
   let mid = market_spread_pregame(event_id_soccer());
   let r = run_fill_bet(&mut env, 803, mid, 2, 1_000_000, 15_000, fill_bet_netting_placeholder());
   assert_program_err(&r, ProgramError::InvalidInstructionData);
}

#[test]
fn fill_bet_event_state_sequence_zero_rejected() {
   let mut env = Env::new();
   env.bootstrap_default_mm_spread();
   let mid = market_spread_pregame(event_id_soccer());
   let bet = bet_pda_for(&user(), 804);
   env.upsert(bet, system_owned_empty());
   let data = FillBetIxData {
      bet_id: 804,
      market_id: mid,
      side: 0,
      amount: 1_000_000,
      min_odds_scaled: 15_000,
      event_state_sequence: 0,
      event_game_state: EventGameState::zeroed(),
   };
   let r = env.run_ix(fill_bet_instruction(&data, bet, &mid, fill_bet_netting_placeholder()));
   assert_program_err(&r, ProgramError::InvalidInstructionData);
}

#[test]
fn fill_bet_live_market_sequence_one_rejected() {
   let mut env = Env::new();
   let mut mid_live = market_spread_pregame(event_id_soccer());
   mid_live.is_pregame = false;
   let body = oracle_body_two_outcome(20_000, 20_000);
   let _ = env.bootstrap_mm_with_markets(&[(mid_live, body.as_slice())]);
   let bet = bet_pda_for(&user(), 805);
   env.upsert(bet, system_owned_empty());
   let data = FillBetIxData {
      bet_id: 805,
      market_id: mid_live,
      side: 0,
      amount: 1_000_000,
      min_odds_scaled: 15_000,
      event_state_sequence: 1,
      event_game_state: EventGameState::zeroed(),
   };
   let r = env.run_ix(fill_bet_instruction(&data, bet, &mid_live, fill_bet_netting_placeholder()));
   assert_program_err(&r, ProgramError::InvalidInstructionData);
}

#[test]
fn fill_bet_no_mm_accounts_rejected() {
   let mut env = Env::new();
   env.bootstrap_default_mm_spread();
   let mid = market_spread_pregame(event_id_soccer());
   let bet = bet_pda_for(&user(), 806);
   env.upsert(bet, system_owned_empty());
   let data = FillBetIxData {
      bet_id: 806,
      market_id: mid,
      side: 0,
      amount: 1_000_000,
      min_odds_scaled: 15_000,
      event_state_sequence: 1,
      event_game_state: EventGameState::zeroed(),
   };
   let mut buf = vec![FILL_BET_IX_DISCRIMINATOR];
   let mut pay = [0u8; spamm_aggregator::instructions::FILL_BET_IX_DATA_LEN];
   data.write_wire(&mut pay).unwrap();
   buf.extend_from_slice(&pay);
   // All 11 fixed accounts, zero MM groups.
   let mut metas =
      crate::common::fill_bet_metas_one_mm(bet, &mid, fill_bet_netting_placeholder());
   metas.truncate(FILL_MM_GROUP_OFFSET);
   let ix = solana_instruction::Instruction::new_with_bytes(crate::common::agg_program_id(), &buf, metas);
   let r = env.run_ix(ix);
   assert_program_err(&r, ProgramError::NotEnoughAccountKeys);
}

#[test]
fn fill_bet_too_many_mm_groups_rejected() {
   let mut env = Env::new();
   env.bootstrap_default_mm_spread();
   let mid = market_spread_pregame(event_id_soccer());
   let bet = bet_pda_for(&user(), 807);
   env.upsert(bet, system_owned_empty());
   let data = FillBetIxData {
      bet_id: 807,
      market_id: mid,
      side: 0,
      amount: 1_000_000,
      min_odds_scaled: 15_000,
      event_state_sequence: 1,
      event_game_state: EventGameState::zeroed(),
   };
   let mut metas = fill_bet_metas_one_mm(bet, &mid, fill_bet_netting_placeholder());
   let group = metas[FILL_MM_GROUP_OFFSET..FILL_MM_GROUP_OFFSET + FILL_BET_MM_ACCOUNTS].to_vec();
   assert_eq!(MAX_NUMBER_OF_MMS, 5);
   for _ in 0..5 {
      metas.extend(group.clone());
   }
   let mut buf = vec![FILL_BET_IX_DISCRIMINATOR];
   let mut pay = [0u8; spamm_aggregator::instructions::FILL_BET_IX_DATA_LEN];
   data.write_wire(&mut pay).unwrap();
   buf.extend_from_slice(&pay);
   let ix = solana_instruction::Instruction::new_with_bytes(crate::common::agg_program_id(), &buf, metas);
   let r = env.run_ix(ix);
   assert_program_err(&r, ProgramError::NotEnoughAccountKeys);
}

#[test]
fn fill_bet_truncated_ix_data_rejected() {
   let mut env = Env::new();
   env.bootstrap_default_mm_spread();
   let mid = market_spread_pregame(event_id_soccer());
   let bet = bet_pda_for(&user(), 808);
   env.upsert(bet, system_owned_empty());
   let ix = solana_instruction::Instruction::new_with_bytes(
      crate::common::agg_program_id(),
      &[FILL_BET_IX_DISCRIMINATOR, 1, 2, 3],
      fill_bet_metas_one_mm(bet, &mid, fill_bet_netting_placeholder()),
   );
   let r = env.run_ix(ix);
   assert_program_err(&r, ProgramError::InvalidInstructionData);
}

#[test]
fn fill_bet_feepayer_not_signer_rejected() {
   let mut env = Env::new();
   env.bootstrap_default_mm_spread();
   let mid = market_spread_pregame(event_id_soccer());
   let bet = bet_pda_for(&user(), 809);
   env.upsert(bet, system_owned_empty());
   let data = FillBetIxData {
      bet_id: 809,
      market_id: mid,
      side: 0,
      amount: 1_000_000,
      min_odds_scaled: 15_000,
      event_state_sequence: 1,
      event_game_state: EventGameState::zeroed(),
   };
   let mut metas = fill_bet_metas_one_mm(bet, &mid, fill_bet_netting_placeholder());
   metas[0] = AccountMeta::new(crate::common::bet_feepayer(), false);
   let mut buf = vec![FILL_BET_IX_DISCRIMINATOR];
   let mut pay = [0u8; spamm_aggregator::instructions::FILL_BET_IX_DATA_LEN];
   data.write_wire(&mut pay).unwrap();
   buf.extend_from_slice(&pay);
   let ix = solana_instruction::Instruction::new_with_bytes(crate::common::agg_program_id(), &buf, metas);
   let r = env.run_ix(ix);
   assert_program_err(&r, ProgramError::MissingRequiredSignature);
}

#[test]
fn fill_bet_partial_fill_clips_to_mm_max() {
   let mut env = Env::new();
   env.bootstrap_default_mm_spread();
   let mid = market_spread_pregame(event_id_soccer());
   let r = run_fill_bet(
      &mut env,
      880,
      mid,
      0,
      150_000_000,
      15_000,
      fill_bet_netting_placeholder(),
   );
   assert_ok_record_cu("fill_bet/partial", &r);
   let bet = bet_pda_for(&user(), 880);
   let b = decode_bet(&env, &bet);
   assert!(b.amount < 150_000_000, "MM max_amount should clip the request");
   assert_eq!(b.num_fillers, 1);
}

/// MM `fill_bet_quote` takes exactly 9 accounts (user, mm_info signer, market_data, event_state,
/// mm_config, mm_token_account, liability, mint, token_program).
fn fill_bet_quote_stub_metas(config: AccountMeta) -> Vec<AccountMeta> {
   let ro = |pk| AccountMeta::new_readonly(pk, false);
   vec![
      ro(user()),
      config,
      ro(user()),
      ro(user()),
      ro(user()),
      ro(user()),
      ro(user()),
      ro(user()),
      ro(user()),
   ]
}

#[test]
fn fill_bet_quote_rejects_invalid_config_pda() {
   let mut env = Env::new();
   let ix = env.mm_ix(
      spamm_aggregator::state::FILL_BET_QUOTE_IX_DISCRIMINATOR,
      vec![],
      fill_bet_quote_stub_metas(AccountMeta::new_readonly(user(), true)),
   );
   let r = env.run_ix(ix);
   assert_program_err(&r, ProgramError::InvalidAccountOwner);
}

#[test]
fn fill_bet_quote_rejects_unsigned_config_pda() {
   let mut env = Env::new();
   let ix = env.mm_ix(
      spamm_aggregator::state::FILL_BET_QUOTE_IX_DISCRIMINATOR,
      vec![],
      fill_bet_quote_stub_metas(AccountMeta::new_readonly(config_pda(), false)),
   );
   let r = env.run_ix(ix);
   assert_program_err(&r, ProgramError::MissingRequiredSignature);
}

#[test]
fn fill_frontend_tracking_and_signer_modes() {
   let mut env = Env::new();
   let m1 = market_spread_pregame(event_id_soccer());
   let m2 = market_spread_pregame(event_id_soccer_n(2));
   let body = oracle_body_two_outcome(20_000, 20_000);
   env.bootstrap_mm_with_markets(&[(m1, body.as_slice()), (m2, body.as_slice())]);

   // Off-curve PDA address used as non-signer tracking-only frontend (never passed to MM).
   let (off_curve_tracking, _) = Pubkey::find_program_address(&[b"tracking-fe"], &config_pda());
   let signer_frontend = Pubkey::new_unique();
   env.upsert(off_curve_tracking, system_owned_empty());
   env.upsert(signer_frontend, system_owned_empty());

   // 1. fill_bet with non-signer off-curve tracking frontend.
   let bet1 = bet_pda_for(&user(), 9901);
   env.upsert(bet1, system_owned_empty());
   let fill1 = FillBetIxData {
      bet_id: 9901,
      market_id: m1,
      side: 0,
      amount: 2_000_000,
      min_odds_scaled: 15_000,
      event_state_sequence: 1,
      event_game_state: EventGameState::zeroed(),
   };
   let mut ix1 = fill_bet_instruction(&fill1, bet1, &m1, fill_bet_netting_placeholder());
   ix1.accounts[1] = AccountMeta::new_readonly(off_curve_tracking, false);
   assert!(env.run_ix(ix1).program_result.is_ok());
   assert_eq!(decode_bet(&env, &bet1).frontend.as_ref(), off_curve_tracking.as_ref());

   // 2. fill_bet with signed frontend.
   let bet2 = bet_pda_for(&user(), 9902);
   env.upsert(bet2, system_owned_empty());
   let fill2 = FillBetIxData { bet_id: 9902, ..fill1 };
   let mut ix2 = fill_bet_instruction(&fill2, bet2, &m1, fill_bet_netting_placeholder());
   ix2.accounts[1] = AccountMeta::new_readonly(signer_frontend, true);
   assert!(env.run_ix(ix2).program_result.is_ok());
   assert_eq!(decode_bet(&env, &bet2).frontend.as_ref(), signer_frontend.as_ref());

   // 3. fill_parlay with non-signer off-curve tracking frontend.
   let p1 = parlay_bet_pda_for(&user(), 9903);
   env.upsert(p1, system_owned_empty());
   let l0 = parlay_leg(m1, 0, 1, EventGameState::zeroed());
   let l1 = parlay_leg(m2, 1, 1, EventGameState::zeroed());
   let p_data = FillParlayIxData {
      bet_id: 9903,
      amount: 2_000_000,
      min_odds_scaled: 15_000,
      num_legs: 2,
      legs: parlay_legs_fill(&[l0, l1]),
   };
   let mut ix3 = fill_parlay_instruction(&p_data, p1, &[m1, m2]);
   ix3.accounts[1] = AccountMeta::new_readonly(off_curve_tracking, false);
   assert!(env.run_ix(ix3).program_result.is_ok());
   assert_eq!(decode_parlay_bet(&env, &p1).frontend.as_ref(), off_curve_tracking.as_ref());

   // 4. fill_rfq_bet with non-signer off-curve tracking frontend.
   let bet4 = bet_pda_for(&user(), 9904);
   env.upsert(bet4, system_owned_empty());
   let gs = EventGameState::zeroed();
   let sig4 = sign_rfq_bet_quote_with_salt(
      &user(),
      &mm_program_id(),
      9904,
      &m1,
      &gs,
      1,
      0,
      4_000_000,
      20_000,
      RFQ_OFFER_EXPIRY,
      9904,
   );
   let rfq4 = FillRfqBetIxData {
      bet_id: 9904,
      market_id: m1,
      side: 0,
      amount: 2_000_000,
      event_state_sequence: 1,
      event_game_state: gs,
      max_stake: 4_000_000,
      odds_scaled: 20_000,
      offer_expiry: RFQ_OFFER_EXPIRY,
      maker_salt: 9904,
   };
   let mut ix4 = fill_rfq_bet_instruction(&rfq4, &sig4, bet4, &m1, fill_bet_netting_placeholder());
   ix4.accounts[1] = AccountMeta::new_readonly(off_curve_tracking, false);
   assert!(env.run_ix(ix4).program_result.is_ok());
   assert_eq!(decode_bet(&env, &bet4).frontend.as_ref(), off_curve_tracking.as_ref());

   // 5. fill_rfq_parlay with non-signer off-curve tracking frontend.
   let p5 = parlay_bet_pda_for(&user(), 9905);
   env.upsert(p5, system_owned_empty());
   let ql = [l0.with_odds(20_000), l1.with_odds(20_000)];
   let table = parlay_legs_rfq(&ql);
   let sig5 = sign_rfq_parlay_quote_with_salt(
      &user(),
      &mm_program_id(),
      9905,
      2,
      &table[..2],
      4_000_000,
      40_000,
      RFQ_OFFER_EXPIRY,
      9905,
   );
   let rfq5 = FillRfqParlayIxData {
      bet_id: 9905,
      amount: 2_000_000,
      max_stake: 4_000_000,
      odds_scaled: 40_000,
      offer_expiry: RFQ_OFFER_EXPIRY,
      maker_salt: 9905,
      num_legs: 2,
      legs: Box::new(table),
   };
   let mut ix5 = fill_rfq_parlay_instruction(&rfq5, &sig5, p5);
   ix5.accounts[1] = AccountMeta::new_readonly(off_curve_tracking, false);
   assert!(env.run_ix(ix5).program_result.is_ok());
   assert_eq!(decode_parlay_bet(&env, &p5).frontend.as_ref(), off_curve_tracking.as_ref());
}
