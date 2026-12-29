//! `fill_rfq_parlay_cashout` Mollusk coverage.

use spamm_aggregator::errors::SpammError;
use spamm_aggregator::instructions::{FillParlayIxData, FillRfqParlayCashoutIxData};
use spamm_aggregator::state::{EventGameState, MarketId, CashoutSnapshot};

use crate::common::{
   assert_ok_record_cu, assert_spamm_err, cashout_escrow_placeholder,
   cashout_parlay_pda_for, credit_liability_free, decode_parlay_bet, encumbrance_pda, event_id_soccer, event_id_soccer_b,
   expected_cashout_payment, fill_parlay_instruction, fill_rfq_parlay_cashout_instruction, liability_token_ata,
   market_soccer_ft_pregame, market_spread_pregame, mm_collateral_ata, mm_program_id, oracle_body_three_outcome,
   oracle_body_two_outcome, parlay_bet_pda_for, parlay_leg,
   cashout_parlay_quote_legs, parlay_legs_fill, read_encumbrance, read_token_balance,
   rfq_parlay_cashout_snapshots, sign_rfq_cashout_parlay_quote, system_owned_empty,
   upsert_cashout_accounts, user, user_collateral_ata, Env, RFQ_OFFER_EXPIRY,
};

fn two_leg_setup() -> (Env, MarketId, MarketId) {
   let mut env = Env::new();
   let m1 = market_spread_pregame(event_id_soccer());
   let m2 = market_soccer_ft_pregame(event_id_soccer_b());
   let b1 = oracle_body_two_outcome(20_000, 20_000);
   let b2 = oracle_body_three_outcome(20_000, 20_000, 20_000);
   let _ = env.bootstrap_mm_with_markets(&[(m1, b1.as_slice()), (m2, b2.as_slice())]);
   (env, m1, m2)
}

fn fill_two_leg(env: &mut Env, m1: MarketId, m2: MarketId, bet_id: u64, amount: u64) {
   let bet = parlay_bet_pda_for(&user(), bet_id);
   env.upsert(bet, system_owned_empty());
   let l0 = parlay_leg(m1, 0, 1, EventGameState::zeroed());
   let l1 = parlay_leg(m2, 1, 1, EventGameState::zeroed());
   let payload = FillParlayIxData {
      is_negated: false,
      bet_id,
      amount,
      min_odds_scaled: 15_000,
      num_legs: 2,
      legs: parlay_legs_fill(&[l0, l1]),
   };
   assert!(env
      .run_ix(fill_parlay_instruction(&payload, bet, &[m1, m2]))
      .program_result
      .is_ok());
}

#[test]
fn fill_rfq_parlay_cashout_pregame_full_success() {
   let (mut env, m1, m2) = two_leg_setup();
   let bet_id = 1701u64;
   let stake = 5_000_000u64;
   fill_two_leg(&mut env, m1, m2, bet_id, stake);
   let bet = parlay_bet_pda_for(&user(), bet_id);
   let bd = decode_parlay_bet(&env, &bet);
   // Combined odds ≈ 20_000² / ODDS_SCALE for two equal legs.
   let combined = crate::common::uniform_parlay_combined_odds(20_000, 2);
   let max_payment = expected_cashout_payment(stake, bd.payout, combined);
   let cashout_id = 9301u64;
   let snaps = [
      CashoutSnapshot {
         event_state_sequence: 1,
         event_game_state: EventGameState::zeroed(),
      },
      CashoutSnapshot {
         event_state_sequence: 1,
         event_game_state: EventGameState::zeroed(),
      },
   ];
   let quote_legs = cashout_parlay_quote_legs(&bd.legs, &snaps);
   let sign_negated_cashout = |bet_id: u64,
                               cashout_id: u64,
                               stake: u64,
                               max_payment: u64,
                               bd: &crate::common::DecodedParlayBet,
                               quote_legs: &[spamm_aggregator::state::ParlayLegQuoted]|
    -> [u8; 64] {
      let mut header = [0u8; spamm_aggregator::state::RFQ_CASHOUT_PARLAY_MESSAGE_HEADER_LEN];
      spamm_aggregator::state::RfqCashoutParlayMessageHeader {
         network_domain: spamm_aggregator::constants::RFQ_NETWORK_DOMAIN,
         kind: spamm_aggregator::state::RFQ_CASHOUT_PARLAY_MESSAGE_KIND,
         user: pinocchio::Address::new_from_array(user().to_bytes()),
         orig_bet_id: bet_id,
         cashout_id,
         amount: stake,
         max_payment,
         offer_expiry: RFQ_OFFER_EXPIRY,
         maker_salt: 2,
         filler_address: pinocchio::Address::new_from_array(mm_program_id().to_bytes()),
         orig_amount: bd.amount,
         orig_payout: bd.payout,
         orig_timestamp: bd.timestamp,
         mm_program_id: pinocchio::Address::new_from_array(mm_program_id().to_bytes()),
         is_negated: bd.is_negated,
         num_legs: 2,
      }
      .write_header(&mut header)
      .unwrap();
      let mut legs_buf = vec![0u8; 2 * spamm_aggregator::state::PARLAY_LEG_QUOTED_LEN];
      spamm_aggregator::state::write_parlay_leg_quoted(&mut legs_buf, quote_legs).unwrap();
      let mut msg = Vec::with_capacity(header.len() + legs_buf.len());
      msg.extend_from_slice(&header);
      msg.extend_from_slice(&legs_buf);
      crate::common::rfq::sign_rfq_message(&msg)
   };
   let sig = sign_negated_cashout(bet_id, cashout_id, stake, max_payment, &bd, &quote_legs);
   let co = cashout_parlay_pda_for(&mm_program_id(), cashout_id);
   upsert_cashout_accounts(&mut env, co, cashout_escrow_placeholder());
   let data = FillRfqParlayCashoutIxData {
      orig_bet_id: bet_id,
      cashout_id,
      amount: stake,
      min_payout: 1,
      max_payment,
      offer_expiry: RFQ_OFFER_EXPIRY,
      maker_salt: 2,
      num_legs: 2,
      snapshots: rfq_parlay_cashout_snapshots(2, 1),
   };
   let r = env.run_ix(fill_rfq_parlay_cashout_instruction(
      &data,
      &sig,
      bet,
      co,
      cashout_escrow_placeholder(),
      cashout_escrow_placeholder(),
      &[m1, m2],
   ));
   assert_ok_record_cu("fill_rfq_parlay_cashout/pregame_full", &r);
}

#[test]
fn fill_rfq_parlay_cashout_full_free_liability() {
   let (mut env, m1, m2) = two_leg_setup();
   let bet_id = 1703u64;
   let stake = 5_000_000u64;
   fill_two_leg(&mut env, m1, m2, bet_id, stake);
   let bet = parlay_bet_pda_for(&user(), bet_id);
   let bd = decode_parlay_bet(&env, &bet);
   let combined = crate::common::uniform_parlay_combined_odds(20_000, 2);
   let max_payment = expected_cashout_payment(stake, bd.payout, combined);
   credit_liability_free(&mut env, max_payment);
   env.patch_spl_token_balance(mm_collateral_ata(), 0);
   let cashout_id = 9303u64;
   let snaps = [
      CashoutSnapshot {
         event_state_sequence: 1,
         event_game_state: EventGameState::zeroed(),
      },
      CashoutSnapshot {
         event_state_sequence: 1,
         event_game_state: EventGameState::zeroed(),
      },
   ];
   let quote_legs = cashout_parlay_quote_legs(&bd.legs, &snaps);
   let sign_negated_cashout = |bet_id: u64,
                               cashout_id: u64,
                               stake: u64,
                               max_payment: u64,
                               bd: &crate::common::DecodedParlayBet,
                               quote_legs: &[spamm_aggregator::state::ParlayLegQuoted]|
    -> [u8; 64] {
      let mut header = [0u8; spamm_aggregator::state::RFQ_CASHOUT_PARLAY_MESSAGE_HEADER_LEN];
      spamm_aggregator::state::RfqCashoutParlayMessageHeader {
         network_domain: spamm_aggregator::constants::RFQ_NETWORK_DOMAIN,
         kind: spamm_aggregator::state::RFQ_CASHOUT_PARLAY_MESSAGE_KIND,
         user: pinocchio::Address::new_from_array(user().to_bytes()),
         orig_bet_id: bet_id,
         cashout_id,
         amount: stake,
         max_payment,
         offer_expiry: RFQ_OFFER_EXPIRY,
         maker_salt: 2,
         filler_address: pinocchio::Address::new_from_array(mm_program_id().to_bytes()),
         orig_amount: bd.amount,
         orig_payout: bd.payout,
         orig_timestamp: bd.timestamp,
         mm_program_id: pinocchio::Address::new_from_array(mm_program_id().to_bytes()),
         is_negated: bd.is_negated,
         num_legs: 2,
      }
      .write_header(&mut header)
      .unwrap();
      let mut legs_buf = vec![0u8; 2 * spamm_aggregator::state::PARLAY_LEG_QUOTED_LEN];
      spamm_aggregator::state::write_parlay_leg_quoted(&mut legs_buf, quote_legs).unwrap();
      let mut msg = Vec::with_capacity(header.len() + legs_buf.len());
      msg.extend_from_slice(&header);
      msg.extend_from_slice(&legs_buf);
      crate::common::rfq::sign_rfq_message(&msg)
   };
   let sig = sign_negated_cashout(bet_id, cashout_id, stake, max_payment, &bd, &quote_legs);
   let co = cashout_parlay_pda_for(&mm_program_id(), cashout_id);
   upsert_cashout_accounts(&mut env, co, cashout_escrow_placeholder());
   let pre_u = read_token_balance(&env, &user_collateral_ata());
   let pre_liab = read_token_balance(&env, &liability_token_ata());
   let pre_mm = read_token_balance(&env, &mm_collateral_ata());
   let data = FillRfqParlayCashoutIxData {
      orig_bet_id: bet_id,
      cashout_id,
      amount: stake,
      min_payout: 1,
      max_payment,
      offer_expiry: RFQ_OFFER_EXPIRY,
      maker_salt: 2,
      num_legs: 2,
      snapshots: rfq_parlay_cashout_snapshots(2, 1),
   };
   let r = env.run_ix(fill_rfq_parlay_cashout_instruction(
      &data,
      &sig,
      bet,
      co,
      cashout_escrow_placeholder(),
      cashout_escrow_placeholder(),
      &[m1, m2],
   ));
   assert_ok_record_cu("fill_rfq_parlay_cashout/full_free_liability", &r);
   assert_eq!(
      read_token_balance(&env, &user_collateral_ata()),
      pre_u + max_payment
   );
   assert_eq!(
      read_token_balance(&env, &liability_token_ata()),
      pre_liab - max_payment
   );
   assert_eq!(read_token_balance(&env, &mm_collateral_ata()), pre_mm);
   assert_eq!(read_encumbrance(&env, &encumbrance_pda()), 0);
}

#[test]
fn fill_rfq_parlay_cashout_partial_free_liability() {
   let (mut env, m1, m2) = two_leg_setup();
   let bet_id = 1704u64;
   let stake = 5_000_000u64;
   fill_two_leg(&mut env, m1, m2, bet_id, stake);
   let bet = parlay_bet_pda_for(&user(), bet_id);
   let bd = decode_parlay_bet(&env, &bet);
   let combined = crate::common::uniform_parlay_combined_odds(20_000, 2);
   let max_payment = expected_cashout_payment(stake, bd.payout, combined);
   let amount_from_liability = max_payment / 2;
   credit_liability_free(&mut env, amount_from_liability);
   let cashout_id = 9304u64;
   let snaps = [
      CashoutSnapshot {
         event_state_sequence: 1,
         event_game_state: EventGameState::zeroed(),
      },
      CashoutSnapshot {
         event_state_sequence: 1,
         event_game_state: EventGameState::zeroed(),
      },
   ];
   let quote_legs = cashout_parlay_quote_legs(&bd.legs, &snaps);
   let sign_negated_cashout = |bet_id: u64,
                               cashout_id: u64,
                               stake: u64,
                               max_payment: u64,
                               bd: &crate::common::DecodedParlayBet,
                               quote_legs: &[spamm_aggregator::state::ParlayLegQuoted]|
    -> [u8; 64] {
      let mut header = [0u8; spamm_aggregator::state::RFQ_CASHOUT_PARLAY_MESSAGE_HEADER_LEN];
      spamm_aggregator::state::RfqCashoutParlayMessageHeader {
         network_domain: spamm_aggregator::constants::RFQ_NETWORK_DOMAIN,
         kind: spamm_aggregator::state::RFQ_CASHOUT_PARLAY_MESSAGE_KIND,
         user: pinocchio::Address::new_from_array(user().to_bytes()),
         orig_bet_id: bet_id,
         cashout_id,
         amount: stake,
         max_payment,
         offer_expiry: RFQ_OFFER_EXPIRY,
         maker_salt: 2,
         filler_address: pinocchio::Address::new_from_array(mm_program_id().to_bytes()),
         orig_amount: bd.amount,
         orig_payout: bd.payout,
         orig_timestamp: bd.timestamp,
         mm_program_id: pinocchio::Address::new_from_array(mm_program_id().to_bytes()),
         is_negated: bd.is_negated,
         num_legs: 2,
      }
      .write_header(&mut header)
      .unwrap();
      let mut legs_buf = vec![0u8; 2 * spamm_aggregator::state::PARLAY_LEG_QUOTED_LEN];
      spamm_aggregator::state::write_parlay_leg_quoted(&mut legs_buf, quote_legs).unwrap();
      let mut msg = Vec::with_capacity(header.len() + legs_buf.len());
      msg.extend_from_slice(&header);
      msg.extend_from_slice(&legs_buf);
      crate::common::rfq::sign_rfq_message(&msg)
   };
   let sig = sign_negated_cashout(bet_id, cashout_id, stake, max_payment, &bd, &quote_legs);
   let co = cashout_parlay_pda_for(&mm_program_id(), cashout_id);
   upsert_cashout_accounts(&mut env, co, cashout_escrow_placeholder());
   let pre_u = read_token_balance(&env, &user_collateral_ata());
   let pre_liab = read_token_balance(&env, &liability_token_ata());
   let pre_mm = read_token_balance(&env, &mm_collateral_ata());
   let data = FillRfqParlayCashoutIxData {
      orig_bet_id: bet_id,
      cashout_id,
      amount: stake,
      min_payout: 1,
      max_payment,
      offer_expiry: RFQ_OFFER_EXPIRY,
      maker_salt: 2,
      num_legs: 2,
      snapshots: rfq_parlay_cashout_snapshots(2, 1),
   };
   let r = env.run_ix(fill_rfq_parlay_cashout_instruction(
      &data,
      &sig,
      bet,
      co,
      cashout_escrow_placeholder(),
      cashout_escrow_placeholder(),
      &[m1, m2],
   ));
   assert_ok_record_cu("fill_rfq_parlay_cashout/partial_free_liability", &r);
   assert_eq!(
      read_token_balance(&env, &user_collateral_ata()),
      pre_u + max_payment
   );
   assert_eq!(
      read_token_balance(&env, &liability_token_ata()),
      pre_liab - max_payment
   );
   assert_eq!(read_token_balance(&env, &mm_collateral_ata()), pre_mm);
   assert_eq!(read_encumbrance(&env, &encumbrance_pda()), 0);
}

#[test]
fn fill_rfq_parlay_cashout_slippage() {
   let (mut env, m1, m2) = two_leg_setup();
   let bet_id = 1702u64;
   fill_two_leg(&mut env, m1, m2, bet_id, 5_000_000);
   let bet = parlay_bet_pda_for(&user(), bet_id);
   let bd = decode_parlay_bet(&env, &bet);
   let cashout_id = 9302u64;
   let snaps = [
      CashoutSnapshot {
         event_state_sequence: 1,
         event_game_state: EventGameState::zeroed(),
      },
      CashoutSnapshot {
         event_state_sequence: 1,
         event_game_state: EventGameState::zeroed(),
      },
   ];
   let quote_legs = cashout_parlay_quote_legs(&bd.legs, &snaps);
   let sig = sign_rfq_cashout_parlay_quote(
      &user(),
      bet_id,
      cashout_id,
      5_000_000,
      100,
      RFQ_OFFER_EXPIRY,
      &mm_program_id(),
      bd.amount,
      bd.payout,
      bd.timestamp,
      2,
      &quote_legs,
   );
   let co = cashout_parlay_pda_for(&mm_program_id(), cashout_id);
   upsert_cashout_accounts(&mut env, co, cashout_escrow_placeholder());
   let data = FillRfqParlayCashoutIxData {
      orig_bet_id: bet_id,
      cashout_id,
      amount: 5_000_000,
      min_payout: 1_000_000,
      max_payment: 100,
      offer_expiry: RFQ_OFFER_EXPIRY,
      maker_salt: 1,
      num_legs: 2,
      snapshots: rfq_parlay_cashout_snapshots(2, 1),
   };
   let r = env.run_ix(fill_rfq_parlay_cashout_instruction(
      &data,
      &sig,
      bet,
      co,
      cashout_escrow_placeholder(),
      cashout_escrow_placeholder(),
      &[m1, m2],
   ));
   assert_spamm_err(&r, SpammError::SlippageExceeded);
}

#[test]
fn fill_rfq_negated_parlay_cashout_pregame_full_success() {
   let (mut env, m1, m2) = two_leg_setup();
   let bet_id = 1790u64;
   let stake = 5_000_000u64;
   let odds = 13_333u32;
   let gs = EventGameState::zeroed();
   let quoted = [
      crate::common::parlay_leg(m1, 0, 1, gs).with_odds(0),
      crate::common::parlay_leg(m2, 1, 1, gs).with_odds(0),
   ];
   let table = crate::common::parlay_legs_rfq(&quoted);
   let mut msg = vec![0u8; spamm_aggregator::state::rfq_parlay_message_len(2)];
   let user_addr = pinocchio::Address::new_from_array(user().to_bytes());
   let mm_addr = pinocchio::Address::new_from_array(mm_program_id().to_bytes());
   spamm_aggregator::state::build_rfq_parlay_message(
      &mut msg,
      &user_addr,
      bet_id,
      true,
      2,
      &table[..2],
      stake * 2,
      odds,
      RFQ_OFFER_EXPIRY,
      1,
      &mm_addr,
   )
   .unwrap();
   let fill_sig = crate::common::rfq::sign_rfq_message(&msg);
   let bet = parlay_bet_pda_for(&user(), bet_id);
   env.upsert(bet, system_owned_empty());
   let fill_data = spamm_aggregator::instructions::FillRfqParlayIxData {
      is_negated: true,
      bet_id,
      amount: stake,
      max_stake: stake * 2,
      odds_scaled: odds,
      offer_expiry: RFQ_OFFER_EXPIRY,
      maker_salt: 1,
      num_legs: 2,
      legs: Box::new(table),
   };
   let r_fill = env.run_ix(crate::common::fill_rfq_parlay_instruction(
      &fill_data,
      &fill_sig,
      bet,
   ));
   assert!(r_fill.program_result.is_ok(), "negated parlay fill failed: {:?}", r_fill);

   let bd = decode_parlay_bet(&env, &bet);
   assert!(bd.is_negated);
   let max_payment = expected_cashout_payment(stake, bd.payout, odds);
   let cashout_id = 9390u64;
   let snaps = [
      CashoutSnapshot {
         event_state_sequence: 1,
         event_game_state: gs,
      },
      CashoutSnapshot {
         event_state_sequence: 1,
         event_game_state: gs,
      },
   ];
   let quote_legs = cashout_parlay_quote_legs(&bd.legs, &snaps);
   let sign_negated_cashout = |bet_id: u64,
                               cashout_id: u64,
                               stake: u64,
                               max_payment: u64,
                               bd: &crate::common::DecodedParlayBet,
                               quote_legs: &[spamm_aggregator::state::ParlayLegQuoted]|
    -> [u8; 64] {
      let mut header = [0u8; spamm_aggregator::state::RFQ_CASHOUT_PARLAY_MESSAGE_HEADER_LEN];
      spamm_aggregator::state::RfqCashoutParlayMessageHeader {
         network_domain: spamm_aggregator::constants::RFQ_NETWORK_DOMAIN,
         kind: spamm_aggregator::state::RFQ_CASHOUT_PARLAY_MESSAGE_KIND,
         user: pinocchio::Address::new_from_array(user().to_bytes()),
         orig_bet_id: bet_id,
         cashout_id,
         amount: stake,
         max_payment,
         offer_expiry: RFQ_OFFER_EXPIRY,
         maker_salt: 2,
         filler_address: pinocchio::Address::new_from_array(mm_program_id().to_bytes()),
         orig_amount: bd.amount,
         orig_payout: bd.payout,
         orig_timestamp: bd.timestamp,
         mm_program_id: pinocchio::Address::new_from_array(mm_program_id().to_bytes()),
         is_negated: bd.is_negated,
         num_legs: 2,
      }
      .write_header(&mut header)
      .unwrap();
      let mut legs_buf = vec![0u8; 2 * spamm_aggregator::state::PARLAY_LEG_QUOTED_LEN];
      spamm_aggregator::state::write_parlay_leg_quoted(&mut legs_buf, quote_legs).unwrap();
      let mut msg = Vec::with_capacity(header.len() + legs_buf.len());
      msg.extend_from_slice(&header);
      msg.extend_from_slice(&legs_buf);
      crate::common::rfq::sign_rfq_message(&msg)
   };
   let sig = sign_negated_cashout(bet_id, cashout_id, stake, max_payment, &bd, &quote_legs);
   let co = cashout_parlay_pda_for(&mm_program_id(), cashout_id);
   upsert_cashout_accounts(&mut env, co, cashout_escrow_placeholder());
   let data = FillRfqParlayCashoutIxData {
      orig_bet_id: bet_id,
      cashout_id,
      amount: stake,
      min_payout: 1,
      max_payment,
      offer_expiry: RFQ_OFFER_EXPIRY,
      maker_salt: 2,
      num_legs: 2,
      snapshots: rfq_parlay_cashout_snapshots(2, 1),
   };
   let r = env.run_ix(fill_rfq_parlay_cashout_instruction(
      &data,
      &sig,
      bet,
      co,
      cashout_escrow_placeholder(),
      cashout_escrow_placeholder(),
      &[m1, m2],
   ));
   assert_ok_record_cu("fill_rfq_parlay_cashout/negated_pregame_full", &r);
   assert_eq!(read_encumbrance(&env, &encumbrance_pda()), 0);
}

#[test]
fn fill_rfq_negated_parlay_cashout_live_claim_and_revert() {
   use spamm_aggregator::instructions::SET_LIVE_CASHOUT_DELAY_IX_DISCRIMINATOR;
   use solana_instruction::{AccountMeta, Instruction};

   let mut env = Env::new();
   let mut m1 = market_spread_pregame(event_id_soccer());
   let m2 = market_soccer_ft_pregame(event_id_soccer_b());
   let b1 = oracle_body_two_outcome(20_000, 20_000);
   let b2 = oracle_body_three_outcome(20_000, 20_000, 20_000);
   let _ = env.bootstrap_mm_with_markets(&[(m1, b1.as_slice()), (m2, b2.as_slice())]);
   env.set_clock_unix_timestamp(100);

   // Enable 30s live cashout delay.
   let set_delay_ix = Instruction::new_with_bytes(
      crate::common::agg_program_id(),
      &{
         let mut d = vec![SET_LIVE_CASHOUT_DELAY_IX_DISCRIMINATOR];
         d.extend_from_slice(&30u32.to_le_bytes());
         d
      },
      vec![
         AccountMeta::new_readonly(crate::common::admin(), true),
         AccountMeta::new(crate::common::config_pda(), false),
         AccountMeta::new_readonly(solana_sdk_ids::system_program::ID, false),
      ],
   );
   assert!(env.run_ix(set_delay_ix).program_result.is_ok());

   let fill_negated_live = |env: &mut Env, bet_id: u64, cashout_id: u64| -> (solana_pubkey::Pubkey, solana_pubkey::Pubkey, solana_pubkey::Pubkey) {
      let stake = 5_000_000u64;
      let odds = 13_333u32;
      let gs = EventGameState::zeroed();
      let quoted = [
         crate::common::parlay_leg(m1, 0, 2, gs).with_odds(0),
         crate::common::parlay_leg(m2, 1, 1, gs).with_odds(0),
      ];
      let table = crate::common::parlay_legs_rfq(&quoted);
      let mut msg = vec![0u8; spamm_aggregator::state::rfq_parlay_message_len(2)];
      let user_addr = pinocchio::Address::new_from_array(user().to_bytes());
      let mm_addr = pinocchio::Address::new_from_array(mm_program_id().to_bytes());
      let fill_salt = bet_id * 10 + 1;
      let cashout_salt = bet_id * 10 + 2;
      spamm_aggregator::state::build_rfq_parlay_message(
         &mut msg,
         &user_addr,
         bet_id,
         true,
         2,
         &table[..2],
         stake * 2,
         odds,
         RFQ_OFFER_EXPIRY,
         fill_salt,
         &mm_addr,
      )
      .unwrap();
      let fill_sig = crate::common::rfq::sign_rfq_message(&msg);
      let bet = parlay_bet_pda_for(&user(), bet_id);
      env.upsert(bet, system_owned_empty());
      let fill_data = spamm_aggregator::instructions::FillRfqParlayIxData {
         is_negated: true,
         bet_id,
         amount: stake,
         max_stake: stake * 2,
         odds_scaled: odds,
         offer_expiry: RFQ_OFFER_EXPIRY,
         maker_salt: fill_salt,
         num_legs: 2,
         legs: Box::new(table),
      };
      assert!(env
         .run_ix(crate::common::fill_rfq_parlay_instruction(&fill_data, &fill_sig, bet))
         .program_result
         .is_ok());

      let bd = decode_parlay_bet(env, &bet);
      let max_payment = expected_cashout_payment(stake, bd.payout, odds);
      let snaps = [
         CashoutSnapshot { event_state_sequence: 2, event_game_state: gs },
         CashoutSnapshot { event_state_sequence: 1, event_game_state: gs },
      ];
      let quote_legs = cashout_parlay_quote_legs(&bd.legs, &snaps);
      let mut header = [0u8; spamm_aggregator::state::RFQ_CASHOUT_PARLAY_MESSAGE_HEADER_LEN];
      spamm_aggregator::state::RfqCashoutParlayMessageHeader {
         network_domain: spamm_aggregator::constants::RFQ_NETWORK_DOMAIN,
         kind: spamm_aggregator::state::RFQ_CASHOUT_PARLAY_MESSAGE_KIND,
         user: pinocchio::Address::new_from_array(user().to_bytes()),
         orig_bet_id: bet_id,
         cashout_id,
         amount: stake,
         max_payment,
         offer_expiry: RFQ_OFFER_EXPIRY,
         maker_salt: cashout_salt,
         filler_address: pinocchio::Address::new_from_array(mm_program_id().to_bytes()),
         orig_amount: bd.amount,
         orig_payout: bd.payout,
         orig_timestamp: bd.timestamp,
         mm_program_id: pinocchio::Address::new_from_array(mm_program_id().to_bytes()),
         is_negated: bd.is_negated,
         num_legs: 2,
      }
      .write_header(&mut header)
      .unwrap();
      let mut legs_buf = vec![0u8; 2 * spamm_aggregator::state::PARLAY_LEG_QUOTED_LEN];
      spamm_aggregator::state::write_parlay_leg_quoted(&mut legs_buf, &quote_legs).unwrap();
      let mut msg = Vec::with_capacity(header.len() + legs_buf.len());
      msg.extend_from_slice(&header);
      msg.extend_from_slice(&legs_buf);
      let sig = crate::common::rfq::sign_rfq_message(&msg);
      let co = cashout_parlay_pda_for(&mm_program_id(), cashout_id);
      let escrow = crate::common::cashout_escrow_pda_for(&user(), bet_id, true);
      let escrow_ata = crate::common::bet_token_ata(&escrow);
      upsert_cashout_accounts(env, co, escrow);
      env.upsert(escrow_ata, system_owned_empty());
      let mut data_snaps = rfq_parlay_cashout_snapshots(2, 1);
      data_snaps[0].event_state_sequence = 2;
      let data = FillRfqParlayCashoutIxData {
         orig_bet_id: bet_id,
         cashout_id,
         amount: stake,
         min_payout: 1,
         max_payment,
         offer_expiry: RFQ_OFFER_EXPIRY,
         maker_salt: cashout_salt,
         num_legs: 2,
         snapshots: data_snaps,
      };
      let r_co = env.run_ix(fill_rfq_parlay_cashout_instruction(
         &data,
         &sig,
         bet,
         co,
         escrow,
         escrow_ata,
         &[m1, m2],
      ));
      assert!(r_co.program_result.is_ok(), "negated live cashout failed: {:?}", r_co);
      (bet, co, escrow)
   };

   // 1. Claim path after delay passes (live leg 1 requires valid EventSeqPDA).
   let (bet1, co1, escrow1) = fill_negated_live(&mut env, 1791, 9391);
   let eseq1 = crate::common::event_seq_pda(&m1.event_id, &crate::common::market_operator());
   env.upsert(eseq1, system_owned_empty());
   assert!(env
      .run_ix(crate::common::post_event_seq_instruction(
         crate::common::admin(),
         &m1.event_id,
         crate::common::market_operator(),
         &[(2, 200)],
      ))
      .program_result
      .is_ok());
   env.set_clock_unix_timestamp(140);
   let r_claim = env.run_ix(crate::common::claim_cashout_escrow_instruction_with_event_seqs(
      escrow1,
      crate::common::bet_token_ata(&escrow1),
      bet1,
      co1,
      &[eseq1],
   ));
   assert!(r_claim.program_result.is_ok(), "negated claim cashout escrow failed: {:?}", r_claim);

   // 2. Revert path: bet2 placed at ts=250 with seq=2 after seq=2 ended at ts=200.
   env.set_clock_unix_timestamp(250);
   let (bet2, co2, escrow2) = fill_negated_live(&mut env, 1792, 9392);
   let r_rev = env.run_ix(crate::common::revert_cashout_instruction_with_event_seq(
      bet2,
      co2,
      escrow2,
      crate::common::bet_token_ata(&escrow2),
      eseq1,
   ));
   assert!(r_rev.program_result.is_ok(), "negated revert cashout failed: {:?}", r_rev);
}
