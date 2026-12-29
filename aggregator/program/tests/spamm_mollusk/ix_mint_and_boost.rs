//! Per-market mint checks and one boosted single (pay the issuer top-up at settle).

use solana_instruction::{AccountMeta, Instruction};
use solana_program_error::ProgramError;
use solana_program_option::COption;
use solana_pubkey::Pubkey;

use mollusk_svm_programs_token::token;
use spl_token_interface::state::Mint;

use spamm_aggregator::constants::{
   FREEBET_REINSTATE_SECS, MAX_BOOST_BPS, MAX_PROMO_ALLOWED_MMS, MAX_PROMO_ALLOWED_OPERATORS,
};
use spamm_aggregator::helpers::calc_potential_profit;
use spamm_aggregator::instructions::{
   BOOSTED_FILL_PARLAY_IX_DISCRIMINATOR, BOOSTED_FILL_RFQ_BET_IX_DISCRIMINATOR,
   BOOSTED_FILL_RFQ_PARLAY_IX_DISCRIMINATOR, FillBetIxData, FillParlayIxData,
   FillRfqBetIxData, FillRfqParlayIxData, ISSUE_BOOST_IX_DISCRIMINATOR,
   REVOKE_BOOST_IX_DISCRIMINATOR, SETTLE_BOOSTED_BET_IX_DISCRIMINATOR,
   SETTLE_BOOSTED_PARLAY_IX_DISCRIMINATOR, FILL_RFQ_BET_IX_DATA_LEN,
};
use spamm_aggregator::state::account_bet::BetResult;
use spamm_aggregator::state::{
   BoostAccountData, EventGameState, PromoState, IssueBoostIxData, BOOST_ACCOUNT_SEED,
   FREEBET_ACCOUNT_SEED, ISSUE_BOOST_IX_HEADER_LEN,
};

use crate::common::{
   admin, agg_program_id, assert_account_closed_or_system_empty, assert_ok_record_cu,
   assert_program_err, bet_pda_for, clock_sysvar_pubkey, config_pda,
   create_promo_issuer_ata_instruction, decode_bet, encumbrance_pda, event_id_soccer,
   event_id_soccer_b, fill_bet_metas_one_mm, fill_bet_netting_placeholder,
   fill_parlay_instruction, fill_parlay_metas, fill_rfq_bet_metas, fill_rfq_parlay_metas_for,
   grade_parlay_via_results, init_freebet_issuer_instruction, issue_freebet_instruction,
   issuer_ata, issuer_auth, issuer_pda, liability_token_ata, market_soccer_ft_pregame,
   market_spread_pregame, mint_pubkey, mm_config_pda, mm_program_id, oracle_body_three_outcome,
   oracle_body_two_outcome, parlay_bet_pda_for, parlay_leg, parlay_legs_fill, parlay_legs_rfq,
   post_result_for_market, read_encumbrance, read_token_balance, rent_sysvar_pubkey,
   rich_signer_account, sign_rfq_bet_quote, sign_rfq_parlay_quote, system_owned_empty,
   uniform_parlay_combined_odds, user, user_collateral_ata, Env, MmKeys, FREEBET_EXPIRY,
   FREEBET_ID_BASIC, RFQ_MAKER_SALT, RFQ_OFFER_EXPIRY, USER_COLLATERAL_TOKENS,
};

const STAKE: u64 = 10_000_000;
const BOOST_ID: u32 = 3;

fn boost_pda() -> Pubkey {
   Pubkey::find_program_address(
      &[
         BOOST_ACCOUNT_SEED,
         issuer_auth().as_ref(),
         mint_pubkey().as_ref(),
         &BOOST_ID.to_le_bytes(),
      ],
      &agg_program_id(),
   )
   .0
}

fn issue_boost_instruction() -> Instruction {
   let parsed = IssueBoostIxData {
      boost_id: BOOST_ID,
      expiry: FREEBET_EXPIRY,
      max_stake: STAKE,
      min_odds_scaled: 10_000,
      max_odds_scaled: 50_000,
      boost_bps: 10_000,
      min_legs: 1,
      num_mms: 0,
      num_operators: 0,
      allowed_mms: [pinocchio::Address::default(); MAX_PROMO_ALLOWED_MMS],
      allowed_operators: [pinocchio::Address::default(); MAX_PROMO_ALLOWED_OPERATORS],
   };
   let mut body = vec![0u8; ISSUE_BOOST_IX_HEADER_LEN];
   parsed.write_wire(&mut body).expect("issue boost wire");
   let mut buf = vec![ISSUE_BOOST_IX_DISCRIMINATOR];
   buf.extend_from_slice(&body);
   let sys = mollusk_svm::program::keyed_account_for_system_program().0;
   Instruction::new_with_bytes(
      agg_program_id(),
      &buf,
      vec![
         AccountMeta::new(issuer_auth(), true),
         AccountMeta::new(issuer_pda(), false),
         AccountMeta::new_readonly(user(), false),
         AccountMeta::new(boost_pda(), false),
         AccountMeta::new_readonly(mint_pubkey(), false),
         AccountMeta::new_readonly(rent_sysvar_pubkey(), false),
         AccountMeta::new_readonly(sys, false),
         AccountMeta::new_readonly(clock_sysvar_pubkey(), false),
      ],
   )
}

fn boosted_fill_instruction(data: &FillBetIxData, bet: Pubkey, market: &spamm_aggregator::state::MarketId) -> Instruction {
   let mut payload = [0u8; spamm_aggregator::instructions::FILL_BET_IX_DATA_LEN];
   data.write_wire(&mut payload).expect("fill bet wire");
   let mut buf = vec![spamm_aggregator::instructions::BOOSTED_FILL_BET_IX_DISCRIMINATOR];
   buf.extend_from_slice(&BOOST_ID.to_le_bytes());
   buf.extend_from_slice(&payload);
   let mut metas = fill_bet_metas_one_mm(bet, market, fill_bet_netting_placeholder());
   metas.splice(
      4..4,
      [
         AccountMeta::new_readonly(issuer_pda(), false),
         AccountMeta::new_readonly(issuer_ata(), false),
         AccountMeta::new(boost_pda(), false),
      ],
   );
   Instruction::new_with_bytes(agg_program_id(), &buf, metas)
}

fn settle_boosted_instruction(bet: Pubkey, result_pda: Pubkey) -> Instruction {
   let sys = solana_sdk_ids::system_program::ID;
   let metas = vec![
      AccountMeta::new(user(), true),
      AccountMeta::new(bet, false),
      AccountMeta::new(crate::common::bet_feepayer(), false),
      AccountMeta::new_readonly(user(), false),
      AccountMeta::new(user_collateral_ata(), false),
      AccountMeta::new(issuer_auth(), false),
      AccountMeta::new(issuer_pda(), false),
      AccountMeta::new(issuer_ata(), false),
      AccountMeta::new(boost_pda(), false),
      AccountMeta::new_readonly(config_pda(), false),
      AccountMeta::new_readonly(agg_program_id(), false),
      AccountMeta::new_readonly(mint_pubkey(), false),
      AccountMeta::new_readonly(token::ID, false),
      AccountMeta::new_readonly(clock_sysvar_pubkey(), false),
      AccountMeta::new_readonly(result_pda, false),
      AccountMeta::new_readonly(sys, false),
      AccountMeta::new_readonly(mm_program_id(), false),
      AccountMeta::new_readonly(mm_config_pda(), false),
      AccountMeta::new(encumbrance_pda(), false),
      AccountMeta::new(liability_token_ata(), false),
      AccountMeta::new_readonly(sys, false),
   ];
   Instruction::new_with_bytes(agg_program_id(), &[SETTLE_BOOSTED_BET_IX_DISCRIMINATOR], metas)
}

fn bootstrap_boost(env: &mut Env, issuer_balance: u64) {
   env.upsert(issuer_auth(), rich_signer_account());
   env.upsert(issuer_pda(), system_owned_empty());
   env.upsert(issuer_ata(), system_owned_empty());
   env.upsert(boost_pda(), system_owned_empty());
   env.set_clock_unix_timestamp(1);
   assert!(env.run_ix(init_freebet_issuer_instruction()).program_result.is_ok());
   assert!(env.run_ix(create_promo_issuer_ata_instruction()).program_result.is_ok());
   if issuer_balance > 0 {
      env.patch_spl_token_balance(issuer_ata(), issuer_balance);
   }
   let r = env.run_ix(issue_boost_instruction());
   assert_ok_record_cu("issue_boost", &r);
}

fn fill_boosted(env: &mut Env, bet_id: u64) -> Pubkey {
   let mid = market_spread_pregame(event_id_soccer());
   let data = FillBetIxData {
      bet_id,
      market_id: mid,
      side: 0,
      amount: STAKE,
      min_odds_scaled: 15_000,
      event_state_sequence: 1,
      event_game_state: EventGameState::zeroed(),
   };
   let bet = bet_pda_for(&user(), bet_id);
   env.upsert(bet, system_owned_empty());
   let issuer_before = read_token_balance(env, &issuer_ata());
   let user_before = read_token_balance(env, &user_collateral_ata());
   let r = env.run_ix(boosted_fill_instruction(&data, bet, &mid));
   assert_ok_record_cu("boosted_fill_bet", &r);
   assert_eq!(read_token_balance(env, &issuer_ata()), issuer_before);
   assert_eq!(read_token_balance(env, &user_collateral_ata()), user_before - STAKE);
   bet
}

fn decode_boost(env: &Env) -> BoostAccountData {
   let acct = env.get_account(&boost_pda()).expect("boost pda");
   BoostAccountData::decode(&acct.data).expect("decode boost")
}

fn upsert_mint(env: &mut Env, key: Pubkey, decimals: u8) {
   env.upsert(
      key,
      token::create_account_for_mint(Mint {
         mint_authority: COption::Some(admin()),
         supply: 0,
         decimals,
         is_initialized: true,
         freeze_authority: COption::None,
      }),
   );
}

#[test]
fn netting_pda_differs_by_operator() {
   let eid = event_id_soccer();
   let other = Pubkey::new_from_array([0x44; 32]);
   let a = crate::common::netting_pda_for_event(&eid);
   let b = Pubkey::find_program_address(
      &[
         b"netting",
         mm_program_id().as_ref(),
         eid.as_wire_bytes().as_slice(),
         other.as_ref(),
         mint_pubkey().as_ref(),
      ],
      &agg_program_id(),
   )
   .0;
   assert_ne!(a, b);
}

#[test]
fn parlay_rejects_mixed_mints() {
   let mut env = Env::new();
   let m1 = market_spread_pregame(event_id_soccer());
   let mut m2 = market_soccer_ft_pregame(event_id_soccer_b());
   m2.mint = Pubkey::new_from_array([0x33; 32]);
   let b1 = oracle_body_two_outcome(20_000, 20_000);
   let b2 = oracle_body_three_outcome(20_000, 20_000, 20_000);
   let _ = env.bootstrap_mm_with_markets(&[(m1, b1.as_slice()), (m2, b2.as_slice())]);
   let bet_id = crate::common::BET_ID_PARLAY;
   let bet = parlay_bet_pda_for(&user(), bet_id);
   env.upsert(bet, system_owned_empty());
   let l0 = parlay_leg(m1, 0, 1, EventGameState::zeroed());
   let l1 = parlay_leg(m2, 1, 1, EventGameState::zeroed());
   let payload = FillParlayIxData {
      is_negated: false,
      bet_id,
      amount: 5_000_000,
      min_odds_scaled: 15_000,
      num_legs: 2,
      legs: parlay_legs_fill(&[l0, l1]),
   };
   let r = env.run_ix(fill_parlay_instruction(&payload, bet, &[m1, m2]));
   assert_program_err(&r, ProgramError::InvalidInstructionData);
}

#[test]
fn nine_decimal_mint_minimum_is_tenth_token() {
   let mut env = Env::new();
   env.bootstrap_agg_only();
   let mint = Pubkey::new_from_array([0x11; 32]);
   upsert_mint(&mut env, mint, 9);
   env.upsert(issuer_auth(), rich_signer_account());
   env.upsert(issuer_pda(), system_owned_empty());
   env.set_clock_unix_timestamp(1);
   assert!(env.run_ix(init_freebet_issuer_instruction()).program_result.is_ok());
   let pda = Pubkey::find_program_address(
      &[FREEBET_ACCOUNT_SEED, issuer_auth().as_ref(), mint.as_ref(), &FREEBET_ID_BASIC.to_le_bytes()],
      &agg_program_id(),
   )
   .0;
   env.upsert(pda, system_owned_empty());
   let mut low = issue_freebet_instruction(FREEBET_ID_BASIC, FREEBET_EXPIRY, 100_000_000 - 1, 10_000, 50_000, 1, &[], &[]);
   low.accounts[3] = AccountMeta::new(pda, false);
   low.accounts[4] = AccountMeta::new_readonly(mint, false);
   assert_program_err(&env.run_ix(low), ProgramError::InvalidInstructionData);
   let mut ok = issue_freebet_instruction(FREEBET_ID_BASIC, FREEBET_EXPIRY, 100_000_000, 10_000, 50_000, 1, &[], &[]);
   ok.accounts[3] = AccountMeta::new(pda, false);
   ok.accounts[4] = AccountMeta::new_readonly(mint, false);
   assert!(env.run_ix(ok).program_result.is_ok(), "min stake 1e8");
}

#[test]
fn eleven_decimal_mint_rejected() {
   let mut env = Env::new();
   env.bootstrap_agg_only();
   let mint = Pubkey::new_from_array([0x22; 32]);
   upsert_mint(&mut env, mint, 11);
   env.upsert(issuer_auth(), rich_signer_account());
   env.upsert(issuer_pda(), system_owned_empty());
   env.upsert(crate::common::freebet_pda(FREEBET_ID_BASIC), system_owned_empty());
   env.set_clock_unix_timestamp(1);
   assert!(env.run_ix(init_freebet_issuer_instruction()).program_result.is_ok());
   let mut ix = issue_freebet_instruction(FREEBET_ID_BASIC, FREEBET_EXPIRY, 1_000_000_000, 10_000, 50_000, 1, &[], &[]);
   ix.accounts[4] = AccountMeta::new_readonly(mint, false);
   assert_program_err(&env.run_ix(ix), ProgramError::InvalidAccountData);
}

#[test]
fn boosted_win_pays_issuer_topup() {
   let mut env = Env::new();
   env.bootstrap_default_mm_spread();
   bootstrap_boost(&mut env, USER_COLLATERAL_TOKENS);
   let bet = fill_boosted(&mut env, 8801);
   let mid = market_spread_pregame(event_id_soccer());
   let rpda = post_result_for_market(&mut env, &mid, 0, BetResult::Won);
   let pre_u = read_token_balance(&env, &user_collateral_ata());
   let pre_i = read_token_balance(&env, &issuer_ata());
   let bd = decode_bet(&env, &bet);
   let profit = calc_potential_profit(bd.fillers[0].amount, bd.fillers[0].odds_scaled).unwrap();
   assert_eq!(profit, STAKE);
   let r = env.run_ix(settle_boosted_instruction(bet, rpda));
   assert_ok_record_cu("settle_boosted_bet/win", &r);
   assert_eq!(read_token_balance(&env, &user_collateral_ata()), pre_u + STAKE + profit + profit);
   assert_eq!(read_token_balance(&env, &issuer_ata()), pre_i - profit);
   assert_account_closed_or_system_empty(&env, &boost_pda());
}

#[test]
fn boosted_loss_moves_no_issuer_tokens() {
   let mut env = Env::new();
   env.bootstrap_default_mm_spread();
   bootstrap_boost(&mut env, USER_COLLATERAL_TOKENS);
   let bet = fill_boosted(&mut env, 8802);
   let mid = market_spread_pregame(event_id_soccer());
   let rpda = post_result_for_market(&mut env, &mid, 0, BetResult::Lost);
   let pre_i = read_token_balance(&env, &issuer_ata());
   assert!(env.run_ix(settle_boosted_instruction(bet, rpda)).program_result.is_ok());
   assert_eq!(read_token_balance(&env, &issuer_ata()), pre_i);
   assert_account_closed_or_system_empty(&env, &boost_pda());
}

#[test]
fn boosted_push_reinstates() {
   let mut env = Env::new();
   env.bootstrap_default_mm_spread();
   bootstrap_boost(&mut env, USER_COLLATERAL_TOKENS);
   let bet = fill_boosted(&mut env, 8803);
   let mid = market_spread_pregame(event_id_soccer());
   env.set_clock_unix_timestamp(1_000);
   let rpda = post_result_for_market(&mut env, &mid, 0, BetResult::Push);
   let pre_i = read_token_balance(&env, &issuer_ata());
   assert!(env.run_ix(settle_boosted_instruction(bet, rpda)).program_result.is_ok());
   assert_eq!(read_token_balance(&env, &issuer_ata()), pre_i);
   let boost = decode_boost(&env);
   assert_eq!(boost.state, PromoState::Available);
   assert_eq!(boost.expiry, 1_000 + FREEBET_REINSTATE_SECS as u64);
}

#[test]
fn boosted_win_empty_issuer_ata_fails() {
   let mut env = Env::new();
   env.bootstrap_default_mm_spread();
   bootstrap_boost(&mut env, 0);
   let bet = fill_boosted(&mut env, 8804);
   let mid = market_spread_pregame(event_id_soccer());
   let rpda = post_result_for_market(&mut env, &mid, 0, BetResult::Won);
   let pre_u = read_token_balance(&env, &user_collateral_ata());
   let r = env.run_ix(settle_boosted_instruction(bet, rpda));
   assert_program_err(&r, ProgramError::Custom(1));
   assert_eq!(read_token_balance(&env, &user_collateral_ata()), pre_u);
   assert_eq!(read_token_balance(&env, &issuer_ata()), 0);
}

#[test]
fn boosted_win_empty_issuer_ata_admin_escape_hatch() {
   let mut env = Env::new();
   env.bootstrap_default_mm_spread();
   bootstrap_boost(&mut env, 0);
   let bet = fill_boosted(&mut env, 8805);
   let mid = market_spread_pregame(event_id_soccer());
   let rpda = post_result_for_market(&mut env, &mid, 0, BetResult::Won);
   let pre_u = read_token_balance(&env, &user_collateral_ata());
   let bd = decode_bet(&env, &bet);
   let profit = calc_potential_profit(bd.fillers[0].amount, bd.fillers[0].odds_scaled).unwrap();

   // Normal signer fails on empty issuer ATA.
   assert_program_err(
      &env.run_ix(settle_boosted_instruction(bet, rpda)),
      ProgramError::Custom(1),
   );

   // Config authority escape hatch settles user stake + MM profit without boost and unwinds encumbrance.
   let mut admin_ix = settle_boosted_instruction(bet, rpda);
   admin_ix.accounts[0] = AccountMeta::new_readonly(admin(), true);
   let r = env.run_ix(admin_ix);
   assert!(r.program_result.is_ok(), "admin escape hatch {:?}", r);
   assert_eq!(read_token_balance(&env, &user_collateral_ata()), pre_u + STAKE + profit);
   assert_eq!(read_encumbrance(&env, &encumbrance_pda()), 0);
   assert_account_closed_or_system_empty(&env, &boost_pda());
}

fn boosted_parlay_instruction(
   payload: &FillParlayIxData,
   bet: Pubkey,
   markets: &[spamm_aggregator::state::MarketId],
) -> Instruction {
   let mut wire = vec![0u8; FillParlayIxData::wire_len(payload.num_legs as usize)];
   payload.write_wire(&mut wire).expect("boosted parlay wire");
   let mut buf = vec![BOOSTED_FILL_PARLAY_IX_DISCRIMINATOR];
   buf.extend_from_slice(&BOOST_ID.to_le_bytes());
   buf.extend_from_slice(&wire);
   let mut metas = fill_parlay_metas(bet, markets);
   metas.splice(
      4..4,
      [
         AccountMeta::new_readonly(issuer_pda(), false),
         AccountMeta::new_readonly(issuer_ata(), false),
         AccountMeta::new(boost_pda(), false),
      ],
   );
   Instruction::new_with_bytes(agg_program_id(), &buf, metas)
}

fn settle_boosted_parlay_instruction(bet: Pubkey) -> Instruction {
   let sys = solana_sdk_ids::system_program::ID;
   let metas = vec![
      AccountMeta::new(user(), true),
      AccountMeta::new(bet, false),
      AccountMeta::new(crate::common::bet_feepayer(), false),
      AccountMeta::new_readonly(user(), false),
      AccountMeta::new(user_collateral_ata(), false),
      AccountMeta::new(issuer_auth(), false),
      AccountMeta::new(issuer_pda(), false),
      AccountMeta::new(issuer_ata(), false),
      AccountMeta::new(boost_pda(), false),
      AccountMeta::new_readonly(config_pda(), false),
      AccountMeta::new_readonly(agg_program_id(), false),
      AccountMeta::new_readonly(mint_pubkey(), false),
      AccountMeta::new_readonly(token::ID, false),
      AccountMeta::new_readonly(clock_sysvar_pubkey(), false),
      AccountMeta::new_readonly(mm_program_id(), false),
      AccountMeta::new_readonly(mm_config_pda(), false),
      AccountMeta::new(encumbrance_pda(), false),
      AccountMeta::new(liability_token_ata(), false),
      AccountMeta::new_readonly(sys, false),
      AccountMeta::new_readonly(sys, false),
   ];
   Instruction::new_with_bytes(
      agg_program_id(),
      &[SETTLE_BOOSTED_PARLAY_IX_DISCRIMINATOR],
      metas,
   )
}

#[test]
fn revoke_boost_success() {
   let mut env = Env::new();
   env.bootstrap_agg_only();
   bootstrap_boost(&mut env, 0);
   assert_eq!(decode_boost(&env).state, PromoState::Available);
   let mut data = vec![REVOKE_BOOST_IX_DISCRIMINATOR];
   data.extend_from_slice(&BOOST_ID.to_le_bytes());
   let ix = Instruction::new_with_bytes(
      agg_program_id(),
      &data,
      vec![
         AccountMeta::new(issuer_auth(), true),
         AccountMeta::new(issuer_pda(), false),
         AccountMeta::new(boost_pda(), false),
         AccountMeta::new_readonly(mint_pubkey(), false),
      ],
   );
   let r = env.run_ix(ix);
   assert_ok_record_cu("revoke_boost", &r);
   assert_account_closed_or_system_empty(&env, &boost_pda());
}

#[test]
fn boosted_fill_parlay_success() {
   let mut env = Env::new();
   let m1 = market_spread_pregame(event_id_soccer());
   let m2 = market_spread_pregame(event_id_soccer_b());
   let b1 = oracle_body_two_outcome(20_000, 20_000);
   let b2 = oracle_body_two_outcome(20_000, 20_000);
   let _ = env.bootstrap_mm_with_markets(&[(m1, b1.as_slice()), (m2, b2.as_slice())]);
   bootstrap_boost(&mut env, 0);
   let bet_id = 8901u64;
   let bet = parlay_bet_pda_for(&user(), bet_id);
   env.upsert(bet, system_owned_empty());
   let gs = EventGameState::zeroed();
   let l0 = parlay_leg(m1, 0, 1, gs);
   let l1 = parlay_leg(m2, 0, 1, gs);
   let amount = 5_000_000u64;
   let payload = FillParlayIxData {
      is_negated: false,
      bet_id,
      amount,
      min_odds_scaled: 15_000,
      num_legs: 2,
      legs: parlay_legs_fill(&[l0, l1]),
   };
   let pre = read_token_balance(&env, &user_collateral_ata());
   let r = env.run_ix(boosted_parlay_instruction(&payload, bet, &[m1, m2]));
   assert_ok_record_cu("boosted_fill_parlay/2_leg", &r);
   assert_eq!(
      read_token_balance(&env, &user_collateral_ata()),
      pre - amount
   );
   assert_eq!(decode_boost(&env).state, PromoState::Used);
}

#[test]
fn boosted_fill_rfq_bet_success() {
   let mut env = Env::new();
   env.bootstrap_default_mm_spread();
   bootstrap_boost(&mut env, 0);
   let market = market_spread_pregame(event_id_soccer());
   let bet_id = 8910u64;
   let amount = 5_000_000u64;
   let max_stake = 10_000_000u64;
   let odds_scaled = 20_000u32;
   let gs = EventGameState::zeroed();
   let sig = sign_rfq_bet_quote(
      &user(),
      bet_id,
      &market,
      &gs,
      1,
      0,
      max_stake,
      odds_scaled,
      RFQ_OFFER_EXPIRY,
   );
   let data = FillRfqBetIxData {
      bet_id,
      market_id: market,
      side: 0,
      amount,
      event_state_sequence: 1,
      event_game_state: gs,
      max_stake,
      odds_scaled,
      offer_expiry: RFQ_OFFER_EXPIRY,
      maker_salt: RFQ_MAKER_SALT,
   };
   let mut payload = [0u8; FILL_RFQ_BET_IX_DATA_LEN];
   data.write_wire_with_signature(&sig, &mut payload)
      .expect("boosted rfq bet wire");
   let mut buf = vec![BOOSTED_FILL_RFQ_BET_IX_DISCRIMINATOR];
   buf.extend_from_slice(&BOOST_ID.to_le_bytes());
   buf.extend_from_slice(&payload);
   let bet = bet_pda_for(&user(), bet_id);
   env.upsert(bet, system_owned_empty());
   let mut metas = fill_rfq_bet_metas(bet, &market, fill_bet_netting_placeholder());
   metas.splice(
      4..4,
      [
         AccountMeta::new_readonly(issuer_pda(), false),
         AccountMeta::new_readonly(issuer_ata(), false),
         AccountMeta::new(boost_pda(), false),
      ],
   );
   let pre = read_token_balance(&env, &user_collateral_ata());
   let r = env.run_ix(Instruction::new_with_bytes(agg_program_id(), &buf, metas));
   assert_ok_record_cu("boosted_fill_rfq_bet", &r);
   assert_eq!(
      read_token_balance(&env, &user_collateral_ata()),
      pre - amount
   );
   assert_eq!(decode_boost(&env).state, PromoState::Used);
}

#[test]
fn boosted_fill_rfq_parlay_success() {
   let mut env = Env::new();
   let m1 = market_spread_pregame(event_id_soccer());
   let m2 = market_soccer_ft_pregame(event_id_soccer_b());
   let b1 = oracle_body_two_outcome(20_000, 20_000);
   let b2 = oracle_body_three_outcome(20_000, 20_000, 20_000);
   let _ = env.bootstrap_mm_with_markets(&[(m1, b1.as_slice()), (m2, b2.as_slice())]);
   bootstrap_boost(&mut env, 0);
   let leg_odds = 20_000u32;
   let gs = EventGameState::zeroed();
   let l0 = parlay_leg(m1, 0, 1, gs).with_odds(leg_odds);
   let l1 = parlay_leg(m2, 1, 1, gs).with_odds(leg_odds);
   let table = parlay_legs_rfq(&[l0, l1]);
   let combined = uniform_parlay_combined_odds(leg_odds, 2);
   let bet_id = 8920u64;
   let amount = 5_000_000u64;
   let max_stake = 10_000_000u64;
   let sig = sign_rfq_parlay_quote(
      &user(),
      bet_id,
      2,
      &table[..2],
      max_stake,
      combined,
      RFQ_OFFER_EXPIRY,
   );
   let bet = parlay_bet_pda_for(&user(), bet_id);
   env.upsert(bet, system_owned_empty());
   let data = FillRfqParlayIxData {
      is_negated: false,
      bet_id,
      amount,
      max_stake,
      odds_scaled: combined,
      offer_expiry: RFQ_OFFER_EXPIRY,
      maker_salt: RFQ_MAKER_SALT,
      num_legs: 2,
      legs: Box::new(table),
   };
   let mut wire = vec![0u8; FillRfqParlayIxData::wire_len(2)];
   data.write_wire_with_signature(&sig, &mut wire)
      .expect("boosted rfq parlay wire");
   let mut buf = vec![BOOSTED_FILL_RFQ_PARLAY_IX_DISCRIMINATOR];
   buf.extend_from_slice(&BOOST_ID.to_le_bytes());
   buf.extend_from_slice(&wire);
   let mut metas =
      fill_rfq_parlay_metas_for(&MmKeys::default_mm(), bet, solana_sdk_ids::system_program::ID);
   metas.splice(
      4..4,
      [
         AccountMeta::new_readonly(issuer_pda(), false),
         AccountMeta::new_readonly(issuer_ata(), false),
         AccountMeta::new(boost_pda(), false),
      ],
   );
   let pre = read_token_balance(&env, &user_collateral_ata());
   let r = env.run_ix(Instruction::new_with_bytes(agg_program_id(), &buf, metas));
   assert_ok_record_cu("boosted_fill_rfq_parlay", &r);
   assert_eq!(
      read_token_balance(&env, &user_collateral_ata()),
      pre - amount
   );
   assert_eq!(decode_boost(&env).state, PromoState::Used);
}

#[test]
fn settle_boosted_parlay_won_success() {
   let mut env = Env::new();
   let m1 = market_spread_pregame(event_id_soccer());
   let m2 = market_spread_pregame(event_id_soccer_b());
   let b1 = oracle_body_two_outcome(20_000, 20_000);
   let b2 = oracle_body_two_outcome(20_000, 20_000);
   let _ = env.bootstrap_mm_with_markets(&[(m1, b1.as_slice()), (m2, b2.as_slice())]);
   bootstrap_boost(&mut env, USER_COLLATERAL_TOKENS);
   let bet_id = 8930u64;
   let bet = parlay_bet_pda_for(&user(), bet_id);
   env.upsert(bet, system_owned_empty());
   let gs = EventGameState::zeroed();
   let l0 = parlay_leg(m1, 0, 1, gs);
   let l1 = parlay_leg(m2, 0, 1, gs);
   let payload = FillParlayIxData {
      is_negated: false,
      bet_id,
      amount: 5_000_000,
      min_odds_scaled: 15_000,
      num_legs: 2,
      legs: parlay_legs_fill(&[l0, l1]),
   };
   let r = env.run_ix(boosted_parlay_instruction(&payload, bet, &[m1, m2]));
   assert!(r.program_result.is_ok(), "boosted parlay fill {:?}", r);
   grade_parlay_via_results(
      &mut env,
      bet,
      &[(m1, 0, BetResult::Won), (m2, 0, BetResult::Won)],
   );
   let pre_u = read_token_balance(&env, &user_collateral_ata());
   let pre_i = read_token_balance(&env, &issuer_ata());
   let r = env.run_ix(settle_boosted_parlay_instruction(bet));
   assert_ok_record_cu("settle_boosted_parlay/win", &r);
   assert_account_closed_or_system_empty(&env, &bet);
   assert!(read_token_balance(&env, &user_collateral_ata()) > pre_u);
   assert!(read_token_balance(&env, &issuer_ata()) < pre_i);
}

#[test]
fn settle_boosted_negated_parlay_won_success() {
   let mut env = Env::new();
   let m1 = market_spread_pregame(event_id_soccer());
   let m2 = market_spread_pregame(event_id_soccer_b());
   let b1 = oracle_body_two_outcome(20_000, 20_000);
   let b2 = oracle_body_two_outcome(20_000, 20_000);
   let _ = env.bootstrap_mm_with_markets(&[(m1, b1.as_slice()), (m2, b2.as_slice())]);
   bootstrap_boost(&mut env, USER_COLLATERAL_TOKENS);
   let bet_id = 8931u64;
   let bet = parlay_bet_pda_for(&user(), bet_id);
   env.upsert(bet, system_owned_empty());
   let gs = EventGameState::zeroed();
   let payload = FillParlayIxData {
      is_negated: true,
      bet_id,
      amount: 5_000_000,
      min_odds_scaled: 10_100,
      num_legs: 2,
      legs: parlay_legs_fill(&[
         parlay_leg(m1, 0, 1, gs),
         parlay_leg(m2, 0, 1, gs),
      ]),
   };
   let r = env.run_ix(boosted_parlay_instruction(&payload, bet, &[m1, m2]));
   assert!(r.program_result.is_ok(), "boosted negated parlay fill {:?}", r);
   // Negated parlay wins when at least one leg loses.
   grade_parlay_via_results(
      &mut env,
      bet,
      &[(m1, 0, BetResult::Lost), (m2, 0, BetResult::Won)],
   );
   let pre_u = read_token_balance(&env, &user_collateral_ata());
   let pre_i = read_token_balance(&env, &issuer_ata());
   let r = env.run_ix(settle_boosted_parlay_instruction(bet));
   assert_ok_record_cu("settle_boosted_parlay/negated_win", &r);
   assert_account_closed_or_system_empty(&env, &bet);
   assert!(read_token_balance(&env, &user_collateral_ata()) > pre_u);
   assert!(read_token_balance(&env, &issuer_ata()) < pre_i);
}

fn issue_boost_custom_instruction(
   boost_bps: u32,
   allowed_mms_slice: &[pinocchio::Address],
) -> Instruction {
   let mut allowed_mms = [pinocchio::Address::default(); MAX_PROMO_ALLOWED_MMS];
   for (i, mm) in allowed_mms_slice.iter().enumerate() {
      allowed_mms[i] = *mm;
   }
   let parsed = IssueBoostIxData {
      boost_id: BOOST_ID,
      expiry: FREEBET_EXPIRY,
      max_stake: STAKE,
      min_odds_scaled: 10_000,
      max_odds_scaled: 50_000,
      boost_bps,
      min_legs: 1,
      num_mms: allowed_mms_slice.len() as u8,
      num_operators: 0,
      allowed_mms,
      allowed_operators: [pinocchio::Address::default(); MAX_PROMO_ALLOWED_OPERATORS],
   };
   let mut body = vec![0u8; ISSUE_BOOST_IX_HEADER_LEN + allowed_mms_slice.len() * 32];
   parsed.write_wire(&mut body).expect("issue boost custom wire");
   let mut buf = vec![ISSUE_BOOST_IX_DISCRIMINATOR];
   buf.extend_from_slice(&body);
   let sys = mollusk_svm::program::keyed_account_for_system_program().0;
   Instruction::new_with_bytes(
      agg_program_id(),
      &buf,
      vec![
         AccountMeta::new(issuer_auth(), true),
         AccountMeta::new(issuer_pda(), false),
         AccountMeta::new_readonly(user(), false),
         AccountMeta::new(boost_pda(), false),
         AccountMeta::new_readonly(mint_pubkey(), false),
         AccountMeta::new_readonly(rent_sysvar_pubkey(), false),
         AccountMeta::new_readonly(sys, false),
         AccountMeta::new_readonly(clock_sysvar_pubkey(), false),
      ],
   )
}

#[test]
fn issue_boost_enforces_max_boost_bps() {
   let mut env = Env::new();
   env.bootstrap_agg_only();
   env.upsert(issuer_auth(), rich_signer_account());
   env.upsert(issuer_pda(), system_owned_empty());
   env.upsert(boost_pda(), system_owned_empty());
   env.set_clock_unix_timestamp(1);
   assert!(env.run_ix(init_freebet_issuer_instruction()).program_result.is_ok());

   let r_over = env.run_ix(issue_boost_custom_instruction(MAX_BOOST_BPS + 1, &[]));
   assert_program_err(&r_over, ProgramError::InvalidInstructionData);

   let r_ok = env.run_ix(issue_boost_custom_instruction(MAX_BOOST_BPS, &[]));
   assert!(r_ok.program_result.is_ok(), "MAX_BOOST_BPS should be accepted: {:?}", r_ok);
   assert_eq!(decode_boost(&env).boost_bps, MAX_BOOST_BPS);
}

#[test]
fn boosted_half_lost_reinstates_with_half_stake() {
   let mut env = Env::new();
   let mut mid = market_spread_pregame(event_id_soccer());
   mid.mkt = 399; // quarter-ball AH -0.25 (draw is HalfLost for side 0)
   let body = oracle_body_two_outcome(20_000, 20_000);
   env.bootstrap_mm_with_markets(&[(mid, body.as_slice())]);
   bootstrap_boost(&mut env, USER_COLLATERAL_TOKENS);

   let bet_id = 8940u64;
   let bet = bet_pda_for(&user(), bet_id);
   env.upsert(bet, system_owned_empty());
   let data = FillBetIxData {
      bet_id,
      market_id: mid,
      side: 0,
      amount: STAKE,
      min_odds_scaled: 15_000,
      event_state_sequence: 1,
      event_game_state: EventGameState::zeroed(),
   };
   assert!(env.run_ix(boosted_fill_instruction(&data, bet, &mid)).program_result.is_ok());

   env.set_clock_unix_timestamp(1_000);
   let rpda = post_result_for_market(&mut env, &mid, 0, BetResult::HalfLost);
   let pre_i = read_token_balance(&env, &issuer_ata());
   let r = env.run_ix(settle_boosted_instruction(bet, rpda));
   assert!(r.program_result.is_ok(), "settle HalfLost {:?}", r);
   assert_eq!(read_token_balance(&env, &issuer_ata()), pre_i);
   let boost = decode_boost(&env);
   assert_eq!(boost.state, PromoState::Available);
   assert_eq!(boost.max_stake, STAKE / 2);
}

#[test]
fn boosted_fill_bet_skips_disallowed_mm_and_fills_remaining() {
   let mut env = Env::new();
   let mid = market_spread_pregame(event_id_soccer());
   let mm1 = MmKeys::default_mm();
   let mm2 = MmKeys::extra(1);
   let body1 = oracle_body_two_outcome(22_000, 18_000); // better odds, but disallowed
   let body2 = oracle_body_two_outcome(20_000, 20_000); // allowed
   env.bootstrap_mm_with_markets(&[(mid, body1.as_slice())]);
   env.bootstrap_extra_mm(&mm2, &[(mid, body2.as_slice())]);

   env.upsert(issuer_auth(), rich_signer_account());
   env.upsert(issuer_pda(), system_owned_empty());
   env.upsert(issuer_ata(), system_owned_empty());
   env.upsert(boost_pda(), system_owned_empty());
   env.set_clock_unix_timestamp(1);
   assert!(env.run_ix(init_freebet_issuer_instruction()).program_result.is_ok());
   assert!(env.run_ix(create_promo_issuer_ata_instruction()).program_result.is_ok());
   let mm2_addr = pinocchio::Address::new_from_array(*mm2.program_id.as_array());
   assert!(env
      .run_ix(issue_boost_custom_instruction(10_000, &[mm2_addr]))
      .program_result
      .is_ok());

   let bet_id = 8950u64;
   let bet = bet_pda_for(&user(), bet_id);
   env.upsert(bet, system_owned_empty());
   let data = FillBetIxData {
      bet_id,
      market_id: mid,
      side: 0,
      amount: STAKE,
      min_odds_scaled: 15_000,
      event_state_sequence: 1,
      event_game_state: EventGameState::zeroed(),
   };
   let mut base_ix = crate::common::fill_bet_instruction_mms(
      &data,
      bet,
      &[
         (&mm1, fill_bet_netting_placeholder()),
         (&mm2, fill_bet_netting_placeholder()),
      ],
      &mid,
   );
   let mut buf = vec![spamm_aggregator::instructions::BOOSTED_FILL_BET_IX_DISCRIMINATOR];
   buf.extend_from_slice(&BOOST_ID.to_le_bytes());
   buf.extend_from_slice(&base_ix.data[1..]);
   base_ix.data = buf;
   base_ix.accounts.splice(
      4..4,
      [
         AccountMeta::new_readonly(issuer_pda(), false),
         AccountMeta::new_readonly(issuer_ata(), false),
         AccountMeta::new(boost_pda(), false),
      ],
   );
   let r = env.run_ix(base_ix);
   assert!(r.program_result.is_ok(), "boosted_fill_bet should skip disallowed mm1: {:?}", r);
   let bd = decode_bet(&env, &bet);
   assert_eq!(bd.header.num_fillers, 1);
   assert_eq!(bd.fillers[0].mm_address.as_ref(), mm2.program_id.as_ref());
   assert_eq!(decode_boost(&env).state, PromoState::Used);
}