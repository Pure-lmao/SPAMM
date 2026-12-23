//! Suite 3: Mode 1 portfolio streaming proofs — spot tests, `RolledBack`/`ModifiedWin`,
//! partial cashouts, async race catch-up, and adversarial prover tests.

use solana_instruction::AccountMeta;
use solana_program_error::ProgramError;
use solana_pubkey::Pubkey;

use spamm_aggregator::errors::SpammError;
use spamm_aggregator::instructions::{
   FillRfqBetIxData, FillRfqParlayCashoutIxData, FillRfqParlayIxData,
};
use spamm_aggregator::state::account_bet::BetResult;
use spamm_aggregator::state::{
   ACTIVE_BOOK_HEADER_LEN, ActiveBookHeader, BOXING, CashoutSnapshot, EventGameState, EventId,
   EventResultStatus, GOLF, LOG_OP_ADD, LOG_OP_REMOVE, MMA, MarketId, MmEncumbrancePdaData,
   NettingKind, PORTFOLIO_MODE_STREAMING, ProofSessionPdaData, TENNIS, TICKET_KIND_PARLAY,
   TICKET_KIND_SINGLE,
};
use zeropod::{Layout, ZeroPod};

use crate::common::portfolio_finder::{
   BookMirror, DeltaEvent, FinderTreeOp, IslandProof, order_and_verify_log_gap,
   parse_NV1L_from_log_messages,
};
use crate::common::{
   abort_delta_stage_instruction, abort_proof_session_instruction, admin, agg_program_id,
   apply_log_delta_instruction, apply_results_to_parlay_instruction,
   assert_account_closed_or_system_empty, assert_ok_record_cu, assert_program_err,
   assert_spamm_err, bet_pda_for, bet_token_ata, cashout_escrow_placeholder,
   cashout_parlay_pda_for, cashout_parlay_quote_legs, close_active_book_instruction,
   close_proof_session_instruction, commit_staged_deltas_instruction,
   compact_active_book_instruction, config_pda, decode_parlay_bet,
   delta_add_parlay, delta_add_single, delta_remove_parlay, delta_remove_single, encumbrance_pda,
   ensure_book_grown_for_events, event_id_basketball, event_id_soccer, event_id_soccer_b,
   event_id_soccer_c, event_id_soccer_d, event_result_pda, fill_bet_instruction,
   fill_bet_netting_placeholder, fill_rfq_bet_instruction, fill_rfq_parlay_cashout_instruction,
   fill_rfq_parlay_instruction, finalize_proof_session_instruction,
   grow_proof_session_instruction, leg_input_from_market,
   liability_token_ata, market_ml_pregame, market_operator, mint_pubkey, mm_admin,
   mm_collateral_ata, mm_config_pda, mm_program_id, oracle_body_three_outcome,
   oracle_body_two_outcome, parlay_bet_pda_for, parlay_leg, parlay_legs_rfq,
   post_event_result_instruction, read_encumbrance, read_encumbrance_mode,
   read_open_total_payout, read_token_balance, rfq_parlay_cashout_snapshots,
   rollback_bet_instruction, run_mode1_proof_cycle, set_vault_portfolio_mode_instruction,
   settle_bet_instruction_with_result,
   settle_parlay_instruction, sign_rfq_bet_quote_with_salt,
   sign_rfq_cashout_parlay_quote_with_salt, sign_rfq_parlay_quote_with_salt,
   snapshot_portfolio_instruction, stage_log_delta_instruction, start_island_raw_instruction,
   start_proof_session_instruction, step_verify_tree_raw_instruction, sync_mode1_deltas,
   system_owned_empty, upsert_cashout_accounts, user, wrong_signer, Env, MmKeys, RFQ_OFFER_EXPIRY,
};

fn enable_mode1(env: &mut Env, mm: &MmKeys) {
   env.approve_netting_operator(market_operator(), true);
   env.upsert(mm.active_book_rows(), system_owned_empty());
   let r = env.run_ix(set_vault_portfolio_mode_instruction(mm, PORTFOLIO_MODE_STREAMING));
   assert_ok_record_cu("set_vault_portfolio_mode", &r);
   assert_eq!(read_encumbrance_mode(env, &mm.encumbrance()), PORTFOLIO_MODE_STREAMING);
}

fn mkt(eid: EventId, mkt: u16, period: u8, player: u64, is_pregame: bool) -> MarketId {
   MarketId {
      event_id: eid,
      player,
      mkt,
      period,
      is_pregame,
      operator: market_operator(),
      mint: mint_pubkey(),
   }
}

fn mkt_with_op(
   eid: EventId,
   mkt: u16,
   period: u8,
   player: u64,
   operator: pinocchio::Address,
) -> MarketId {
   MarketId {
      event_id: eid,
      player,
      mkt,
      period,
      is_pregame: true,
      operator,
      mint: mint_pubkey(),
   }
}

fn fill_rfq_single(
   env: &mut Env,
   bet_id: u64,
   mid: MarketId,
   side: u8,
   stake: u64,
   odds_scaled: u32,
) -> (Pubkey, Pubkey, u64) {
   let seq = if mid.is_pregame { 1 } else { 2 };
   let gs = EventGameState::zeroed();
   let sig = sign_rfq_bet_quote_with_salt(
      &user(),
      &mm_program_id(),
      bet_id,
      &mid,
      &gs,
      seq,
      side,
      stake * 2,
      odds_scaled,
      RFQ_OFFER_EXPIRY,
      bet_id,
   );
   let bet = bet_pda_for(&user(), bet_id);
   let bat = bet_token_ata(&bet);
   env.upsert(bet, system_owned_empty());
   let data = FillRfqBetIxData {
      bet_id,
      market_id: mid,
      side,
      amount: stake,
      event_state_sequence: seq,
      event_game_state: gs,
      max_stake: stake * 2,
      odds_scaled,
      offer_expiry: RFQ_OFFER_EXPIRY,
      maker_salt: bet_id,
   };
   let r = env.run_ix(fill_rfq_bet_instruction(
      &data,
      &sig,
      bet,
      &mid,
      fill_bet_netting_placeholder(),
   ));
   assert!(r.program_result.is_ok(), "fill_rfq_single {bet_id} {:?}", r);
   let profit = spamm_aggregator::helpers::calc_potential_profit(stake, odds_scaled).unwrap();
   (bet, bat, profit)
}

fn fill_rfq_parlay_ticket(
   env: &mut Env,
   bet_id: u64,
   legs_in: &[(MarketId, u8, u32)],
   stake: u64,
   combined_odds: u32,
) -> (Pubkey, Pubkey, u64) {
   let gs = EventGameState::zeroed();
   let quoted: Vec<_> = legs_in
      .iter()
      .map(|(m, s, o)| {
         let seq = if m.is_pregame { 1 } else { 2 };
         parlay_leg(*m, *s, seq, gs).with_odds(*o)
      })
      .collect();
   let table = parlay_legs_rfq(&quoted);
   let n = legs_in.len() as u8;
   let sig = sign_rfq_parlay_quote_with_salt(
      &user(),
      &mm_program_id(),
      bet_id,
      n,
      &table[..legs_in.len()],
      stake * 2,
      combined_odds,
      RFQ_OFFER_EXPIRY,
      bet_id,
   );
   let bet = parlay_bet_pda_for(&user(), bet_id);
   let bat = bet_token_ata(&bet);
   env.upsert(bet, system_owned_empty());
   let data = FillRfqParlayIxData {
      bet_id,
      amount: stake,
      max_stake: stake * 2,
      odds_scaled: combined_odds,
      offer_expiry: RFQ_OFFER_EXPIRY,
      maker_salt: bet_id,
      num_legs: n,
      legs: Box::new(table),
   };
   let r = env.run_ix(fill_rfq_parlay_instruction(&data, &sig, bet));
   assert!(r.program_result.is_ok(), "fill_rfq_parlay {bet_id} {:?}", r);
   let profit = spamm_aggregator::helpers::calc_potential_profit(stake, combined_odds).unwrap();
   (bet, bat, profit)
}

fn withdraw_ix(env: &Env, amount: u64) -> solana_instruction::Instruction {
   env.agg_ix(
      150,
      amount.to_le_bytes().to_vec(),
      vec![
         AccountMeta::new(mm_admin(), true),
         AccountMeta::new_readonly(mm_program_id(), false),
         AccountMeta::new(mm_config_pda(), false),
         AccountMeta::new(encumbrance_pda(), false),
         AccountMeta::new(liability_token_ata(), false),
         AccountMeta::new(mm_collateral_ata(), false),
         AccountMeta::new_readonly(config_pda(), false),
         AccountMeta::new_readonly(mint_pubkey(), false),
         AccountMeta::new_readonly(mollusk_svm_programs_token::token::ID, false),
      ],
   )
}

fn post_event_final(env: &mut Env, eid: EventId, period: u8, h: u16, a: u16) -> Pubkey {
   let er = event_result_pda(&eid, &market_operator(), period);
   env.upsert(er, system_owned_empty());
   let r = env.run_ix(post_event_result_instruction(
      admin(),
      &eid,
      market_operator(),
      period,
      EventResultStatus::Final,
      h,
      a,
   ));
   assert!(r.program_result.is_ok(), "post_event_final {:?}", r);
   er
}

/// 1. Two opposing NBA singles: gross payout $400 -> proved $200 -> MM withdraws $200 -> winner settles first -> loser settles -> 0.
#[test]
fn spot_two_opposing_singles() {
   let mut env = Env::new();
   let eid = event_id_basketball();
   let mid = market_ml_pregame(eid);
   let b2 = oracle_body_two_outcome(20_000, 20_000);
   env.bootstrap_mm_with_markets(&[(mid, b2.as_slice())]);
   let mm = MmKeys::default_mm();
   enable_mode1(&mut env, &mm);

   let (b0, _a0, p0) = fill_rfq_single(&mut env, 3001, mid, 0, 100_000_000, 20_000);
   let (b1, _a1, p1) = fill_rfq_single(&mut env, 3002, mid, 1, 100_000_000, 20_000);
   // Fills reserve total payout (stake + profit); both stakes are pooled in the liability ATA.
   assert_eq!(
      read_encumbrance(&env, &encumbrance_pda()),
      (200_000_000 + p0 + p1) as i64
   );
   assert_eq!(read_token_balance(&env, &liability_token_ata()), 400_000_000);

   let mut mirror = BookMirror::new();
   let events = vec![
      delta_add_single(&mid, 0, 100_000_000, p0),
      delta_add_single(&mid, 1, 100_000_000, p1),
   ];
   let plan = run_mode1_proof_cycle(&mut env, mm_admin(), &mm, &mut mirror, &events, true);
   // Either side pays $200M; cancel refunds $200M.
   assert_eq!(plan.total_c, 200_000_000);
   assert_eq!(read_encumbrance(&env, &encumbrance_pda()), 200_000_000);

   // MM withdraws freed $200M down to $200M liability balance!
   assert!(env.run_ix(withdraw_ix(&env, 200_000_001)).program_result.is_err());
   assert!(env.run_ix(withdraw_ix(&env, 200_000_000)).program_result.is_ok());
   assert_eq!(read_token_balance(&env, &liability_token_ata()), 200_000_000);

   // Post Home win (110-100) and settle WINNER first -> vault pays the $200M payout cleanly!
   let er = post_event_final(&mut env, eid, 0, 110, 100);
   assert!(env
      .run_ix(settle_bet_instruction_with_result(b0, 3001, er))
      .program_result
      .is_ok());
   assert_eq!(read_token_balance(&env, &liability_token_ata()), 0);
   assert_eq!(read_encumbrance(&env, &encumbrance_pda()), 0);

   // Settle LOSER -> open_total_payout drops to 0, encumbrance stays 0.
   assert!(env
      .run_ix(settle_bet_instruction_with_result(b1, 3002, er))
      .program_result
      .is_ok());
   assert_eq!(read_open_total_payout(&env, &encumbrance_pda()), 0);
   assert_eq!(read_encumbrance(&env, &encumbrance_pda()), 0);
}

/// 2. Loser settles first -> encumbrance stays $200 (subtracts 0), MM cannot rug winner, winner paid in full!
#[test]
fn spot_loser_settles_first_no_rug() {
   let mut env = Env::new();
   let eid = event_id_basketball();
   let mid = market_ml_pregame(eid);
   let b2 = oracle_body_two_outcome(20_000, 20_000);
   env.bootstrap_mm_with_markets(&[(mid, b2.as_slice())]);
   let mm = MmKeys::default_mm();
   enable_mode1(&mut env, &mm);

   let (b0, _a0, p0) = fill_rfq_single(&mut env, 3011, mid, 0, 100_000_000, 20_000);
   let (b1, _a1, p1) = fill_rfq_single(&mut env, 3012, mid, 1, 100_000_000, 20_000);

   let mut mirror = BookMirror::new();
   run_mode1_proof_cycle(
      &mut env,
      mm_admin(),
      &mm,
      &mut mirror,
      &[
         delta_add_single(&mid, 0, 100_000_000, p0),
         delta_add_single(&mid, 1, 100_000_000, p1),
      ],
      false,
   );
   assert!(env.run_ix(withdraw_ix(&env, 200_000_000)).program_result.is_ok());
   assert_eq!(read_token_balance(&env, &liability_token_ata()), 200_000_000);

   let er = post_event_final(&mut env, eid, 0, 110, 100);
   // Settle LOSER (side 1) first!
   assert!(env
      .run_ix(settle_bet_instruction_with_result(b1, 3012, er))
      .program_result
      .is_ok());
   // Encumbrance MUST stay $200M (loser paid out nothing); the loser's stake was pooled at fill and
   // is already part of the $200M liability balance, so nothing is free.
   assert_eq!(read_encumbrance(&env, &encumbrance_pda()), 200_000_000);
   assert_eq!(read_token_balance(&env, &liability_token_ata()), 200_000_000);
   // MM cannot withdraw any of the winner's $200M payout!
   assert!(env.run_ix(withdraw_ix(&env, 1)).program_result.is_err());

   // Now settle WINNER -> paid in full!
   assert!(env
      .run_ix(settle_bet_instruction_with_result(b0, 3011, er))
      .program_result
      .is_ok());
   assert_eq!(read_open_total_payout(&env, &encumbrance_pda()), 0);
   assert_eq!(read_encumbrance(&env, &encumbrance_pda()), 0);
   assert_eq!(read_token_balance(&env, &liability_token_ata()), 0);
}

/// 3. Soccer 3-way 1X2: Home ($100 -> $200), Away ($80 -> $160), Draw ($60 -> $120) -> the
///    event-cancel refund of all $240 of stake is the worst case.
#[test]
fn spot_soccer_3way_1x2() {
   let mut env = Env::new();
   let eid = event_id_soccer();
   let mid = mkt(eid, 1, 1, 0, true);
   let b3 = oracle_body_three_outcome(20_000, 20_000, 20_000);
   env.bootstrap_mm_with_markets(&[(mid, b3.as_slice())]);
   let mm = MmKeys::default_mm();
   enable_mode1(&mut env, &mm);

   let (_, _, p0) = fill_rfq_single(&mut env, 3021, mid, 0, 100_000_000, 20_000);
   let (_, _, p1) = fill_rfq_single(&mut env, 3022, mid, 1, 80_000_000, 20_000);
   let (_, _, p2) = fill_rfq_single(&mut env, 3023, mid, 2, 60_000_000, 20_000);

   let mut mirror = BookMirror::new();
   let plan = run_mode1_proof_cycle(
      &mut env,
      mm_admin(),
      &mm,
      &mut mirror,
      &[
         delta_add_single(&mid, 0, 100_000_000, p0),
         delta_add_single(&mid, 1, 80_000_000, p1),
         delta_add_single(&mid, 2, 60_000_000, p2),
      ],
      false,
   );
   assert_eq!(plan.total_c, 240_000_000);
   assert_eq!(read_encumbrance(&env, &encumbrance_pda()), 240_000_000);
}

/// 4. SGP `(Team A ML + Player X Over 25.5, $50 @ 4.0 -> $200)` vs Single `(Team B ML, $100 -> $200)`
///    -> proved $200 (not the $400 gross).
#[test]
fn spot_sgp_vs_main_market() {
   let mut env = Env::new();
   let eid = event_id_basketball();
   let m_ml = market_ml_pregame(eid);
   let m_prop = mkt(eid, 12000, 0, 23, true);
   let b2 = oracle_body_two_outcome(20_000, 20_000);
   env.bootstrap_mm_with_markets(&[(m_ml, b2.as_slice()), (m_prop, b2.as_slice())]);
   let mm = MmKeys::default_mm();
   enable_mode1(&mut env, &mm);

   let (_, _, p_s) = fill_rfq_single(&mut env, 3031, m_ml, 1, 100_000_000, 20_000);
   let (_, _, p_sgp) = fill_rfq_parlay_ticket(
      &mut env,
      3032,
      &[(m_ml, 0, 20_000), (m_prop, 0, 20_000)],
      50_000_000,
      40_000,
   );
   assert_eq!(p_sgp, 150_000_000);

   let mut mirror = BookMirror::new();
   let plan = run_mode1_proof_cycle(
      &mut env,
      mm_admin(),
      &mm,
      &mut mirror,
      &[
         delta_add_single(&m_ml, 1, 100_000_000, p_s),
         delta_add_parlay(
            vec![
               leg_input_from_market(&m_ml, 0, 20_000),
               leg_input_from_market(&m_prop, 0, 20_000),
            ],
            50_000_000,
            p_sgp,
         ),
      ],
      false,
   );
   assert_eq!(plan.total_c, 200_000_000);
   assert_eq!(read_encumbrance(&env, &encumbrance_pda()), 200_000_000);
}

/// 5. All 16 combinations of 4 binary games ($160 payout each = $2,560 gross) -> 16x reduction to $160!
#[test]
fn spot_4_game_16_parlays_16x_reduction() {
   let mut env = Env::new();
   let eids = [
      event_id_soccer(),
      event_id_soccer_b(),
      event_id_soccer_c(),
      event_id_soccer_d(),
   ];
   let mkts: Vec<MarketId> = eids.iter().map(|e| mkt(*e, 199, 1, 0, true)).collect(); // AH -0.5 (binary!)
   let b2 = oracle_body_two_outcome(20_000, 20_000);
   let pairs: Vec<(MarketId, &[u8])> = mkts.iter().map(|m| (*m, b2.as_slice())).collect();
   env.bootstrap_mm_with_markets(&pairs);
   let mm = MmKeys::default_mm();
   enable_mode1(&mut env, &mm);

   let mut events = Vec::new();
   // 16 combos @ 2.0^4 = 16.0 -> stake 6_666_667 gives ~100M profit; use exact 10_000_000 @ 11.0 => 100M profit!
   // Wait: product of leg odds must match combined odds on RFQ parlay -> use 10_000_000 @ 16.0 (2.0^4) => 150M profit each!
   let stake = 10_000_000u64;
   for mask in 0u8..16 {
      let legs: Vec<(MarketId, u8, u32)> = (0..4)
         .map(|i| (mkts[i], (mask >> i) & 1, 20_000))
         .collect();
      let (_, _, profit) = fill_rfq_parlay_ticket(&mut env, 3100 + mask as u64, &legs, stake, 160_000);
      assert_eq!(profit, 150_000_000);
      events.push(delta_add_parlay(
         legs.iter().map(|(m, s, o)| leg_input_from_market(m, *s, *o)).collect(),
         stake,
         profit,
      ));
   }
   assert_eq!(read_encumbrance(&env, &encumbrance_pda()), 16 * (stake + 150_000_000) as i64);

   // Exactly one combo wins (160M); a full cancel refunds 16 * 10M = 160M as well.
   let mut mirror = BookMirror::new();
   let plan = run_mode1_proof_cycle(&mut env, mm_admin(), &mm, &mut mirror, &events, true);
   assert_eq!(plan.total_c, 160_000_000, "exact 16x collateral reduction!");
   assert_eq!(read_encumbrance(&env, &encumbrance_pda()), 160_000_000);
}

/// 6. 20 identical 3-leg SGPs collapse into a single `BookRow` (`live_rows == 1`).
#[test]
fn spot_duplicate_bets_collapse() {
   let mut env = Env::new();
   let eid = event_id_soccer();
   let m1 = mkt(eid, 1, 1, 0, true);
   let m2 = mkt(eid, 1005, 1, 0, true);
   let m3 = mkt(eid, 4, 1, 0, true);
   let b2 = oracle_body_two_outcome(20_000, 20_000);
   let b3 = oracle_body_three_outcome(20_000, 20_000, 20_000);
   env.bootstrap_mm_with_markets(&[(m1, b3.as_slice()), (m2, b2.as_slice()), (m3, b2.as_slice())]);
   let mm = MmKeys::default_mm();
   enable_mode1(&mut env, &mm);

   let legs = [(m1, 0, 20_000), (m2, 0, 15_000), (m3, 0, 15_000)];
   let mut events = Vec::new();
   for i in 0u64..20 {
      let (_, _, profit) = fill_rfq_parlay_ticket(&mut env, 3200 + i, &legs, 10_000_000, 45_000);
      events.push(delta_add_parlay(
         legs.iter().map(|(m, s, o)| leg_input_from_market(m, *s, *o)).collect(),
         10_000_000,
         profit,
      ));
   }

   let mut mirror = BookMirror::new();
   run_mode1_proof_cycle(&mut env, mm_admin(), &mm, &mut mirror, &events, false);
   let rows_data = &env.get_account(&mm.active_book_rows()).unwrap().data;
   let hdr = unsafe { ActiveBookHeader::view_unchecked(&rows_data[..ACTIVE_BOOK_HEADER_LEN]) };
   assert_eq!(hdr.live_rows(), 1, "20 identical SGPs must collapse into 1 BookRow");
   assert_eq!(hdr.num_rows(), 1);
}

/// 7. 6 First Goalscorer SGPs (`11101`) + Chelsea Win + Draw+Under 2.5 + CS 2-1 -> `LeafCliques` + `LeafEventGrid`.
#[test]
fn spot_first_scorer_cliques_and_event_grid() {
   let mut env = Env::new();
   let eid = event_id_soccer();
   let m_1x2 = mkt(eid, 1, 1, 0, true);
   let m_ou25 = mkt(eid, 1005, 1, 0, true);
   let m_cs21 = mkt(eid, 10201, 1, 0, true);
   let b2 = oracle_body_two_outcome(20_000, 20_000);
   let b3 = oracle_body_three_outcome(20_000, 20_000, 20_000);
   env.bootstrap_mm_with_markets(&[
      (m_1x2, b3.as_slice()),
      (m_ou25, b2.as_slice()),
      (m_cs21, b2.as_slice()),
   ]);
   let mm = MmKeys::default_mm();
   enable_mode1(&mut env, &mm);

   let mut events = Vec::new();
   // 6 SGPs: Arsenal Win + [6 mutually exclusive First Goalscorers (11101)], profit $50M each
   for p in 1u64..=6 {
      let m_fg = mkt(eid, 11101, 1, p, true);
      let legs = [(m_1x2, 0, 20_000), (m_fg, 0, 30_000)];
      let (_, _, profit) = fill_rfq_parlay_ticket(&mut env, 3300 + p, &legs, 10_000_000, 60_000);
      assert_eq!(profit, 50_000_000);
      events.push(delta_add_parlay(
         legs.iter().map(|(m, s, o)| leg_input_from_market(m, *s, *o)).collect(),
         10_000_000,
         profit,
      ));
   }
   // Chelsea Win ($80M), Draw + Under 2.5 ($70M), CS 2-1 ($120M)
   let (_, _, p_ch) = fill_rfq_single(&mut env, 3310, m_1x2, 1, 80_000_000, 20_000);
   events.push(delta_add_single(&m_1x2, 1, 80_000_000, p_ch));

   let du_legs = [(m_1x2, 2, 20_000), (m_ou25, 1, 22_500)];
   let (_, _, p_du) = fill_rfq_parlay_ticket(&mut env, 3311, &du_legs, 20_000_000, 45_000);
   events.push(delta_add_parlay(
      du_legs.iter().map(|(m, s, o)| leg_input_from_market(m, *s, *o)).collect(),
      20_000_000,
      p_du,
   ));

   let (_, _, p_cs) = fill_rfq_single(&mut env, 3312, m_cs21, 0, 120_000_000, 20_000);
   events.push(delta_add_single(&m_cs21, 0, 120_000_000, p_cs));

   // Payouts: FG SGPs 60M each (cancel/mod_max = 30M each), Chelsea 160M, Draw+Under 90M, CS 2-1 240M. Gross = 850M.
   // Independent-cancel First Scorer clique = 6 * 30M + (60M - 30M) = 210M; plus CS 2-1 (240M) = 450M.
   let mut mirror = BookMirror::new();
   let plan = run_mode1_proof_cycle(&mut env, mm_admin(), &mm, &mut mirror, &events, false);
   assert_eq!(plan.total_c, 450_000_000, "CS 2-1 (240M) + independent-cancel First Scorer clique (210M)");
   assert_eq!(read_encumbrance(&env, &encumbrance_pda()), 450_000_000);
}

/// 8. Example B: Live rollback `ModifiedWin` solvency!
///    Live G1 Away Single ($1,000 stake -> $2,000) + Live G1 Home @ 1.5 + Pregame G2 Home @ 5.0
///    (stake $200 -> $1,500, modified $1,000) + G2 Away Single ($800 -> $1,600).
///    A live leg that is losing can still be rolled back, so it keeps its stake (singles) or its
///    modified payout (parlays) reserved. Worst case = G1 Away + G2 Away = $2,000 + $1,600 = $3,600.
///    Withdraw to $3,600 -> rollback live Leg 1 -> G1 Away + G2 Home win -> both pay in full
///    ($2,000 + $1,000) and the losing G2 Away single leaves $600 free.
#[test]
fn spot_live_rollback_modified_win_solvency() {
   let mut env = Env::new();
   let g1 = event_id_soccer();
   let g2 = event_id_soccer_b();
   let m1_live = mkt(g1, 199, 1, 0, false); // Live binary AH -0.5
   let m2_pre = mkt(g2, 199, 1, 0, true);   // Pregame binary AH -0.5
   let b2 = oracle_body_two_outcome(20_000, 20_000);
   env.bootstrap_mm_with_markets(&[(m1_live, b2.as_slice()), (m2_pre, b2.as_slice())]);
   env.patch_event_state_sequence(&g1, 2);
   let mm = MmKeys::default_mm();
   enable_mode1(&mut env, &mm);

   let (b_g1a, _a_g1a, p_g1a) = fill_rfq_single(&mut env, 3401, m1_live, 1, 1_000_000_000, 20_000);
   let p_legs = [(m1_live, 0, 15_000), (m2_pre, 0, 50_000)];
   let (b_par, _a_par, p_par) = fill_rfq_parlay_ticket(&mut env, 3402, &p_legs, 200_000_000, 75_000);
   let (b_g2a, _, p_g2a) = fill_rfq_single(&mut env, 3403, m2_pre, 1, 800_000_000, 20_000);
   assert_eq!(p_g1a, 1_000_000_000);
   assert_eq!(p_par, 1_300_000_000);
   assert_eq!(p_g2a, 800_000_000);

   let mut mirror = BookMirror::new();
   let events = vec![
      delta_add_single(&m1_live, 1, 1_000_000_000, p_g1a),
      delta_add_parlay(
         p_legs.iter().map(|(m, s, o)| leg_input_from_market(m, *s, *o)).collect(),
         200_000_000,
         p_par,
      ),
      delta_add_single(&m2_pre, 1, 800_000_000, p_g2a),
   ];
   let plan = run_mode1_proof_cycle(&mut env, mm_admin(), &mm, &mut mirror, &events, false);
   // Gross payout = 5,100M. Worst case = G1 Away (2,000M) + G2 Away (1,600M) = 3,600M.
   assert_eq!(plan.total_c, 3_600_000_000);
   assert_eq!(read_encumbrance(&env, &encumbrance_pda()), 3_600_000_000);

   // Withdraw excess down to exact $3,600M
   let excess = read_token_balance(&env, &liability_token_ata()) - 3_600_000_000;
   assert!(env.run_ix(withdraw_ix(&env, excess)).program_result.is_ok());
   assert_eq!(read_token_balance(&env, &liability_token_ata()), 3_600_000_000);

   // Roll back live Leg 0 of the parlay, post G1 Away (0-2) and G2 Home (2-0)
   assert!(env
      .run_ix(rollback_bet_instruction(admin(), b_par, &[0]))
      .program_result
      .is_ok());
   let er1 = post_event_final(&mut env, g1, 1, 0, 2);
   let er2 = post_event_final(&mut env, g2, 1, 2, 0);
   assert!(env
      .run_ix(apply_results_to_parlay_instruction(b_par, &[1], &[er2]))
      .program_result
      .is_ok());
   assert!(matches!(decode_parlay_bet(&env, &b_par).result, BetResult::ModifiedWin));

   // Settle BOTH winners cleanly from the $3,600M vault -> zero shortfall!
   let eseq1 = crate::common::event_seq_pda(&g1, &market_operator());
   env.upsert(eseq1, system_owned_empty());
   let pre_u = read_token_balance(&env, &crate::common::user_collateral_ata());
   assert!(env
      .run_ix(crate::common::settle_bet_instruction_with_result_and_seq(
         b_g1a, 3401, er1, eseq1,
      ))
      .program_result
      .is_ok());
   assert!(env
      .run_ix(settle_parlay_instruction(b_par, 3402))
      .program_result
      .is_ok());
   assert_eq!(
      read_token_balance(&env, &crate::common::user_collateral_ata()),
      pre_u + 2_000_000_000 + 1_000_000_000
   );
   assert_eq!(read_token_balance(&env, &liability_token_ata()), 600_000_000);
   // The losing G2 Away single pays nothing; once it settles the book is empty.
   assert!(env
      .run_ix(settle_bet_instruction_with_result(b_g2a, 3403, er2))
      .program_result
      .is_ok());
   assert_eq!(read_open_total_payout(&env, &encumbrance_pda()), 0);
   assert_eq!(read_encumbrance(&env, &encumbrance_pda()), 0);
   assert_eq!(read_token_balance(&env, &liability_token_ata()), 600_000_000);
}

/// 9. Cancelled event `ModifiedWin` solvency: two opposing parlays share G2 Home @ 10.0;
///    G1 Cancelled makes BOTH pay `ModifiedWin` ($1,000 + $1,000 = $2,000 > $1,800 full payout)!
#[test]
fn spot_cancelled_event_modified_win_solvency() {
   let mut env = Env::new();
   let g1 = event_id_soccer();
   let g2 = event_id_soccer_b();
   let m1 = mkt(g1, 199, 1, 0, true);
   let m2 = mkt(g2, 199, 1, 0, true);
   let b2 = oracle_body_two_outcome(20_000, 20_000);
   env.bootstrap_mm_with_markets(&[(m1, b2.as_slice()), (m2, b2.as_slice())]);
   let mm = MmKeys::default_mm();
   enable_mode1(&mut env, &mm);

   let legs_a = [(m1, 0, 18_000), (m2, 0, 100_000)];
   let legs_b = [(m1, 1, 18_000), (m2, 0, 100_000)];
   let (ba, _aa, pa) = fill_rfq_parlay_ticket(&mut env, 3501, &legs_a, 100_000_000, 180_000);
   let (bb, _ab, pb) = fill_rfq_parlay_ticket(&mut env, 3502, &legs_b, 100_000_000, 180_000);
   assert_eq!(pa, 1_700_000_000);
   assert_eq!(pb, 1_700_000_000);

   let mut mirror = BookMirror::new();
   let events = vec![
      delta_add_parlay(
         legs_a.iter().map(|(m, s, o)| leg_input_from_market(m, *s, *o)).collect(),
         100_000_000,
         pa,
      ),
      delta_add_parlay(
         legs_b.iter().map(|(m, s, o)| leg_input_from_market(m, *s, *o)).collect(),
         100_000_000,
         pb,
      ),
   ];
   let plan = run_mode1_proof_cycle(&mut env, mm_admin(), &mm, &mut mirror, &events, false);
   // Cancel/Push child catches 1,000M + 1,000M = 2,000M > 1,800M!
   assert_eq!(plan.total_c, 2_000_000_000);
   assert_eq!(read_encumbrance(&env, &encumbrance_pda()), 2_000_000_000);

   let excess = read_token_balance(&env, &liability_token_ata()) - 2_000_000_000;
   assert!(env.run_ix(withdraw_ix(&env, excess)).program_result.is_ok());

   // Post G1 Cancelled + G2 Home win -> BOTH parlays pay their $1,000M modified payout cleanly!
   let er1 = event_result_pda(&g1, &market_operator(), 1);
   env.upsert(er1, system_owned_empty());
   assert!(env
      .run_ix(post_event_result_instruction(
         admin(),
         &g1,
         market_operator(),
         1,
         EventResultStatus::Cancelled,
         0,
         0,
      ))
      .program_result
      .is_ok());
   let er2 = post_event_final(&mut env, g2, 1, 2, 0);

   assert!(env
      .run_ix(apply_results_to_parlay_instruction(ba, &[0, 1], &[er1, er2]))
      .program_result
      .is_ok());
   assert!(env
      .run_ix(apply_results_to_parlay_instruction(bb, &[0, 1], &[er1, er2]))
      .program_result
      .is_ok());
   assert!(env.run_ix(settle_parlay_instruction(ba, 3501)).program_result.is_ok());
   assert!(env.run_ix(settle_parlay_instruction(bb, 3502)).program_result.is_ok());
   assert_eq!(read_token_balance(&env, &liability_token_ata()), 0);
}

/// 10. Unapproved operator fails `SplitMarket`, while cross-operator parlay nets on its approved leg!
#[test]
fn unapproved_operator_and_cross_operator_parlay() {
   let mut env = Env::new();
   let eid = event_id_basketball();
   let op_x = pinocchio::Address::new_from_array([0x77; 32]);
   let m_a = market_ml_pregame(eid); // approved market_operator()
   let m_x = mkt_with_op(eid, 199, 0, 0, op_x); // unapproved op_x
   let b2 = oracle_body_two_outcome(20_000, 20_000);
   env.bootstrap_mm_with_markets(&[(m_a, b2.as_slice()), (m_x, b2.as_slice())]);
   let mm = MmKeys::default_mm();
   enable_mode1(&mut env, &mm);

   // Unapproved single on op_x + cross-op parlay (op_a side 0 + op_x side 0) + opposing single (op_a side 1)
   let (_, _, p_x) = fill_rfq_single(&mut env, 3601, m_x, 0, 40_000_000, 20_000);
   let (_, _, p_a1) = fill_rfq_single(&mut env, 3602, m_a, 1, 100_000_000, 20_000);
   let cross_legs = [(m_a, 0, 20_000), (m_x, 0, 20_000)];
   let (_, _, p_cross) = fill_rfq_parlay_ticket(&mut env, 3603, &cross_legs, 50_000_000, 40_000);

   let mut mirror = BookMirror::new();
   let events = vec![
      delta_add_single(&m_x, 0, 40_000_000, p_x),
      delta_add_single(&m_a, 1, 100_000_000, p_a1),
      delta_add_parlay(
         cross_legs.iter().map(|(m, s, o)| leg_input_from_market(m, *s, *o)).collect(),
         50_000_000,
         p_cross,
      ),
   ];

   // First manually verify attempting SplitMarket on unapproved op_x row 0 fails OperatorNotNettingApproved!
   ensure_book_grown_for_events(&mut env, mm_admin(), &mm, &mut mirror, &events, false);
   assert!(env.run_ix(snapshot_portfolio_instruction(mm_admin(), &mm)).program_result.is_ok());
   for chunk in mirror.apply_events_and_encode_deltas(&events, 700) {
      assert!(env
         .run_ix(apply_log_delta_instruction(mm_admin(), &mm, &chunk))
         .program_result
         .is_ok());
   }
   env.upsert(mm.proof_session(), system_owned_empty());
   assert!(env.run_ix(start_proof_session_instruction(mm_admin(), &mm)).program_result.is_ok());
   let bad_island = IslandProof {
      global_rows: vec![0],
      row_weights: vec![],
      cap_c: p_x,
      ops: vec![FinderTreeOp::SplitMarket {
         local_row: 0,
         leg_idx: 0,
      }],
   };
   assert!(env
      .run_ix(start_island_raw_instruction(
         mm_admin(),
         &mm,
         &bad_island.encode_start_island(),
      ))
      .program_result
      .is_ok());
   let bad_step = env.run_ix(step_verify_tree_raw_instruction(
      mm_admin(),
      &mm,
      &bad_island.encode_step_chunks(4)[0],
   ));
   assert_spamm_err(&bad_step, SpammError::OperatorNotNettingApproved);
   assert!(env
      .run_ix(abort_proof_session_instruction(mm_admin(), mm_admin(), &mm))
      .program_result
      .is_ok());

   // Now run the Smart Finder proof: it leaves op_x unsplit ($80M payout) and splits op_a to net the
   // cross-op parlay ($200M) vs op_a side 1 ($200M) -> 80 + 200 = 280M (vs 480M gross)!
   let plan = run_mode1_proof_cycle(&mut env, mm_admin(), &mm, &mut mirror, &[], false);
   assert_eq!(plan.total_c, 280_000_000);
   assert_eq!(read_encumbrance(&env, &encumbrance_pda()), 280_000_000);
}

/// 11. Partial cashout + split settle in Mode 1 (plus self-cashout `actual_profit_paid_out == 0`).
#[test]
fn partial_cashout_and_self_cashout_mode1() {
   let mut env = Env::new();
   let g1 = event_id_soccer();
   let g2 = event_id_soccer_b();
   let g3 = event_id_soccer_c();
   let m1 = mkt(g1, 199, 1, 0, true);
   let m2 = mkt(g2, 199, 1, 0, true);
   let m3 = mkt(g3, 199, 1, 0, true);
   let b2 = oracle_body_two_outcome(20_000, 20_000);
   env.bootstrap_mm_with_markets(&[(m1, b2.as_slice()), (m2, b2.as_slice()), (m3, b2.as_slice())]);
   let mm = MmKeys::default_mm();
   enable_mode1(&mut env, &mm);

   // 3-leg RFQ parlay: stake 100M @ 5.0 (approx 1.71^3, use exact 2.0 * 2.0 * 1.25 = 5.0 -> profit = 400M!)
   let legs = [(m1, 0, 20_000), (m2, 0, 20_000), (m3, 0, 12_500)];
   let (bet, _bat, profit) = fill_rfq_parlay_ticket(&mut env, 3701, &legs, 100_000_000, 50_000);
   assert_eq!(profit, 400_000_000);

   // Self-cashout 40% (40M stake -> 160M profit slice) via fill_rfq_parlay_cashout
   let pd = decode_parlay_bet(&env, &bet);
   let co_id = 9701u64;
   let co = cashout_parlay_pda_for(&mm.program_id, co_id);
   upsert_cashout_accounts(&mut env, co, cashout_escrow_placeholder());
   let snaps = [
      CashoutSnapshot {
         event_state_sequence: 1,
         event_game_state: EventGameState::zeroed(),
      };
      3
   ];
   let qlegs = cashout_parlay_quote_legs(&pd.legs, &snaps);
   let max_payment = 50_000_000u64;
   let sig = sign_rfq_cashout_parlay_quote_with_salt(
      &user(),
      &mm.program_id,
      3701,
      co_id,
      40_000_000,
      max_payment,
      RFQ_OFFER_EXPIRY,
      co_id,
      &mm.program_id,
      pd.amount,
      pd.payout,
      pd.timestamp,
      3,
      &qlegs,
   );
   let co_data = FillRfqParlayCashoutIxData {
      orig_bet_id: 3701,
      cashout_id: co_id,
      amount: 40_000_000,
      min_payout: 1,
      max_payment,
      offer_expiry: RFQ_OFFER_EXPIRY,
      maker_salt: co_id,
      num_legs: 3,
      snapshots: rfq_parlay_cashout_snapshots(3, 1),
   };
   let r_co = env.run_ix(fill_rfq_parlay_cashout_instruction(
      &co_data,
      &sig,
      bet,
      co,
      cashout_escrow_placeholder(),
      cashout_escrow_placeholder(),
      &[m1, m2, m3],
   ));
   assert!(r_co.program_result.is_ok(), "rfq parlay cashout {:?}", r_co);
   // Self-cashout burns the 40M/160M slice immediately in Mode 1 (no CashoutParlayAccount created).
   assert_eq!(env.get_account(&co).map(|a| a.data.len()).unwrap_or(0), 0);
   assert_eq!(read_open_total_payout(&env, &encumbrance_pda()), 300_000_000);
   assert_eq!(read_encumbrance(&env, &encumbrance_pda()), 300_000_000);

   // Post all 3 games Won -> settle remaining user slice (60M stake, 240M profit).
   let er1 = post_event_final(&mut env, g1, 1, 2, 0);
   let er2 = post_event_final(&mut env, g2, 1, 2, 0);
   let er3 = post_event_final(&mut env, g3, 1, 2, 0);

   assert!(env
      .run_ix(apply_results_to_parlay_instruction(bet, &[0, 1, 2], &[er1, er2, er3]))
      .program_result
      .is_ok());

   assert!(env.run_ix(settle_parlay_instruction(bet, 3701)).program_result.is_ok());

   // Total open_reserved_profit and encumbrance MUST be 0!
   assert_eq!(read_open_total_payout(&env, &encumbrance_pda()), 0);
   assert_eq!(read_encumbrance(&env, &encumbrance_pda()), 0);
}

/// 12. Async race: fills + winning settle + losing settle occur mid-proof between `snapshot_portfolio`
///     and `finalize_proof_session`; catch-up formula lands at exact `(C_snap + added_since) - paid_since`!
#[test]
fn async_race_fills_and_settles_mid_proof() {
   let mut env = Env::new();
   let g1 = event_id_basketball();
   let g2 = EventId { event: 99, league: 200, sport: 2 };
   let m1 = market_ml_pregame(g1);
   let m2 = market_ml_pregame(g2);
   let b2 = oracle_body_two_outcome(20_000, 20_000);
   env.bootstrap_mm_with_markets(&[(m1, b2.as_slice()), (m2, b2.as_slice())]);
   let mm = MmKeys::default_mm();
   enable_mode1(&mut env, &mm);

   // Initial opposing bets on g1: $120M Home vs $120M Away (gross payout 480M, C_snap = 240M)
   let (b0, _a0, p0) = fill_rfq_single(&mut env, 3801, m1, 0, 120_000_000, 20_000);
   let (b1, _a1, p1) = fill_rfq_single(&mut env, 3802, m1, 1, 120_000_000, 20_000);
   let init_events = vec![
      delta_add_single(&m1, 0, 120_000_000, p0),
      delta_add_single(&m1, 1, 120_000_000, p1),
   ];

   let mut mirror = BookMirror::new();
   ensure_book_grown_for_events(&mut env, mm_admin(), &mm, &mut mirror, &init_events, false);
   assert!(env.run_ix(snapshot_portfolio_instruction(mm_admin(), &mm)).program_result.is_ok());
   for chunk in mirror.apply_events_and_encode_deltas(&init_events, 700) {
      assert!(env
         .run_ix(apply_log_delta_instruction(mm_admin(), &mm, &chunk))
         .program_result
         .is_ok());
   }
   env.upsert(mm.proof_session(), system_owned_empty());
   assert!(env.run_ix(start_proof_session_instruction(mm_admin(), &mm)).program_result.is_ok());

   // MID-PROOF RACE:
   // - Fill 2 new bets on g2 (+$300M + $300M = +$600M added_since, in payout terms)
   let (_, _, p2) = fill_rfq_single(&mut env, 3803, m2, 0, 150_000_000, 20_000);
   let (_, _, p3) = fill_rfq_single(&mut env, 3804, m2, 1, 150_000_000, 20_000);
   // - Post g1 Home win and settle BOTH old winner (-$240M paid_since) AND old loser ($0 paid_since)!
   let er1 = post_event_final(&mut env, g1, 0, 105, 99);
   assert!(env
      .run_ix(settle_bet_instruction_with_result(b0, 3801, er1))
      .program_result
      .is_ok());
   assert!(env
      .run_ix(settle_bet_instruction_with_result(b1, 3802, er1))
      .program_result
      .is_ok());

   // Finish verifying the pre-race snapshot (C_snap = 240M) and finalize!
   let approved = crate::common::approved_operators_set(&env, &mm);
   let plan = crate::common::portfolio_finder::find_portfolio_proof(&mirror, &approved, 64);
   assert_eq!(plan.total_c, 240_000_000);
   for island in &plan.islands {
      assert!(env
         .run_ix(start_island_raw_instruction(
            mm_admin(),
            &mm,
            &island.encode_start_island(),
         ))
         .program_result
         .is_ok());
      for chunk in island.encode_step_chunks(12) {
         assert!(env
            .run_ix(step_verify_tree_raw_instruction(mm_admin(), &mm, &chunk))
            .program_result
            .is_ok());
      }
   }
   assert!(env
      .run_ix(finalize_proof_session_instruction(mm_admin(), mm_admin(), &mm))
      .program_result
      .is_ok());

   // Exact catch-up: (C_snap 240M + added_since 600M) - paid_since 240M = 600M!
   assert_eq!(read_encumbrance(&env, &encumbrance_pda()), 600_000_000);

   // Next proof cycle syncs the 4 mid-proof events and nets g2 down to 300M!
   let race_events = vec![
      delta_add_single(&m2, 0, 150_000_000, p2),
      delta_add_single(&m2, 1, 150_000_000, p3),
      delta_remove_single(&m1, 0, 120_000_000, p0),
      delta_remove_single(&m1, 1, 120_000_000, p1),
   ];
   let plan2 = run_mode1_proof_cycle(&mut env, mm_admin(), &mm, &mut mirror, &race_events, false);
   assert_eq!(plan2.total_c, 300_000_000);
   assert_eq!(read_encumbrance(&env, &encumbrance_pda()), 300_000_000);

   // Compact active book strips dead g1 rows cleanly
   let r_comp = env.run_ix(compact_active_book_instruction(mm_admin(), &mm));
   assert_ok_record_cu("compact_active_book", &r_comp);
   mirror.compact();
   let rows_data = &env.get_account(&mm.active_book_rows()).unwrap().data;
   let hdr = unsafe { ActiveBookHeader::view_unchecked(&rows_data[..ACTIVE_BOOK_HEADER_LEN]) };
   assert_eq!(hdr.num_rows(), 2);
   assert_eq!(hdr.live_rows(), 2);
}

/// 13. Adversarial prover, under-claimed cap, omitted row, bad log hash, wrong auth, Mode 0/1 mismatch,
///     and `abort_proof_session` + `close_active_book` teardown.
#[test]
fn adversarial_prover_and_abort() {
   let mut env = Env::new();
   let eid = event_id_basketball();
   let mid = market_ml_pregame(eid);
   let b2 = oracle_body_two_outcome(20_000, 20_000);
   env.bootstrap_mm_with_markets(&[(mid, b2.as_slice())]);
   let mm = MmKeys::default_mm();
   enable_mode1(&mut env, &mm);

   // Passing a non-system NettingPda in Mode 1 create/fill is rejected (`PortfolioModeMismatch`)!
   let fake_np = crate::common::netting_pda_for_scope(
      &mm.program_id,
      &eid,
      0,
      &market_operator(),
      &mint_pubkey(),
   );
   env.upsert(fake_np, system_owned_empty());
   let bad_create = env.run_ix(crate::common::create_netting_account_instruction(
      &mm,
      &eid,
      0,
      market_operator(),
      mint_pubkey(),
      NettingKind::Dynamic2DStaircase,
   ));
   assert_spamm_err(&bad_create, SpammError::PortfolioModeMismatch);

   let (b0, _a0, p0) = fill_rfq_single(&mut env, 3901, mid, 0, 100_000_000, 20_000);
   let (b1, _a1, p1) = fill_rfq_single(&mut env, 3902, mid, 1, 100_000_000, 20_000);
   let events = vec![
      delta_add_single(&mid, 0, 100_000_000, p0),
      delta_add_single(&mid, 1, 100_000_000, p1),
   ];

   let mut mirror = BookMirror::new();
   ensure_book_grown_for_events(&mut env, mm_admin(), &mm, &mut mirror, &events, false);

   // Random wallet cannot call snapshot_portfolio before fallback timeout
   let unauth = env.run_ix(snapshot_portfolio_instruction(wrong_signer(), &mm));
   assert_program_err(&unauth, ProgramError::IncorrectAuthority);

   assert!(env.run_ix(snapshot_portfolio_instruction(mm_admin(), &mm)).program_result.is_ok());

   // Applying only 1 of 2 bets in apply_log_delta MUST revert atomically (ProofLogHashMismatch),
   // leaving ActiveBookRowsPda untouched!
   let mut partial_mirror = mirror.clone();
   let partial_chunks = partial_mirror.apply_events_and_encode_deltas(&events[..1], 700);
   let bad_apply = env.run_ix(apply_log_delta_instruction(mm_admin(), &mm, &partial_chunks[0]));
   assert_spamm_err(&bad_apply, SpammError::ProofLogHashMismatch);
   env.upsert(mm.proof_session(), system_owned_empty());
   let bad_start = env.run_ix(start_proof_session_instruction(mm_admin(), &mm));
   assert_spamm_err(&bad_start, SpammError::ProofLogHashMismatch);

   // Apply both bets together -> start_proof_session now succeeds!
   let full_chunks = mirror.apply_events_and_encode_deltas(&events, 700);
   sync_mode1_deltas(&mut env, mm_admin(), &mm, &full_chunks, events.len(), false);
   assert!(env.run_ix(start_proof_session_instruction(mm_admin(), &mm)).program_result.is_ok());

   // Adversarial prover claims island_cap_c = true_max - 1 (199_999_999) -> ProofLeafCapExceeded!
   let cheat_island = IslandProof {
      global_rows: vec![0, 1],
      row_weights: vec![],
      cap_c: 199_999_999,
      ops: vec![
         FinderTreeOp::SplitMarket { local_row: 0, leg_idx: 0 },
         FinderTreeOp::LeafSum,
         FinderTreeOp::LeafSum,
         FinderTreeOp::LeafSum,
      ],
   };
   assert!(env
      .run_ix(start_island_raw_instruction(
         mm_admin(),
         &mm,
         &cheat_island.encode_start_island(),
      ))
      .program_result
      .is_ok());
   let bad_leaf = env.run_ix(step_verify_tree_raw_instruction(
      mm_admin(),
      &mm,
      &cheat_island.encode_step_chunks(12)[0],
   ));
   assert_spamm_err(&bad_leaf, SpammError::ProofLeafCapExceeded);
   // Gross payout reservation is untouched by the failed proof.
   assert_eq!(read_encumbrance(&env, &encumbrance_pda()), 400_000_000);

   // Abort session -> keeps persistent ProofSessionPda idle (`session_active == 0`), unlocks book
   let r_abort = env.run_ix(abort_proof_session_instruction(mm_admin(), mm_admin(), &mm));
   assert_ok_record_cu("abort_proof_session", &r_abort);
   {
      let ps_data = &env.get_account(&mm.proof_session()).unwrap().data;
      let ps_view = ProofSessionPdaData::view_checked(ps_data).unwrap();
      assert_eq!(ps_view.session_active(), 0);
   }

   // Start fresh session (reusing persistent PDA) and omit live row 1 -> finalize_proof_session fails ProofCoverageIncomplete!
   assert!(env.run_ix(start_proof_session_instruction(mm_admin(), &mm)).program_result.is_ok());
   let only_row0 = IslandProof {
      global_rows: vec![0],
      row_weights: vec![],
      cap_c: 200_000_000,
      ops: vec![FinderTreeOp::LeafSum],
   };
   assert!(env
      .run_ix(start_island_raw_instruction(
         mm_admin(),
         &mm,
         &only_row0.encode_start_island(),
      ))
      .program_result
      .is_ok());
   assert!(env
      .run_ix(step_verify_tree_raw_instruction(
         mm_admin(),
         &mm,
         &only_row0.encode_step_chunks(4)[0],
      ))
      .program_result
      .is_ok());
   let bad_fin = env.run_ix(finalize_proof_session_instruction(mm_admin(), mm_admin(), &mm));
   assert_spamm_err(&bad_fin, SpammError::ProofCoverageIncomplete);
   assert!(env
      .run_ix(abort_proof_session_instruction(mm_admin(), mm_admin(), &mm))
      .program_result
      .is_ok());

   // Settle both bets and close active book cleanly
   let er = post_event_final(&mut env, eid, 0, 100, 90);
   assert!(env
      .run_ix(settle_bet_instruction_with_result(b0, 3901, er))
      .program_result
      .is_ok());
   assert!(env
      .run_ix(settle_bet_instruction_with_result(b1, 3902, er))
      .program_result
      .is_ok());
   let r_close = env.run_ix(close_active_book_instruction(mm_admin(), mm_admin(), &mm));
   assert_ok_record_cu("close_active_book", &r_close);
   assert_account_closed_or_system_empty(&env, &mm.active_book_rows());
   assert_account_closed_or_system_empty(&env, &mm.active_book_legs());
   let _ = (agg_program_id, fill_bet_instruction, delta_remove_parlay);
}

fn fill_rfq_single_with_logs(
   env: &mut Env,
   bet_id: u64,
   mid: MarketId,
   side: u8,
   stake: u64,
   odds_scaled: u32,
) -> (Pubkey, Pubkey, u64, Vec<String>) {
   let seq = if mid.is_pregame { 1 } else { 2 };
   let gs = EventGameState::zeroed();
   let sig = sign_rfq_bet_quote_with_salt(
      &user(),
      &mm_program_id(),
      bet_id,
      &mid,
      &gs,
      seq,
      side,
      stake * 2,
      odds_scaled,
      RFQ_OFFER_EXPIRY,
      bet_id,
   );
   let bet = bet_pda_for(&user(), bet_id);
   let bat = bet_token_ata(&bet);
   env.upsert(bet, system_owned_empty());
   let data = FillRfqBetIxData {
      bet_id,
      market_id: mid,
      side,
      amount: stake,
      event_state_sequence: seq,
      event_game_state: gs,
      max_stake: stake * 2,
      odds_scaled,
      offer_expiry: RFQ_OFFER_EXPIRY,
      maker_salt: bet_id,
   };
   let (r, logs) = env.run_ix_with_logs(fill_rfq_bet_instruction(
      &data,
      &sig,
      bet,
      &mid,
      fill_bet_netting_placeholder(),
   ));
   assert!(r.program_result.is_ok(), "fill_rfq_single_with_logs {bet_id} {:?}", r);
   let profit = spamm_aggregator::helpers::calc_potential_profit(stake, odds_scaled).unwrap();
   (bet, bat, profit, logs)
}

fn fill_rfq_parlay_with_logs(
   env: &mut Env,
   bet_id: u64,
   legs_in: &[(MarketId, u8, u32)],
   stake: u64,
   combined_odds: u32,
) -> (Pubkey, Pubkey, u64, Vec<String>) {
   let gs = EventGameState::zeroed();
   let quoted: Vec<_> = legs_in
      .iter()
      .map(|(m, s, o)| {
         let seq = if m.is_pregame { 1 } else { 2 };
         parlay_leg(*m, *s, seq, gs).with_odds(*o)
      })
      .collect();
   let table = parlay_legs_rfq(&quoted);
   let n = legs_in.len() as u8;
   let sig = sign_rfq_parlay_quote_with_salt(
      &user(),
      &mm_program_id(),
      bet_id,
      n,
      &table[..legs_in.len()],
      stake * 2,
      combined_odds,
      RFQ_OFFER_EXPIRY,
      bet_id,
   );
   let bet = parlay_bet_pda_for(&user(), bet_id);
   let bat = bet_token_ata(&bet);
   env.upsert(bet, system_owned_empty());
   let data = FillRfqParlayIxData {
      bet_id,
      amount: stake,
      max_stake: stake * 2,
      odds_scaled: combined_odds,
      offer_expiry: RFQ_OFFER_EXPIRY,
      maker_salt: bet_id,
      num_legs: n,
      legs: Box::new(table),
   };
   let (r, logs) = env.run_ix_with_logs(fill_rfq_parlay_instruction(&data, &sig, bet));
   assert!(r.program_result.is_ok(), "fill_rfq_parlay_with_logs {bet_id} {:?}", r);
   let profit = spamm_aggregator::helpers::calc_potential_profit(stake, combined_odds).unwrap();
   (bet, bat, profit, logs)
}

/// 12. Real SBF `NV1L` `sol_log_data` verification: single fills, 2-leg SGP, worst-case 40-leg
/// RFQ parlay, single/parlay settles, cold-start `order_and_verify_log_gap` replay, and stateless
/// `BookMirror::from_onchain_accounts` re-hydration.
#[test]
fn mode1_NV1L_logs_cold_start_40leg_and_hydration() {
   let mut env = Env::new();
   let e1 = event_id_soccer();
   let e2 = event_id_soccer_b();
   let m_1x2 = mkt(e1, 1, 1, 0, true);
   let m_ou = mkt(e1, 1005, 1, 0, true);
   let m_e2_1x2 = mkt(e2, 1, 1, 0, true);
   let b3 = oracle_body_three_outcome(20_000, 30_000, 30_000);
   let b2 = oracle_body_two_outcome(20_000, 20_000);
   env.bootstrap_mm_with_markets(&[
      (m_1x2, b3.as_slice()),
      (m_ou, b2.as_slice()),
      (m_e2_1x2, b3.as_slice()),
   ]);
   let mm = MmKeys::default_mm();
   enable_mode1(&mut env, &mm);

   let mut all_logs: Vec<String> = Vec::new();

   // 1. Two opposing singles on e1 (1X2 Home vs Away)
   let (b0, _a0, _p0, l0) =
      fill_rfq_single_with_logs(&mut env, 4101, m_1x2, 0, 100_000_000, 20_000);
   let (_, _, p1, l1) = fill_rfq_single_with_logs(&mut env, 4102, m_1x2, 1, 100_000_000, 20_000);
   all_logs.extend(l0);
   all_logs.extend(l1);

   // 2. 2-leg SGP on e1 (Home + Over 2.5)
   let sgp_legs = vec![(m_1x2, 0u8, 20_000u32), (m_ou, 0u8, 20_000u32)];
   let (sgp_bet, _sgp_ata, _p_sgp, l_sgp) =
      fill_rfq_parlay_with_logs(&mut env, 4103, &sgp_legs, 50_000_000, 40_000);
   all_logs.extend(l_sgp);

   // 3. Worst-case 40-leg RFQ parlay (2,496B NV1L record inside 10KB tx log budget!)
   let mut forty_legs = Vec::with_capacity(40);
   for i in 0..40u64 {
      let eid = EventId {
         event: 90_000 + i,
         league: 1,
         sport: 1,
      };
      forty_legs.push((mkt(eid, 101, 1, 0, true), (i % 2) as u8, 10_200u32));
   }
   let combined_40 = (0..40).fold(10_000u128, |acc, _| acc * 10_200 / 10_000) as u32;
   let (_p40_bet, _p40_ata, p_40, l_40) =
      fill_rfq_parlay_with_logs(&mut env, 4104, &forty_legs, 10_000_000, combined_40);
   all_logs.extend(l_40);

   // 4. Settle single #1 (lost) and 2-leg SGP (lost) -> emits 94-byte NV1L REMOVE records.
   let er1 = post_event_final(&mut env, e1, 1, 0, 2);
   let (r_set0, l_set0) =
      env.run_ix_with_logs(settle_bet_instruction_with_result(b0, 4101, er1));
   assert!(r_set0.program_result.is_ok(), "settle single {:?}", r_set0);
   all_logs.extend(l_set0);

   assert!(env
      .run_ix(apply_results_to_parlay_instruction(sgp_bet, &[0, 1], &[er1, er1]))
      .program_result
      .is_ok());
   let (r_set_sgp, l_set_sgp) =
      env.run_ix_with_logs(settle_parlay_instruction(sgp_bet, 4103));
   assert!(r_set_sgp.program_result.is_ok(), "settle sgp {:?}", r_set_sgp);
   all_logs.extend(l_set_sgp);

   // Parse ONLY the raw SBF `sol_log_data` lines and verify against on-chain `MmEncumbrancePda`.
   let enc_target = pinocchio::Address::new_from_array(encumbrance_pda().to_bytes());
   let parsed = parse_NV1L_from_log_messages(&all_logs, Some(&enc_target));
   assert_eq!(parsed.len(), 6, "expected 4 ADDs + 2 REMOVEs from NV1L logs");
   assert_eq!(parsed[0].op, LOG_OP_ADD);
   assert_eq!(parsed[0].kind, TICKET_KIND_SINGLE);
   assert_eq!(parsed[0].legs.len(), 1);
   assert_eq!(parsed[0].legs[0].odds_scaled, 0);
   assert_eq!(parsed[2].op, LOG_OP_ADD);
   assert_eq!(parsed[2].kind, TICKET_KIND_PARLAY);
   assert_eq!(parsed[2].legs.len(), 2);
   assert_eq!(parsed[3].op, LOG_OP_ADD);
   assert_eq!(parsed[3].kind, TICKET_KIND_PARLAY);
   assert_eq!(parsed[3].legs.len(), 40);
   assert_eq!(parsed[4].op, LOG_OP_REMOVE);
   assert_eq!(parsed[5].op, LOG_OP_REMOVE);

   let (onchain_seq, onchain_hash): (u64, [u8; 32]) = {
      let acct = env.get_account(&encumbrance_pda()).unwrap();
      let v = MmEncumbrancePdaData::view_checked(&acct.data).unwrap();
      (v.seq(), ZeroPod::own(v.log_hash()))
   };
   assert_eq!(onchain_seq, 6);

   let ordered =
      order_and_verify_log_gap(parsed, 0, [0u8; 32], onchain_seq, onchain_hash).unwrap();
   let delta_events: Vec<DeltaEvent> = ordered
      .iter()
      .map(|ev| DeltaEvent::from_NV1L(ev).unwrap())
      .collect();

   // Run full on-chain proof cycle using ONLY events reconstructed from SBF NV1L logs!
   let mut mirror = BookMirror::new();
   run_mode1_proof_cycle(&mut env, mm_admin(), &mm, &mut mirror, &delta_events, false);
   // Open: e1 Away single (100M stake) + 40-leg parlay (10M stake) on independent events.
   assert_eq!(
      read_encumbrance(&env, &encumbrance_pda()),
      (100_000_000 + p1 + 10_000_000 + p_40) as i64
   );

   // Cold-start hydration test: drop in-memory `mirror`, hydrate straight from on-chain PDAs!
   let rows_data = env.get_account(&mm.active_book_rows()).unwrap().data.clone();
   let legs_data = env.get_account(&mm.active_book_legs()).unwrap().data.clone();
   let mut hydrated = BookMirror::from_onchain_accounts(&rows_data, &legs_data).unwrap();
   assert_eq!(hydrated.synced_seq, 6);
   assert_eq!(hydrated.synced_log_hash, onchain_hash);

   // Fill two opposing singles on e2, capture NV1L logs, and prove using the hydrated mirror!
   let (_, _, e2_p0, l_e2_0) =
      fill_rfq_single_with_logs(&mut env, 4105, m_e2_1x2, 0, 100_000_000, 20_000);
   let (_, _, _e2_p1, l_e2_1) =
      fill_rfq_single_with_logs(&mut env, 4106, m_e2_1x2, 1, 100_000_000, 20_000);
   let mut gap_logs = Vec::new();
   gap_logs.extend(l_e2_0);
   gap_logs.extend(l_e2_1);

   let (seq2, hash2): (u64, [u8; 32]) = {
      let acct = env.get_account(&encumbrance_pda()).unwrap();
      let v = MmEncumbrancePdaData::view_checked(&acct.data).unwrap();
      (v.seq(), ZeroPod::own(v.log_hash()))
   };
   let gap_parsed = parse_NV1L_from_log_messages(&gap_logs, Some(&enc_target));
   let gap_ordered = order_and_verify_log_gap(
      gap_parsed,
      hydrated.synced_seq,
      hydrated.synced_log_hash,
      seq2,
      hash2,
   )
   .unwrap();
   let gap_events: Vec<DeltaEvent> = gap_ordered
      .iter()
      .map(|ev| DeltaEvent::from_NV1L(ev).unwrap())
      .collect();

   run_mode1_proof_cycle(&mut env, mm_admin(), &mm, &mut hydrated, &gap_events, false);
   // e2 opposing singles net to one $200M payout (= the $200M cancel refund).
   assert_eq!(
      read_encumbrance(&env, &encumbrance_pda()),
      (100_000_000 + p1 + 10_000_000 + p_40 + 100_000_000 + e2_p0) as i64
   );
}

/// 13. Mode 0 fills and settles must NOT emit any `NV1L` `sol_log_data` records.
#[test]
fn mode0_fills_and_settles_emit_no_NV1L_logs() {
   let mut env = Env::new();
   let eid = event_id_basketball();
   let mid = market_ml_pregame(eid);
   let b2 = oracle_body_two_outcome(20_000, 20_000);
   env.bootstrap_mm_with_markets(&[(mid, b2.as_slice())]);

   let (b0, _a0, _, fill_logs) =
      fill_rfq_single_with_logs(&mut env, 4201, mid, 0, 50_000_000, 20_000);
   assert!(
      parse_NV1L_from_log_messages(&fill_logs, None).is_empty(),
      "Mode 0 fill should not emit NV1L logs"
   );

   let er = post_event_final(&mut env, eid, 0, 100, 90);
   let (r_set, settle_logs) =
      env.run_ix_with_logs(settle_bet_instruction_with_result(b0, 4201, er));
   assert!(r_set.program_result.is_ok(), "mode0 settle {:?}", r_set);
   assert!(
      parse_NV1L_from_log_messages(&settle_logs, None).is_empty(),
      "Mode 0 settle should not emit NV1L logs"
   );
}

/// 14. Mode 1 SportFamily enforcement + Tennis (sets & games) + Combat (`LeafFightGrid`) proofs.
#[test]
fn mode1_sport_family_tennis_and_combat_leaf_fight_grid() {
   let mut env = Env::new();
   let golf = EventId { event: 7401, league: 1, sport: GOLF };
   let tennis = EventId { event: 7402, league: 60, sport: TENNIS };
   let mma = EventId { event: 7403, league: 50, sport: MMA };
   let boxing = EventId { event: 7404, league: 51, sport: BOXING };

   let m_golf = mkt(golf, 0, 0, 0, true);
   let m_ten_ml = mkt(tennis, 0, 0, 0, true);
   let m_ten_cs = mkt(tennis, 10200, 0, 0, true);
   let m_ten_g_hcp = mkt(tennis, 193, 30, 0, true);
   let m_ten_g_ou = mkt(tennis, 1045, 30, 0, true);
   let m_mma_ml = mkt(mma, 0, 0, 0, true);
   let m_mma_dist = mkt(mma, 600, 0, 0, true);
   let m_mma_fm = mkt(mma, 602, 0, 0, true);
   let m_mma_rnd = mkt(mma, 603, 0, 0, true);
   let m_mma_ou = mkt(mma, 1003, 0, 0, true);
   let m_box_ml = mkt(boxing, 0, 0, 0, true);
   let m_box_rnd = mkt(boxing, 603, 0, 0, true);
   let m_box_ou = mkt(boxing, 1017, 0, 0, true);

   let mk_body = |n: usize, odds: u32| -> Vec<u8> {
      let mut out = Vec::with_capacity(n * 4);
      for _ in 0..n {
         out.extend_from_slice(&odds.to_le_bytes());
      }
      out
   };
   let b1 = mk_body(1, 40_000);
   let b2 = oracle_body_two_outcome(20_000, 20_000);
   let b9 = mk_body(9, 40_000);
   let b13 = mk_body(13, 50_000);
   env.bootstrap_mm_with_markets(&[
      (m_golf, b2.as_slice()),
      (m_ten_ml, b2.as_slice()),
      (m_ten_cs, b1.as_slice()),
      (m_ten_g_hcp, b2.as_slice()),
      (m_ten_g_ou, b2.as_slice()),
      (m_mma_ml, b2.as_slice()),
      (m_mma_dist, b2.as_slice()),
      (m_mma_fm, b9.as_slice()),
      (m_mma_rnd, b13.as_slice()),
      (m_mma_ou, b2.as_slice()),
      (m_box_ml, b2.as_slice()),
      (m_box_rnd, b13.as_slice()),
      (m_box_ou, b2.as_slice()),
   ]);
   let mm = MmKeys::default_mm();
   enable_mode1(&mut env, &mm);

   let mut all_logs = Vec::new();
   // Golf (Generic): 2 opposing ML singles ($100 @ 2.0 each -> 400M gross, 200M netted via SplitMarket)
   let (_, _, _, l) = fill_rfq_single_with_logs(&mut env, 7411, m_golf, 0, 100_000_000, 20_000);
   all_logs.extend(l);
   let (_, _, _, l) = fill_rfq_single_with_logs(&mut env, 7412, m_golf, 1, 100_000_000, 20_000);
   all_logs.extend(l);

   // Tennis sets (ScorelineLow -> LeafEventGrid): Player A ML ($100 @ 2.0), Player B ML ($100 @ 2.0), 2-0 ($50 @ 4.0)
   // Gross = 600M, Netted = 400M (on 2-0: A ML 200M + CS 2-0 200M)
   let (_, _, _, l) = fill_rfq_single_with_logs(&mut env, 7413, m_ten_ml, 0, 100_000_000, 20_000);
   all_logs.extend(l);
   let (_, _, _, l) = fill_rfq_single_with_logs(&mut env, 7414, m_ten_ml, 1, 100_000_000, 20_000);
   all_logs.extend(l);
   let (_, _, _, l) = fill_rfq_single_with_logs(&mut env, 7415, m_ten_cs, 0, 50_000_000, 40_000);
   all_logs.extend(l);

   // Tennis games (ScorelineHigh -> LeafEventStaircase): -3.5 ($100 @ 2.0), +3.5 ($100 @ 2.0), O22.5 ($100 @ 2.0), U22.5 ($100 @ 2.0)
   // Gross = 800M, Netted = 400M
   let (_, _, _, l) = fill_rfq_single_with_logs(&mut env, 7416, m_ten_g_hcp, 0, 100_000_000, 20_000);
   all_logs.extend(l);
   let (_, _, _, l) = fill_rfq_single_with_logs(&mut env, 7417, m_ten_g_hcp, 1, 100_000_000, 20_000);
   all_logs.extend(l);
   let (_, _, _, l) = fill_rfq_single_with_logs(&mut env, 7418, m_ten_g_ou, 0, 100_000_000, 20_000);
   all_logs.extend(l);
   let (_, _, _, l) = fill_rfq_single_with_logs(&mut env, 7419, m_ten_g_ou, 1, 100_000_000, 20_000);
   all_logs.extend(l);

   // MMA (Combat -> LeafFightGrid): A ML (200M), B ML (200M), Goes Distance Yes (200M), A by KO (200M), R1 stoppage (200M), O1.5 (200M)
   // Gross = 1,200M; Peak on (A, KO, R2+, half=1): A ML(200) + A KO(200) + O1.5(200) = 600M!
   // (On Decision: A ML(200) + Dist(200) + O1.5(200) = 600M; on R1 A KO: A ML(200) + A KO(200) + R1(200) = 600M!)
   let (_, _, _, l) = fill_rfq_single_with_logs(&mut env, 7420, m_mma_ml, 0, 100_000_000, 20_000);
   all_logs.extend(l);
   let (_, _, _, l) = fill_rfq_single_with_logs(&mut env, 7421, m_mma_ml, 1, 100_000_000, 20_000);
   all_logs.extend(l);
   let (_, _, _, l) = fill_rfq_single_with_logs(&mut env, 7422, m_mma_dist, 0, 100_000_000, 20_000);
   all_logs.extend(l);
   let (_, _, _, l) = fill_rfq_single_with_logs(&mut env, 7423, m_mma_fm, 0, 50_000_000, 40_000);
   all_logs.extend(l);
   let (_, _, _, l) = fill_rfq_single_with_logs(&mut env, 7424, m_mma_rnd, 0, 40_000_000, 50_000);
   all_logs.extend(l);
   let (_, _, _, l) = fill_rfq_single_with_logs(&mut env, 7425, m_mma_ou, 0, 100_000_000, 20_000);
   all_logs.extend(l);

   // Boxing (Combat -> LeafFightGrid): A ML (200M), R10 stoppage (200M), Under 8.5 (200M)
   // Gross = 600M; Peak = 400M (R10 stoppage & Under 8.5 cannot both win!)
   let (_, _, _, l) = fill_rfq_single_with_logs(&mut env, 7426, m_box_ml, 0, 100_000_000, 20_000);
   all_logs.extend(l);
   let (_, _, _, l) = fill_rfq_single_with_logs(&mut env, 7427, m_box_rnd, 9, 40_000_000, 50_000);
   all_logs.extend(l);
   let (_, _, _, l) = fill_rfq_single_with_logs(&mut env, 7428, m_box_ou, 1, 100_000_000, 20_000);
   all_logs.extend(l);

   let enc_target = pinocchio::Address::new_from_array(encumbrance_pda().to_bytes());
   let parsed = parse_NV1L_from_log_messages(&all_logs, Some(&enc_target));
   let (onchain_seq, onchain_hash): (u64, [u8; 32]) = {
      let acct = env.get_account(&encumbrance_pda()).unwrap();
      let v = MmEncumbrancePdaData::view_checked(&acct.data).unwrap();
      (v.seq(), ZeroPod::own(v.log_hash()))
   };
   let ordered =
      order_and_verify_log_gap(parsed, 0, [0u8; 32], onchain_seq, onchain_hash).unwrap();
   let events: Vec<DeltaEvent> = ordered
      .iter()
      .map(|ev| DeltaEvent::from_NV1L(ev).unwrap())
      .collect();

   let mut mirror = BookMirror::new();
   run_mode1_proof_cycle(&mut env, mm_admin(), &mm, &mut mirror, &events, false);

   // Total unnetted = 400 + 600 + 800 + 1200 + 600 = 3,600M.
   // Proved netted = 200 (Golf) + 400 (Tennis sets) + 400 (Tennis games) + 600 (MMA) + 400 (Boxing) = 2,000M!
   assert_eq!(read_encumbrance(&env, &encumbrance_pda()), 2_000_000_000);

   // Verify on-chain rejection: Generic sport (Golf, row 0) rejects LeafEventGrid, LeafEventStaircase, LeafFightGrid!
   let ps = mm.proof_session();
   env.upsert(ps, system_owned_empty());
   assert!(env.run_ix(start_proof_session_instruction(mm_admin(), &mm)).program_result.is_ok());
   let bad_island = IslandProof {
      global_rows: vec![0, 1],
      row_weights: vec![],
      cap_c: 400_000_000,
      ops: vec![],
   };
   assert!(env
      .run_ix(start_island_raw_instruction(mm_admin(), &mm, &bad_island.encode_start_island()))
      .program_result
      .is_ok());
   for bad_op in [
      FinderTreeOp::LeafEventGrid { local_row: 0, leg_idx: 0 },
      FinderTreeOp::LeafEventStaircase { local_row: 0, leg_idx: 0 },
      FinderTreeOp::LeafFightGrid { local_row: 0, leg_idx: 0 },
   ] {
      let mut bytes = Vec::new();
      bad_op.encode(&mut bytes);
      let r = env.run_ix(step_verify_tree_raw_instruction(mm_admin(), &mm, &bytes));
      assert_spamm_err(&r, SpammError::MarketNotSplittable);
   }
   assert!(env
      .run_ix(abort_proof_session_instruction(mm_admin(), mm_admin(), &mm))
      .program_result
      .is_ok());
}

/// Regression: SplitMarket cancel child on a player prop MarketResultPda MUST NOT downgrade an
/// EventResultPda match bet on the same event.
#[test]
fn mode1_split_market_cancel_scoped_to_result_pda() {
   let mut env = Env::new();
   let eid = event_id_soccer();
   let m_1x2 = mkt(eid, 1, 1, 0, true);
   let m_prop = mkt(eid, 11201, 1, 7, true);
   let b3 = oracle_body_three_outcome(60_000, 20_000, 30_000);
   let b2 = oracle_body_two_outcome(13_333, 13_333);
   env.bootstrap_mm_with_markets(&[(m_1x2, b3.as_slice()), (m_prop, b2.as_slice())]);
   let mm = MmKeys::default_mm();
   enable_mode1(&mut env, &mm);

   // Row 0: Arsenal ML 100M @ 6.0x -> 600M full.
   // Row 1/2: Player 7 Over/Under 0.5, 300M each @ 1.3333x -> ~400M full each.
   // If Player 7 is DNP (Cancelled -> 600M refund) and Arsenal wins (600M), total = 1,200M.
   let (_, _, p_ml) = fill_rfq_single(&mut env, 9201, m_1x2, 0, 100_000_000, 60_000);
   let (_, _, p_ov) = fill_rfq_single(&mut env, 9202, m_prop, 0, 300_000_000, 13_333);
   let (_, _, p_un) = fill_rfq_single(&mut env, 9203, m_prop, 1, 300_000_000, 13_333);
   let events = vec![
      delta_add_single(&m_1x2, 0, 100_000_000, p_ml),
      delta_add_single(&m_prop, 0, 300_000_000, p_ov),
      delta_add_single(&m_prop, 1, 300_000_000, p_un),
   ];

   let mut mirror = BookMirror::new();
   let plan = run_mode1_proof_cycle(&mut env, mm_admin(), &mm, &mut mirror, &events, false);
   assert!(
      plan.total_c >= 1_200_000_000,
      "prop cancel + ML win = 1,200M must be reserved, got {}",
      plan.total_c
   );
}

/// Regression: 0-profit parlay partial cashout slice stays live in ActiveBookRowsPda when orig
/// settles first, and replays REMOVE(stake, 0) cleanly when the cashout settles.
#[test]
fn mode1_zero_profit_parlay_partial_cashout_stays_alive_and_replays() {
   let mut env = Env::new();
   let g1 = event_id_soccer();
   let g2 = EventId { event: 9299, ..g1 };
   let m1 = mkt(g1, 1, 1, 0, true);
   let m2 = mkt(g2, 1, 1, 0, true);
   let b3 = oracle_body_three_outcome(15_000, 20_000, 30_000);
   env.bootstrap_mm_with_markets(&[(m1, b3.as_slice()), (m2, b3.as_slice())]);
   let mm = MmKeys::default_mm();
   enable_mode1(&mut env, &mm);

   let legs = [(m1, 0, 12_000), (m2, 0, 12_500)];
   let (bet_pda, _, profit) = fill_rfq_parlay_ticket(&mut env, 9210, &legs, 100_000, 15_000);
   assert_eq!(profit, 50_000);
   let leg_inputs: Vec<_> = legs.iter().map(|(m, s, o)| leg_input_from_market(m, *s, *o)).collect();
   let mut mirror = BookMirror::new();
   let add_ev = vec![delta_add_parlay(leg_inputs.clone(), 100_000, profit)];
   run_mode1_proof_cycle(&mut env, mm_admin(), &mm, &mut mirror, &add_ev, false);

   // Dust partial cashout of 1 atom: payout_removed = floor(150_000 * 1 / 100_000) = 1 (0 profit).
   let cashout_id = 9211u64;
   let co_pda = cashout_parlay_pda_for(&mm_program_id(), cashout_id);
   env.upsert(co_pda, system_owned_empty());
   let pd = decode_parlay_bet(&env, &bet_pda);
   let snaps = [
      CashoutSnapshot { event_state_sequence: 1, event_game_state: EventGameState::zeroed() },
      CashoutSnapshot { event_state_sequence: 1, event_game_state: EventGameState::zeroed() },
   ];
   let qlegs = cashout_parlay_quote_legs(&pd.legs, &snaps);
   let sig = sign_rfq_cashout_parlay_quote_with_salt(
      &user(),
      &mm.program_id,
      9210,
      cashout_id,
      1,
      1,
      RFQ_OFFER_EXPIRY,
      cashout_id,
      &mm.program_id,
      pd.amount,
      pd.payout,
      pd.timestamp,
      2,
      &qlegs,
   );
   let co_data = FillRfqParlayCashoutIxData {
      orig_bet_id: 9210,
      cashout_id,
      amount: 1,
      min_payout: 1,
      max_payment: 1,
      offer_expiry: RFQ_OFFER_EXPIRY,
      maker_salt: cashout_id,
      num_legs: 2,
      snapshots: rfq_parlay_cashout_snapshots(2, 1),
   };
   let r = env.run_ix(fill_rfq_parlay_cashout_instruction(
      &co_data,
      &sig,
      bet_pda,
      co_pda,
      cashout_escrow_placeholder(),
      cashout_escrow_placeholder(),
      &[m1, m2],
   ));
   assert!(r.program_result.is_ok(), "dust parlay cashout {:?}", r);
   // Self-cashout burns the 1-atom (0-profit) slice immediately and emits NV1L REMOVE(1, 0).
   assert_eq!(env.get_account(&co_pda).map(|a| a.data.len()).unwrap_or(0), 0);

   // Grade both events as Cancelled and settle orig (99_999 stake, 50_000 profit).
   let er1 = event_result_pda(&g1, &market_operator(), 1);
   let er2 = event_result_pda(&g2, &market_operator(), 1);
   env.upsert(er1, system_owned_empty());
   env.upsert(er2, system_owned_empty());
   assert!(env
      .run_ix(post_event_result_instruction(
         admin(),
         &g1,
         market_operator(),
         1,
         EventResultStatus::Cancelled,
         0,
         0,
      ))
      .program_result
      .is_ok());
   assert!(env
      .run_ix(post_event_result_instruction(
         admin(),
         &g2,
         market_operator(),
         1,
         EventResultStatus::Cancelled,
         0,
         0,
      ))
      .program_result
      .is_ok());
   assert!(env
      .run_ix(apply_results_to_parlay_instruction(bet_pda, &[0, 1], &[er1, er2]))
      .program_result
      .is_ok());
   assert!(env
      .run_ix(settle_parlay_instruction(bet_pda, 9210))
      .program_result
      .is_ok());

   // Both REMOVE(1, 0) (from self-fill cashout) and REMOVE(99_999, 50_000) (from orig settle)
   // leave an empty book with encumbrance == 0.
   assert_eq!(read_open_total_payout(&env, &encumbrance_pda()), 0);
   assert_eq!(read_encumbrance(&env, &encumbrance_pda()), 0);
}

/// Regression: compact_active_book evicts unused operators so a 9th distinct operator can be added.
#[test]
fn mode1_compact_evicts_unused_operators() {
   let mut env = Env::new();
   let eid = event_id_soccer();
   let m0 = mkt(eid, 1, 1, 0, true);
   let b3 = oracle_body_three_outcome(20_000, 20_000, 30_000);
   let mut markets = Vec::with_capacity(9);
   for i in 0u8..8 {
      let mut m = m0;
      m.operator = pinocchio::Address::from([0x20 + i; 32]);
      markets.push((m, b3.as_slice()));
   }
   let mut m9 = m0;
   m9.operator = pinocchio::Address::from([0x99; 32]);
   markets.push((m9, b3.as_slice()));
   env.bootstrap_mm_with_markets(&markets);
   let mm = MmKeys::default_mm();
   enable_mode1(&mut env, &mm);

   let mut mirror = BookMirror::new();
   // Fill & settle 8 bets across 8 distinct operator pubkeys (exhausting MAX_BOOK_OPERATORS = 8).
   for i in 0u8..8 {
      let m = markets[i as usize].0;
      let op_addr = m.operator;
      let (bet, _, profit) = fill_rfq_single(&mut env, 9220 + i as u64, m, 0, 10_000_000, 20_000);
      let add = vec![delta_add_single(&m, 0, 10_000_000, profit)];
      run_mode1_proof_cycle(&mut env, mm_admin(), &mm, &mut mirror, &add, false);

      let er = event_result_pda(&eid, &op_addr, 1);
      env.upsert(er, system_owned_empty());
      assert!(env
         .run_ix(post_event_result_instruction(
            admin(),
            &eid,
            op_addr,
            1,
            EventResultStatus::Final,
            0,
            1,
         ))
         .program_result
         .is_ok());
      assert!(env
         .run_ix(settle_bet_instruction_with_result(bet, 9220 + i as u64, er))
         .program_result
         .is_ok());
      let rem = vec![delta_remove_single(&m, 0, 10_000_000, profit)];
      run_mode1_proof_cycle(&mut env, mm_admin(), &mm, &mut mirror, &rem, false);
   }

   // Compact must evict all 8 dead operators so a 9th operator succeeds in apply_log_delta.
   assert!(env
      .run_ix(compact_active_book_instruction(mm_admin(), &mm))
      .program_result
      .is_ok());
   mirror.compact();
   assert_eq!(mirror.operators.len(), 0);

   let (_, _, p9) = fill_rfq_single(&mut env, 9230, m9, 0, 10_000_000, 20_000);
   let add9 = vec![delta_add_single(&m9, 0, 10_000_000, p9)];
   run_mode1_proof_cycle(&mut env, mm_admin(), &mm, &mut mirror, &add9, false);
   assert_eq!(mirror.operators.len(), 1);
}

/// Regression: Mode 1 proving instructions are strictly gated to `mm_admin` / `config.authority`
/// even after > 300s idle, and `start_island` binds signer == `session.payer`.
#[test]
fn mode1_prover_auth_and_session_payer_binding() {
   let mut env = Env::new();
   let eid = event_id_soccer();
   let m_1x2 = mkt(eid, 1, 1, 0, true);
   let b3 = oracle_body_three_outcome(20_000, 20_000, 30_000);
   env.bootstrap_mm_with_markets(&[(m_1x2, b3.as_slice())]);
   let mm = MmKeys::default_mm();
   enable_mode1(&mut env, &mm);

   env.set_clock_unix_timestamp(10_000);
   let (_, _, p0) = fill_rfq_single(&mut env, 9240, m_1x2, 0, 50_000_000, 20_000);
   let events = vec![delta_add_single(&m_1x2, 0, 50_000_000, p0)];
   let mut mirror = BookMirror::new();
   ensure_book_grown_for_events(&mut env, mm_admin(), &mm, &mut mirror, &events, false);
   let unauth = env.run_ix(snapshot_portfolio_instruction(wrong_signer(), &mm));
   assert_program_err(&unauth, ProgramError::IncorrectAuthority);

   // Complete one real proof so last_verified_ts = 10_000, then advance well past 300s.
   run_mode1_proof_cycle(&mut env, mm_admin(), &mm, &mut mirror, &events, false);
   env.set_clock_unix_timestamp(10_500);

   // Unprivileged signer MUST remain rejected on snapshot_portfolio and apply_log_delta.
   let unauth_snap = env.run_ix(snapshot_portfolio_instruction(wrong_signer(), &mm));
   assert_program_err(&unauth_snap, ProgramError::IncorrectAuthority);
   let mut fake_mirror = mirror.clone();
   let fake_ev = vec![delta_add_single(&m_1x2, 0, 1_000_000, 1_000_000)];
   let fake_chunks = fake_mirror.apply_events_and_encode_deltas(&fake_ev, 700);
   let unauth_delta = env.run_ix(apply_log_delta_instruction(wrong_signer(), &mm, &fake_chunks[0]));
   assert_program_err(&unauth_delta, ProgramError::IncorrectAuthority);

   // Session started by mm_admin MUST reject start_island and abort from wrong_signer even if stale.
   env.upsert(mm.proof_session(), system_owned_empty());
   assert!(env
      .run_ix(snapshot_portfolio_instruction(mm_admin(), &mm))
      .program_result
      .is_ok());
   assert!(env
      .run_ix(start_proof_session_instruction(mm_admin(), &mm))
      .program_result
      .is_ok());
   let island = IslandProof { global_rows: vec![0], row_weights: vec![], cap_c: 100_000_000, ops: vec![] };
   let hijack = env.run_ix(start_island_raw_instruction(
      wrong_signer(),
      &mm,
      &island.encode_start_island(),
   ));
   assert_program_err(&hijack, ProgramError::IncorrectAuthority);
   env.set_clock_unix_timestamp(11_000);
   let unauth_abort = env.run_ix(abort_proof_session_instruction(
      wrong_signer(),
      mm_admin(),
      &mm,
   ));
   assert_program_err(&unauth_abort, ProgramError::IncorrectAuthority);
   assert!(env
      .run_ix(abort_proof_session_instruction(mm_admin(), mm_admin(), &mm))
      .program_result
      .is_ok());
}

/// Regression: @0 quarter-ball leg in a multi-priced-leg SGP must reserve half-lost ModifiedWin
/// profit on SplitMarket's half_frame so an evil MM cannot prove an under-collateralized cap.
#[test]
fn mode1_zero_odds_quarter_ball_sgp_split_market_solvency() {
   let mut env = Env::new();
   let eid = event_id_soccer();
   let m_btts = mkt(eid, 4, 1, 0, true);
   let m_ou25 = mkt(eid, 1005, 1, 0, true);
   let m_ah_q = mkt(eid, 399, 1, 0, true);
   let b2 = oracle_body_two_outcome(20_000, 20_000);
   env.bootstrap_mm_with_markets(&[
      (m_btts, b2.as_slice()),
      (m_ou25, b2.as_slice()),
      (m_ah_q, b2.as_slice()),
   ]);
   let mm = MmKeys::default_mm();
   enable_mode1(&mut env, &mm);

   let stake = 100_000_000u64;
   let legs_a = [(m_btts, 0, 20_000), (m_ou25, 0, 50_000), (m_ah_q, 0, 0)];
   let legs_b = [(m_ou25, 0, 100_000), (m_ah_q, 1, 10_100)];
   let (bet_a, _, profit_a) = fill_rfq_parlay_ticket(&mut env, 9260, &legs_a, stake, 100_000);
   let (bet_b, _, profit_b) = fill_rfq_parlay_ticket(&mut env, 9261, &legs_b, stake, 101_000);
   assert_eq!(profit_a, 900_000_000);
   assert_eq!(profit_b, 910_000_000);

   let leg_inputs_a: Vec<_> = legs_a
      .iter()
      .map(|(m, s, o)| leg_input_from_market(m, *s, *o))
      .collect();
   let leg_inputs_b: Vec<_> = legs_b
      .iter()
      .map(|(m, s, o)| leg_input_from_market(m, *s, *o))
      .collect();
   let events = vec![
      delta_add_parlay(leg_inputs_a, stake, profit_a),
      delta_add_parlay(leg_inputs_b, stake, profit_b),
   ];

   let mut mirror = BookMirror::new();
   ensure_book_grown_for_events(&mut env, mm_admin(), &mm, &mut mirror, &events, false);
   assert!(env
      .run_ix(snapshot_portfolio_instruction(mm_admin(), &mm))
      .program_result
      .is_ok());
   for chunk in mirror.apply_events_and_encode_deltas(&events, 700) {
      assert!(env
         .run_ix(apply_log_delta_instruction(mm_admin(), &mm, &chunk))
         .program_result
         .is_ok());
   }

   // Adversarial SplitMarket(mkt = 399) proof claiming cap_c = 1,110M (what the bug allowed) MUST fail.
   env.upsert(mm.proof_session(), system_owned_empty());
   assert!(env
      .run_ix(start_proof_session_instruction(mm_admin(), &mm))
      .program_result
      .is_ok());
   let bad_island = IslandProof {
      global_rows: vec![0, 1],
      row_weights: vec![],
      cap_c: 1_110_000_000,
      ops: vec![
         FinderTreeOp::SplitMarket { local_row: 0, leg_idx: 2 },
         FinderTreeOp::LeafSum,
         FinderTreeOp::LeafSum,
         FinderTreeOp::LeafSum,
         FinderTreeOp::LeafSum,
      ],
   };
   assert!(env
      .run_ix(start_island_raw_instruction(
         mm_admin(),
         &mm,
         &bad_island.encode_start_island(),
      ))
      .program_result
      .is_ok());
   let step_res = env.run_ix(step_verify_tree_raw_instruction(
      mm_admin(),
      &mm,
      &bad_island.encode_step_chunks(12)[0],
   ));
   assert_spamm_err(&step_res, SpammError::ProofLeafCapExceeded);
   assert!(env
      .run_ix(abort_proof_session_instruction(mm_admin(), mm_admin(), &mm))
      .program_result
      .is_ok());

   // Legitimate proof must reserve at least the 2-2 draw payout (500M + 1,005M = 1,505M).
   let plan = run_mode1_proof_cycle(&mut env, mm_admin(), &mm, &mut mirror, &[], false);
   assert!(
      plan.total_c >= 1_505_000_000,
      "proved cap {} < 2-2 draw payout 1,505M",
      plan.total_c
   );

   // Withdraw excess down to exact proved encumbrance before settling.
   let excess = read_token_balance(&env, &liability_token_ata()) - plan.total_c;
   if excess > 0 {
      assert!(env.run_ix(withdraw_ix(&env, excess)).program_result.is_ok());
   }
   assert_eq!(read_token_balance(&env, &liability_token_ata()), plan.total_c);

   // Post 2-2 draw result and verify both parlays settle cleanly from the liability vault.
   let er_pda = post_event_final(&mut env, eid, 1, 2, 2);
   assert!(env
      .run_ix(apply_results_to_parlay_instruction(
         bet_a,
         &[0, 1, 2],
         &[er_pda, er_pda, er_pda],
      ))
      .program_result
      .is_ok());
   assert!(env
      .run_ix(apply_results_to_parlay_instruction(
         bet_b,
         &[0, 1],
         &[er_pda, er_pda],
      ))
      .program_result
      .is_ok());
   let user_before = read_token_balance(&env, &crate::common::user_collateral_ata());
   assert!(env
      .run_ix(settle_parlay_instruction(bet_a, 9260))
      .program_result
      .is_ok());
   assert!(env
      .run_ix(settle_parlay_instruction(bet_b, 9261))
      .program_result
      .is_ok());
   let user_after = read_token_balance(&env, &crate::common::user_collateral_ata());
   assert_eq!(user_after - user_before, 1_505_000_000);
}

/// Regression: atomic single-tx `apply_log_delta` reverts on mismatch without corrupting
/// `ActiveBookRowsPda`, and multi-tx `stage_log_delta` + `abort_delta_stage` /
/// `commit_staged_deltas` safely recovers from bad chunks and commits across multiple txs.
#[test]
fn mode1_atomic_delta_revert_and_staged_multi_tx() {
   let mut env = Env::new();
   let eid = event_id_soccer();
   let m_1x2 = mkt(eid, 1, 1, 0, true);
   let b3 = oracle_body_three_outcome(20_000, 20_000, 30_000);
   env.bootstrap_mm_with_markets(&[(m_1x2, b3.as_slice())]);
   let mm = MmKeys::default_mm();
   enable_mode1(&mut env, &mm);

   let (_, _, p0) = fill_rfq_single(&mut env, 9270, m_1x2, 0, 50_000_000, 20_000);
   let (_, _, p1) = fill_rfq_single(&mut env, 9271, m_1x2, 1, 50_000_000, 20_000);
   let (_, _, p2) = fill_rfq_single(&mut env, 9272, m_1x2, 2, 50_000_000, 30_000);
   let events = vec![
      delta_add_single(&m_1x2, 0, 50_000_000, p0),
      delta_add_single(&m_1x2, 1, 50_000_000, p1),
      delta_add_single(&m_1x2, 2, 50_000_000, p2),
   ];

   let mut mirror = BookMirror::new();
   ensure_book_grown_for_events(&mut env, mm_admin(), &mm, &mut mirror, &events, false);
   assert!(env
      .run_ix(snapshot_portfolio_instruction(mm_admin(), &mm))
      .program_result
      .is_ok());

   // 1. Corrupt single-tx apply_log_delta must revert atomically; ActiveBookRowsPda stays at seq=0.
   let mut bad_mirror = mirror.clone();
   let bad_events = vec![
      delta_add_single(&m_1x2, 0, 50_000_000, p0),
      delta_add_single(&m_1x2, 1, 49_999_999, p1),
      delta_add_single(&m_1x2, 2, 50_000_000, p2),
   ];
   let bad_chunks = bad_mirror.apply_events_and_encode_deltas(&bad_events, 700);
   let bad_res = env.run_ix(apply_log_delta_instruction(mm_admin(), &mm, &bad_chunks[0]));
   assert_spamm_err(&bad_res, SpammError::ProofLogHashMismatch);
   {
      let rows = &env.get_account(&mm.active_book_rows()).unwrap().data;
      let hdr = unsafe { ActiveBookHeader::view_unchecked(&rows[..ACTIVE_BOOK_HEADER_LEN]) };
      assert_eq!(hdr.synced_seq(), 0);
      assert_eq!(hdr.num_rows(), 0);
   }

   // 2. Multi-tx staging with a bad 2nd chunk -> commit_staged_deltas rejects (uncommitted),
   //    abort_delta_stage closes DeltaStagePda cleanly and ActiveBookRowsPda is still untouched!
   env.upsert(mm.delta_stage(), system_owned_empty());
   let mut bad_stage_mirror = mirror.clone();
   let bad_c0 = bad_stage_mirror.apply_events_and_encode_deltas(&bad_events[..1], 700);
   let bad_c1 = bad_stage_mirror.apply_events_and_encode_deltas(&bad_events[1..], 700);
   assert!(env
      .run_ix(stage_log_delta_instruction(mm_admin(), &mm, &bad_c0[0]))
      .program_result
      .is_ok());
   assert!(env
      .run_ix(stage_log_delta_instruction(mm_admin(), &mm, &bad_c1[0]))
      .program_result
      .is_ok());
   let bad_commit = env.run_ix(commit_staged_deltas_instruction(mm_admin(), mm_admin(), &mm, 0));
   assert_spamm_err(&bad_commit, SpammError::ProofLogHashMismatch);
   assert!(env
      .run_ix(abort_delta_stage_instruction(mm_admin(), mm_admin(), &mm))
      .program_result
      .is_ok());
   assert_account_closed_or_system_empty(&env, &mm.delta_stage());
   {
      let rows = &env.get_account(&mm.active_book_rows()).unwrap().data;
      let hdr = unsafe { ActiveBookHeader::view_unchecked(&rows[..ACTIVE_BOOK_HEADER_LEN]) };
      assert_eq!(hdr.synced_seq(), 0);
      assert_eq!(hdr.num_rows(), 0);
   }

   // 3. Valid multi-tx staging (3 chunks) + multi-tx commit (max_ops=1 per tx) -> proof succeeds!
   env.upsert(mm.delta_stage(), system_owned_empty());
   let c0 = mirror.apply_events_and_encode_deltas(&events[..1], 700);
   let c1 = mirror.apply_events_and_encode_deltas(&events[1..2], 700);
   let c2 = mirror.apply_events_and_encode_deltas(&events[2..], 700);
   for chunk in [&c0[0], &c1[0], &c2[0]] {
      assert!(env
         .run_ix(stage_log_delta_instruction(mm_admin(), &mm, chunk))
         .program_result
         .is_ok());
   }
   for _ in 0..3 {
      assert!(env
         .run_ix(commit_staged_deltas_instruction(mm_admin(), mm_admin(), &mm, 1))
         .program_result
         .is_ok());
   }
   assert_account_closed_or_system_empty(&env, &mm.delta_stage());
   let plan = run_mode1_proof_cycle(&mut env, mm_admin(), &mm, &mut mirror, &[], false);
   assert_eq!(plan.total_c, 150_000_000);
}

#[test]
fn fractional_row_splitting_and_persistent_session_lifecycle() {
   let mut env = Env::new();
   let g1 = EventId { event: 9_101, league: 100, sport: 1 };
   let g2 = EventId { event: 9_102, league: 100, sport: 1 };
   let m1 = mkt(g1, 199, 0, 0, true); // AH -0.5 on game 1 (2-way, no push)
   let m2 = mkt(g2, 199, 0, 0, true); // AH -0.5 on game 2 (2-way, no push)
   let body = oracle_body_two_outcome(20_000, 20_000);
   env.bootstrap_mm_with_markets(&[(m1, body.as_slice()), (m2, body.as_slice())]);
   let mm = MmKeys::default_mm();
   enable_mode1(&mut env, &mm);

   // Row 0: 2-leg parlay (G1 side 0, G2 side 0), $50 stake @ 4.0x -> $200 gross ($150 profit)
   // Row 1: Single (G1 side 1), $50 stake @ 2.0x -> $100 gross
   // Row 2: Single (G2 side 1), $50 stake @ 2.0x -> $100 gross
   // Naive total gross = $400.
   // With 50/50 fractional row-splitting of Row 0:
   //   Island 1: 50% of Row 0 ($100 gross) + 100% of Row 1 ($100 gross) -> Split(G1) => cap = $100!
   //   Island 2: 50% of Row 0 ($100 gross) + 100% of Row 2 ($100 gross) -> Split(G2) => cap = $100!
   // Total fractional cap = $200 (50% reduction using ONLY depth-1 splits!).
   let legs0 = vec![(m1, 0u8, 20_000u32), (m2, 0u8, 20_000u32)];
   let (_, _, p0) = fill_rfq_parlay_ticket(&mut env, 9401, &legs0, 50_000_000, 40_000);
   let (_, _, p1) = fill_rfq_single(&mut env, 9402, m1, 1, 50_000_000, 20_000);
   let (_, _, p2) = fill_rfq_single(&mut env, 9403, m2, 1, 50_000_000, 20_000);
   let events = vec![
      delta_add_parlay(
         legs0.iter().map(|(m, s, o)| leg_input_from_market(m, *s, *o)).collect(),
         50_000_000,
         p0,
      ),
      delta_add_single(&m1, 1, 50_000_000, p1),
      delta_add_single(&m2, 1, 50_000_000, p2),
   ];

   let mut mirror = BookMirror::new();
   ensure_book_grown_for_events(&mut env, mm_admin(), &mm, &mut mirror, &events, false);
   assert!(env
      .run_ix(snapshot_portfolio_instruction(mm_admin(), &mm))
      .program_result
      .is_ok());
   let chunks = mirror.apply_events_and_encode_deltas(&events, 700);
   for c in &chunks {
      assert!(env
         .run_ix(apply_log_delta_instruction(mm_admin(), &mm, c))
         .program_result
         .is_ok());
   }

   // 1. Pre-grow persistent ProofSessionPda explicitly via `grow_proof_session` (+2048 bytes).
   env.upsert(mm.proof_session(), system_owned_empty());
   let r_grow = env.run_ix(grow_proof_session_instruction(mm_admin(), &mm, 2_048));
   assert_ok_record_cu("grow_proof_session", &r_grow);
   assert!(env.get_account(&mm.proof_session()).unwrap().data.len() >= 10_000);

   // 2. Start proof session (reuses persistent PDA) and verify invalid weights are rejected.
   assert!(env
      .run_ix(start_proof_session_instruction(mm_admin(), &mm))
      .program_result
      .is_ok());

   let bad_zero = IslandProof {
      global_rows: vec![0, 1],
      row_weights: vec![],
      cap_c: 100_000_000,
      ops: vec![],
   }
   .encode_start_island_weighted(&[0, 10_000]);
   assert!(env
      .run_ix(start_island_raw_instruction(mm_admin(), &mm, &bad_zero))
      .program_result
      .is_err());

   let bad_over = IslandProof {
      global_rows: vec![0, 1],
      row_weights: vec![],
      cap_c: 100_000_000,
      ops: vec![],
   }
   .encode_start_island_weighted(&[10_001, 10_000]);
   assert!(env
      .run_ix(start_island_raw_instruction(mm_admin(), &mm, &bad_over))
      .program_result
      .is_err());

   // 3. Under-coverage test: cover Row 0 with 5,000 + 4,999 = 9,999 bps -> finalize MUST fail!
   let isl1 = IslandProof {
      global_rows: vec![0, 1],
      row_weights: vec![],
      cap_c: 100_000_000,
      ops: vec![
         FinderTreeOp::SplitMarket { local_row: 1, leg_idx: 0 },
         FinderTreeOp::LeafSum,
         FinderTreeOp::LeafSum,
         FinderTreeOp::LeafSum,
      ],
   };
   let isl2 = IslandProof {
      global_rows: vec![0, 2],
      row_weights: vec![],
      cap_c: 100_000_000,
      ops: vec![
         FinderTreeOp::SplitMarket { local_row: 1, leg_idx: 0 },
         FinderTreeOp::LeafSum,
         FinderTreeOp::LeafSum,
         FinderTreeOp::LeafSum,
      ],
   };
   assert!(env
      .run_ix(start_island_raw_instruction(
         mm_admin(),
         &mm,
         &isl1.encode_start_island_weighted(&[5_000, 10_000]),
      ))
      .program_result
      .is_ok());
   assert!(env
      .run_ix(step_verify_tree_raw_instruction(
         mm_admin(),
         &mm,
         &isl1.encode_step_chunks(12)[0],
      ))
      .program_result
      .is_ok());
   assert!(env
      .run_ix(start_island_raw_instruction(
         mm_admin(),
         &mm,
         &isl2.encode_start_island_weighted(&[4_999, 10_000]),
      ))
      .program_result
      .is_ok());
   assert!(env
      .run_ix(step_verify_tree_raw_instruction(
         mm_admin(),
         &mm,
         &isl2.encode_step_chunks(12)[0],
      ))
      .program_result
      .is_ok());
   let bad_fin = env.run_ix(finalize_proof_session_instruction(mm_admin(), mm_admin(), &mm));
   assert_spamm_err(&bad_fin, SpammError::ProofCoverageIncomplete);

   // Abort and verify persistent PDA stays alive (idle, session_active = 0) and reusable!
   assert!(env
      .run_ix(abort_proof_session_instruction(mm_admin(), mm_admin(), &mm))
      .program_result
      .is_ok());
   assert!(env.get_account(&mm.proof_session()).unwrap().lamports > 0);

   // 4. Exact 50/50 fractional proof (5,000 + 5,000 = 10,000 bps) -> finalizes cleanly at $200!
   assert!(env
      .run_ix(start_proof_session_instruction(mm_admin(), &mm))
      .program_result
      .is_ok());
   assert!(env
      .run_ix(start_island_raw_instruction(
         mm_admin(),
         &mm,
         &isl1.encode_start_island_weighted(&[5_000, 10_000]),
      ))
      .program_result
      .is_ok());
   assert!(env
      .run_ix(step_verify_tree_raw_instruction(
         mm_admin(),
         &mm,
         &isl1.encode_step_chunks(12)[0],
      ))
      .program_result
      .is_ok());
   assert!(env
      .run_ix(start_island_raw_instruction(
         mm_admin(),
         &mm,
         &isl2.encode_start_island_weighted(&[5_000, 10_000]),
      ))
      .program_result
      .is_ok());
   assert!(env
      .run_ix(step_verify_tree_raw_instruction(
         mm_admin(),
         &mm,
         &isl2.encode_step_chunks(12)[0],
      ))
      .program_result
      .is_ok());
   let r_fin = env.run_ix(finalize_proof_session_instruction(mm_admin(), mm_admin(), &mm));
   assert_ok_record_cu("finalize_proof_session_fractional", &r_fin);
   assert_eq!(read_encumbrance(&env, &encumbrance_pda()), 200_000_000);

   // 5. Close persistent ProofSessionPda and verify rent is refunded.
   let r_close = env.run_ix(close_proof_session_instruction(mm_admin(), mm_admin(), &mm));
   assert_ok_record_cu("close_proof_session", &r_close);
   assert_account_closed_or_system_empty(&env, &mm.proof_session());
}
