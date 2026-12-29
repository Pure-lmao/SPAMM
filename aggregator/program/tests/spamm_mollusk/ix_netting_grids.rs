//! Suite 2: Mode 0 instant per-event netting (`FixedScorelineGrid`, `Dynamic2DStaircase`,
//! `Separate1DStaircases`, Mode 0 SGP grid netting, and operator whitelist enforcement).

use solana_instruction::AccountMeta;
use solana_program_error::ProgramError;
use solana_pubkey::Pubkey;

use spamm_aggregator::errors::SpammError;
use spamm_aggregator::instructions::{
   FillBetIxData, FillCashoutIxData, FillRfqBetIxData, FillRfqParlayIxData,
};
use spamm_aggregator::state::account_netting::{DYN2D_NUM_M_OFFSET, DYN2D_NUM_T_OFFSET};
use spamm_aggregator::state::{
   BOXING, EventGameState, EventId, EventResultStatus, FIGHT_METHOD_DECISION, FIGHT_METHOD_KO_TKO,
   FIGHT_METHOD_SUB, FIGHT_WINNER_A, GOLF, MMA, MarketId, MarketResultStatus, NettingKind, TENNIS,
   pack_fight_outcome,
};

use crate::common::{
   admin, apply_results_to_parlay_instruction, assert_account_closed_or_system_empty,
   assert_netting_pda_initialized, assert_ok_record_cu, assert_program_err, assert_spamm_err,
   bet_pda_for, bet_token_ata, cashout_escrow_placeholder, cashout_pda_for,
   close_netting_account_instruction, create_netting_account_instruction, decode_bet,
   decode_parlay_bet, encumbrance_pda, event_id_basketball, event_id_soccer, event_result_pda,
   fill_bet_instruction, fill_bet_netting_placeholder, fill_cashout_instruction,
   fill_rfq_bet_instruction, fill_rfq_parlay_instruction_for, market_ml_pregame, market_operator,
   market_result_pda, mint_pubkey, mm_program_id, netting_pda_for_scope,
   oracle_body_three_outcome, oracle_body_two_outcome, parlay_bet_pda_for, parlay_leg,
   parlay_legs_rfq, post_event_result_instruction, post_market_result_instruction,
   read_encumbrance, read_netting_cancel_payout, read_netting_kind_and_peak,
   rollback_bet_instruction, settle_bet_instruction_with_result,
   settle_bet_instruction_with_result_and_netting,
   settle_parlay_instruction_for, sign_rfq_bet_quote_with_salt, sign_rfq_parlay_quote,
   system_owned_empty, user, Env, MmKeys, RFQ_OFFER_EXPIRY,
};

fn mkt_for(eid: EventId, mkt: u16, period: u8, is_pregame: bool) -> MarketId {
   let m = MarketId {
      event_id: eid,
      player: 0,
      mkt,
      period,
      operator: market_operator(),
      mint: mint_pubkey(),
   };
   crate::common::set_test_market_pregame(&m, is_pregame);
   m
}

fn fill_netted_single(
   env: &mut Env,
   bet_id: u64,
   mid: MarketId,
   side: u8,
   stake: u64,
   np: Pubkey,
   cu_label: Option<&str>,
) -> (Pubkey, Pubkey) {
   let bet = bet_pda_for(&user(), bet_id);
   let bat = bet_token_ata(&bet);
   env.upsert(bet, system_owned_empty());
   let seq = if crate::common::test_market_is_pregame(&mid) { 1 } else { 2 };
   let data = FillBetIxData {
      bet_id,
      market_id: mid,
      side,
      amount: stake,
      min_odds_scaled: 15_000,
      event_state_sequence: seq,
      event_game_state: EventGameState::zeroed(),
   };
   let r = env.run_ix(fill_bet_instruction(&data, bet, &mid, np));
   if let Some(lbl) = cu_label {
      assert_ok_record_cu(lbl, &r);
   } else {
      assert!(r.program_result.is_ok(), "fill netted single {bet_id} {:?}", r);
   }
   assert!(decode_bet(env, &bet).fillers[0].netting_route == 1);
   (bet, bat)
}

fn fill_netted_sgp(
   env: &mut Env,
   bet_id: u64,
   legs_in: &[(MarketId, u8, u32)],
   stake: u64,
   combined_odds: u32,
   np: Pubkey,
   cu_label: Option<&str>,
) -> (Pubkey, Pubkey) {
   let gs = EventGameState::zeroed();
   let quoted: Vec<_> = legs_in
      .iter()
      .map(|(m, s, o)| {
         let seq = if crate::common::test_market_is_pregame(m) { 1 } else { 2 };
         parlay_leg(*m, *s, seq, gs).with_odds(*o)
      })
      .collect();
   let table = parlay_legs_rfq(&quoted);
   let n = legs_in.len() as u8;
   let sig = sign_rfq_parlay_quote(
      &user(),
      bet_id,
      n,
      &table[..legs_in.len()],
      stake * 2,
      combined_odds,
      RFQ_OFFER_EXPIRY,
   );
   let bet = parlay_bet_pda_for(&user(), bet_id);
   let bat = bet_token_ata(&bet);
   env.upsert(bet, system_owned_empty());
   let data = FillRfqParlayIxData {
      is_negated: false,
      bet_id,
      amount: stake,
      max_stake: stake * 2,
      odds_scaled: combined_odds,
      offer_expiry: RFQ_OFFER_EXPIRY,
      maker_salt: 1,
      num_legs: n,
      legs: Box::new(table),
   };
   let r = env.run_ix(fill_rfq_parlay_instruction_for(
      &MmKeys::default_mm(),
      &data,
      &sig,
      bet,
      np,
   ));
   if let Some(lbl) = cu_label {
      assert_ok_record_cu(lbl, &r);
   } else {
      assert!(r.program_result.is_ok(), "fill netted sgp {bet_id} {:?}", r);
   }
   (bet, bat)
}

/// 1. Soccer `FixedScorelineGrid`: singles + `.25` AH half-win + Correct Score + 3-leg SGP,
///    exact worst-case `2-1` peak, overflow-tail settlement (`9-8`), and clean zero unwind + close.
#[test]
fn soccer_fixed_scoreline_grid_singles_and_sgps() {
   let mut env = Env::new();
   let eid = event_id_soccer();
   let b2 = oracle_body_two_outcome(20_000, 20_000);
   let b3 = oracle_body_three_outcome(20_000, 20_000, 20_000);

   let m_1x2 = mkt_for(eid, 1, 1, true);
   let m_ou25 = mkt_for(eid, 1005, 1, true);
   let m_ou15 = mkt_for(eid, 1003, 1, true);
   let m_btts = mkt_for(eid, 4, 1, true);
   let m_cs21 = mkt_for(eid, 10201, 1, true);
   let m_ah_m025 = mkt_for(eid, 399, 1, true);

   env.bootstrap_mm_with_markets(&[
      (m_1x2, b3.as_slice()),
      (m_ou25, b2.as_slice()),
      (m_ou15, b2.as_slice()),
      (m_btts, b2.as_slice()),
      (m_cs21, b2.as_slice()),
      (m_ah_m025, b2.as_slice()),
   ]);

   let mm = MmKeys::default_mm();
   let np = env.create_netting_for_event_kind(&mm, &eid, 1, NettingKind::FixedScorelineGrid);
   assert_netting_pda_initialized(&env, &np, &eid, 1, NettingKind::FixedScorelineGrid);

   // Cells hold total payouts (stake + profit). At odds 2.0 each 100M single pays 200M
   // (CS 2-1 x2 = 400M); the pregame SGP books its full 200M payout (50M @ 4.0) on the grid.
   // Gross sum = 8 singles * 200M + SGP 200M = 1800M.
   // At scoreline (2, 1):
   // - Home Win (200), Over 2.5 (200), BTTS Yes (200), CS 2-1 (400), AH -0.25 (200), SGP (200) = 1400M!
   // (Draw=0, Under 1.5=0 -> saved 400M immediately; cancel refund = 850M stays below the peak.)
   let t1 = fill_netted_single(&mut env, 2001, m_1x2, 0, 100_000_000, np, Some("fill_bet/mode0_fixed_grid"));
   let t2 = fill_netted_single(&mut env, 2002, m_1x2, 2, 100_000_000, np, None); // Draw
   let t3 = fill_netted_single(&mut env, 2003, m_ou25, 0, 100_000_000, np, None);
   let t4 = fill_netted_single(&mut env, 2004, m_ou15, 1, 100_000_000, np, None); // Under 1.5
   let t5 = fill_netted_single(&mut env, 2005, m_btts, 0, 100_000_000, np, None);
   let t6a = fill_netted_single(&mut env, 2006, m_cs21, 0, 100_000_000, np, None);
   let t6b = fill_netted_single(&mut env, 2009, m_cs21, 0, 100_000_000, np, None);
   let t7 = fill_netted_single(&mut env, 2007, m_ah_m025, 0, 100_000_000, np, None);
   // SGP: Home Win + Over 2.5 + BTTS Yes (stake 50M @ 4.0 -> profit 150M)
   let sgp = fill_netted_sgp(
      &mut env,
      2008,
      &[(m_1x2, 0, 15_000), (m_ou25, 0, 16_000), (m_btts, 0, 16_667)],
      50_000_000,
      40_000,
      np,
      Some("fill_rfq_parlay/mode0_fixed_grid_sgp"),
   );
   // Pregame SGP: the whole gross payout is booked on the grid.
   assert_eq!(decode_parlay_bet(&env, &sgp.0).netted_grid_profit, 200_000_000);

   assert_eq!(read_netting_cancel_payout(&env, &np), 850_000_000);
   assert_eq!(read_netting_kind_and_peak(&env, &np).1, 1_400_000_000);
   assert_eq!(read_encumbrance(&env, &encumbrance_pda()), 1_400_000_000);

   // Post overflow-tail scoreline 9-8 (tests 8+ overflow cells too!):
   // Winners at 9-8: Home Win, Over 2.5, BTTS Yes, AH -0.25, SGP (CS 2-1, Draw, Under 1.5 lose!)
   let er = event_result_pda(&eid, &market_operator(), 1);
   env.upsert(er, system_owned_empty());
   assert!(env
      .run_ix(post_event_result_instruction(
         admin(),
         &eid,
         market_operator(),
         1,
         EventResultStatus::Final,
         9,
         8,
      ))
      .program_result
      .is_ok());

   for (id, (bet, _bat)) in [
      (2001, t1),
      (2002, t2),
      (2003, t3),
      (2004, t4),
      (2005, t5),
      (2006, t6a),
      (2009, t6b),
      (2007, t7),
   ] {
      let r = env.run_ix(settle_bet_instruction_with_result_and_netting(bet, id, er, np));
      assert!(r.program_result.is_ok(), "settle {id} {:?}", r);
   }
   assert!(env
      .run_ix(apply_results_to_parlay_instruction(sgp.0, &[0, 1, 2], &[er, er, er]))
      .program_result
      .is_ok());
   let r_sgp = env.run_ix(settle_parlay_instruction_for(
      &mm,
      sgp.0,
      2008,
      np,
      solana_sdk_ids::system_program::ID,
      None,
   ));
   assert_ok_record_cu("settle_parlay/mode0_fixed_grid_sgp", &r_sgp);

   assert_eq!(read_netting_kind_and_peak(&env, &np).1, 0);
   assert_eq!(read_encumbrance(&env, &encumbrance_pda()), 0);
   let r_close = env.run_ix(close_netting_account_instruction(
      &mm,
      &eid,
      1,
      market_operator(),
      mint_pubkey(),
   ));
   assert_ok_record_cu("close_netting_account/fixed_grid", &r_close);
   assert_account_closed_or_system_empty(&env, &np);
}

/// 2. NBA `Dynamic2DStaircase`: starts at 0 cuts (1x1), inserts cuts on first bet, losslessly splits
///    columns/rows when lines move (`S -> S'`, `T -> T'`), and unwinds cleanly across split bands.
#[test]
fn nba_dynamic_2d_staircase_add_on_first_bet() {
   let mut env = Env::new();
   let eid = event_id_basketball();
   let b2 = oracle_body_two_outcome(20_000, 20_000);

   let m_ml = market_ml_pregame(eid);           // mkt 0 -> cuts [-1, 0]
   let m_sp55 = mkt_for(eid, 189, 0, true);     // Home -5.5: 2*m + (189-200) = 2*m - 11 -> cut 5
   let m_sp35 = mkt_for(eid, 193, 0, true);     // Home -3.5: 2*m - 7 -> cut 3
   let m_tot220 = mkt_for(eid, 1441, 0, true);  // Total 220.5: 1000 + 2*220.5 = 1441 -> cut 220
   let m_tot224 = mkt_for(eid, 1449, 0, true);  // Total 224.5: 1000 + 2*224.5 = 1449 -> cut 224

   env.bootstrap_mm_with_markets(&[
      (m_ml, b2.as_slice()),
      (m_sp55, b2.as_slice()),
      (m_sp35, b2.as_slice()),
      (m_tot220, b2.as_slice()),
      (m_tot224, b2.as_slice()),
   ]);

   let mm = MmKeys::default_mm();
   let np = env.create_netting_for_event_kind(&mm, &eid, 0, NettingKind::Dynamic2DStaircase);
   assert_netting_pda_initialized(&env, &np, &eid, 0, NettingKind::Dynamic2DStaircase);

   let t_ml = fill_netted_single(&mut env, 2101, m_ml, 0, 50_000_000, np, Some("fill_bet/mode0_dyn2d_insert"));
   let t_sp55_h = fill_netted_single(&mut env, 2102, m_sp55, 0, 100_000_000, np, None);
   let t_sp55_a = fill_netted_single(&mut env, 2103, m_sp55, 1, 80_000_000, np, None);
   let t_tot220 = fill_netted_single(&mut env, 2104, m_tot220, 0, 100_000_000, np, None);
   let t_sgp = fill_netted_sgp(
      &mut env,
      2105,
      &[(m_sp55, 0, 20_000), (m_tot220, 0, 15_000)],
      30_000_000,
      30_000,
      np,
      Some("fill_rfq_parlay/mode0_dyn2d_sgp"),
   );

   {
      let d = &env.get_account(&np).unwrap().data;
      assert_eq!(d[DYN2D_NUM_M_OFFSET], 3, "cuts [-1, 0, 5]");
      assert_eq!(d[DYN2D_NUM_T_OFFSET], 1, "cuts [220]");
   }
   // Payouts at 2.0 (SGP 30M @ 3.0 -> 90M). Peak at (margin >= 6, total >= 221):
   // ML(100) + Sp5.5H(200) + Over220.5(200) + SGP(90) = 590M (cancel refund 360M is lower).
   assert_eq!(read_netting_cancel_payout(&env, &np), 360_000_000);
   assert_eq!(read_encumbrance(&env, &encumbrance_pda()), 590_000_000);

   // Lines move to -3.5 and 224.5 -> lossless column/row duplication to 4 margin cuts x 2 total cuts (5x3 = 15 cells)
   let t_sp35_h = fill_netted_single(&mut env, 2106, m_sp35, 0, 50_000_000, np, Some("fill_bet/mode0_dyn2d_split"));
   let t_tot224_u = fill_netted_single(&mut env, 2107, m_tot224, 1, 70_000_000, np, None);
   {
      let d = &env.get_account(&np).unwrap().data;
      assert_eq!(d[DYN2D_NUM_M_OFFSET], 4, "cuts [-1, 0, 3, 5]");
      assert_eq!(d[DYN2D_NUM_T_OFFSET], 2, "cuts [220, 224]");
   }
   // Peak at (margin >= 6, total in 221..=224):
   // ML(100)+Sp5.5H(200)+Over220.5(200)+SGP(90)+Sp3.5H(100)+Under224.5(140) = 830M!
   // (Gross sum = 100+200+160+200+90+100+140 = 990M; Away +5.5 (160M) never overlaps margin >= 6!)
   assert_eq!(read_encumbrance(&env, &encumbrance_pda()), 830_000_000);

   // Post Final 115-107 (margin=+8, total=222) and settle Away +5.5 first, verifying clean subtraction across split columns
   let er = event_result_pda(&eid, &market_operator(), 0);
   env.upsert(er, system_owned_empty());
   assert!(env
      .run_ix(post_event_result_instruction(
         admin(),
         &eid,
         market_operator(),
         0,
         EventResultStatus::Final,
         115,
         107,
      ))
      .program_result
      .is_ok());

   assert!(env
      .run_ix(settle_bet_instruction_with_result_and_netting(
         t_sp55_a.0, 2103, er, np,
      ))
      .program_result
      .is_ok());
   // Peak is still 830M (loser settled first, peak winners still open)
   assert_eq!(read_encumbrance(&env, &encumbrance_pda()), 830_000_000);

   for (id, (bet, _bat)) in [
      (2101, t_ml),
      (2102, t_sp55_h),
      (2104, t_tot220),
      (2106, t_sp35_h),
      (2107, t_tot224_u),
   ] {
      assert!(env
         .run_ix(settle_bet_instruction_with_result_and_netting(bet, id, er, np))
         .program_result
         .is_ok());
   }
   assert!(env
      .run_ix(apply_results_to_parlay_instruction(t_sgp.0, &[0, 1], &[er, er]))
      .program_result
      .is_ok());
   assert!(env
      .run_ix(settle_parlay_instruction_for(
         &mm,
         t_sgp.0,
         2105,
         np,
         solana_sdk_ids::system_program::ID,
         None,
      ))
      .program_result
      .is_ok());

   assert_eq!(read_netting_kind_and_peak(&env, &np).1, 0);
   assert_eq!(read_encumbrance(&env, &encumbrance_pda()), 0);
   assert!(env
      .run_ix(close_netting_account_instruction(
         &mm,
         &eid,
         0,
         market_operator(),
         mint_pubkey(),
      ))
      .program_result
      .is_ok());
}

/// 3. `Dynamic2DStaircase` skips impossible boxes (`margin >= 11` and `total <= 8`), keeping peak = $200 not $400.
#[test]
fn dynamic_2d_impossible_box_skip() {
   let mut env = Env::new();
   let eid = event_id_basketball();
   let b2 = oracle_body_two_outcome(20_000, 20_000);
   let m_sp105 = mkt_for(eid, 179, 0, true); // Home -10.5 (cut 10 -> margin >= 11)
   let m_tot85 = mkt_for(eid, 1017, 0, true); // Total 8.5 (1000 + 2*8.5 = 1017, cut 8 -> total <= 8)
   env.bootstrap_mm_with_markets(&[(m_sp105, b2.as_slice()), (m_tot85, b2.as_slice())]);

   let mm = MmKeys::default_mm();
   let np = env.create_netting_for_event_kind(&mm, &eid, 0, NettingKind::Dynamic2DStaircase);
   fill_netted_single(&mut env, 2201, m_sp105, 0, 100_000_000, np, None);
   fill_netted_single(&mut env, 2202, m_tot85, 1, 100_000_000, np, None);
   // Each bet pays 200M; they can never both win, so peak = 200M (= the 200M cancel refund).
   assert_eq!(
      read_encumbrance(&env, &encumbrance_pda()),
      200_000_000,
      "impossible box (margin>=11, total<=8) must be skipped"
   );
}

/// 4. `Separate1DStaircases` absorbs 25 moving live spreads + 25 moving live totals in linear memory.
#[test]
fn separate_1d_staircases_live_volatility() {
   let mut env = Env::new();
   let eid = event_id_basketball();
   let b2 = oracle_body_two_outcome(20_000, 20_000);
   let mut markets = Vec::new();
   for i in 0u16..25 {
      markets.push((mkt_for(eid, 175 + 2 * i, 0, true), b2.as_slice())); // spreads -12.5 .. +11.5
      markets.push((mkt_for(eid, 1401 + 2 * i, 0, true), b2.as_slice())); // totals 200.5 .. 224.5
   }
   env.bootstrap_mm_with_markets(&markets);

   let mm = MmKeys::default_mm();
   let np = env.create_netting_for_event_kind(&mm, &eid, 0, NettingKind::Separate1DStaircases);
   assert_netting_pda_initialized(&env, &np, &eid, 0, NettingKind::Separate1DStaircases);

   for i in 0u16..25 {
      let sp = mkt_for(eid, 175 + 2 * i, 0, true);
      let tot = mkt_for(eid, 1401 + 2 * i, 0, true);
      let side = (i % 2) as u8;
      let lbl = if i == 24 { Some("fill_bet/mode0_sep1d_25th") } else { None };
      fill_netted_single(&mut env, 2300 + i as u64, sp, side, 10_000_000, np, lbl);
      fill_netted_single(&mut env, 2400 + i as u64, tot, side, 10_000_000, np, None);
   }
   // 25 spreads (13 side-0 + 12 side-1) + 25 totals (13 side-0 + 12 side-1): 1000M gross payout,
   // 500M of refundable stake (the cancel floor). Alternating opposing sides net sharply on each axis.
   let peak = read_encumbrance(&env, &encumbrance_pda());
   assert_eq!(read_netting_cancel_payout(&env, &np), 500_000_000);
   assert!(peak >= 500_000_000, "effective peak never drops below the cancel refund, got {peak}");
   assert!(peak < 600_000_000, "expected substantial 1D staircase netting, got {peak}");
}

/// 5. Unapproved operator rejected on `create_netting_account`; live SGP reserves `p_mod` safely for rollback.
#[test]
fn mode0_unapproved_operator_rejected_and_live_sgp_p_mod() {
   let mut env = Env::new();
   let eid = event_id_soccer();
   let m_1x2_live = mkt_for(eid, 1, 1, false);
   let m_ou25_pre = mkt_for(eid, 1005, 1, true);
   let b3 = oracle_body_three_outcome(20_000, 20_000, 20_000);
   let b2 = oracle_body_two_outcome(30_000, 30_000);
   env.bootstrap_mm_with_markets(&[(m_1x2_live, b3.as_slice()), (m_ou25_pre, b2.as_slice())]);
   env.patch_event_state_sequence(&eid, 2);

   let mm = MmKeys::default_mm();
   let np_unapproved = netting_pda_for_scope(&mm.program_id, &eid, 1, &market_operator(), &mint_pubkey());
   env.upsert(np_unapproved, system_owned_empty());
   // Operator is NOT approved yet -> create_netting_account must fail OperatorNotNettingApproved!
   let r_unapp = env.run_ix(create_netting_account_instruction(
      &mm,
      &eid,
      1,
      market_operator(),
      mint_pubkey(),
      NettingKind::FixedScorelineGrid,
   ));
   assert_spamm_err(&r_unapp, SpammError::OperatorNotNettingApproved);

   // Approve operator & create FixedScorelineGrid
   let np = env.create_netting_for_event_kind(&mm, &eid, 1, NettingKind::FixedScorelineGrid);

   // Fill opposing Away Win single ($100M) + Live SGP (Live Home Win @ 2.0 + Pregame Over 2.5 @ 3.0, stake 50M @ 6.0 -> P=250M, P_mod=100M)
   let (s_bet, _s_bat) = fill_netted_single(&mut env, 2501, m_1x2_live, 1, 100_000_000, np, None);
   let (sgp_bet, _sgp_bat) = fill_netted_sgp(
      &mut env,
      2502,
      &[(m_1x2_live, 0, 20_000), (m_ou25_pre, 0, 30_000)],
      50_000_000,
      60_000,
      np,
      None,
   );
   // Live SGP: stake + p_mod (50M + 100M) is reserved unnetted; the grid books gross_margin - p_mod
   // = 150M on the Home Win + Over 2.5 cells. Live single (rollbackable) holds 200M on Away Win and
   // its 100M stake everywhere else.
   // Grid at (2, 1): single 100M + SGP 150M = 250M; at (0, 3): 200M. Grid peak = 250M (cancel 100M).
   // Encumbrance = 150M unnetted + 250M grid = 400M.
   assert_eq!(read_netting_kind_and_peak(&env, &np).1, 250_000_000);
   assert_eq!(read_encumbrance(&env, &encumbrance_pda()), 400_000_000);

   // Roll back live Leg 0 of SGP and post Final 0-3 (Away Win + Over 2.5):
   // BOTH Away Win single (200M payout) AND SGP ModifiedWin (150M payout) pay cleanly from the 400M reserve!
   assert!(env
      .run_ix(rollback_bet_instruction(admin(), sgp_bet, &[0]))
      .program_result
      .is_ok());
   let er = event_result_pda(&eid, &market_operator(), 1);
   env.upsert(er, system_owned_empty());
   assert!(env
      .run_ix(post_event_result_instruction(
         admin(),
         &eid,
         market_operator(),
         1,
         EventResultStatus::Final,
         0,
         3,
      ))
      .program_result
      .is_ok());
   let eseq = crate::common::event_seq_pda(&eid, &market_operator());
   env.upsert(eseq, system_owned_empty());
   assert!(env
      .run_ix(crate::common::post_event_seq_instruction(
         admin(),
         &eid,
         market_operator(),
         &[(2, u64::MAX)],
      ))
      .program_result
      .is_ok());
   assert!(env
      .run_ix(crate::common::settle_bet_instruction_with_result_seq_and_netting(
         s_bet, 2501, er, eseq, np,
      ))
      .program_result
      .is_ok());
   assert!(env
      .run_ix(apply_results_to_parlay_instruction(sgp_bet, &[1], &[er]))
      .program_result
      .is_ok());
   assert!(env
      .run_ix(settle_parlay_instruction_for(
         &mm,
         sgp_bet,
         2502,
         np,
         solana_sdk_ids::system_program::ID,
         None,
      ))
      .program_result
      .is_ok());
   assert_eq!(read_netting_kind_and_peak(&env, &np).1, 0);
   assert_eq!(read_encumbrance(&env, &encumbrance_pda()), 0);
}

fn oracle_body_n(n: usize, odds: u32) -> Vec<u8> {
   let mut out = Vec::with_capacity(n * 4);
   for _ in 0..n {
      out.extend_from_slice(&odds.to_le_bytes());
   }
   out
}

fn fill_netted_rfq_single(
   env: &mut Env,
   bet_id: u64,
   mid: MarketId,
   side: u8,
   stake: u64,
   odds: u32,
   np: Pubkey,
) -> Pubkey {
   let bet = bet_pda_for(&user(), bet_id);
   env.upsert(bet, system_owned_empty());
   let seq = if crate::common::test_market_is_pregame(&mid) { 1 } else { 2 };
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
      odds,
      RFQ_OFFER_EXPIRY,
      bet_id,
   );
   let data = FillRfqBetIxData {
      bet_id,
      market_id: mid,
      side,
      amount: stake,
      max_stake: stake * 2,
      odds_scaled: odds,
      offer_expiry: RFQ_OFFER_EXPIRY,
      maker_salt: bet_id,
      event_state_sequence: seq,
      event_game_state: gs,
   };
   let r = env.run_ix(fill_rfq_bet_instruction(&data, &sig, bet, &mid, np));
   assert!(r.program_result.is_ok(), "fill rfq netted single {bet_id} {:?}", r);
   if np != fill_bet_netting_placeholder() {
      assert!(decode_bet(env, &bet).fillers[0].netting_route == 1);
   }
   bet
}

/// 6. SportFamily enforcement on `post_event_result` and `create_netting_account`.
#[test]
fn sport_family_enforcement_mode0_and_grading() {
   let mut env = Env::new();
   let mm = MmKeys::default_mm();
   let golf = EventId { event: 6001, league: 1, sport: GOLF };
   let nba = EventId { event: 6002, league: 20, sport: 4 };
   let mma = EventId { event: 6003, league: 50, sport: MMA };
   let boxing = EventId { event: 6004, league: 51, sport: BOXING };
   let tennis = EventId { event: 6005, league: 60, sport: TENNIS };

   let m_golf = mkt_for(golf, 0, 0, true);
   let b2 = oracle_body_two_outcome(20_000, 20_000);
   env.bootstrap_mm_with_markets(&[(m_golf, b2.as_slice())]);
   env.approve_netting_operator(market_operator(), true);

   // Generic sport (Golf) cannot post EventResultPda or create any Mode 0 netting PDA.
   let er_golf = event_result_pda(&golf, &market_operator(), 0);
   env.upsert(er_golf, system_owned_empty());
   let r_er_golf = env.run_ix(post_event_result_instruction(
      admin(),
      &golf,
      market_operator(),
      0,
      EventResultStatus::Final,
      1,
      0,
   ));
   assert_program_err(&r_er_golf, ProgramError::InvalidInstructionData);

   for kind in [
      NettingKind::FixedScorelineGrid,
      NettingKind::Dynamic2DStaircase,
      NettingKind::Separate1DStaircases,
      NettingKind::FightGrid,
   ] {
      let np = netting_pda_for_scope(&mm.program_id, &golf, 0, &market_operator(), &mint_pubkey());
      env.upsert(np, system_owned_empty());
      let r = env.run_ix(create_netting_account_instruction(
         &mm,
         &golf,
         0,
         market_operator(),
         mint_pubkey(),
         kind,
      ));
      assert_program_err(&r, ProgramError::InvalidInstructionData);
   }

   // Generic sport grades cleanly through MarketResultPda.
   let b_golf = fill_netted_rfq_single(
      &mut env,
      6101,
      m_golf,
      0,
      100_000_000,
      20_000,
      fill_bet_netting_placeholder(),
   );
   let mr_golf = market_result_pda(&m_golf);
   env.upsert(mr_golf, system_owned_empty());
   assert!(env
      .run_ix(post_market_result_instruction(
         admin(),
         &m_golf,
         MarketResultStatus::Resolved,
         0,
      ))
      .program_result
      .is_ok());
   assert!(env
      .run_ix(settle_bet_instruction_with_result(b_golf, 6101, mr_golf))
      .program_result
      .is_ok());
   assert_eq!(read_encumbrance(&env, &encumbrance_pda()), 0);

   // ScorelineHigh (NBA, Tennis games period 30) rejects FixedScorelineGrid & FightGrid.
   for (eid, period) in [(nba, 0u8), (tennis, 30u8)] {
      for bad_kind in [NettingKind::FixedScorelineGrid, NettingKind::FightGrid] {
         let np = netting_pda_for_scope(&mm.program_id, &eid, period, &market_operator(), &mint_pubkey());
         env.upsert(np, system_owned_empty());
         let r = env.run_ix(create_netting_account_instruction(
            &mm,
            &eid,
            period,
            market_operator(),
            mint_pubkey(),
            bad_kind,
         ));
         assert_program_err(&r, ProgramError::InvalidInstructionData);
      }
   }

   // Combat (MMA / Boxing) rejects scoreline kinds; Boxing rejects Submission in post_event_result.
   for bad_kind in [
      NettingKind::FixedScorelineGrid,
      NettingKind::Dynamic2DStaircase,
      NettingKind::Separate1DStaircases,
   ] {
      let np = netting_pda_for_scope(&mm.program_id, &mma, 0, &market_operator(), &mint_pubkey());
      env.upsert(np, system_owned_empty());
      let r = env.run_ix(create_netting_account_instruction(
         &mm,
         &mma,
         0,
         market_operator(),
         mint_pubkey(),
         bad_kind,
      ));
      assert_program_err(&r, ProgramError::InvalidInstructionData);
   }
   let er_box = event_result_pda(&boxing, &market_operator(), 0);
   env.upsert(er_box, system_owned_empty());
   let (bh, ba) = pack_fight_outcome(FIGHT_WINNER_A, FIGHT_METHOD_SUB, 3, 0);
   let r_box_sub = env.run_ix(post_event_result_instruction(
      admin(),
      &boxing,
      market_operator(),
      0,
      EventResultStatus::Final,
      bh,
      ba,
   ));
   assert_program_err(&r_box_sub, ProgramError::InvalidInstructionData);
}

/// 7. Tennis sets (period 0 -> FixedScorelineGrid) and games (period 30 -> Dynamic2DStaircase).
#[test]
fn tennis_sets_and_games_mode0_netting() {
   let mut env = Env::new();
   let mm = MmKeys::default_mm();
   let eid = EventId { event: 6201, league: 60, sport: TENNIS };

   let m_ml = mkt_for(eid, 0, 0, true);
   let m_set_hcp = mkt_for(eid, 197, 0, true); // -1.5 sets
   let m_set_ou = mkt_for(eid, 1005, 0, true); // O/U 2.5 sets
   let m_set_cs = mkt_for(eid, 10200, 0, true); // 2-0 sets
   let m_games_hcp = mkt_for(eid, 193, 30, true); // -3.5 games
   let m_games_ou = mkt_for(eid, 1045, 30, true); // O/U 22.5 games

   let b1 = oracle_body_n(1, 40_000);
   let b2 = oracle_body_two_outcome(20_000, 20_000);
   env.bootstrap_mm_with_markets(&[
      (m_ml, b2.as_slice()),
      (m_set_hcp, b2.as_slice()),
      (m_set_ou, b2.as_slice()),
      (m_set_cs, b1.as_slice()),
      (m_games_hcp, b2.as_slice()),
      (m_games_ou, b2.as_slice()),
   ]);
   env.approve_netting_operator(market_operator(), true);

   let np_sets = env.create_netting_for_event_kind(&mm, &eid, 0, NettingKind::FixedScorelineGrid);
   assert_netting_pda_initialized(&env, &np_sets, &eid, 0, NettingKind::FixedScorelineGrid);
   let np_games = env.create_netting_for_event_kind(&mm, &eid, 30, NettingKind::Dynamic2DStaircase);
   assert_netting_pda_initialized(&env, &np_games, &eid, 30, NettingKind::Dynamic2DStaircase);

   // Sets grid: Player A ML ($100 @ 2.0), Player B ML ($100 @ 2.0), Player A -1.5 ($50 @ 2.5),
   // Over 2.5 sets ($100 @ 2.0), Correct Score 2-0 ($20 @ 4.0).
   let b1 = fill_netted_rfq_single(&mut env, 6211, m_ml, 0, 100_000_000, 20_000, np_sets);
   let b2_bet = fill_netted_rfq_single(&mut env, 6212, m_ml, 1, 100_000_000, 20_000, np_sets);
   let b3 = fill_netted_rfq_single(&mut env, 6213, m_set_hcp, 0, 50_000_000, 25_000, np_sets);
   let b4 = fill_netted_rfq_single(&mut env, 6214, m_set_ou, 0, 100_000_000, 20_000, np_sets);
   let b5 = fill_netted_rfq_single(&mut env, 6215, m_set_cs, 0, 20_000_000, 40_000, np_sets);
   // Unnetted total payout = 200+200+125+200+80 = 805M; netted peak on Bo5 3-0 = A ML(200) + A -1.5(125) + O2.5(200) = 525M.
   assert_eq!(read_netting_kind_and_peak(&env, &np_sets).1, 525_000_000);

   // Games staircase: Player A -3.5 ($100 @ 2.0), Player B +3.5 ($100 @ 2.0), Over 22.5 ($100 @ 2.0), Under 22.5 ($100 @ 2.0).
   let g1 = fill_netted_rfq_single(&mut env, 6221, m_games_hcp, 0, 100_000_000, 20_000, np_games);
   let g2 = fill_netted_rfq_single(&mut env, 6222, m_games_hcp, 1, 100_000_000, 20_000, np_games);
   let g3 = fill_netted_rfq_single(&mut env, 6223, m_games_ou, 0, 100_000_000, 20_000, np_games);
   let g4 = fill_netted_rfq_single(&mut env, 6224, m_games_ou, 1, 100_000_000, 20_000, np_games);
   // Unnetted = 800M; netted = 400M (1 spread winner + 1 total winner = 400M = cancel refund).
   assert_eq!(read_netting_kind_and_peak(&env, &np_games).1, 400_000_000);

   // Retirement on sets (Cancelled -> all stakes refunded) & Final 15-10 on games!
   let er_sets = event_result_pda(&eid, &market_operator(), 0);
   env.upsert(er_sets, system_owned_empty());
   assert!(env
      .run_ix(post_event_result_instruction(
         admin(),
         &eid,
         market_operator(),
         0,
         EventResultStatus::Cancelled,
         0,
         0,
      ))
      .program_result
      .is_ok());
   let er_games = event_result_pda(&eid, &market_operator(), 30);
   env.upsert(er_games, system_owned_empty());
   assert!(env
      .run_ix(post_event_result_instruction(
         admin(),
         &eid,
         market_operator(),
         30,
         EventResultStatus::Final,
         15,
         10,
      ))
      .program_result
      .is_ok());

   for (bet, id) in [(b1, 6211), (b2_bet, 6212), (b3, 6213), (b4, 6214), (b5, 6215)] {
      assert!(env
         .run_ix(settle_bet_instruction_with_result_and_netting(bet, id, er_sets, np_sets))
         .program_result
         .is_ok());
   }
   for (bet, id) in [(g1, 6221), (g2, 6222), (g3, 6223), (g4, 6224)] {
      assert!(env
         .run_ix(settle_bet_instruction_with_result_and_netting(bet, id, er_games, np_games))
         .program_result
         .is_ok());
   }
   assert_eq!(read_netting_kind_and_peak(&env, &np_sets).1, 0);
   assert_eq!(read_netting_kind_and_peak(&env, &np_games).1, 0);
   assert_eq!(read_encumbrance(&env, &encumbrance_pda()), 0);
}

/// 8. Combat (MMA 95-cell + Boxing 164-cell) Mode 0 `FightGrid` netting, grading, and unwind.
#[test]
fn combat_mma_and_boxing_mode0_fight_grid() {
   let mut env = Env::new();
   let mm = MmKeys::default_mm();
   let mma = EventId { event: 6301, league: 50, sport: MMA };
   let boxing = EventId { event: 6302, league: 51, sport: BOXING };

   let m_mma_ml = mkt_for(mma, 0, 0, true);
   let m_mma_dist = mkt_for(mma, 600, 0, true); // Goes Distance
   let m_mma_meth = mkt_for(mma, 601, 0, true); // Method of Victory
   let m_mma_fm = mkt_for(mma, 602, 0, true); // Fighter + Method
   let m_mma_rnd = mkt_for(mma, 603, 0, true); // Winning Round
   let m_mma_fr = mkt_for(mma, 604, 0, true); // Fighter + Round
   let m_mma_ou = mkt_for(mma, 1003, 0, true); // O/U 1.5 rounds

   let m_box_ml = mkt_for(boxing, 0, 0, true);
   let m_box_rnd = mkt_for(boxing, 603, 0, true);
   let m_box_ou = mkt_for(boxing, 1017, 0, true); // O/U 8.5 rounds

   let b2 = oracle_body_two_outcome(20_000, 20_000);
   let b4 = oracle_body_n(4, 25_000);
   let b9 = oracle_body_n(9, 40_000);
   let b13 = oracle_body_n(13, 50_000);
   let b27 = oracle_body_n(27, 70_000);
   env.bootstrap_mm_with_markets(&[
      (m_mma_ml, b2.as_slice()),
      (m_mma_dist, b2.as_slice()),
      (m_mma_meth, b4.as_slice()),
      (m_mma_fm, b9.as_slice()),
      (m_mma_rnd, b13.as_slice()),
      (m_mma_fr, b27.as_slice()),
      (m_mma_ou, b2.as_slice()),
      (m_box_ml, b2.as_slice()),
      (m_box_rnd, b13.as_slice()),
      (m_box_ou, b2.as_slice()),
   ]);
   env.approve_netting_operator(market_operator(), true);

   let np_mma = env.create_netting_for_event_kind(&mm, &mma, 0, NettingKind::FightGrid);
   assert_netting_pda_initialized(&env, &np_mma, &mma, 0, NettingKind::FightGrid);
   let np_box = env.create_netting_for_event_kind(&mm, &boxing, 0, NettingKind::FightGrid);
   assert_netting_pda_initialized(&env, &np_box, &boxing, 0, NettingKind::FightGrid);

   // MMA bets across Winner, Goes Distance, Method, Fighter+Method, Round, Fighter+Round, Total Rounds, + SGP!
   let m1 = fill_netted_rfq_single(&mut env, 6311, m_mma_ml, 0, 100_000_000, 20_000, np_mma); // A ML: 200M
   let m2 = fill_netted_rfq_single(&mut env, 6312, m_mma_ml, 1, 100_000_000, 20_000, np_mma); // B ML: 200M
   let m3 = fill_netted_rfq_single(&mut env, 6313, m_mma_dist, 0, 100_000_000, 22_000, np_mma); // Goes Distance Yes: 220M
   let m4 = fill_netted_rfq_single(&mut env, 6314, m_mma_meth, 0, 80_000_000, 25_000, np_mma); // KO/TKO: 200M
   let m5 = fill_netted_rfq_single(&mut env, 6315, m_mma_fm, 1, 50_000_000, 40_000, np_mma); // A by Sub: 200M
   let m6 = fill_netted_rfq_single(&mut env, 6316, m_mma_rnd, 1, 40_000_000, 50_000, np_mma); // R2 stoppage: 200M
   let m7 = fill_netted_rfq_single(&mut env, 6317, m_mma_fr, 1, 30_000_000, 70_000, np_mma); // A in R2: 210M
   let m8 = fill_netted_rfq_single(&mut env, 6318, m_mma_ou, 1, 100_000_000, 20_000, np_mma); // Under 1.5: 200M
   // SGP: Fighter A by KO + Over 1.5 ($50 @ 4.0 -> 200M)
   let (m9_sgp, _) = fill_netted_sgp(
      &mut env,
      6319,
      &[(m_mma_fm, 0, 25_000), (m_mma_ou, 0, 16_000)],
      50_000_000,
      40_000,
      np_mma,
      Some("fill_rfq_parlay/fight_grid_mma_sgp_fill"),
   );
   // Unnetted gross payout = 200+200+220+200+200+200+210+200+200 = 1,830M!
   // Peak cell is (A, KO/TKO, R2, half=1): A ML(200) + KO(200) + R2(200) + A R2(210) + SGP(200) = 1,010M (45% netted)!
   assert_eq!(read_netting_kind_and_peak(&env, &np_mma).1, 1_010_000_000);

   // Boxing bets: A ML ($100 @ 2.0), R9 stoppage ($50 @ 8.0 = 400M), Under 8.5 ($100 @ 2.0 = 200M), Decision ($100 @ 2.0 = 200M).
   let x1 = fill_netted_rfq_single(&mut env, 6321, m_box_ml, 0, 100_000_000, 20_000, np_box);
   let x2 = fill_netted_rfq_single(&mut env, 6322, m_box_rnd, 8, 50_000_000, 80_000, np_box); // R9
   let x3 = fill_netted_rfq_single(&mut env, 6323, m_box_ou, 1, 100_000_000, 20_000, np_box); // Under 8.5
   let x4 = fill_netted_rfq_single(&mut env, 6324, m_box_rnd, 12, 100_000_000, 20_000, np_box); // Decision
   // Unnetted = 1,000M; Peak on (A, KO, R9, half=0): A ML(200) + R9(400) + Under 8.5(200) = 800M? No: R9 half=0 IS Under 8.5!
   // Wait: 4*(9-1)+1 = 33 < 34 (2*17) -> R9 first half IS Under 8.5! So R9 half=0 hits A ML(200)+R9(400)+Under8.5(200)=800M!
   assert_eq!(read_netting_kind_and_peak(&env, &np_box).1, 800_000_000);

   // Post MMA result: Fighter A by KO/TKO in Round 2, second half (Over 1.5 wins, Under 1.5 loses, SGP wins!).
   let er_mma = event_result_pda(&mma, &market_operator(), 0);
   env.upsert(er_mma, system_owned_empty());
   let (mh, ma) = pack_fight_outcome(FIGHT_WINNER_A, FIGHT_METHOD_KO_TKO, 2, 1);
   assert!(env
      .run_ix(post_event_result_instruction(
         admin(),
         &mma,
         market_operator(),
         0,
         EventResultStatus::Final,
         mh,
         ma,
      ))
      .program_result
      .is_ok());

   // Post Boxing result: Fighter A by Decision after 12 rounds.
   let er_box = event_result_pda(&boxing, &market_operator(), 0);
   env.upsert(er_box, system_owned_empty());
   let (bh, ba) = pack_fight_outcome(FIGHT_WINNER_A, FIGHT_METHOD_DECISION, 12, 0);
   assert!(env
      .run_ix(post_event_result_instruction(
         admin(),
         &boxing,
         market_operator(),
         0,
         EventResultStatus::Final,
         bh,
         ba,
      ))
      .program_result
      .is_ok());

   for (bet, id) in [
      (m1, 6311),
      (m2, 6312),
      (m3, 6313),
      (m4, 6314),
      (m5, 6315),
      (m6, 6316),
      (m7, 6317),
      (m8, 6318),
   ] {
      assert!(env
         .run_ix(settle_bet_instruction_with_result_and_netting(bet, id, er_mma, np_mma))
         .program_result
         .is_ok());
   }
   assert!(env
      .run_ix(apply_results_to_parlay_instruction(m9_sgp, &[0, 1], &[er_mma, er_mma]))
      .program_result
      .is_ok());
   assert!(env
      .run_ix(settle_parlay_instruction_for(
         &mm,
         m9_sgp,
         6319,
         np_mma,
         solana_sdk_ids::system_program::ID,
         None,
      ))
      .program_result
      .is_ok());
   for (bet, id) in [(x1, 6321), (x2, 6322), (x3, 6323), (x4, 6324)] {
      assert!(env
         .run_ix(settle_bet_instruction_with_result_and_netting(bet, id, er_box, np_box))
         .program_result
         .is_ok());
   }

   assert_eq!(read_netting_kind_and_peak(&env, &np_mma).1, 0);
   assert_eq!(read_netting_kind_and_peak(&env, &np_box).1, 0);
   assert_eq!(read_encumbrance(&env, &encumbrance_pda()), 0);
}

#[test]
fn mode0_quarter_ball_odd_partial_cashout_unwinds_to_zero() {
   let mut env = Env::new();
   let eid = event_id_soccer();
   let m_ou025 = mkt_for(eid, 51, 1, true);
   let b2 = oracle_body_two_outcome(20_000, 20_000);
   env.bootstrap_mm_with_markets(&[(m_ou025, b2.as_slice())]);
   env.approve_netting_operator(market_operator(), true);

   let np = netting_pda_for_scope(&mm_program_id(), &eid, 1, &market_operator(), &mint_pubkey());
   env.upsert(np, system_owned_empty());
   assert!(env
      .run_ix(create_netting_account_instruction(
         &MmKeys::default_mm(),
         &eid,
         1,
         market_operator(),
         mint_pubkey(),
         NettingKind::FixedScorelineGrid,
      ))
      .program_result
      .is_ok());

   let bet_id = 6401u64;
   let (bet, _) = fill_netted_single(&mut env, bet_id, m_ou025, 0, 100_000, np, None);

   // Odd partial cashout (49_999 / 50_001) on a quarter-ball netted single.
   let cashout_id = 9401u64;
   let co = cashout_pda_for(&mm_program_id(), cashout_id);
   env.upsert(co, system_owned_empty());
   let co_data = FillCashoutIxData {
      orig_bet_id: bet_id,
      cashout_id,
      amount: 49_999,
      min_payout: 1,
      event_game_state: EventGameState::zeroed(),
      event_state_sequence: 1,
   };
   let mut co_ix = fill_cashout_instruction(
      &co_data,
      bet,
      co,
      cashout_escrow_placeholder(),
      cashout_escrow_placeholder(),
      &m_ou025,
   );
   co_ix.accounts[crate::common::FILL_CASHOUT_MM_GROUP_OFFSET + 8] = AccountMeta::new(np, false);
   let r = env.run_ix(co_ix);
   assert!(r.program_result.is_ok(), "odd partial cashout {:?}", r);
   assert_eq!(env.get_account(&co).map(|a| a.data.len()).unwrap_or(0), 0);

   let er = event_result_pda(&eid, &market_operator(), 1);
   env.upsert(er, system_owned_empty());
   assert!(env
      .run_ix(post_event_result_instruction(
         admin(),
         &eid,
         market_operator(),
         1,
         EventResultStatus::Final,
         0,
         0,
      ))
      .program_result
      .is_ok());
   assert!(env
      .run_ix(settle_bet_instruction_with_result_and_netting(bet, bet_id, er, np))
      .program_result
      .is_ok());

   assert_eq!(read_netting_kind_and_peak(&env, &np).1, 0);
   assert_eq!(read_encumbrance(&env, &encumbrance_pda()), 0);
   let close_r = env.run_ix(close_netting_account_instruction(
      &MmKeys::default_mm(),
      &eid,
      1,
      market_operator(),
      mint_pubkey(),
   ));
   assert!(close_r.program_result.is_ok(), "close_netting_account {:?}", close_r);
}

#[test]
fn mode0_grid_rejects_negated_parlay() {
   let mut env = Env::new();
   let eid = event_id_soccer();
   let b3 = oracle_body_three_outcome(20_000, 20_000, 20_000);
   let m_1x2 = mkt_for(eid, 1, 1, true);
   let m_ou25 = mkt_for(eid, 1005, 1, true);
   env.bootstrap_mm_with_markets(&[(m_1x2, b3.as_slice()), (m_ou25, b3.as_slice())]);

   let mm = MmKeys::default_mm();
   let np = env.create_netting_for_event_kind(&mm, &eid, 1, NettingKind::FixedScorelineGrid);

   let bet_id = 2099u64;
   let stake = 5_000_000u64;
   let combined_odds = 13_333u32;
   let gs = EventGameState::zeroed();
   let quoted = [
      parlay_leg(m_1x2, 0, 1, gs).with_odds(0),
      parlay_leg(m_ou25, 0, 1, gs).with_odds(0),
   ];
   let table = parlay_legs_rfq(&quoted);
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
      combined_odds,
      RFQ_OFFER_EXPIRY,
      1,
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
      odds_scaled: combined_odds,
      offer_expiry: RFQ_OFFER_EXPIRY,
      maker_salt: 1,
      num_legs: 2,
      legs: Box::new(table),
   };
   let r = env.run_ix(fill_rfq_parlay_instruction_for(&mm, &data, &sig, bet, np));
   assert_spamm_err(&r, SpammError::PortfolioModeMismatch);
}
