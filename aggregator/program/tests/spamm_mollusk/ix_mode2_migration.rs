use solana_instruction::{AccountMeta, Instruction};
use solana_program_error::ProgramError;
use solana_pubkey::Pubkey;
use spamm_aggregator::{
   errors::SpammError,
   instructions::{
      CRANK_LIVE_NETTING_IX_DISCRIMINATOR, FillBetIxData, FillCashoutIxData, FillRfqParlayIxData,
      MIGRATE_BET_MODE0_TO_MODE1_IX_DISCRIMINATOR, MIGRATE_BET_MODE1_TO_MODE0_IX_DISCRIMINATOR,
      MIGRATE_PARLAY_MODE0_TO_MODE1_IX_DISCRIMINATOR,
      MIGRATE_PARLAY_MODE1_TO_MODE0_IX_DISCRIMINATOR, SET_NETTING_ROUTE_FREEZE_IX_DISCRIMINATOR,
   },
   state::{
      CASHOUT_ACCOUNT_DISCRIMINATOR, CASHOUT_PARLAY_ACCOUNT_DISCRIMINATOR, CashoutAccountData,
      CashoutParlayHeader, EventId, EventResultStatus, MarketId, MmEncumbrancePdaData,
      NETTING_FREEZE_OFFSET, NETTING_ROUTE_MODE0_NETTED, NETTING_ROUTE_MODE1_STREAMING,
      NettingKind, NettingScopeIxData, PORTFOLIO_MODE_GRIDS, PORTFOLIO_MODE_HYBRID,
      PORTFOLIO_MODE_STREAMING,
   },
};

use crate::common::{
   Env, MmKeys, RFQ_OFFER_EXPIRY, admin, agg_program_id, apply_results_to_parlay_instruction,
   assert_program_err, assert_spamm_err, bet_pda_for, cashout_escrow_pda_for,
   cashout_escrow_placeholder, cashout_parlay_pda_for, cashout_pda_for, clock_sysvar_pubkey,
   config_pda, create_netting_account_instruction, decode_bet, decode_parlay_bet,
   event_id_soccer, event_result_pda, fill_bet_instruction, fill_bet_instruction_mms,
   fill_cashout_instruction, fill_rfq_parlay_instruction_for,
   market_operator, mint_pubkey, mm_admin, netting_pda_for_scope,
   oracle_body_three_outcome, oracle_body_two_outcome, parlay_bet_pda_for, parlay_legs_rfq,
   post_event_result_instruction, read_netting_kind_and_peak, rent_sysvar_pubkey,
   rollback_bet_instruction, set_vault_portfolio_mode_instruction, settle_parlay_instruction_for,
   sign_rfq_parlay_quote_with_salt, system_owned_empty, user, wrong_signer,
};

fn mkt(event_id: EventId, period: u8, mkt: u16, player: u64, _is_pregame: bool) -> MarketId {
   MarketId {
      event_id,
      player,
      mkt,
      period,
      mint: mint_pubkey().to_bytes().into(),
      operator: market_operator().to_bytes().into(),
   }
}

fn read_enc_pair(env: &Env, enc_pda: &Pubkey) -> (u64, u64, u64, u64) {
   let data = env.get_account(enc_pda).unwrap().data.clone();
   let v = MmEncumbrancePdaData::view_checked(&data).unwrap();
   (
      v.encumbrance_mode0(),
      v.encumbrance_mode1(),
      v.open_total_payout_mode1(),
      v.seq(),
   )
}

fn set_freeze_ix(
   mm: &MmKeys,
   authority: Pubkey,
   event_id: &EventId,
   period: u8,
   operator: Pubkey,
   mint: Pubkey,
   frozen: u8,
) -> Instruction {
   let np = netting_pda_for_scope(&mm.program_id, event_id, period, &operator, &mint);
   let scope = NettingScopeIxData {
      event_id: *event_id,
      period,
      operator: operator.to_bytes().into(),
      mint: mint.to_bytes().into(),
   };
   let mut scope_buf = [0u8; spamm_aggregator::state::NETTING_SCOPE_IX_LEN];
   zeropod::write(&scope, &mut scope_buf).unwrap();
   let mut data = Vec::with_capacity(1 + spamm_aggregator::state::NETTING_SCOPE_IX_LEN + 1);
   data.push(SET_NETTING_ROUTE_FREEZE_IX_DISCRIMINATOR);
   data.extend_from_slice(&scope_buf);
   data.push(frozen);
   Instruction {
      program_id: agg_program_id(),
      accounts: vec![
         AccountMeta::new_readonly(authority, true),
         AccountMeta::new_readonly(config_pda(), false),
         AccountMeta::new_readonly(mm.program_id, false),
         AccountMeta::new_readonly(mm.config, false),
         AccountMeta::new_readonly(mm.encumbrance(), false),
         AccountMeta::new(np, false),
      ],
      data,
   }
}

fn migrate_bet_ix(
   disc: u8,
   authority: Pubkey,
   mm: &MmKeys,
   ticket: Pubkey,
   escrow: Pubkey,
   netting_pda: Pubkey,
   filler_idx: u8,
   include_rent: bool,
) -> Instruction {
   let mint = mint_pubkey();
   let (mm_info, _) = Pubkey::find_program_address(
      &[b"mm_info", mm.program_id.as_ref()],
      &agg_program_id(),
   );
   let mut accounts = vec![
      if include_rent {
         AccountMeta::new(authority, true)
      } else {
         AccountMeta::new_readonly(authority, true)
      },
      AccountMeta::new_readonly(config_pda(), false),
      AccountMeta::new_readonly(agg_program_id(), false),
      AccountMeta::new(ticket, false),
      AccountMeta::new_readonly(escrow, false),
      AccountMeta::new_readonly(mm.program_id, false),
      AccountMeta::new_readonly(mm_info, false),
      AccountMeta::new(mm.config, false),
      AccountMeta::new(mm.encumbrance(), false),
      AccountMeta::new(mm.collateral_ata(), false),
      AccountMeta::new(mm.liability_ata(), false),
      AccountMeta::new(netting_pda, false),
      AccountMeta::new_readonly(mint, false),
      AccountMeta::new_readonly(Pubkey::new_from_array(pinocchio_token::ID.to_bytes()), false),
      AccountMeta::new_readonly(solana_sdk_ids::system_program::id(), false),
   ];
   if include_rent {
      accounts.push(AccountMeta::new_readonly(rent_sysvar_pubkey(), false));
   }
   Instruction {
      program_id: agg_program_id(),
      accounts,
      data: vec![disc, filler_idx],
   }
}

#[test]
fn freeze_routes_new_fills_to_mode1_and_migrate_1_to_0_bypasses_freeze() {
   let mut env = Env::new();
   let mm = MmKeys::default_mm();
   let ev_a = event_id_soccer();
   let mid_a = mkt(ev_a, 1, 1, 0, true);
   let body = oracle_body_three_outcome(20_000, 35_000, 35_000);
   env.bootstrap_mm_with_markets(&[(mid_a, body.as_slice())]);
   env.approve_netting_operator(market_operator(), true);

   assert!(env
      .run_ix(set_vault_portfolio_mode_instruction(&mm, PORTFOLIO_MODE_HYBRID))
      .program_result
      .is_ok());

   let np_a = netting_pda_for_scope(&mm.program_id, &ev_a, 1, &market_operator(), &mint_pubkey());
   env.upsert(np_a, system_owned_empty());
   assert!(env
      .run_ix(create_netting_account_instruction(
         &mm,
         &ev_a,
         1,
         market_operator(),
         mint_pubkey(),
         NettingKind::FixedScorelineGrid,
      ))
      .program_result
      .is_ok());

   // Freeze NettingPda for new fills.
   let r_frz = env.run_ix(set_freeze_ix(
      &mm,
      mm_admin(),
      &ev_a,
      1,
      market_operator(),
      mint_pubkey(),
      1,
   ));
   assert!(r_frz.program_result.is_ok(), "freeze failed: {:?}", r_frz);
   assert_eq!(env.get_account(&np_a).unwrap().data[NETTING_FREEZE_OFFSET], 1);

   // New fill passing np_a automatically routes to Mode 1!
   let bet_1 = bet_pda_for(&user(), 61_001);
   env.upsert(bet_1, system_owned_empty());
   let fill_1 = FillBetIxData {
      bet_id: 61_001,
      market_id: mid_a,
      side: 0,
      amount: 10_000_000,
      min_odds_scaled: 15_000,
      event_state_sequence: 1,
      event_game_state: spamm_aggregator::state::EventGameState::zeroed(),
   };
   let r_fill = env.run_ix(fill_bet_instruction(&fill_1, bet_1, &mid_a, np_a));
   assert!(r_fill.program_result.is_ok(), "frozen fill failed: {:?}", r_fill);
   let dec_1 = decode_bet(&env, &bet_1);
   assert_eq!(dec_1.fillers[0].netting_route, NETTING_ROUTE_MODE1_STREAMING);
   assert_eq!(dec_1.fillers[0].mode1_fill_seq, 1);

   let (m0, m1, open1, seq1) = read_enc_pair(&env, &mm.encumbrance());
   assert_eq!(m0, 0);
   assert!(m1 > 0 && m1 == open1);
   assert_eq!(seq1, 1);

   // Migrate 1 -> 0 bypasses freeze and triggers #2A immediate unproven release!
   let escrow_1 = cashout_escrow_pda_for(&user(), 61_001, false);
   env.upsert(escrow_1, system_owned_empty());
   let r_mig = env.run_ix(migrate_bet_ix(
      MIGRATE_BET_MODE1_TO_MODE0_IX_DISCRIMINATOR,
      mm_admin(),
      &mm,
      bet_1,
      escrow_1,
      np_a,
      0,
      true,
   ));
   assert!(r_mig.program_result.is_ok(), "migrate 1->0 while frozen failed: {:?}", r_mig);
   let dec_1b = decode_bet(&env, &bet_1);
   assert_eq!(dec_1b.fillers[0].netting_route, NETTING_ROUTE_MODE0_NETTED);
   assert_eq!(dec_1b.fillers[0].mode1_fill_seq, 0);

   let (m0_b, m1_b, open1_b, seq_b) = read_enc_pair(&env, &mm.encumbrance());
   assert!(m0_b > 0);
   assert_eq!(m1_b, 0);
   assert_eq!(open1_b, 0);
   assert_eq!(seq_b, 2);

   // Unfreeze -> new fill routes to Mode 0 normally.
   assert!(env
      .run_ix(set_freeze_ix(
         &mm,
         mm_admin(),
         &ev_a,
         1,
         market_operator(),
         mint_pubkey(),
         0,
      ))
      .program_result
      .is_ok());
   let bet_2 = bet_pda_for(&user(), 61_002);
   env.upsert(bet_2, system_owned_empty());
   let fill_2 = FillBetIxData {
      bet_id: 61_002,
      market_id: mid_a,
      side: 1,
      amount: 5_000_000,
      min_odds_scaled: 15_000,
      event_state_sequence: 1,
      event_game_state: spamm_aggregator::state::EventGameState::zeroed(),
   };
   let r_fill2 = env.run_ix(fill_bet_instruction(&fill_2, bet_2, &mid_a, np_a));
   assert!(r_fill2.program_result.is_ok(), "unfrozen fill failed: {:?}", r_fill2);
   assert_eq!(decode_bet(&env, &bet_2).fillers[0].netting_route, NETTING_ROUTE_MODE0_NETTED);
}

#[test]
fn migrate_bet_roundtrip_0_to_1_and_back_and_reject_wrong_route() {
   let mut env = Env::new();
   let mm = MmKeys::default_mm();
   let ev_a = event_id_soccer();
   let mid_a = mkt(ev_a, 1, 1, 0, true);
   let body = oracle_body_three_outcome(20_000, 35_000, 35_000);
   env.bootstrap_mm_with_markets(&[(mid_a, body.as_slice())]);
   env.approve_netting_operator(market_operator(), true);

   assert!(env
      .run_ix(set_vault_portfolio_mode_instruction(&mm, PORTFOLIO_MODE_HYBRID))
      .program_result
      .is_ok());
   let np_a = netting_pda_for_scope(&mm.program_id, &ev_a, 1, &market_operator(), &mint_pubkey());
   env.upsert(np_a, system_owned_empty());
   assert!(env
      .run_ix(create_netting_account_instruction(
         &mm,
         &ev_a,
         1,
         market_operator(),
         mint_pubkey(),
         NettingKind::FixedScorelineGrid,
      ))
      .program_result
      .is_ok());

   let bet_1 = bet_pda_for(&user(), 62_001);
   env.upsert(bet_1, system_owned_empty());
   let fill_1 = FillBetIxData {
      bet_id: 62_001,
      market_id: mid_a,
      side: 0,
      amount: 10_000_000,
      min_odds_scaled: 15_000,
      event_state_sequence: 1,
      event_game_state: spamm_aggregator::state::EventGameState::zeroed(),
   };
   assert!(env.run_ix(fill_bet_instruction(&fill_1, bet_1, &mid_a, np_a)).program_result.is_ok());
   let escrow_1 = cashout_escrow_pda_for(&user(), 62_001, false);
   env.upsert(escrow_1, system_owned_empty());

   // Wrong direction: 1->0 on Mode 0 filler must fail.
   let r_bad = env.run_ix(migrate_bet_ix(
      MIGRATE_BET_MODE1_TO_MODE0_IX_DISCRIMINATOR,
      mm_admin(),
      &mm,
      bet_1,
      escrow_1,
      np_a,
      0,
      true,
   ));
   assert_spamm_err(&r_bad, SpammError::PortfolioModeMismatch);

   // 0 -> 1 succeeds!
   let r_01 = env.run_ix(migrate_bet_ix(
      MIGRATE_BET_MODE0_TO_MODE1_IX_DISCRIMINATOR,
      mm_admin(),
      &mm,
      bet_1,
      escrow_1,
      np_a,
      0,
      false,
   ));
   assert!(r_01.program_result.is_ok(), "migrate 0->1 failed: {:?}", r_01);
   assert_eq!(decode_bet(&env, &bet_1).fillers[0].netting_route, NETTING_ROUTE_MODE1_STREAMING);
   let (m0, m1, open1, _) = read_enc_pair(&env, &mm.encumbrance());
   assert_eq!(m0, 0);
   assert!(m1 > 0 && m1 == open1);

   // Wrong direction: 0->1 on Mode 1 filler must fail.
   let r_bad2 = env.run_ix(migrate_bet_ix(
      MIGRATE_BET_MODE0_TO_MODE1_IX_DISCRIMINATOR,
      mm_admin(),
      &mm,
      bet_1,
      escrow_1,
      np_a,
      0,
      false,
   ));
   assert_spamm_err(&r_bad2, SpammError::PortfolioModeMismatch);

   // 1 -> 0 succeeds and releases Mode 1 immediately!
   let r_10 = env.run_ix(migrate_bet_ix(
      MIGRATE_BET_MODE1_TO_MODE0_IX_DISCRIMINATOR,
      mm_admin(),
      &mm,
      bet_1,
      escrow_1,
      np_a,
      0,
      true,
   ));
   assert!(r_10.program_result.is_ok(), "migrate 1->0 failed: {:?}", r_10);
   assert_eq!(decode_bet(&env, &bet_1).fillers[0].netting_route, NETTING_ROUTE_MODE0_NETTED);
   let (m0_2, m1_2, open1_2, _) = read_enc_pair(&env, &mm.encumbrance());
   assert!(m0_2 > 0);
   assert_eq!(m1_2, 0);
   assert_eq!(open1_2, 0);
}

#[test]
fn migrate_negative_checks_wrong_mode_unauthorized_and_live_escrow() {
   let mut env = Env::new();
   let mm = MmKeys::default_mm();
   let ev_a = event_id_soccer();
   let mid_a = mkt(ev_a, 1, 1, 0, true);
   let body = oracle_body_three_outcome(20_000, 35_000, 35_000);
   env.bootstrap_mm_with_markets(&[(mid_a, body.as_slice())]);
   env.approve_netting_operator(market_operator(), true);

   let np_a = netting_pda_for_scope(&mm.program_id, &ev_a, 1, &market_operator(), &mint_pubkey());
   env.upsert(np_a, system_owned_empty());
   assert!(env
      .run_ix(create_netting_account_instruction(
         &mm,
         &ev_a,
         1,
         market_operator(),
         mint_pubkey(),
         NettingKind::FixedScorelineGrid,
      ))
      .program_result
      .is_ok());

   let bet_1 = bet_pda_for(&user(), 63_001);
   env.upsert(bet_1, system_owned_empty());
   let fill_1 = FillBetIxData {
      bet_id: 63_001,
      market_id: mid_a,
      side: 0,
      amount: 10_000_000,
      min_odds_scaled: 15_000,
      event_state_sequence: 1,
      event_game_state: spamm_aggregator::state::EventGameState::zeroed(),
   };
   assert!(env.run_ix(fill_bet_instruction(&fill_1, bet_1, &mid_a, np_a)).program_result.is_ok());
   let escrow_1 = cashout_escrow_pda_for(&user(), 63_001, false);
   env.upsert(escrow_1, system_owned_empty());

   // Wrong vault mode (Mode 0) -> freeze and migrate both fail.
   let r_frz_mode0 = env.run_ix(set_freeze_ix(
      &mm,
      mm_admin(),
      &ev_a,
      1,
      market_operator(),
      mint_pubkey(),
      1,
   ));
   assert_spamm_err(&r_frz_mode0, SpammError::PortfolioModeMismatch);
   let r_mig_mode0 = env.run_ix(migrate_bet_ix(
      MIGRATE_BET_MODE0_TO_MODE1_IX_DISCRIMINATOR,
      mm_admin(),
      &mm,
      bet_1,
      escrow_1,
      np_a,
      0,
      false,
   ));
   assert_spamm_err(&r_mig_mode0, SpammError::PortfolioModeMismatch);

   // Unauthorized caller fails on both freeze and migrate.
   let mut env2 = Env::new();
   env2.bootstrap_mm_with_markets(&[(mid_a, body.as_slice())]);
   env2.approve_netting_operator(market_operator(), true);
   assert!(env2
      .run_ix(set_vault_portfolio_mode_instruction(&mm, PORTFOLIO_MODE_HYBRID))
      .program_result
      .is_ok());
   env2.upsert(np_a, system_owned_empty());
   assert!(env2
      .run_ix(create_netting_account_instruction(
         &mm,
         &ev_a,
         1,
         market_operator(),
         mint_pubkey(),
         NettingKind::FixedScorelineGrid,
      ))
      .program_result
      .is_ok());
   env2.upsert(bet_1, system_owned_empty());
   assert!(env2.run_ix(fill_bet_instruction(&fill_1, bet_1, &mid_a, np_a)).program_result.is_ok());
   env2.upsert(escrow_1, system_owned_empty());

   let r_frz_unauth = env2.run_ix(set_freeze_ix(
      &mm,
      wrong_signer(),
      &ev_a,
      1,
      market_operator(),
      mint_pubkey(),
      1,
   ));
   assert_program_err(&r_frz_unauth, ProgramError::IncorrectAuthority);
   let r_mig_unauth = env2.run_ix(migrate_bet_ix(
      MIGRATE_BET_MODE0_TO_MODE1_IX_DISCRIMINATOR,
      wrong_signer(),
      &mm,
      bet_1,
      escrow_1,
      np_a,
      0,
      false,
   ));
   assert_program_err(&r_mig_unauth, ProgramError::IncorrectAuthority);

   // Live CashoutEscrow blocks migration.
   env2.upsert(
      escrow_1,
      solana_account::Account {
         lamports: 1_000_000,
         data: vec![1u8; 8],
         owner: agg_program_id(),
         executable: false,
         rent_epoch: 0,
      },
   );
   let r_mig_escrow = env2.run_ix(migrate_bet_ix(
      MIGRATE_BET_MODE0_TO_MODE1_IX_DISCRIMINATOR,
      mm_admin(),
      &mm,
      bet_1,
      escrow_1,
      np_a,
      0,
      false,
   ));
   assert_spamm_err(&r_mig_escrow, SpammError::InvalidCashout);
}

#[test]
fn migrate_parlay_roundtrip_and_mode2_live_sgp_rollback_does_not_touch_mode1() {
   let mut env = Env::new();
   let mm = MmKeys::default_mm();
   let ev_a = event_id_soccer();
   let mid_ml = mkt(ev_a, 1, 1, 0, true);
   let mid_ou = mkt(ev_a, 1, 1005, 0, true);
   let mid_live = mkt(ev_a, 1, 1, 0, false);
   let body_ml = oracle_body_three_outcome(20_000, 35_000, 35_000);
   let body_ou = oracle_body_three_outcome(19_000, 19_000, 19_000);
   env.bootstrap_mm_with_markets(&[
      (mid_ml, body_ml.as_slice()),
      (mid_ou, body_ou.as_slice()),
      (mid_live, body_ml.as_slice()),
   ]);
   env.approve_netting_operator(market_operator(), true);

   assert!(env
      .run_ix(set_vault_portfolio_mode_instruction(&mm, PORTFOLIO_MODE_HYBRID))
      .program_result
      .is_ok());
   let np_a = netting_pda_for_scope(&mm.program_id, &ev_a, 1, &market_operator(), &mint_pubkey());
   env.upsert(np_a, system_owned_empty());
   assert!(env
      .run_ix(create_netting_account_instruction(
         &mm,
         &ev_a,
         1,
         market_operator(),
         mint_pubkey(),
         NettingKind::FixedScorelineGrid,
      ))
      .program_result
      .is_ok());

   // Fill pregame 2-leg SGP in Mode 0.
   let stake = 10_000_000u64;
   let odds = 30_000u32;
   let bet_id = 64_001u64;
   let legs_in = [
      spamm_aggregator::state::ParlayLegQuoted {
         market_id: mid_ml,
         side: 0,
         event_state_sequence: 1,
         event_game_state: spamm_aggregator::state::EventGameState::zeroed(),
         odds_scaled: 20_000,
      },
      spamm_aggregator::state::ParlayLegQuoted {
         market_id: mid_ou,
         side: 0,
         event_state_sequence: 1,
         event_game_state: spamm_aggregator::state::EventGameState::zeroed(),
         odds_scaled: 15_000,
      },
   ];
   let table = parlay_legs_rfq(&legs_in);
   let n = legs_in.len() as u8;
   let sig = sign_rfq_parlay_quote_with_salt(
      &user(),
      &mm.program_id,
      bet_id,
      n,
      &table[..legs_in.len()],
      stake * 2,
      odds,
      RFQ_OFFER_EXPIRY,
      bet_id,
   );
   let p_bet = parlay_bet_pda_for(&user(), bet_id);
   env.upsert(p_bet, system_owned_empty());
   let p_data = FillRfqParlayIxData {
      is_negated: false,
      bet_id,
      amount: stake,
      max_stake: stake * 2,
      odds_scaled: odds,
      offer_expiry: RFQ_OFFER_EXPIRY,
      maker_salt: bet_id,
      num_legs: n,
      legs: Box::new(table),
   };
   let r_fill = env.run_ix(fill_rfq_parlay_instruction_for(
      &mm,
      &p_data,
      &sig,
      p_bet,
      np_a,
   ));
   assert!(r_fill.program_result.is_ok(), "sgp fill failed: {:?}", r_fill);
   let dec0 = decode_parlay_bet(&env, &p_bet);
   assert_eq!(dec0.netting_mode_flags, NETTING_ROUTE_MODE0_NETTED);
   let p_payout = dec0.payout;

   let escrow = cashout_escrow_pda_for(&user(), bet_id, true);
   env.upsert(escrow, system_owned_empty());

   // Migrate SGP 0 -> 1 (disc 158).
   let r_01 = env.run_ix(Instruction {
      program_id: agg_program_id(),
      accounts: migrate_bet_ix(
         MIGRATE_PARLAY_MODE0_TO_MODE1_IX_DISCRIMINATOR,
         mm_admin(),
         &mm,
         p_bet,
         escrow,
         np_a,
         0,
         false,
      )
      .accounts,
      data: vec![MIGRATE_PARLAY_MODE0_TO_MODE1_IX_DISCRIMINATOR],
   });
   assert!(r_01.program_result.is_ok(), "parlay 0->1 failed: {:?}", r_01);
   let dec1 = decode_parlay_bet(&env, &p_bet);
   assert_eq!(dec1.netting_mode_flags, NETTING_ROUTE_MODE1_STREAMING);
   assert_eq!(dec1.netted_grid_profit, 0);
   assert_eq!(dec1.mode1_fill_seq, 1);
   let (m0, m1, open1, seq1) = read_enc_pair(&env, &mm.encumbrance());
   assert_eq!(m0, 0);
   assert_eq!(m1, p_payout);
   assert_eq!(open1, p_payout);
   assert_eq!(seq1, 1);

   // Migrate SGP 1 -> 0 (disc 159).
   let r_10 = env.run_ix(Instruction {
      program_id: agg_program_id(),
      accounts: migrate_bet_ix(
         MIGRATE_PARLAY_MODE1_TO_MODE0_IX_DISCRIMINATOR,
         mm_admin(),
         &mm,
         p_bet,
         escrow,
         np_a,
         0,
         true,
      )
      .accounts,
      data: vec![MIGRATE_PARLAY_MODE1_TO_MODE0_IX_DISCRIMINATOR],
   });
   assert!(r_10.program_result.is_ok(), "parlay 1->0 failed: {:?}", r_10);
   let dec2 = decode_parlay_bet(&env, &p_bet);
   assert_eq!(dec2.netting_mode_flags, NETTING_ROUTE_MODE0_NETTED);
   assert_eq!(dec2.netted_grid_profit, p_payout);
   assert_eq!(dec2.mode1_fill_seq, 0);
   let (m0_2, m1_2, open1_2, seq2) = read_enc_pair(&env, &mm.encumbrance());
   assert_eq!(m0_2, p_payout);
   assert_eq!(m1_2, 0);
   assert_eq!(open1_2, 0);
   assert_eq!(seq2, 2);

   // Regression test (Bug 4): rolling back a live leg of a Mode 0 SGP in Mode 2 must NOT emit
   // a bogus LOG_OP_ROLLBACK into Mode 1's log_hash / seq / encumbrance_mode1.
   let live_id = 64_002u64;
   let live_legs = [
      spamm_aggregator::state::ParlayLegQuoted {
         market_id: mid_live,
         side: 0,
         event_state_sequence: 2,
         event_game_state: spamm_aggregator::state::EventGameState::zeroed(),
         odds_scaled: 20_000,
      },
      spamm_aggregator::state::ParlayLegQuoted {
         market_id: mid_ou,
         side: 0,
         event_state_sequence: 1,
         event_game_state: spamm_aggregator::state::EventGameState::zeroed(),
         odds_scaled: 15_000,
      },
   ];
   let l_table = parlay_legs_rfq(&live_legs);
   let l_n = live_legs.len() as u8;
   let l_sig = sign_rfq_parlay_quote_with_salt(
      &user(),
      &mm.program_id,
      live_id,
      l_n,
      &l_table[..live_legs.len()],
      stake * 2,
      odds,
      RFQ_OFFER_EXPIRY,
      live_id,
   );
   let lp_bet = parlay_bet_pda_for(&user(), live_id);
   env.upsert(lp_bet, system_owned_empty());
   let l_data = FillRfqParlayIxData {
      is_negated: false,
      bet_id: live_id,
      amount: stake,
      max_stake: stake * 2,
      odds_scaled: odds,
      offer_expiry: RFQ_OFFER_EXPIRY,
      maker_salt: live_id,
      num_legs: l_n,
      legs: Box::new(l_table),
   };
   let r_live = env.run_ix(fill_rfq_parlay_instruction_for(
      &mm,
      &l_data,
      &l_sig,
      lp_bet,
      np_a,
   ));
   assert!(r_live.program_result.is_ok(), "live sgp fill failed: {:?}", r_live);
   let (_, m1_before, open1_before, seq_before) = read_enc_pair(&env, &mm.encumbrance());
   assert_eq!(m1_before, 0);
   assert_eq!(open1_before, 0);
   assert_eq!(seq_before, 2);

   let r_rb = env.run_ix(rollback_bet_instruction(
      market_operator(),
      lp_bet,
      &[0],
   ));
   assert!(r_rb.program_result.is_ok(), "live sgp rollback failed: {:?}", r_rb);
   let (_, m1_after, open1_after, seq_after) = read_enc_pair(&env, &mm.encumbrance());
   assert_eq!(m1_after, 0);
   assert_eq!(open1_after, 0);
   assert_eq!(seq_after, 2);
}

#[test]
fn mode2_negated_parlay_routes_to_mode1_and_rejects_migration_to_mode0() {
   let mut env = Env::new();
   let mm = MmKeys::default_mm();
   let ev_a = event_id_soccer();
   let mid_sp = mkt(ev_a, 1, 1, 0, true);
   let mid_ou = mkt(ev_a, 1, 1005, 0, true);
   let body_ml = oracle_body_three_outcome(20_000, 35_000, 35_000);
   let body_ou = oracle_body_three_outcome(19_000, 19_000, 19_000);
   env.bootstrap_mm_with_markets(&[
      (mid_sp, body_ml.as_slice()),
      (mid_ou, body_ou.as_slice()),
   ]);
   env.approve_netting_operator(market_operator(), true);
   assert!(env
      .run_ix(set_vault_portfolio_mode_instruction(&mm, PORTFOLIO_MODE_HYBRID))
      .program_result
      .is_ok());
   let np_a = netting_pda_for_scope(&mm.program_id, &ev_a, 1, &market_operator(), &mint_pubkey());
   env.upsert(np_a, system_owned_empty());
   assert!(env
      .run_ix(create_netting_account_instruction(
         &mm,
         &ev_a,
         1,
         market_operator(),
         mint_pubkey(),
         NettingKind::FixedScorelineGrid,
      ))
      .program_result
      .is_ok());
   let bet_id = 77_901u64;
   let stake = 4_000_000u64;
   let odds = 13_333u32;
   let legs = [
      spamm_aggregator::state::ParlayLegQuoted {
         market_id: mid_sp,
         side: 0,
         event_state_sequence: 1,
         event_game_state: spamm_aggregator::state::EventGameState::zeroed(),
         odds_scaled: 0,
      },
      spamm_aggregator::state::ParlayLegQuoted {
         market_id: mid_ou,
         side: 0,
         event_state_sequence: 1,
         event_game_state: spamm_aggregator::state::EventGameState::zeroed(),
         odds_scaled: 0,
      },
   ];
   let table = parlay_legs_rfq(&legs);
   let mut msg = vec![0u8; spamm_aggregator::state::rfq_parlay_message_len(2)];
   let user_addr = pinocchio::Address::new_from_array(user().to_bytes());
   let mm_addr = pinocchio::Address::new_from_array(mm.program_id.to_bytes());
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
      bet_id,
      &mm_addr,
   )
   .unwrap();
   let sig = crate::common::rfq::sign_rfq_message(&msg);
   let bet = parlay_bet_pda_for(&user(), bet_id);
   env.upsert(bet, system_owned_empty());
   let data = FillRfqParlayIxData {
      is_negated: true,
      bet_id,
      amount: stake,
      max_stake: stake * 2,
      odds_scaled: odds,
      offer_expiry: RFQ_OFFER_EXPIRY,
      maker_salt: bet_id,
      num_legs: 2,
      legs: Box::new(table),
   };
   let r_fill = env.run_ix(fill_rfq_parlay_instruction_for(
      &mm,
      &data,
      &sig,
      bet,
      solana_sdk_ids::system_program::id(),
   ));
   assert!(r_fill.program_result.is_ok(), "mode2 negated fill failed: {:?}", r_fill);
   let (m0, m1, open1, seq) = read_enc_pair(&env, &mm.encumbrance());
   assert_eq!(m0, 0, "negated parlay must never enter Mode 0");
   assert!(m1 > 0 && open1 == m1 && seq == 1, "negated parlay must route straight to Mode 1");

   let escrow = cashout_escrow_pda_for(&user(), bet_id, true);
   env.upsert(escrow, system_owned_empty());
   let r_mig = env.run_ix(Instruction {
      program_id: agg_program_id(),
      accounts: migrate_bet_ix(
         MIGRATE_PARLAY_MODE1_TO_MODE0_IX_DISCRIMINATOR,
         mm_admin(),
         &mm,
         bet,
         escrow,
         np_a,
         0,
         true,
      )
      .accounts,
      data: vec![MIGRATE_PARLAY_MODE1_TO_MODE0_IX_DISCRIMINATOR],
   });
   assert_spamm_err(&r_mig, SpammError::PortfolioModeMismatch);
}

#[test]
fn migrate_live_cranked_cashout_roundtrip_and_settle_clean() {
   let mut env = Env::new();
   let mm_buyer = MmKeys::default_mm();
   let mm = MmKeys::extra(1);
   let ev_a = event_id_soccer();
   let mid_live = mkt(ev_a, 1, 51, 0, false); // soccer O/U 0.25 live
   let body = oracle_body_two_outcome(20_000, 20_000);
   env.bootstrap_mm_with_markets(&[(mid_live, body.as_slice())]);
   env.bootstrap_extra_mm(&mm, &[(mid_live, body.as_slice())]);
   env.patch_event_state_sequence(&ev_a, 2);
   env.patch_event_state_sequence_at(&mm, &ev_a, 2);
   env.approve_netting_operator(market_operator(), true);
   env.set_clock_unix_timestamp(1_000);

   assert!(env
      .run_ix(set_vault_portfolio_mode_instruction(&mm, PORTFOLIO_MODE_HYBRID))
      .program_result
      .is_ok());
   let np_a = netting_pda_for_scope(&mm.program_id, &ev_a, 1, &market_operator(), &mint_pubkey());
   env.upsert(np_a, system_owned_empty());
   assert!(env
      .run_ix(create_netting_account_instruction(
         &mm,
         &ev_a,
         1,
         market_operator(),
         mint_pubkey(),
         NettingKind::FixedScorelineGrid,
      ))
      .program_result
      .is_ok());

   let bet_id = 65_001u64;
   let bet = bet_pda_for(&user(), bet_id);
   env.upsert(bet, system_owned_empty());
   let fill_1 = FillBetIxData {
      bet_id,
      market_id: mid_live,
      side: 0,
      amount: 10_000_000,
      min_odds_scaled: 15_000,
      event_state_sequence: 2,
      event_game_state: spamm_aggregator::state::EventGameState::zeroed(),
   };
   let mut fill_ix = fill_bet_instruction(&fill_1, bet, &mid_live, np_a);
   let mm_off = fill_ix.accounts.len() - 9;
   fill_ix.accounts[mm_off] = AccountMeta::new_readonly(mm.program_id, false);
   fill_ix.accounts[mm_off + 1] = AccountMeta::new(mm.config, false);
   fill_ix.accounts[mm_off + 2] = AccountMeta::new(mm.event_state(&ev_a), false);
   fill_ix.accounts[mm_off + 3] = AccountMeta::new(mm.market_data(&mid_live), false);
   fill_ix.accounts[mm_off + 4] = AccountMeta::new(mm.encumbrance(), false);
   fill_ix.accounts[mm_off + 5] = AccountMeta::new(mm.liability_ata(), false);
   fill_ix.accounts[mm_off + 6] = AccountMeta::new(mm.collateral_ata(), false);
   fill_ix.accounts[mm_off + 7] = AccountMeta::new(np_a, false);
   fill_ix.accounts[mm_off + 8] = AccountMeta::new_readonly(mm.mm_info(), false);
   assert!(env.run_ix(fill_ix).program_result.is_ok());

   // Cash out the full live bet to `mm_buyer` (`default_mm`) into a novated `CashoutAccount`.
   let cashout_id = 95_001u64;
   let co = cashout_pda_for(&mm_buyer.program_id, cashout_id);
   let escrow_co = cashout_escrow_pda_for(&user(), bet_id, false);
   let escrow_co_ata = crate::common::bet_token_ata(&escrow_co);
   crate::common::upsert_cashout_accounts(&mut env, co, escrow_co);
   let co_data = FillCashoutIxData {
      orig_bet_id: bet_id,
      cashout_id,
      amount: 10_000_000,
      min_payout: 1,
      event_game_state: spamm_aggregator::state::EventGameState::zeroed(),
      event_state_sequence: 2,
   };
   let co_ix = fill_cashout_instruction(
      &co_data,
      bet,
      co,
      escrow_co,
      escrow_co_ata,
      &mid_live,
   );
   let r_co = env.run_ix(co_ix);
   assert!(r_co.program_result.is_ok(), "fill_cashout failed: {:?}", r_co);

   // Post valid EventSeqPDA and claim the cashout escrow so `co` is live with no escrow.
   let eseq = crate::common::event_seq_pda(&ev_a, &market_operator());
   env.upsert(eseq, system_owned_empty());
   assert!(env
      .run_ix(crate::common::post_event_seq_instruction(
         admin(),
         &ev_a,
         market_operator(),
         &[(2, u64::MAX)],
      ))
      .program_result
      .is_ok());

   let deadline = {
      let raw = &env.get_account(&co).unwrap().data;
      assert_eq!(raw[0], CASHOUT_ACCOUNT_DISCRIMINATOR);
      CashoutAccountData::decode_header(raw).unwrap().rollback_deadline
   };
   env.set_clock_unix_timestamp((deadline + 100) as i64);
   let r_claim = env.run_ix(crate::common::claim_cashout_escrow_instruction_with_event_seqs(
      escrow_co,
      escrow_co_ata,
      bet,
      co,
      &[eseq],
   ));
   assert!(r_claim.program_result.is_ok(), "claim cashout escrow failed: {:?}", r_claim);

   // Crank the live `CashoutAccount` after the rollback deadline.
   let crank_ix = Instruction {
      program_id: agg_program_id(),
      accounts: vec![
         AccountMeta::new(co, false),
         AccountMeta::new_readonly(clock_sysvar_pubkey(), false),
         AccountMeta::new_readonly(mm.program_id, false),
         AccountMeta::new(mm.encumbrance(), false),
         AccountMeta::new(np_a, false),
      ],
      data: vec![CRANK_LIVE_NETTING_IX_DISCRIMINATOR],
   };
   let r_crank = env.run_ix(crank_ix);
   assert!(r_crank.program_result.is_ok(), "crank cashout failed: {:?}", r_crank);
   {
      let raw = &env.get_account(&co).unwrap().data;
      assert!(CashoutAccountData::decode_header(raw).unwrap().mode0_live_cranked);
   }

   // Migrate live-cranked `CashoutAccount` Mode 0 -> 1 and back Mode 1 -> 0 (C-2 regression).
   let r_01 = env.run_ix(migrate_bet_ix(
      MIGRATE_BET_MODE0_TO_MODE1_IX_DISCRIMINATOR,
      mm.admin,
      &mm,
      co,
      escrow_co,
      np_a,
      0,
      false,
   ));
   assert!(r_01.program_result.is_ok(), "cashout 0->1 failed: {:?}", r_01);
   let (m0_1, m1_1, _, _) = read_enc_pair(&env, &mm.encumbrance());
   assert_eq!(m0_1, 0);
   assert!(m1_1 > 0);

   let r_10 = env.run_ix(migrate_bet_ix(
      MIGRATE_BET_MODE1_TO_MODE0_IX_DISCRIMINATOR,
      mm.admin,
      &mm,
      co,
      escrow_co,
      np_a,
      0,
      true,
   ));
   assert!(r_10.program_result.is_ok(), "cashout 1->0 failed: {:?}", r_10);
   let (m0_2, m1_2, _, _) = read_enc_pair(&env, &mm.encumbrance());
   assert!(m0_2 > 0);
   assert_eq!(m1_2, 0);

   // Settle cleanly and confirm zero stuck encumbrance and zero grid peak.
   let er = event_result_pda(&ev_a, &market_operator(), 1);
   env.upsert(er, system_owned_empty());
   assert!(env
      .run_ix(post_event_result_instruction(
         admin(),
         &ev_a,
         market_operator(),
         1,
         EventResultStatus::Final,
         0,
         0,
      ))
      .program_result
      .is_ok());
   let co_feepayer = {
      let raw = &env.get_account(&co).unwrap().data;
      Pubkey::new_from_array(*CashoutAccountData::decode_header(raw).unwrap().feepayer.as_array())
   };
   let settle_ix = Instruction {
      program_id: agg_program_id(),
      accounts: vec![
         AccountMeta::new_readonly(admin(), true),
         AccountMeta::new(co, false),
         AccountMeta::new(co_feepayer, false),
         AccountMeta::new_readonly(mm_buyer.program_id, false),
         AccountMeta::new(mm_buyer.liability_ata(), false),
         AccountMeta::new_readonly(config_pda(), false),
         AccountMeta::new_readonly(agg_program_id(), false),
         AccountMeta::new_readonly(mint_pubkey(), false),
         AccountMeta::new_readonly(mollusk_svm_programs_token::token::ID, false),
         AccountMeta::new_readonly(escrow_co, false),
         AccountMeta::new(mm_buyer.encumbrance(), false),
         AccountMeta::new_readonly(er, false),
         AccountMeta::new_readonly(eseq, false),
         AccountMeta::new_readonly(mm.program_id, false),
         AccountMeta::new_readonly(mm.config, false),
         AccountMeta::new(mm.encumbrance(), false),
         AccountMeta::new(mm.liability_ata(), false),
         AccountMeta::new(np_a, false),
      ],
      data: vec![spamm_aggregator::instructions::SETTLE_BET_IX_DISCRIMINATOR],
   };
   let r_settle = env.run_ix(settle_ix);
   assert!(r_settle.program_result.is_ok(), "settle cashout failed: {:?}", r_settle);
   assert_eq!(read_netting_kind_and_peak(&env, &np_a).1, 0);
   let (m0_f, m1_f, open1_f, _) = read_enc_pair(&env, &mm.encumbrance());
   assert_eq!(m0_f, 0);
   assert_eq!(m1_f, 0);
   assert_eq!(open1_f, 0);
}

#[test]
fn migrate_novated_cashout_parlay_roundtrip() {
   let mut env = Env::new();
   let mm_buyer = MmKeys::default_mm();
   let mm = MmKeys::extra(1);
   let ev_a = event_id_soccer();
   let mid_ml = mkt(ev_a, 1, 1, 0, true);
   let mid_ou = mkt(ev_a, 1, 1005, 0, true);
   let body_ml = oracle_body_three_outcome(20_000, 35_000, 35_000);
   let body_ou = oracle_body_three_outcome(19_000, 19_000, 19_000);
   env.bootstrap_mm_with_markets(&[
      (mid_ml, body_ml.as_slice()),
      (mid_ou, body_ou.as_slice()),
   ]);
   env.bootstrap_extra_mm(
      &mm,
      &[
         (mid_ml, body_ml.as_slice()),
         (mid_ou, body_ou.as_slice()),
      ],
   );
   env.approve_netting_operator(market_operator(), true);
   assert!(env
      .run_ix(set_vault_portfolio_mode_instruction(&mm, PORTFOLIO_MODE_HYBRID))
      .program_result
      .is_ok());
   let np_a = netting_pda_for_scope(&mm.program_id, &ev_a, 1, &market_operator(), &mint_pubkey());
   env.upsert(np_a, system_owned_empty());
   assert!(env
      .run_ix(create_netting_account_instruction(
         &mm,
         &ev_a,
         1,
         market_operator(),
         mint_pubkey(),
         NettingKind::FixedScorelineGrid,
      ))
      .program_result
      .is_ok());

   let bet_id = 66_001u64;
   let stake = 10_000_000u64;
   let odds = 30_000u32;
   let legs_in = [
      spamm_aggregator::state::ParlayLegQuoted {
         market_id: mid_ml,
         side: 0,
         event_state_sequence: 1,
         event_game_state: spamm_aggregator::state::EventGameState::zeroed(),
         odds_scaled: 20_000,
      },
      spamm_aggregator::state::ParlayLegQuoted {
         market_id: mid_ou,
         side: 0,
         event_state_sequence: 1,
         event_game_state: spamm_aggregator::state::EventGameState::zeroed(),
         odds_scaled: 15_000,
      },
   ];
   let table = parlay_legs_rfq(&legs_in);
   let sig = sign_rfq_parlay_quote_with_salt(
      &user(),
      &mm.program_id,
      bet_id,
      2,
      &table[..2],
      stake * 2,
      odds,
      RFQ_OFFER_EXPIRY,
      bet_id,
   );
   let p_bet = parlay_bet_pda_for(&user(), bet_id);
   env.upsert(p_bet, system_owned_empty());
   let p_data = FillRfqParlayIxData {
      is_negated: false,
      bet_id,
      amount: stake,
      max_stake: stake * 2,
      odds_scaled: odds,
      offer_expiry: RFQ_OFFER_EXPIRY,
      maker_salt: bet_id,
      num_legs: 2,
      legs: Box::new(table),
   };
   assert!(env
      .run_ix(fill_rfq_parlay_instruction_for(&mm, &p_data, &sig, p_bet, np_a))
      .program_result
      .is_ok());

   // Cash out to `mm_buyer` (`default_mm`) so it novates into `CashoutParlay` (no self-fill burn).
   let cashout_id = 96_001u64;
   let co = cashout_parlay_pda_for(&mm_buyer.program_id, cashout_id);
   let escrow = cashout_escrow_pda_for(&user(), bet_id, true);
   env.upsert(co, system_owned_empty());
   env.upsert(escrow, system_owned_empty());
   let co_data = spamm_aggregator::instructions::FillParlayCashoutIxData {
      orig_bet_id: bet_id,
      cashout_id,
      amount: stake,
      min_payout: 1,
      num_legs: 2,
      snapshots: crate::common::parlay_cashout_snapshots(2, 1),
   };
   let co_ix = crate::common::fill_parlay_cashout_instruction(
      &co_data,
      p_bet,
      co,
      escrow,
      cashout_escrow_placeholder(),
      &[mid_ml, mid_ou],
   );
   let r_co = env.run_ix(co_ix);
   assert!(r_co.program_result.is_ok(), "fill_parlay_cashout failed: {:?}", r_co);
   {
      let raw = &env.get_account(&co).unwrap().data;
      assert_eq!(raw[0], CASHOUT_PARLAY_ACCOUNT_DISCRIMINATOR);
      let hdr = unsafe {
         <CashoutParlayHeader as zeropod::Layout>::view_unchecked(
            &raw[..spamm_aggregator::state::CASHOUT_PARLAY_HEADER_LEN],
         )
      };
      assert_eq!(hdr.cashout_id(), cashout_id);
   }

   let r_01 = env.run_ix(Instruction {
      program_id: agg_program_id(),
      accounts: migrate_bet_ix(
         MIGRATE_PARLAY_MODE0_TO_MODE1_IX_DISCRIMINATOR,
         mm.admin,
         &mm,
         co,
         escrow,
         np_a,
         0,
         false,
      )
      .accounts,
      data: vec![MIGRATE_PARLAY_MODE0_TO_MODE1_IX_DISCRIMINATOR],
   });
   assert!(r_01.program_result.is_ok(), "cashout_parlay 0->1 failed: {:?}", r_01);
   let (m0_1, m1_1, _, _) = read_enc_pair(&env, &mm.encumbrance());
   assert_eq!(m0_1, 0);
   assert!(m1_1 > 0);

   let r_10 = env.run_ix(Instruction {
      program_id: agg_program_id(),
      accounts: migrate_bet_ix(
         MIGRATE_PARLAY_MODE1_TO_MODE0_IX_DISCRIMINATOR,
         mm.admin,
         &mm,
         co,
         escrow,
         np_a,
         0,
         true,
      )
      .accounts,
      data: vec![MIGRATE_PARLAY_MODE1_TO_MODE0_IX_DISCRIMINATOR],
   });
   assert!(r_10.program_result.is_ok(), "cashout_parlay 1->0 failed: {:?}", r_10);
   let (m0_2, m1_2, _, _) = read_enc_pair(&env, &mm.encumbrance());
   assert!(m0_2 > 0);
   assert_eq!(m1_2, 0);
}

#[test]
fn migrate_single_bet_second_filler_idx() {
   let mut env = Env::new();
   let mm_a = MmKeys::default_mm();
   let mm_b = MmKeys::extra(1);
   let ev_a = event_id_soccer();
   let mid_a = mkt(ev_a, 1, 1, 0, true);
   let body_a = oracle_body_three_outcome(22_000, 18_000, 18_000);
   let body_b = oracle_body_three_outcome(20_000, 35_000, 35_000);
   env.bootstrap_mm_with_markets(&[(mid_a, body_a.as_slice())]);
   env.bootstrap_extra_mm(&mm_b, &[(mid_a, body_b.as_slice())]);
   env.approve_netting_operator(market_operator(), true);

   assert!(env
      .run_ix(set_vault_portfolio_mode_instruction(&mm_b, PORTFOLIO_MODE_HYBRID))
      .program_result
      .is_ok());
   let np_b = netting_pda_for_scope(&mm_b.program_id, &ev_a, 1, &market_operator(), &mint_pubkey());
   env.upsert(np_b, system_owned_empty());
   assert!(env
      .run_ix(create_netting_account_instruction(
         &mm_b,
         &ev_a,
         1,
         market_operator(),
         mint_pubkey(),
         NettingKind::FixedScorelineGrid,
      ))
      .program_result
      .is_ok());

   let bet_id = 67_001u64;
   let bet = bet_pda_for(&user(), bet_id);
   env.upsert(bet, system_owned_empty());
   let fill = FillBetIxData {
      bet_id,
      market_id: mid_a,
      side: 0,
      amount: 200_000_000,
      min_odds_scaled: 15_000,
      event_state_sequence: 1,
      event_game_state: spamm_aggregator::state::EventGameState::zeroed(),
   };
   let r_fill = env.run_ix(fill_bet_instruction_mms(
      &fill,
      bet,
      &[(&mm_a, crate::common::fill_bet_netting_placeholder()), (&mm_b, np_b)],
      &mid_a,
   ));
   assert!(r_fill.program_result.is_ok(), "multi-filler fill failed: {:?}", r_fill);
   assert_eq!(decode_bet(&env, &bet).fillers.len(), 2);

   let escrow = cashout_escrow_pda_for(&user(), bet_id, false);
   env.upsert(escrow, system_owned_empty());
   let (mm_info_b, _) = Pubkey::find_program_address(
      &[b"mm_info", mm_b.program_id.as_ref()],
      &agg_program_id(),
   );
   let r_01 = env.run_ix(Instruction {
      program_id: agg_program_id(),
      accounts: vec![
         AccountMeta::new_readonly(mm_b.admin, true),
         AccountMeta::new_readonly(config_pda(), false),
         AccountMeta::new_readonly(agg_program_id(), false),
         AccountMeta::new(bet, false),
         AccountMeta::new_readonly(escrow, false),
         AccountMeta::new_readonly(mm_b.program_id, false),
         AccountMeta::new_readonly(mm_info_b, false),
         AccountMeta::new(mm_b.config, false),
         AccountMeta::new(mm_b.encumbrance(), false),
         AccountMeta::new(mm_b.collateral_ata(), false),
         AccountMeta::new(mm_b.liability_ata(), false),
         AccountMeta::new(np_b, false),
         AccountMeta::new_readonly(mint_pubkey(), false),
         AccountMeta::new_readonly(Pubkey::new_from_array(pinocchio_token::ID.to_bytes()), false),
         AccountMeta::new_readonly(solana_sdk_ids::system_program::id(), false),
      ],
      data: vec![MIGRATE_BET_MODE0_TO_MODE1_IX_DISCRIMINATOR, 1u8],
   });
   assert!(r_01.program_result.is_ok(), "migrate filler_idx=1 0->1 failed: {:?}", r_01);
   let dec = decode_bet(&env, &bet);
   assert_eq!(dec.fillers[0].netting_route, 0);
   assert_eq!(dec.fillers[1].netting_route, NETTING_ROUTE_MODE1_STREAMING);
}

#[test]
fn migrate_parlay_1_to_0_while_frozen() {
   let mut env = Env::new();
   let mm = MmKeys::default_mm();
   let ev_a = event_id_soccer();
   let mid_ml = mkt(ev_a, 1, 1, 0, true);
   let mid_ou = mkt(ev_a, 1, 1005, 0, true);
   let body_ml = oracle_body_three_outcome(20_000, 35_000, 35_000);
   let body_ou = oracle_body_three_outcome(19_000, 19_000, 19_000);
   env.bootstrap_mm_with_markets(&[
      (mid_ml, body_ml.as_slice()),
      (mid_ou, body_ou.as_slice()),
   ]);
   env.approve_netting_operator(market_operator(), true);
   assert!(env
      .run_ix(set_vault_portfolio_mode_instruction(&mm, PORTFOLIO_MODE_HYBRID))
      .program_result
      .is_ok());
   let np_a = netting_pda_for_scope(&mm.program_id, &ev_a, 1, &market_operator(), &mint_pubkey());
   env.upsert(np_a, system_owned_empty());
   assert!(env
      .run_ix(create_netting_account_instruction(
         &mm,
         &ev_a,
         1,
         market_operator(),
         mint_pubkey(),
         NettingKind::FixedScorelineGrid,
      ))
      .program_result
      .is_ok());

   // Freeze NettingPda so new SGP fills route to Mode 1.
   assert!(env
      .run_ix(set_freeze_ix(
         &mm,
         mm_admin(),
         &ev_a,
         1,
         market_operator(),
         mint_pubkey(),
         1,
      ))
      .program_result
      .is_ok());

   let bet_id = 68_001u64;
   let stake = 10_000_000u64;
   let odds = 30_000u32;
   let legs_in = [
      spamm_aggregator::state::ParlayLegQuoted {
         market_id: mid_ml,
         side: 0,
         event_state_sequence: 1,
         event_game_state: spamm_aggregator::state::EventGameState::zeroed(),
         odds_scaled: 20_000,
      },
      spamm_aggregator::state::ParlayLegQuoted {
         market_id: mid_ou,
         side: 0,
         event_state_sequence: 1,
         event_game_state: spamm_aggregator::state::EventGameState::zeroed(),
         odds_scaled: 15_000,
      },
   ];
   let table = parlay_legs_rfq(&legs_in);
   let sig = sign_rfq_parlay_quote_with_salt(
      &user(),
      &mm.program_id,
      bet_id,
      2,
      &table[..2],
      stake * 2,
      odds,
      RFQ_OFFER_EXPIRY,
      bet_id,
   );
   let p_bet = parlay_bet_pda_for(&user(), bet_id);
   env.upsert(p_bet, system_owned_empty());
   let p_data = FillRfqParlayIxData {
      is_negated: false,
      bet_id,
      amount: stake,
      max_stake: stake * 2,
      odds_scaled: odds,
      offer_expiry: RFQ_OFFER_EXPIRY,
      maker_salt: bet_id,
      num_legs: 2,
      legs: Box::new(table),
   };
   assert!(env
      .run_ix(fill_rfq_parlay_instruction_for(&mm, &p_data, &sig, p_bet, np_a))
      .program_result
      .is_ok());
   assert_eq!(decode_parlay_bet(&env, &p_bet).netting_mode_flags, NETTING_ROUTE_MODE1_STREAMING);

   // Migrate parlay 1 -> 0 while frozen must succeed (bypasses `route_new_to_mode1`).
   let escrow = cashout_escrow_pda_for(&user(), bet_id, true);
   env.upsert(escrow, system_owned_empty());
   let r_10 = env.run_ix(Instruction {
      program_id: agg_program_id(),
      accounts: migrate_bet_ix(
         MIGRATE_PARLAY_MODE1_TO_MODE0_IX_DISCRIMINATOR,
         mm_admin(),
         &mm,
         p_bet,
         escrow,
         np_a,
         0,
         true,
      )
      .accounts,
      data: vec![MIGRATE_PARLAY_MODE1_TO_MODE0_IX_DISCRIMINATOR],
   });
   assert!(r_10.program_result.is_ok(), "parlay 1->0 while frozen failed: {:?}", r_10);
   assert_eq!(decode_parlay_bet(&env, &p_bet).netting_mode_flags, NETTING_ROUTE_MODE0_NETTED);

   // Settle cleanly and confirm zero stuck encumbrance/grid cells.
   let er = event_result_pda(&ev_a, &market_operator(), 1);
   env.upsert(er, system_owned_empty());
   assert!(env
      .run_ix(post_event_result_instruction(
         admin(),
         &ev_a,
         market_operator(),
         1,
         EventResultStatus::Final,
         2,
         1,
      ))
      .program_result
      .is_ok());
   assert!(env
      .run_ix(apply_results_to_parlay_instruction(p_bet, &[0, 1], &[er, er]))
      .program_result
      .is_ok());
   assert!(env
      .run_ix(settle_parlay_instruction_for(
         &mm,
         p_bet,
         bet_id,
         np_a,
         solana_sdk_ids::system_program::ID,
         None,
      ))
      .program_result
      .is_ok());
   assert_eq!(read_netting_kind_and_peak(&env, &np_a).1, 0);
   let (m0_f, m1_f, open1_f, _) = read_enc_pair(&env, &mm.encumbrance());
   assert_eq!(m0_f, 0);
   assert_eq!(m1_f, 0);
   assert_eq!(open1_f, 0);
}

#[test]
fn set_vault_portfolio_mode_transitions_and_guards() {
   let mut env = Env::new();
   let mm = MmKeys::default_mm();
   let ev_a = event_id_soccer();
   let mid_a = mkt(ev_a, 1, 1, 0, true);
   let body = oracle_body_three_outcome(20_000, 35_000, 35_000);
   env.bootstrap_mm_with_markets(&[(mid_a, body.as_slice())]);

   // Full transition cycle: 0 -> 1 -> 2 -> 1 -> 0 -> 2 -> 0
   for mode in [
      PORTFOLIO_MODE_STREAMING,
      PORTFOLIO_MODE_HYBRID,
      PORTFOLIO_MODE_STREAMING,
      PORTFOLIO_MODE_GRIDS,
      PORTFOLIO_MODE_HYBRID,
      PORTFOLIO_MODE_GRIDS,
   ] {
      let r = env.run_ix(set_vault_portfolio_mode_instruction(&mm, mode));
      assert!(r.program_result.is_ok(), "mode transition to {} failed: {:?}", mode, r);
   }

   // Blocked when active_book_rows_pda is initialized
   assert!(env
      .run_ix(set_vault_portfolio_mode_instruction(&mm, PORTFOLIO_MODE_STREAMING))
      .program_result
      .is_ok());
   env.upsert(mm.active_book_rows(), system_owned_empty());
   env.upsert(mm.active_book_legs(), system_owned_empty());
   assert!(env
      .run_ix(crate::common::grow_active_book_instruction(mm_admin(), &mm, 0, 0))
      .program_result
      .is_ok());
   let r_book_open = env.run_ix(set_vault_portfolio_mode_instruction(&mm, PORTFOLIO_MODE_GRIDS));
   assert_spamm_err(&r_book_open, SpammError::PortfolioBookNotEmpty);

   // Close active book, then switch to Mode 2 and verify non-zero encumbrance blocks mode switch
   assert!(env
      .run_ix(crate::common::close_active_book_instruction(mm_admin(), mm_admin(), &mm))
      .program_result
      .is_ok());
   assert!(env
      .run_ix(set_vault_portfolio_mode_instruction(&mm, PORTFOLIO_MODE_HYBRID))
      .program_result
      .is_ok());
   let bet_id = 69_001u64;
   let bet = bet_pda_for(&user(), bet_id);
   env.upsert(bet, system_owned_empty());
   let fill = FillBetIxData {
      bet_id,
      market_id: mid_a,
      side: 0,
      amount: 5_000_000,
      min_odds_scaled: 15_000,
      event_state_sequence: 1,
      event_game_state: spamm_aggregator::state::EventGameState::zeroed(),
   };
   assert!(env
      .run_ix(fill_bet_instruction(
         &fill,
         bet,
         &mid_a,
         solana_sdk_ids::system_program::id(),
      ))
      .program_result
      .is_ok());
   let r_nonempty = env.run_ix(set_vault_portfolio_mode_instruction(&mm, PORTFOLIO_MODE_GRIDS));
   assert_spamm_err(&r_nonempty, SpammError::PortfolioBookNotEmpty);
}

#[test]
fn set_netting_route_freeze_negative_guards() {
   let mut env = Env::new();
   let mm = MmKeys::default_mm();
   let ev_a = event_id_soccer();
   env.bootstrap_mm_with_markets(&[]);
   env.approve_netting_operator(market_operator(), true);
   let np_a = netting_pda_for_scope(&mm.program_id, &ev_a, 1, &market_operator(), &mint_pubkey());
   env.upsert(np_a, system_owned_empty());
   assert!(env
      .run_ix(create_netting_account_instruction(
         &mm,
         &ev_a,
         1,
         market_operator(),
         mint_pubkey(),
         NettingKind::FixedScorelineGrid,
      ))
      .program_result
      .is_ok());

   // Mode 1 (Streaming) vault must reject set_netting_route_freeze
   assert!(env
      .run_ix(set_vault_portfolio_mode_instruction(&mm, PORTFOLIO_MODE_STREAMING))
      .program_result
      .is_ok());
   let r_m1 = env.run_ix(set_freeze_ix(&mm, mm_admin(), &ev_a, 1, market_operator(), mint_pubkey(), 1));
   assert_spamm_err(&r_m1, SpammError::PortfolioModeMismatch);

   // Switch to Mode 2 and check invalid frozen flag (> 1) and wrong data length
   assert!(env
      .run_ix(set_vault_portfolio_mode_instruction(&mm, PORTFOLIO_MODE_HYBRID))
      .program_result
      .is_ok());
   let r_bad_flag = env.run_ix(set_freeze_ix(&mm, mm_admin(), &ev_a, 1, market_operator(), mint_pubkey(), 2));
   assert_program_err(&r_bad_flag, ProgramError::InvalidInstructionData);

   let mut bad_len_ix = set_freeze_ix(&mm, mm_admin(), &ev_a, 1, market_operator(), mint_pubkey(), 1);
   bad_len_ix.data.push(0);
   assert_program_err(&env.run_ix(bad_len_ix), ProgramError::InvalidInstructionData);
}
