//! `fill_rfq_bet` coverage (success + representative failures).

use solana_instruction::AccountMeta;

use spamm_aggregator::errors::SpammError;
use spamm_aggregator::helpers::calc_potential_profit;
use spamm_aggregator::instructions::FillRfqBetIxData;
use spamm_aggregator::state::EventGameState;

use crate::common::{
   admin, assert_bet_after_fill, assert_ok_record_cu, assert_spamm_err, bet_pda_for, bet_token_ata,
   config_pda, encumbrance_pda, event_id_soccer, fill_bet_netting_placeholder, fill_rfq_bet_instruction,
   market_spread_pregame, read_encumbrance, read_token_balance, sign_rfq_bet_quote,
   sign_rfq_bet_quote_other_mm, sign_rfq_bet_quote_wrong_domain, system_owned_empty, user,
   user_collateral_ata, RFQ_OFFER_EXPIRY, Env,
};

fn run_fill_rfq_bet(
   env: &mut Env,
   bet_id: u64,
   amount: u64,
   max_stake: u64,
   odds_scaled: u32,
   offer_expiry: u64,
   signature: [u8; 64],
   mm_netting: solana_pubkey::Pubkey,
) -> mollusk_svm::result::InstructionResult {
   let market = market_spread_pregame(event_id_soccer());
   let bet = bet_pda_for(&user(), bet_id);
   let bat = bet_token_ata(&bet);
   if env.get_account(&bet).is_none() {
      env.upsert(bet, system_owned_empty());
   }
   if env.get_account(&bat).is_none() {
   }
   let gs = EventGameState::zeroed();
   let data = FillRfqBetIxData {
      bet_id,
      market_id: market,
      side: 0,
      amount,
      event_state_sequence: 1,
      event_game_state: gs,
      max_stake,
      odds_scaled,
      offer_expiry,
      maker_salt: crate::common::RFQ_MAKER_SALT,
   };
   let ix = fill_rfq_bet_instruction(&data, &signature, bet, &market, mm_netting);
   env.run_ix(ix)
}

#[test]
fn fill_rfq_bet_one_mm_success() {
   let mut env = Env::new();
   env.bootstrap_default_mm_spread();
   let market = market_spread_pregame(event_id_soccer());
   let amount = 10_000_000u64;
   let max_stake = 50_000_000u64;
   let odds_scaled = 20_000u32;
   let gs = EventGameState::zeroed();
   let sig = sign_rfq_bet_quote(
      &user(),
      crate::common::BET_ID_BASIC,
      &market,
      &gs,
      1,
      0,
      max_stake,
      odds_scaled,
      RFQ_OFFER_EXPIRY,
   );
   let enc_pre = read_encumbrance(&env, &encumbrance_pda());
   let pre_u = read_token_balance(&env, &user_collateral_ata());
   let r = run_fill_rfq_bet(
      &mut env,
      crate::common::BET_ID_BASIC,
      amount,
      max_stake,
      odds_scaled,
      RFQ_OFFER_EXPIRY,
      sig,
      fill_bet_netting_placeholder(),
   );
   assert_ok_record_cu("fill_rfq_bet/1_mm/no_netting", &r);
   let bet = bet_pda_for(&user(), crate::common::BET_ID_BASIC);
   assert_bet_after_fill(&env, &bet, amount, 0);
   let post_u = read_token_balance(&env, &user_collateral_ata());
   assert_eq!(pre_u - post_u, amount);
   let enc_post = read_encumbrance(&env, &encumbrance_pda());
   assert!(enc_post >= enc_pre);
}

#[test]
fn fill_rfq_bet_bad_signature_rejected() {
   let mut env = Env::new();
   env.bootstrap_default_mm_spread();
   let market = market_spread_pregame(event_id_soccer());
   let mut sig = sign_rfq_bet_quote(
      &user(),
      901,
      &market,
      &EventGameState::zeroed(),
      1,
      0,
      50_000_000,
      20_000,
      RFQ_OFFER_EXPIRY,
   );
   sig[0] ^= 0xff;
   let r = run_fill_rfq_bet(
      &mut env,
      901,
      10_000_000,
      50_000_000,
      20_000,
      RFQ_OFFER_EXPIRY,
      sig,
      fill_bet_netting_placeholder(),
   );
   assert_spamm_err(&r, SpammError::InvalidRfqSignature);
}

#[test]
fn fill_rfq_bet_expired_quote_rejected() {
   let mut env = Env::new();
   env.bootstrap_default_mm_spread();
   env.set_clock_unix_timestamp(1);
   let market = market_spread_pregame(event_id_soccer());
   let sig = sign_rfq_bet_quote(
      &user(),
      902,
      &market,
      &EventGameState::zeroed(),
      1,
      0,
      50_000_000,
      20_000,
      0,
   );
   let r = run_fill_rfq_bet(
      &mut env,
      902,
      10_000_000,
      50_000_000,
      20_000,
      0,
      sig,
      fill_bet_netting_placeholder(),
   );
   assert_spamm_err(&r, SpammError::QuoteExpired);
}

#[test]
fn fill_rfq_bet_amount_exceeds_max_stake() {
   let mut env = Env::new();
   env.bootstrap_default_mm_spread();
   let market = market_spread_pregame(event_id_soccer());
   let max_stake = 5_000_000u64;
   let sig = sign_rfq_bet_quote(
      &user(),
      903,
      &market,
      &EventGameState::zeroed(),
      1,
      0,
      max_stake,
      20_000,
      RFQ_OFFER_EXPIRY,
   );
   let r = run_fill_rfq_bet(
      &mut env,
      903,
      10_000_000,
      max_stake,
      20_000,
      RFQ_OFFER_EXPIRY,
      sig,
      fill_bet_netting_placeholder(),
   );
   assert_spamm_err(&r, SpammError::StakeExceedsMaxStake);
}

#[test]
fn fill_rfq_bet_replay_same_bet_id_fails() {
   let mut env = Env::new();
   env.bootstrap_default_mm_spread();
   let market = market_spread_pregame(event_id_soccer());
   let bet_id = 904u64;
   let gs = EventGameState::zeroed();
   let sig = sign_rfq_bet_quote(
      &user(),
      bet_id,
      &market,
      &gs,
      1,
      0,
      50_000_000,
      20_000,
      RFQ_OFFER_EXPIRY,
   );
   let r1 = run_fill_rfq_bet(
      &mut env,
      bet_id,
      10_000_000,
      50_000_000,
      20_000,
      RFQ_OFFER_EXPIRY,
      sig,
      fill_bet_netting_placeholder(),
   );
   assert!(r1.program_result.is_ok(), "first fill {:?}", r1);
   let sig2 = sign_rfq_bet_quote(
      &user(),
      bet_id,
      &market,
      &gs,
      1,
      0,
      50_000_000,
      20_000,
      RFQ_OFFER_EXPIRY,
   );
   let r2 = run_fill_rfq_bet(
      &mut env,
      bet_id,
      10_000_000,
      50_000_000,
      20_000,
      RFQ_OFFER_EXPIRY,
      sig2,
      fill_bet_netting_placeholder(),
   );
   assert_spamm_err(&r2, SpammError::AccountAlreadyExists);
}

#[test]
fn fill_rfq_bet_wrong_user_in_signed_message() {
   let mut env = Env::new();
   env.bootstrap_default_mm_spread();
   let market = market_spread_pregame(event_id_soccer());
   let sig = sign_rfq_bet_quote(
      &crate::common::wrong_signer(),
      905,
      &market,
      &EventGameState::zeroed(),
      1,
      0,
      50_000_000,
      20_000,
      RFQ_OFFER_EXPIRY,
   );
   let r = run_fill_rfq_bet(
      &mut env,
      905,
      10_000_000,
      50_000_000,
      20_000,
      RFQ_OFFER_EXPIRY,
      sig,
      fill_bet_netting_placeholder(),
   );
   assert_spamm_err(&r, SpammError::InvalidRfqSignature);
}

#[test]
fn fill_rfq_bet_encumbrance_equals_payout() {
   let mut env = Env::new();
   env.bootstrap_default_mm_spread();
   let market = market_spread_pregame(event_id_soccer());
   let amount = 10_000_000u64;
   let odds_scaled = 20_000u32;
   let sig = sign_rfq_bet_quote(
      &user(),
      881,
      &market,
      &EventGameState::zeroed(),
      1,
      0,
      50_000_000,
      odds_scaled,
      RFQ_OFFER_EXPIRY,
   );
   let enc_pre = read_encumbrance(&env, &encumbrance_pda());
   let r = run_fill_rfq_bet(
      &mut env,
      881,
      amount,
      50_000_000,
      odds_scaled,
      RFQ_OFFER_EXPIRY,
      sig,
      fill_bet_netting_placeholder(),
   );
   assert!(r.program_result.is_ok(), "{:?}", r);
   // Unnetted fill reserves the full payout: pooled stake + MM profit.
   let p = calc_potential_profit(amount, odds_scaled).unwrap();
   assert_eq!(read_encumbrance(&env, &encumbrance_pda()), enc_pre + (amount + p) as i64);
}

#[test]
fn fill_rfq_bet_paused() {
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
   let market = market_spread_pregame(event_id_soccer());
   let sig = sign_rfq_bet_quote(
      &user(),
      882,
      &market,
      &EventGameState::zeroed(),
      1,
      0,
      50_000_000,
      20_000,
      RFQ_OFFER_EXPIRY,
   );
   let r = run_fill_rfq_bet(
      &mut env,
      882,
      1_000_000,
      50_000_000,
      20_000,
      RFQ_OFFER_EXPIRY,
      sig,
      fill_bet_netting_placeholder(),
   );
   assert_spamm_err(&r, SpammError::ProgramPaused);
}

#[test]
fn fill_rfq_bet_wrong_domain() {
   let mut env = Env::new();
   env.bootstrap_default_mm_spread();
   let market = market_spread_pregame(event_id_soccer());
   let sig = sign_rfq_bet_quote_wrong_domain(
      &user(),
      883,
      &market,
      &EventGameState::zeroed(),
      1,
      0,
      50_000_000,
      20_000,
      RFQ_OFFER_EXPIRY,
   );
   let r = run_fill_rfq_bet(
      &mut env,
      883,
      1_000_000,
      50_000_000,
      20_000,
      RFQ_OFFER_EXPIRY,
      sig,
      fill_bet_netting_placeholder(),
   );
   assert_spamm_err(&r, SpammError::InvalidRfqSignature);
}

#[test]
fn fill_rfq_bet_signed_other_mm() {
   let mut env = Env::new();
   env.bootstrap_default_mm_spread();
   let market = market_spread_pregame(event_id_soccer());
   let sig = sign_rfq_bet_quote_other_mm(
      &user(),
      884,
      &market,
      &EventGameState::zeroed(),
      1,
      0,
      50_000_000,
      20_000,
      RFQ_OFFER_EXPIRY,
   );
   let r = run_fill_rfq_bet(
      &mut env,
      884,
      1_000_000,
      50_000_000,
      20_000,
      RFQ_OFFER_EXPIRY,
      sig,
      fill_bet_netting_placeholder(),
   );
   assert_spamm_err(&r, SpammError::InvalidRfqSignature);
}

fn set_allow_rfq_without_pdas(env: &mut Env, enabled: bool) {
   let r = env.set_allow_rfq_without_pdas_execute(enabled);
   assert!(r.program_result.is_ok(), "set_allow_rfq_without_pdas failed: {:?}", r);
}

#[test]
fn fill_rfq_bet_allow_without_pdas_missing_and_placeholder() {
   use solana_program_error::ProgramError;
   let sys_pk = solana_sdk_ids::system_program::ID;
   let market = market_spread_pregame(event_id_soccer());
   let gs = EventGameState::zeroed();

   // 1. Flag = true, would-be PDAs passed but do not exist -> succeeds.
   let mut env = Env::new();
   env.bootstrap_default_mm_spread();
   set_allow_rfq_without_pdas(&mut env, true);
   let (ev_pda, _) = spamm_aggregator::helpers::find_event_state_pda(
      &pinocchio::Address::new_from_array(crate::common::mm_program_id().to_bytes()),
      &market.event_id.as_wire_bytes(),
   );
   let (mkt_pda, _) = spamm_aggregator::helpers::find_mm_market_data_pda(
      &pinocchio::Address::new_from_array(crate::common::mm_program_id().to_bytes()),
      &market.as_bytes(),
   );
   env.upsert(solana_pubkey::Pubkey::new_from_array(ev_pda.to_bytes()), system_owned_empty());
   env.upsert(solana_pubkey::Pubkey::new_from_array(mkt_pda.to_bytes()), system_owned_empty());
   let sig1 = sign_rfq_bet_quote(&user(), 950, &market, &gs, 1, 0, 50_000_000, 20_000, RFQ_OFFER_EXPIRY);
   let r1 = run_fill_rfq_bet(&mut env, 950, 10_000_000, 50_000_000, 20_000, RFQ_OFFER_EXPIRY, sig1, fill_bet_netting_placeholder());
   assert!(r1.program_result.is_ok(), "missing would-be pdas {:?}", r1);

   // 2. Flag = true, system program readonly placeholders -> succeeds.
   let bet2 = bet_pda_for(&user(), 951);
   env.upsert(bet2, system_owned_empty());
   let data2 = FillRfqBetIxData {
      bet_id: 951,
      market_id: market,
      side: 0,
      amount: 10_000_000,
      event_state_sequence: 1,
      event_game_state: gs,
      max_stake: 50_000_000,
      odds_scaled: 20_000,
      offer_expiry: RFQ_OFFER_EXPIRY,
      maker_salt: crate::common::RFQ_MAKER_SALT + 1,
   };
   let sig2 = crate::common::sign_rfq_bet_quote_with_salt(
      &user(),
      &crate::common::mm_program_id(),
      951,
      &market,
      &gs,
      1,
      0,
      50_000_000,
      20_000,
      RFQ_OFFER_EXPIRY,
      crate::common::RFQ_MAKER_SALT + 1,
   );
   let mut ix2 = fill_rfq_bet_instruction(&data2, &sig2, bet2, &market, fill_bet_netting_placeholder());
   ix2.accounts[14] = AccountMeta::new_readonly(sys_pk, false);
   ix2.accounts[15] = AccountMeta::new_readonly(sys_pk, false);
   let r2 = env.run_ix(ix2);
   assert!(r2.program_result.is_ok(), "system placeholders {:?}", r2);

   // 3. Flag = true, arbitrary wrong account -> rejected.
   let bet3 = bet_pda_for(&user(), 952);
   env.upsert(bet3, system_owned_empty());
   let wrong_pk = solana_pubkey::Pubkey::new_unique();
   env.upsert(wrong_pk, system_owned_empty());
   let data3 = FillRfqBetIxData {
      bet_id: 952,
      maker_salt: crate::common::RFQ_MAKER_SALT + 2,
      ..data2
   };
   let sig3 = crate::common::sign_rfq_bet_quote_with_salt(
      &user(),
      &crate::common::mm_program_id(),
      952,
      &market,
      &gs,
      1,
      0,
      50_000_000,
      20_000,
      RFQ_OFFER_EXPIRY,
      crate::common::RFQ_MAKER_SALT + 2,
   );
   let mut ix3 = fill_rfq_bet_instruction(&data3, &sig3, bet3, &market, fill_bet_netting_placeholder());
   ix3.accounts[14] = AccountMeta::new(wrong_pk, false);
   let r3 = env.run_ix(ix3);
   assert_eq!(r3.program_result, mollusk_svm::result::ProgramResult::Failure(ProgramError::InvalidAccountData));

   // 4. Flag = false, system program placeholder -> rejected.
   set_allow_rfq_without_pdas(&mut env, false);
   let bet4 = bet_pda_for(&user(), 953);
   env.upsert(bet4, system_owned_empty());
   let data4 = FillRfqBetIxData {
      bet_id: 953,
      maker_salt: crate::common::RFQ_MAKER_SALT + 3,
      ..data2
   };
   let sig4 = crate::common::sign_rfq_bet_quote_with_salt(
      &user(),
      &crate::common::mm_program_id(),
      953,
      &market,
      &gs,
      1,
      0,
      50_000_000,
      20_000,
      RFQ_OFFER_EXPIRY,
      crate::common::RFQ_MAKER_SALT + 3,
   );
   let mut ix4 = fill_rfq_bet_instruction(&data4, &sig4, bet4, &market, fill_bet_netting_placeholder());
   ix4.accounts[14] = AccountMeta::new_readonly(sys_pk, false);
   ix4.accounts[15] = AccountMeta::new_readonly(sys_pk, false);
   let r4 = env.run_ix(ix4);
   assert_eq!(r4.program_result, mollusk_svm::result::ProgramResult::Failure(ProgramError::InvalidAccountData));
}

/// Regression [C-01]: zeroed / small-order torsion `rfq_signer` ([0u8; 32]) must be rejected,
/// even against a crafted 4-torsion signature (`R = G, s = 1`) that non-strict verify accepts.
#[test]
fn fill_rfq_bet_zero_rfq_signer_rejected() {
   let mut env = Env::new();
   env.bootstrap_default_mm_spread();
   // Call MM `set_rfq_signer` (disc 101, 3 accounts, empty payload) to set rfq_signer = [0u8; 32].
   let zero_pk = solana_pubkey::Pubkey::default();
   env.upsert(zero_pk, system_owned_empty());
   let set_zero = env.mm_ix(
      101,
      vec![],
      vec![
         AccountMeta::new(crate::common::mm_admin(), true),
         AccountMeta::new(crate::common::mm_config_pda(), false),
         AccountMeta::new_readonly(zero_pk, false),
      ],
   );
   let r_set = env.run_ix(set_zero);
   assert!(r_set.program_result.is_ok(), "set_rfq_signer(0) failed: {:?}", r_set);

   let market = market_spread_pregame(event_id_soccer());
   let gs = EventGameState::zeroed();
   let bet_id = 960u64;
   let bet = bet_pda_for(&user(), bet_id);
   env.upsert(bet, system_owned_empty());
   // Canonical compressed Ed25519 basepoint G and s = 1 (passes non-strict verify for [0u8; 32]
   // whenever SHA-512(R || A || M) == 0 mod 4; try 8 salts to cover all mod-4 residues).
   let mut forged_sig = [0u8; 64];
   forged_sig[..32].copy_from_slice(&[
      0x58, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66,
      0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66,
      0x66, 0x66,
   ]);
   forged_sig[32] = 1;
   for salt_offset in 0..8u64 {
      let data = FillRfqBetIxData {
         bet_id,
         market_id: market,
         event_game_state: gs,
         event_state_sequence: 1,
         side: 0,
         amount: 10_000_000,
         max_stake: 50_000_000,
         odds_scaled: 20_000,
         offer_expiry: RFQ_OFFER_EXPIRY,
         maker_salt: crate::common::RFQ_MAKER_SALT + 40 + salt_offset,
      };
      let r = env.run_ix(fill_rfq_bet_instruction(
         &data,
         &forged_sig,
         bet,
         &market,
         fill_bet_netting_placeholder(),
      ));
      assert_spamm_err(&r, SpammError::InvalidRfqSignature);
   }
}
