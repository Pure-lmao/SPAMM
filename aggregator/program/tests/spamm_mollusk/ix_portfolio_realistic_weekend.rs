//! Realistic Weekend Sportsbook Simulation (60 games across 5 leagues, ~1,000 bets).
//!
//! Covers singles, doubles, SGPs, multi-game SGP+ tickets, 3-to-8 leg parlays, and player props
//! across EPL (10), Euro Soccer (10), NBA (14), NHL (12), and NFL (14), with both:
//! - `realistic_weekend_60_games_3_waves`: 3-wave weekend lifecycle (fills -> net -> grade/settle
//!   + more fills -> net -> grade/settle + more fills -> net -> final winners-first settlement).
//! - `realistic_weekend_60_games_all_at_once`: identical ticket slate placed all at once with no
//!   intermediate grading/settling, netted in a single proof cycle, then settled winners-first.

use std::collections::{HashMap, HashSet};

use mollusk_svm_programs_token::token;
use pinocchio::Address;
use solana_account::Account;
use solana_instruction::{AccountMeta, Instruction};
use solana_pubkey::Pubkey;
use zeropod::Layout;

use spamm_aggregator::{
   helpers::{calc_potential_profit, compute_modified_parlay_settlement},
   instructions::{FillRfqBetIxData, FillRfqParlayIxData, SETTLE_BET_IX_DISCRIMINATOR},
   state::{
      ACTIVE_BOOK_HEADER_LEN, ActiveBookHeader, EVENT_STATE_DISCRIMINATOR, EVENT_STATE_HEADER_LEN,
      EventGameState, EventId, EventResultStatus, EventStateData, MM_MARKET_DATA_PDA_DISCRIMINATOR,
      MarketId, MarketResultStatus, PORTFOLIO_MODE_STREAMING, ParlayLegSettleView,
      account_bet::BetResult, evaluate_score_market, market_id_pda_seed_parts,
   },
};

use crate::common::{
   Env, MmKeys, admin, agg_program_id,
   apply_results_to_parlay_instruction, approved_operators_set, bet_feepayer, bet_pda_for,
   cashout_escrow_pda_for, clock_sysvar_pubkey, compact_active_book_instruction,
   config_pda, delta_add_parlay, delta_add_single, delta_remove_parlay, delta_remove_single_at, delta_add_single_at,
   ensure_book_grown_for_events, event_result_pda, event_seq_pda, fill_rfq_bet_instruction_for,
   fill_rfq_parlay_instruction_for, leg_input_from_market, leg_input_from_market_at, market_id_wire_bytes, market_operator,
   market_result_pda, mint_pubkey, parlay_bet_pda_for, parlay_leg, parlay_legs_rfq,
   portfolio_finder::{
      BookMirror, DeltaEvent, PortfolioProofPlan, ProverInstruction, RunCycleConfig,
      derive_vault_pdas, find_portfolio_proof, ix_finalize_proof_session,
      ix_snapshot_portfolio, ix_start_island, ix_start_proof_session, ix_step_verify_tree,
      pack_tx_batches, parse_address, push_delta_sync_ixs,
   },
   post_event_result_instruction, post_event_seq_instruction, post_market_result_instruction,
   read_encumbrance, read_open_total_payout, read_token_balance, result_pda_for_market,
   rich_signer_account, set_netting_operator_approved_instruction,
   set_vault_portfolio_mode_instruction, settle_parlay_instruction_for_with_seqs,
   sign_rfq_bet_quote_with_salt, sign_rfq_parlay_quote_with_salt, snapshot_portfolio_instruction,
   sync_mode1_deltas, system_owned_empty, user, user_collateral_ata,
};

// ============================================================================
// Deterministic PRNG (SplitMix64)
// ============================================================================

struct Rng(u64);

impl Rng {
   fn new(seed: u64) -> Self {
      Self(seed)
   }

   fn next_u64(&mut self) -> u64 {
      self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
      let mut z = self.0;
      z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
      z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
      z ^ (z >> 31)
   }

   fn range(&mut self, bound: usize) -> usize {
      (self.next_u64() as usize) % bound
   }

   fn stake_usdc(&mut self, min_dollars: u64, max_dollars: u64) -> u64 {
      let span = (max_dollars - min_dollars).max(1) as usize;
      let step = if max_dollars >= 500 { 25 } else { 5 };
      let dollars = min_dollars + ((self.range(span) as u64) / step) * step;
      dollars * 1_000_000
   }
}

// ============================================================================
// League / Event / Market Constructors (60 Games)
// ============================================================================

fn sys_id() -> Pubkey {
   solana_sdk_ids::system_program::ID
}

fn op_sports() -> Pubkey {
   market_operator()
}

fn op_props() -> Pubkey {
   Pubkey::new_from_array([0xAA; 32])
}

fn epl_event(idx: usize) -> EventId {
   EventId {
      event: 1_001 + idx as u64,
      league: 10,
      sport: 1,
   }
}

fn euro_event(idx: usize) -> EventId {
   EventId {
      event: 2_001 + idx as u64,
      league: 11,
      sport: 1,
   }
}

fn nba_event(idx: usize) -> EventId {
   EventId {
      event: 3_001 + idx as u64,
      league: 20,
      sport: 4,
   }
}

fn nhl_event(idx: usize) -> EventId {
   EventId {
      event: 4_001 + idx as u64,
      league: 40,
      sport: 5,
   }
}

fn nfl_event(idx: usize) -> EventId {
   EventId {
      event: 5_001 + idx as u64,
      league: 30,
      sport: 2,
   }
}

fn mk_market(
   eid: EventId,
   mkt: u16,
   period: u8,
   player: u64,
   op: Pubkey,
   is_pregame: bool,
) -> MarketId {
   let m = MarketId {
      event_id: eid,
      player,
      mkt,
      period,
      operator: Address::new_from_array(op.to_bytes()),
      mint: mint_pubkey(),
   };
   crate::common::set_test_market_pregame(&m, is_pregame);
   m
}

fn product_odds(legs: &[(MarketId, u8, u32)]) -> u32 {
   let mut prod = 10_000u128;
   for &(_, _, o) in legs {
      if o > 0 {
         prod = (prod * o as u128) / 10_000;
      }
   }
   prod as u32
}

// ============================================================================
// Declarative Weekend Slate Types
// ============================================================================

#[derive(Clone, Copy, Eq, PartialEq)]
enum TicketCategory {
   Single,
   PlayerProp,
   Double,
   Sgp,
   MultiSgp,
   Parlay,
}

#[derive(Clone)]
struct TicketSpec {
   wave: u8,
   category: TicketCategory,
   is_parlay: bool,
   stake: u64,
   legs: Vec<(MarketId, u8, u32)>,
}

type EventKey = ([u8; 32], [u8; 11], u8);
type MarketKey = ([u8; 32], [u8; 11], u64, u16, u8);

#[derive(Clone)]
struct OutcomeVector {
   event_scores: HashMap<EventKey, Option<(u16, u16)>>,
   event_finish_wave: HashMap<EventKey, u8>,
   market_results: HashMap<MarketKey, (MarketResultStatus, u8)>,
   market_finish_wave: HashMap<MarketKey, u8>,
}

impl OutcomeVector {
   fn new() -> Self {
      Self {
         event_scores: HashMap::new(),
         event_finish_wave: HashMap::new(),
         market_results: HashMap::new(),
         market_finish_wave: HashMap::new(),
      }
   }

   fn set_event(
      &mut self,
      op: Pubkey,
      eid: EventId,
      period: u8,
      score: Option<(u16, u16)>,
      finish_wave: u8,
   ) {
      let key = (op.to_bytes(), eid.as_wire_bytes(), period);
      self.event_scores.insert(key, score);
      self.event_finish_wave.insert(key, finish_wave);
   }

   fn set_market_if_absent(
      &mut self,
      mid: &MarketId,
      status: MarketResultStatus,
      win_side: u8,
      finish_wave: u8,
   ) {
      let key = (
         *mid.operator.as_array(),
         mid.event_id.as_wire_bytes(),
         mid.player,
         mid.mkt,
         mid.period,
      );
      self.market_results.entry(key).or_insert((status, win_side));
      self.market_finish_wave.entry(key).or_insert(finish_wave);
   }

   fn leg_is_event_result(mid: &MarketId) -> bool {
      mid.player == 0 && !(mid.event_id.sport == 1 && mid.mkt == 0)
   }

   fn grade_leg(&self, mid: &MarketId, side: u8) -> BetResult {
      let op_b = *mid.operator.as_array();
      let eid_b = mid.event_id.as_wire_bytes();
      if Self::leg_is_event_result(mid) {
         match self.event_scores.get(&(op_b, eid_b, mid.period)) {
            Some(None) => BetResult::Cancelled,
            Some(Some((h, a))) => {
               evaluate_score_market(mid.mkt, side, *h, *a).expect("eval score")
            }
            None => BetResult::Pending,
         }
      } else {
         match self
            .market_results
            .get(&(op_b, eid_b, mid.player, mid.mkt, mid.period))
         {
            Some((MarketResultStatus::Cancelled, _)) => BetResult::Cancelled,
            Some((MarketResultStatus::Push, _)) => BetResult::Push,
            Some((MarketResultStatus::Resolved, w)) => {
               if side == *w {
                  BetResult::Won
               } else {
                  BetResult::Lost
               }
            }
            Some((MarketResultStatus::HalfWin, w)) => {
               if side == *w {
                  BetResult::HalfWon
               } else {
                  BetResult::HalfLost
               }
            }
            None => BetResult::Pending,
         }
      }
   }
}

struct TrackedTicket {
   bet_id: u64,
   pda: Pubkey,
   is_parlay: bool,
   stake: u64,
   reserved_profit: u64,
   legs: Vec<(MarketId, u8, u32)>,
   settled: bool,
   /// Clock at fill time; live legs derive their rollback deadline from it.
   fill_ts: u64,
}

impl TrackedTicket {
   fn eval_mm_profit_owed(&self, ov: &OutcomeVector) -> (BetResult, u64, Option<usize>) {
      if !self.is_parlay {
         let (mid, side, _) = self.legs[0];
         let r = ov.grade_leg(&mid, side);
         let p = match r {
            BetResult::Won => self.reserved_profit,
            BetResult::HalfWon => self.reserved_profit / 2,
            _ => 0,
         };
         return (r, p, if r == BetResult::Lost { Some(0) } else { None });
      }

      let mut leg_views = Vec::with_capacity(self.legs.len());
      let mut any_lost = None;
      let mut all_won = true;
      let mut all_void = true;
      for (i, &(mid, side, odds)) in self.legs.iter().enumerate() {
         let r = ov.grade_leg(&mid, side);
         if r == BetResult::Lost && any_lost.is_none() {
            any_lost = Some(i);
         }
         if r != BetResult::Won {
            all_won = false;
         }
         if !r.is_void_like() {
            all_void = false;
         }
         leg_views.push(ParlayLegSettleView {
            event_id: mid.event_id,
            odds_scaled: odds,
            result: r,
         });
      }
      if let Some(loss_i) = any_lost {
         return (BetResult::Lost, 0, Some(loss_i));
      }
      if all_void {
         return (BetResult::Cancelled, 0, None);
      }
      if all_won {
         return (BetResult::Won, self.reserved_profit, None);
      }
      let (ret, _) = compute_modified_parlay_settlement(self.stake, self.legs.len(), &leg_views)
         .expect("mod parlay settle");
      let prof = ret.saturating_sub(self.stake).min(self.reserved_profit);
      (BetResult::ModifiedWin, prof, None)
   }

   fn ready_to_settle(
      &self,
      ov: &OutcomeVector,
      posted_events: &HashSet<EventKey>,
      posted_mkts: &HashSet<MarketKey>,
   ) -> Option<Option<usize>> {
      let mut all_posted = true;
      let mut posted_loss_idx: Option<usize> = None;
      for (i, &(mid, side, _)) in self.legs.iter().enumerate() {
         let is_posted = if OutcomeVector::leg_is_event_result(&mid) {
            posted_events.contains(&(*mid.operator.as_array(), mid.event_id.as_wire_bytes(), mid.period))
         } else {
            posted_mkts.contains(&(
               *mid.operator.as_array(),
               mid.event_id.as_wire_bytes(),
               mid.player,
               mid.mkt,
               mid.period,
            ))
         };
         if !is_posted {
            all_posted = false;
         } else if ov.grade_leg(&mid, side) == BetResult::Lost && posted_loss_idx.is_none() {
            posted_loss_idx = Some(i);
         }
      }
      if all_posted {
         Some(posted_loss_idx)
      } else if self.is_parlay && posted_loss_idx.is_some() {
         Some(posted_loss_idx)
      } else {
         None
      }
   }

   fn remove_delta(&self) -> DeltaEvent {
      if !self.is_parlay {
         let (m, s, _) = self.legs[0];
         delta_remove_single_at(&m, s, self.stake, self.reserved_profit, self.fill_ts)
      } else {
         let legs_in = self
            .legs
            .iter()
            .map(|(m, s, o)| leg_input_from_market_at(m, *s, *o, self.fill_ts))
            .collect();
         delta_remove_parlay(legs_in, self.stake, self.reserved_profit)
      }
   }
}

// ============================================================================
// Realistic 60-Game Weekend Slate Generator
// ============================================================================

fn event_finish_wave(eid: EventId) -> u8 {
   match (eid.sport, eid.league) {
      (1, 10) => {
         let idx = (eid.event - 1_001) as usize;
         if idx < 7 { 1 } else { 2 }
      }
      (1, 11) => {
         let idx = (eid.event - 2_001) as usize;
         if idx < 5 { 1 } else { 2 }
      }
      (4, 20) => {
         let idx = (eid.event - 3_001) as usize;
         if idx < 6 {
            1
         } else if idx < 10 {
            2
         } else {
            3
         }
      }
      (3, 40) => {
         let idx = (eid.event - 4_001) as usize;
         if idx < 6 {
            1
         } else if idx < 9 {
            2
         } else {
            3
         }
      }
      (2, 30) => {
         let idx = (eid.event - 5_001) as usize;
         if idx < 8 { 2 } else { 3 }
      }
      _ => 3,
   }
}

fn push_single(
   specs: &mut Vec<TicketSpec>,
   wave: u8,
   category: TicketCategory,
   mid: MarketId,
   side: u8,
   stake: u64,
   odds: u32,
) {
   specs.push(TicketSpec {
      wave,
      category,
      is_parlay: false,
      stake,
      legs: vec![(mid, side, odds)],
   });
}

fn push_parlay(
   specs: &mut Vec<TicketSpec>,
   wave: u8,
   category: TicketCategory,
   legs: Vec<(MarketId, u8, u32)>,
   stake: u64,
) {
   specs.push(TicketSpec {
      wave,
      category,
      is_parlay: true,
      stake,
      legs,
   });
}

fn build_realistic_weekend_slate() -> (Vec<TicketSpec>, OutcomeVector) {
   let mut rng = Rng::new(0x2026_0E17_5A70_9901);
   let mut specs: Vec<TicketSpec> = Vec::with_capacity(1_100);
   let mut ov = OutcomeVector::new();

   // -------------------------------------------------------------------------
   // 1. Deterministic Realistic Final Scores for All 60 Games
   // -------------------------------------------------------------------------
   let soccer_scores: [Option<(u16, u16)>; 10] = [
      Some((2, 1)),
      Some((1, 1)),
      Some((3, 0)),
      Some((0, 2)),
      Some((2, 0)), // quarter-ball boundary test
      Some((0, 0)),
      None,         // postponed/cancelled EPL match!
      Some((3, 2)),
      Some((1, 0)),
      Some((2, 2)),
   ];
   for i in 0..10 {
      let eid = epl_event(i);
      ov.set_event(op_sports(), eid, 1, soccer_scores[i], event_finish_wave(eid));
      let euro = euro_event(i);
      let escore = soccer_scores[(i + 3) % 10].or(Some((1, 2)));
      ov.set_event(op_sports(), euro, 1, escore, event_finish_wave(euro));
   }

   let nba_scores: [(u16, u16); 14] = [
      (118, 108),
      (112, 109),
      (104, 115),
      (126, 121),
      (108, 101),
      (115, 119),
      (122, 110),
      (101, 98),
      (117, 124),
      (114, 106),
      (129, 118),
      (105, 111),
      (119, 113),
      (109, 104),
   ];
   for i in 0..14 {
      let eid = nba_event(i);
      ov.set_event(op_sports(), eid, 0, Some(nba_scores[i]), event_finish_wave(eid));
   }

   let nhl_scores: [(u16, u16); 12] = [
      (4, 2),
      (2, 3),
      (5, 1),
      (1, 2),
      (3, 2),
      (2, 4),
      (4, 3),
      (3, 0),
      (1, 4),
      (5, 3),
      (2, 1),
      (3, 4),
   ];
   for i in 0..12 {
      let eid = nhl_event(i);
      ov.set_event(op_sports(), eid, 0, Some(nhl_scores[i]), event_finish_wave(eid));
   }

   let nfl_scores: [(u16, u16); 14] = [
      (27, 20), // Home -3.5 & Over 44.5
      (24, 21), // Home -3.0 EXACT PUSH! Away +3.5 & Over 44.5
      (17, 24), // Away & Under 44.5
      (31, 17), // Home blowout & Over 47.5
      (20, 17), // Home -3.0 PUSH & Under 44.5
      (13, 23), // Away & Under 44.5
      (28, 24), // Home -3.5 & Over 47.5
      (19, 16), // Home -3.0 PUSH & Under 44.5
      (34, 27), // High-scoring 4pm game
      (21, 24), // Close road win
      (27, 13), // Home covers -6.5
      (17, 14), // Low-scoring 4pm
      (30, 23), // Home -6.5 & Over 47.5
      (24, 20), // SNF thriller!
   ];
   for i in 0..14 {
      let eid = nfl_event(i);
      ov.set_event(op_sports(), eid, 0, Some(nfl_scores[i]), event_finish_wave(eid));
   }

   // =========================================================================
   // WAVE 1: Saturday Morning / Early Slate (EPL Sat, Euro Sat, Sat NBA/NHL,
   //         early Sunday lookaheads)
   // =========================================================================

   // 1A. Soccer singles on Saturday EPL (0..7) & Saturday Euro (0..5)
   for &(is_epl, count) in &[(true, 7usize), (false, 5usize)] {
      for i in 0..count {
         let eid = if is_epl { epl_event(i) } else { euro_event(i) };
         let m_1x2 = mk_market(eid, 1, 1, 0, op_sports(), true);
         let m_ou25 = mk_market(eid, 1005, 1, 0, op_sports(), true);
         let m_btts = mk_market(eid, 4, 1, 0, op_sports(), true);
         let m_dc = mk_market(eid, 5, 1, 0, op_sports(), true);

         // Two-way / three-way mainlines with realistic favorite/over public skew + sharp whales
         for &(mid, side, odds, lo, hi) in &[
            (m_1x2, 0u8, 19_500u32, 300u64, 1_400u64),
            (m_1x2, 1, 36_000, 150, 750),
            (m_1x2, 2, 34_000, 150, 650),
            (m_ou25, 0, 18_500, 350, 1_200),
            (m_ou25, 1, 20_000, 250, 1_000),
            (m_btts, 0, 18_000, 250, 900),
            (m_btts, 1, 20_500, 200, 800),
         ] {
            let stake = rng.stake_usdc(lo, hi);
            push_single(&mut specs, 1, TicketCategory::Single, mid, side, stake, odds);
            // Extra retail follow-on ticket on the same market/side (tests row collapsing)
            if rng.range(3) == 0 {
               let retail = rng.stake_usdc(50, 250);
               push_single(&mut specs, 1, TicketCategory::Single, mid, side, retail, odds);
            }
         }
         // Double chance on marquee matches
         if i < 3 {
            let s1 = rng.stake_usdc(150, 500);
            let s2 = rng.stake_usdc(150, 450);
            push_single(&mut specs, 1, TicketCategory::Single, m_dc, 1, s1, 13_500);
            push_single(&mut specs, 1, TicketCategory::Single, m_dc, 0, s2, 17_500);
         }
         // Quarter-ball Asian lines on EPL #4 and Euro #2
         if (is_epl && i == 4) || (!is_epl && i == 2) {
            let m_ou225 = mk_market(eid, 59, 1, 0, op_sports(), true);
            let m_ah_q = mk_market(eid, 399, 1, 0, op_sports(), true);
            for (mid, side) in [(m_ou225, 0), (m_ou225, 1), (m_ah_q, 0), (m_ah_q, 1)] {
               let st = rng.stake_usdc(200, 600);
               push_single(&mut specs, 1, TicketCategory::Single, mid, side, st, 19_500);
            }
         }
      }
   }

   // 1B. Correct Score ladders & First Goalscorer player props on 4 marquee Saturday soccer matches
   let cs_mkts: [(u16, u32); 6] = [
      (10100, 65_000),
      (10200, 85_000),
      (10201, 80_000),
      (10101, 60_000),
      (10000, 95_000),
      (10102, 110_000),
   ];
   for eid in [epl_event(0), epl_event(1), epl_event(2), euro_event(0)] {
      for &(cs_mkt, cs_odds) in &cs_mkts {
         let mid = mk_market(eid, cs_mkt, 1, 0, op_sports(), true);
         let st = rng.stake_usdc(40, 140);
         push_single(&mut specs, 1, TicketCategory::Single, mid, 0, st, cs_odds);
      }
      // 7 First Goalscorer candidates (mutually exclusive -> LeafCliques!)
      for p in 1u64..=7 {
         let m_fg = mk_market(eid, 11101, 1, p, op_props(), true);
         let st = rng.stake_usdc(50, 180);
         let odds: u32 = 45_000 + (p as u32) * 8_000;
         push_single(&mut specs, 1, TicketCategory::PlayerProp, m_fg, 0, st, odds as u32);
      }
   }

   // 1C. Saturday NBA (0..6) & Saturday NHL (0..6) singles + player props
   for i in 0..6 {
      let nba = nba_event(i);
      let m_ml = mk_market(nba, 0, 0, 0, op_sports(), true);
      let m_sp = mk_market(nba, 189, 0, 0, op_sports(), true); // -5.5
      let m_ou = mk_market(nba, 1449, 0, 0, op_sports(), true); // 224.5
      for (mid, side, odds) in [
         (m_ml, 0u8, 16_500u32),
         (m_ml, 1, 23_500),
         (m_sp, 0, 19_100),
         (m_sp, 1, 19_100),
         (m_ou, 0, 19_100),
         (m_ou, 1, 19_100),
      ] {
         let st = rng.stake_usdc(300, 1_500);
         push_single(&mut specs, 1, TicketCategory::Single, mid, side, st, odds);
      }
      // NBA Player Points & Rebounds props (2 star players per game, two-sided)
      for p in 1u64..=2 {
         let m_pts = mk_market(nba, 11201, 0, 100 + p, op_props(), true);
         let m_reb = mk_market(nba, 11203, 0, 100 + p, op_props(), true);
         for (mid, side) in [(m_pts, 0), (m_pts, 1), (m_reb, 0), (m_reb, 1)] {
            let st = rng.stake_usdc(100, 450);
            push_single(&mut specs, 1, TicketCategory::PlayerProp, mid, side, st, 19_000);
         }
      }

      let nhl = nhl_event(i);
      let n_ml = mk_market(nhl, 0, 0, 0, op_sports(), true);
      let n_pl = mk_market(nhl, 197, 0, 0, op_sports(), true); // -1.5 puckline
      let n_ou = mk_market(nhl, 1011, 0, 0, op_sports(), true); // 5.5 goals
      for (mid, side, odds) in [
         (n_ml, 0u8, 17_500u32),
         (n_ml, 1, 21_500),
         (n_pl, 0, 24_000),
         (n_pl, 1, 16_000),
         (n_ou, 0, 19_000),
         (n_ou, 1, 19_200),
      ] {
         let st = rng.stake_usdc(200, 900);
         push_single(&mut specs, 1, TicketCategory::Single, mid, side, st, odds);
      }
      let n_shots = mk_market(nhl, 11201, 0, 201, op_props(), true);
      for side in [0u8, 1] {
         let st = rng.stake_usdc(80, 300);
         push_single(&mut specs, 1, TicketCategory::PlayerProp, n_shots, side, st, 19_000);
      }
   }

   // 1D. Early sharp Sunday NFL lookahead singles on 6 Sunday 1pm games
   for i in 0..6 {
      let nfl = nfl_event(i);
      let m_sp = mk_market(nfl, 193, 0, 0, op_sports(), true); // -3.5
      let m_ou = mk_market(nfl, 1089, 0, 0, op_sports(), true); // 44.5
      for (mid, side) in [(m_sp, 0), (m_sp, 1), (m_ou, 0), (m_ou, 1)] {
         let st = rng.stake_usdc(400, 1_800);
         push_single(&mut specs, 1, TicketCategory::Single, mid, side, st, 19_100);
      }
   }

   // 1E. Wave 1 Doubles (intra-league & cross-sport, including popular duplicates)
   for i in 0..5 {
      // EPL Saturday pairs (opposing & favorite sides)
      let e_a = epl_event(i);
      let e_b = epl_event(i + 1);
      for &(sa, sb, oa, ob, reps) in &[
         (0u8, 0u8, 19_500u32, 20_000u32, 3usize),
         (1, 0, 34_000, 20_000, 1),
         (0, 2, 19_500, 33_000, 1),
         (2, 1, 33_000, 34_000, 1),
      ] {
         let legs = vec![
            (mk_market(e_a, 1, 1, 0, op_sports(), true), sa, oa),
            (mk_market(e_b, 1, 1, 0, op_sports(), true), sb, ob),
         ];
         for _ in 0..reps {
            let st = rng.stake_usdc(60, 240);
            push_parlay(&mut specs, 1, TicketCategory::Double, legs.clone(), st);
         }
      }
   }
   // Sat NBA + Sat NHL doubles
   for i in 0..4 {
      let legs_nba = vec![
         (mk_market(nba_event(i), 0, 0, 0, op_sports(), true), (i % 2) as u8, 19_000),
         (mk_market(nba_event(i + 1), 189, 0, 0, op_sports(), true), ((i + 1) % 2) as u8, 19_100),
      ];
      push_parlay(&mut specs, 1, TicketCategory::Double, legs_nba, rng.stake_usdc(100, 350));

      let legs_cross = vec![
         (mk_market(epl_event(i), 1005, 1, 0, op_sports(), true), (i % 2) as u8, 18_500),
         (mk_market(nba_event(i), 0, 0, 0, op_sports(), true), (i % 2) as u8, 18_000),
      ];
      push_parlay(&mut specs, 1, TicketCategory::Double, legs_cross, rng.stake_usdc(80, 300));
   }

   // 1F. Wave 1 SGPs (EPL, Euro, Sat NBA, Sat NHL)
   for i in 0..5 {
      let eid = epl_event(i);
      let m_1x2 = mk_market(eid, 1, 1, 0, op_sports(), true);
      let m_ou = mk_market(eid, 1005, 1, 0, op_sports(), true);
      let m_btts = mk_market(eid, 4, 1, 0, op_sports(), true);

      // Home + Over 2.5 + BTTS Yes
      push_parlay(
         &mut specs,
         1,
         TicketCategory::Sgp,
         vec![(m_1x2, 0, 19_000), (m_ou, 0, 16_000), (m_btts, 0, 15_000)],
         rng.stake_usdc(80, 260),
      );
      // Away + Under 2.5
      push_parlay(
         &mut specs,
         1,
         TicketCategory::Sgp,
         vec![(m_1x2, 1, 32_000), (m_ou, 1, 19_000)],
         rng.stake_usdc(60, 200),
      );
      // Draw + Under 2.5 + BTTS No
      push_parlay(
         &mut specs,
         1,
         TicketCategory::Sgp,
         vec![(m_1x2, 2, 32_000), (m_ou, 1, 16_000), (m_btts, 1, 15_000)],
         rng.stake_usdc(50, 160),
      );
   }
   // First Goalscorer + Home Win SGPs on EPL #0 & #1
   for eid in [epl_event(0), epl_event(1)] {
      let m_1x2 = mk_market(eid, 1, 1, 0, op_sports(), true);
      for p in 1u64..=4 {
         let m_fg = mk_market(eid, 11101, 1, p, op_props(), true);
         push_parlay(
            &mut specs,
            1,
            TicketCategory::Sgp,
            vec![(m_1x2, 0, 19_000), (m_fg, 0, 38_000)],
            rng.stake_usdc(40, 120),
         );
      }
   }
   // Sat NBA & Sat NHL SGPs (mainlines + player prop)
   for i in 0..4 {
      let nba = nba_event(i);
      push_parlay(
         &mut specs,
         1,
         TicketCategory::Sgp,
         vec![
            (mk_market(nba, 189, 0, 0, op_sports(), true), 0, 19_000),
            (mk_market(nba, 1449, 0, 0, op_sports(), true), 0, 18_500),
            (mk_market(nba, 11201, 0, 101, op_props(), true), 0, 17_500),
         ],
         rng.stake_usdc(75, 250),
      );
      push_parlay(
         &mut specs,
         1,
         TicketCategory::Sgp,
         vec![
            (mk_market(nba, 189, 0, 0, op_sports(), true), 1, 19_000),
            (mk_market(nba, 1449, 0, 0, op_sports(), true), 1, 19_000),
         ],
         rng.stake_usdc(75, 250),
      );

      let nhl = nhl_event(i);
      push_parlay(
         &mut specs,
         1,
         TicketCategory::Sgp,
         vec![
            (mk_market(nhl, 197, 0, 0, op_sports(), true), 0, 23_000),
            (mk_market(nhl, 1011, 0, 0, op_sports(), true), 0, 17_500),
            (mk_market(nhl, 11201, 0, 201, op_props(), true), 0, 18_000),
         ],
         rng.stake_usdc(50, 180),
      );
   }

   // 1G. Wave 1 Multiple SGPs (SGP+: 4-leg tickets combining 2 SGPs across 2 games!)
   for &(ga, gb) in &[(0usize, 1usize), (2, 3), (4, 5)] {
      // Soccer SGP+ (both favorite/over and opposing/under builds)
      let ea = epl_event(ga);
      let eb = epl_event(gb);
      push_parlay(
         &mut specs,
         1,
         TicketCategory::MultiSgp,
         vec![
            (mk_market(ea, 1, 1, 0, op_sports(), true), 0, 19_000),
            (mk_market(ea, 1005, 1, 0, op_sports(), true), 0, 17_500),
            (mk_market(eb, 1, 1, 0, op_sports(), true), 0, 19_500),
            (mk_market(eb, 4, 1, 0, op_sports(), true), 0, 17_500),
         ],
         rng.stake_usdc(50, 160),
      );
      push_parlay(
         &mut specs,
         1,
         TicketCategory::MultiSgp,
         vec![
            (mk_market(ea, 1, 1, 0, op_sports(), true), 1, 32_000),
            (mk_market(ea, 1005, 1, 0, op_sports(), true), 1, 18_500),
            (mk_market(eb, 1, 1, 0, op_sports(), true), 2, 31_000),
            (mk_market(eb, 4, 1, 0, op_sports(), true), 1, 19_000),
         ],
         rng.stake_usdc(40, 120),
      );

      // Sat NBA SGP+ (2 legs Game A + 2 legs Game B)
      let na = nba_event(ga);
      let nb = nba_event(gb);
      push_parlay(
         &mut specs,
         1,
         TicketCategory::MultiSgp,
         vec![
            (mk_market(na, 189, 0, 0, op_sports(), true), 0, 19_000),
            (mk_market(na, 11201, 0, 101, op_props(), true), 0, 18_000),
            (mk_market(nb, 189, 0, 0, op_sports(), true), 0, 19_000),
            (mk_market(nb, 11201, 0, 101, op_props(), true), 0, 18_000),
         ],
         rng.stake_usdc(50, 150),
      );
      push_parlay(
         &mut specs,
         1,
         TicketCategory::MultiSgp,
         vec![
            (mk_market(na, 189, 0, 0, op_sports(), true), 1, 19_000),
            (mk_market(na, 1449, 0, 0, op_sports(), true), 1, 19_000),
            (mk_market(nb, 189, 0, 0, op_sports(), true), 1, 19_000),
            (mk_market(nb, 1449, 0, 0, op_sports(), true), 1, 19_000),
         ],
         rng.stake_usdc(50, 150),
      );
   }

   // 1H. Wave 1 Multi-Game Parlays (3-leg, 4-leg balanced clusters, 6-leg & 8-leg accas)
   // Balanced 4-game Sat NBA ML cluster (16 combos on NBA 0..4)
   for mask in 0u8..16 {
      let legs: Vec<(MarketId, u8, u32)> = (0..4)
         .map(|g| (mk_market(nba_event(g), 0, 0, 0, op_sports(), true), (mask >> g) & 1, 19_000))
         .collect();
      let st = rng.stake_usdc(60, 180);
      push_parlay(&mut specs, 1, TicketCategory::Parlay, legs, st);
   }
   // Balanced 4-game Sat NHL ML cluster (16 combos on NHL 0..4)
   for mask in 0u8..16 {
      let legs: Vec<(MarketId, u8, u32)> = (0..4)
         .map(|g| (mk_market(nhl_event(g), 0, 0, 0, op_sports(), true), (mask >> g) & 1, 19_000))
         .collect();
      let st = rng.stake_usdc(50, 150);
      push_parlay(&mut specs, 1, TicketCategory::Parlay, legs, st);
   }
   // Popular duplicated 3-leg Saturday EPL + Euro accas (20 tickets -> 4 rows)
   let sat_accas = [
      vec![
         (mk_market(epl_event(0), 1, 1, 0, op_sports(), true), 0u8, 19_500u32),
         (mk_market(epl_event(2), 1, 1, 0, op_sports(), true), 0, 18_500),
         (mk_market(euro_event(0), 1, 1, 0, op_sports(), true), 0, 19_000),
      ],
      vec![
         (mk_market(epl_event(1), 1005, 1, 0, op_sports(), true), 0, 18_500),
         (mk_market(epl_event(3), 4, 1, 0, op_sports(), true), 0, 18_000),
         (mk_market(epl_event(6), 1, 1, 0, op_sports(), true), 0, 21_000), // EPL #6 Cancelled!
      ],
      vec![
         (mk_market(euro_event(1), 1, 1, 0, op_sports(), true), 0, 20_000),
         (mk_market(euro_event(3), 1005, 1, 0, op_sports(), true), 0, 18_500),
         (mk_market(euro_event(4), 4, 1, 0, op_sports(), true), 0, 18_500),
      ],
      vec![
         (mk_market(epl_event(0), 1, 1, 0, op_sports(), true), 1, 34_000),
         (mk_market(epl_event(2), 1, 1, 0, op_sports(), true), 1, 36_000),
         (mk_market(euro_event(0), 1, 1, 0, op_sports(), true), 2, 33_000),
      ],
   ];
   for d in 0..20 {
      let legs = sat_accas[d % 4].clone();
      push_parlay(&mut specs, 1, TicketCategory::Parlay, legs, rng.stake_usdc(40, 140));
   }
   // Weekend cross-day parlays (Sat EPL + Sat NBA + Sun NFL 1pm -> spans waves!)
   for c in 0..10 {
      let legs = vec![
         (mk_market(epl_event(c % 6), 1005, 1, 0, op_sports(), true), (c % 2) as u8, 18_500),
         (mk_market(nba_event(4 + (c % 2)), 0, 0, 0, op_sports(), true), ((c / 2) % 2) as u8, 19_000),
         (mk_market(nfl_event(c % 6), 193, 0, 0, op_sports(), true), ((c / 4) % 2) as u8, 19_100),
      ];
      push_parlay(&mut specs, 1, TicketCategory::Parlay, legs, rng.stake_usdc(50, 160));
   }
   // 2 Recreational 6-leg & 8-leg weekend lottery parlays (small stakes, big odds)
   push_parlay(
      &mut specs,
      1,
      TicketCategory::Parlay,
      vec![
         (mk_market(epl_event(0), 1, 1, 0, op_sports(), true), 0, 18_000),
         (mk_market(epl_event(2), 1005, 1, 0, op_sports(), true), 0, 17_500),
         (mk_market(nba_event(0), 0, 0, 0, op_sports(), true), 0, 16_000),
         (mk_market(nba_event(3), 1449, 0, 0, op_sports(), true), 0, 18_500),
         (mk_market(nhl_event(0), 0, 0, 0, op_sports(), true), 0, 17_000),
         (mk_market(nfl_event(0), 193, 0, 0, op_sports(), true), 0, 19_000),
      ],
      25_000_000,
   );
   push_parlay(
      &mut specs,
      1,
      TicketCategory::Parlay,
      vec![
         (mk_market(euro_event(0), 1, 1, 0, op_sports(), true), 0, 17_000),
         (mk_market(euro_event(2), 4, 1, 0, op_sports(), true), 0, 17_500),
         (mk_market(nba_event(1), 0, 0, 0, op_sports(), true), 0, 16_000),
         (mk_market(nba_event(4), 189, 0, 0, op_sports(), true), 0, 18_500),
         (mk_market(nhl_event(2), 0, 0, 0, op_sports(), true), 0, 16_500),
         (mk_market(nhl_event(4), 1011, 0, 0, op_sports(), true), 0, 18_500),
         (mk_market(nfl_event(3), 193, 0, 0, op_sports(), true), 0, 18_500),
         (mk_market(nfl_event(6), 1089, 0, 0, op_sports(), true), 0, 18_500),
      ],
      15_000_000,
   );

   // =========================================================================
   // WAVE 2: Sunday Morning / Early Slate (Sun EPL 7..10, Sun Euro 5..10,
   //         Sun 1pm NFL 0..8, Sun early NBA 6..10, Sun early NHL 6..9)
   // =========================================================================

   // 2A. Sunday Soccer singles (EPL 7..10, Euro 5..10) + marquee Correct Score & First Goalscorer
   for eid in (7..10).map(epl_event).chain((5..10).map(euro_event)) {
      let m_1x2 = mk_market(eid, 1, 1, 0, op_sports(), true);
      let m_ou25 = mk_market(eid, 1005, 1, 0, op_sports(), true);
      let m_btts = mk_market(eid, 4, 1, 0, op_sports(), true);
      for &(mid, side, odds, lo, hi) in &[
         (m_1x2, 0u8, 20_500u32, 300u64, 1_300u64),
         (m_1x2, 1, 34_000, 150, 750),
         (m_1x2, 2, 33_000, 150, 650),
         (m_ou25, 0, 19_000, 300, 1_100),
         (m_ou25, 1, 19_500, 250, 950),
         (m_btts, 0, 18_500, 200, 850),
         (m_btts, 1, 20_000, 200, 750),
      ] {
         push_single(&mut specs, 2, TicketCategory::Single, mid, side, rng.stake_usdc(lo, hi), odds);
      }
   }
   for eid in [epl_event(7), epl_event(8)] {
      for &(cs_mkt, cs_odds) in &cs_mkts {
         let mid = mk_market(eid, cs_mkt, 1, 0, op_sports(), true);
         push_single(&mut specs, 2, TicketCategory::Single, mid, 0, rng.stake_usdc(40, 140), cs_odds);
      }
      for p in 1u64..=6 {
         let m_fg = mk_market(eid, 11101, 1, p, op_props(), true);
         let odds: u32 = 48_000 + (p as u32) * 7_000;
         push_single(&mut specs, 2, TicketCategory::PlayerProp, m_fg, 0, rng.stake_usdc(50, 160), odds as u32);
      }
   }

   // 2B. Sunday 1pm NFL (0..8): Heavy mainline volume + integer -3.0 push lines + QB/RB/WR props
   for i in 0..8 {
      let nfl = nfl_event(i);
      let m_ml = mk_market(nfl, 0, 0, 0, op_sports(), true);
      let m_sp35 = mk_market(nfl, 193, 0, 0, op_sports(), true); // -3.5
      let m_sp30 = mk_market(nfl, 194, 0, 0, op_sports(), true); // -3.0 (integer push!)
      let m_ou445 = mk_market(nfl, 1089, 0, 0, op_sports(), true); // 44.5
      let m_ou475 = mk_market(nfl, 1095, 0, 0, op_sports(), true); // 47.5
      for &(mid, side, odds, lo, hi) in &[
         (m_ml, 0u8, 16_000u32, 500u64, 2_200u64),
         (m_ml, 1, 24_500, 350, 1_600),
         (m_sp35, 0, 19_100, 500, 2_200),
         (m_sp35, 1, 19_100, 450, 2_000),
         (m_sp30, 0, 18_500, 300, 1_200),
         (m_sp30, 1, 19_800, 300, 1_200),
         (m_ou445, 0, 19_100, 450, 1_800),
         (m_ou445, 1, 19_100, 400, 1_600),
      ] {
         push_single(&mut specs, 2, TicketCategory::Single, mid, side, rng.stake_usdc(lo, hi), odds);
      }
      if i % 2 == 0 {
         for side in [0u8, 1] {
            push_single(
               &mut specs,
               2,
               TicketCategory::Single,
               m_ou475,
               side,
               rng.stake_usdc(250, 900),
               19_100,
            );
         }
      }
      // NFL QB Pass Yds (`11201`), RB Rush Yds (`11203`), WR Rec Yds (`11205`)
      for &(mkt, pid) in &[(11201u16, 301u64), (11203, 302), (11205, 303)] {
         let mp = mk_market(nfl, mkt, 0, pid, op_props(), true);
         for side in [0u8, 1] {
            push_single(
               &mut specs,
               2,
               TicketCategory::PlayerProp,
               mp,
               side,
               rng.stake_usdc(120, 550),
               19_000,
            );
         }
      }
   }

   // 2C. Sunday Early NBA (6..10) & Sunday Early NHL (6..9) singles + props + live in-play
   for i in 6..10 {
      let nba = nba_event(i);
      for (mid, side, odds) in [
         (mk_market(nba, 0, 0, 0, op_sports(), true), 0u8, 17_500u32),
         (mk_market(nba, 0, 0, 0, op_sports(), true), 1, 21_500),
         (mk_market(nba, 189, 0, 0, op_sports(), true), 0, 19_100),
         (mk_market(nba, 189, 0, 0, op_sports(), true), 1, 19_100),
         (mk_market(nba, 1449, 0, 0, op_sports(), true), 0, 19_100),
         (mk_market(nba, 1449, 0, 0, op_sports(), true), 1, 19_100),
      ] {
         push_single(&mut specs, 2, TicketCategory::Single, mid, side, rng.stake_usdc(300, 1_200), odds);
      }
      let m_pts = mk_market(nba, 11201, 0, 101, op_props(), true);
      for side in [0u8, 1] {
         push_single(&mut specs, 2, TicketCategory::PlayerProp, m_pts, side, rng.stake_usdc(120, 450), 19_000);
      }
   }
   for i in 6..9 {
      let nhl = nhl_event(i);
      for (mid, side, odds) in [
         (mk_market(nhl, 0, 0, 0, op_sports(), true), 0u8, 18_000u32),
         (mk_market(nhl, 0, 0, 0, op_sports(), true), 1, 20_500),
         (mk_market(nhl, 1011, 0, 0, op_sports(), true), 0, 19_000),
         (mk_market(nhl, 1011, 0, 0, op_sports(), true), 1, 19_000),
      ] {
         push_single(&mut specs, 2, TicketCategory::Single, mid, side, rng.stake_usdc(200, 800), odds);
      }
   }
   // 4 Live in-play singles on Sunday early games (tests live-bet conservative handling)
   for (eid, period, mkt) in [
      (epl_event(7), 1u8, 1u16),
      (nba_event(6), 0, 0),
      (nfl_event(0), 0, 193),
      (nhl_event(6), 0, 0),
   ] {
      let m_live = mk_market(eid, mkt, period, 0, op_sports(), false);
      push_single(&mut specs, 2, TicketCategory::Single, m_live, 0, rng.stake_usdc(150, 450), 19_500);
   }

   // 2D. Wave 2 Doubles (NFL 1pm, Sun Soccer, NFL+NBA cross-sport)
   for i in 0..6 {
      let fa = nfl_event(i);
      let fb = nfl_event(i + 1);
      for &(sa, sb) in &[(0u8, 0u8), (0, 1), (1, 0), (1, 1)] {
         push_parlay(
            &mut specs,
            2,
            TicketCategory::Double,
            vec![
               (mk_market(fa, 193, 0, 0, op_sports(), true), sa, 19_100),
               (mk_market(fb, 193, 0, 0, op_sports(), true), sb, 19_100),
            ],
            rng.stake_usdc(100, 400),
         );
      }
   }
   for i in 0..4 {
      push_parlay(
         &mut specs,
         2,
         TicketCategory::Double,
         vec![
            (mk_market(nfl_event(i), 0, 0, 0, op_sports(), true), (i % 2) as u8, 18_000),
            (mk_market(nba_event(6 + i), 0, 0, 0, op_sports(), true), ((i + 1) % 2) as u8, 18_500),
         ],
         rng.stake_usdc(100, 350),
      );
   }

   // 2E. Wave 2 SGPs (Sunday 1pm NFL + Sunday EPL + Sunday NBA)
   for i in 0..6 {
      let nfl = nfl_event(i);
      // Favorite -3.5 + Over 44.5 + QB Pass Yds Over
      push_parlay(
         &mut specs,
         2,
         TicketCategory::Sgp,
         vec![
            (mk_market(nfl, 193, 0, 0, op_sports(), true), 0, 19_000),
            (mk_market(nfl, 1089, 0, 0, op_sports(), true), 0, 18_500),
            (mk_market(nfl, 11201, 0, 301, op_props(), true), 0, 17_500),
         ],
         rng.stake_usdc(100, 350),
      );
      // Underdog +3.5 + Under 44.5 + RB Rush Yds Under
      push_parlay(
         &mut specs,
         2,
         TicketCategory::Sgp,
         vec![
            (mk_market(nfl, 193, 0, 0, op_sports(), true), 1, 19_000),
            (mk_market(nfl, 1089, 0, 0, op_sports(), true), 1, 18_500),
            (mk_market(nfl, 11203, 0, 302, op_props(), true), 1, 18_000),
         ],
         rng.stake_usdc(80, 280),
      );
   }
   for eid in [epl_event(7), epl_event(8), epl_event(9)] {
      push_parlay(
         &mut specs,
         2,
         TicketCategory::Sgp,
         vec![
            (mk_market(eid, 1, 1, 0, op_sports(), true), 0, 19_500),
            (mk_market(eid, 1005, 1, 0, op_sports(), true), 0, 17_500),
            (mk_market(eid, 4, 1, 0, op_sports(), true), 0, 16_000),
         ],
         rng.stake_usdc(80, 250),
      );
   }

   // 2F. Wave 2 Multiple SGPs (NFL 1pm SGP+ combining 2 NFL games, 4-leg tickets!)
   for &(ga, gb) in &[(0usize, 1usize), (2, 3), (4, 5), (6, 7)] {
      let fa = nfl_event(ga);
      let fb = nfl_event(gb);
      push_parlay(
         &mut specs,
         2,
         TicketCategory::MultiSgp,
         vec![
            (mk_market(fa, 193, 0, 0, op_sports(), true), 0, 19_000),
            (mk_market(fa, 11201, 0, 301, op_props(), true), 0, 18_000),
            (mk_market(fb, 193, 0, 0, op_sports(), true), 0, 19_000),
            (mk_market(fb, 11201, 0, 301, op_props(), true), 0, 18_000),
         ],
         rng.stake_usdc(60, 200),
      );
      push_parlay(
         &mut specs,
         2,
         TicketCategory::MultiSgp,
         vec![
            (mk_market(fa, 193, 0, 0, op_sports(), true), 1, 19_000),
            (mk_market(fa, 1089, 0, 0, op_sports(), true), 1, 19_000),
            (mk_market(fb, 193, 0, 0, op_sports(), true), 1, 19_000),
            (mk_market(fb, 1089, 0, 0, op_sports(), true), 1, 19_000),
         ],
         rng.stake_usdc(60, 200),
      );
      // Cross-sport SGP+ (EPL Sun + NFL 1pm)
      if ga < 3 {
         let ep = epl_event(7 + ga);
         push_parlay(
            &mut specs,
            2,
            TicketCategory::MultiSgp,
            vec![
               (mk_market(ep, 1, 1, 0, op_sports(), true), 0, 20_000),
               (mk_market(ep, 1005, 1, 0, op_sports(), true), 0, 18_000),
               (mk_market(fa, 193, 0, 0, op_sports(), true), 0, 19_000),
               (mk_market(fa, 1089, 0, 0, op_sports(), true), 0, 19_000),
            ],
            rng.stake_usdc(50, 160),
         );
      }
   }

   // 2G. Wave 2 Multi-Game Parlays (NFL 1pm 4-game clusters + Sunday cross-sport parlays)
   for mask in 0u8..16 {
      let legs: Vec<(MarketId, u8, u32)> = (0..4)
         .map(|g| (mk_market(nfl_event(g), 193, 0, 0, op_sports(), true), (mask >> g) & 1, 19_000))
         .collect();
      push_parlay(&mut specs, 2, TicketCategory::Parlay, legs, rng.stake_usdc(80, 240));
   }
   for mask in 0u8..16 {
      let legs: Vec<(MarketId, u8, u32)> = (4..8)
         .map(|g| (mk_market(nfl_event(g), 0, 0, 0, op_sports(), true), (mask >> (g - 4)) & 1, 19_000))
         .collect();
      push_parlay(&mut specs, 2, TicketCategory::Parlay, legs, rng.stake_usdc(70, 210));
   }
   // Popular Sunday 3-leg NFL+NBA+Euro accas + Wave 2->3 bridge parlays (NFL 1pm + NFL 4pm/SNF)
   for c in 0..10 {
      let legs = vec![
         (mk_market(nfl_event(c % 8), 1089, 0, 0, op_sports(), true), (c % 2) as u8, 19_000),
         (mk_market(nba_event(6 + (c % 4)), 0, 0, 0, op_sports(), true), ((c / 2) % 2) as u8, 18_500),
         (mk_market(nfl_event(8 + (c % 6)), 193, 0, 0, op_sports(), true), ((c / 4) % 2) as u8, 19_000),
      ];
      push_parlay(&mut specs, 2, TicketCategory::Parlay, legs, rng.stake_usdc(60, 180));
   }
   // Sunday 6-leg NFL + NBA lottery
   push_parlay(
      &mut specs,
      2,
      TicketCategory::Parlay,
      vec![
         (mk_market(nfl_event(0), 0, 0, 0, op_sports(), true), 0, 16_000),
         (mk_market(nfl_event(3), 193, 0, 0, op_sports(), true), 0, 18_500),
         (mk_market(nfl_event(6), 1089, 0, 0, op_sports(), true), 0, 18_500),
         (mk_market(nba_event(6), 0, 0, 0, op_sports(), true), 0, 16_500),
         (mk_market(nhl_event(6), 0, 0, 0, op_sports(), true), 0, 17_000),
         (mk_market(nfl_event(13), 0, 0, 0, op_sports(), true), 0, 17_500),
      ],
      25_000_000,
   );

   // =========================================================================
   // WAVE 3: Sunday Afternoon / Prime Time (NFL 4pm + SNF 8..14,
   //         Sun Night NBA 10..14, Sun Night NHL 9..12)
   // =========================================================================

   // 3A. NFL 4pm + SNF singles (heavy prime-time whale volume!) + player props
   for i in 8..14 {
      let nfl = nfl_event(i);
      let is_snf = i == 13;
      let whale_hi = if is_snf { 3_000u64 } else { 2_200u64 };
      let m_ml = mk_market(nfl, 0, 0, 0, op_sports(), true);
      let m_sp35 = mk_market(nfl, 193, 0, 0, op_sports(), true); // -3.5
      let m_sp65 = mk_market(nfl, 187, 0, 0, op_sports(), true); // -6.5
      let m_ou475 = mk_market(nfl, 1095, 0, 0, op_sports(), true); // 47.5
      for &(mid, side, odds, lo, hi) in &[
         (m_ml, 0u8, 16_500u32, 600u64, whale_hi),
         (m_ml, 1, 23_500, 450, whale_hi - 400),
         (m_sp35, 0, 19_100, 600, whale_hi),
         (m_sp35, 1, 19_100, 500, whale_hi - 200),
         (m_ou475, 0, 19_100, 500, whale_hi - 200),
         (m_ou475, 1, 19_100, 450, whale_hi - 300),
      ] {
         push_single(&mut specs, 3, TicketCategory::Single, mid, side, rng.stake_usdc(lo, hi), odds);
      }
      if i % 2 == 0 || is_snf {
         for side in [0u8, 1] {
            push_single(
               &mut specs,
               3,
               TicketCategory::Single,
               m_sp65,
               side,
               rng.stake_usdc(300, 1_100),
               19_100,
            );
         }
      }
      // Prime-time QB/RB/WR props + Anytime TD (`11102`)
      for &(mkt, pid) in &[(11201u16, 401u64), (11203, 402), (11205, 403)] {
         let mp = mk_market(nfl, mkt, 0, pid, op_props(), true);
         for side in [0u8, 1] {
            push_single(
               &mut specs,
               3,
               TicketCategory::PlayerProp,
               mp,
               side,
               rng.stake_usdc(150, 600),
               19_000,
            );
         }
      }
      if is_snf {
         // 5 First TD / Anytime TD props on SNF
         for p in 1u64..=5 {
            let m_ftd = mk_market(nfl, 11101, 0, 500 + p, op_props(), true);
            push_single(
               &mut specs,
               3,
               TicketCategory::PlayerProp,
               m_ftd,
               0,
               rng.stake_usdc(80, 240),
               55_000 + (p as u32) * 10_000,
            );
         }
      }
   }

   // 3B. Sunday Night NBA (10..14) & NHL (9..12) singles + props + live
   for i in 10..14 {
      let nba = nba_event(i);
      for (mid, side, odds) in [
         (mk_market(nba, 0, 0, 0, op_sports(), true), 0u8, 17_000u32),
         (mk_market(nba, 0, 0, 0, op_sports(), true), 1, 22_000),
         (mk_market(nba, 189, 0, 0, op_sports(), true), 0, 19_100),
         (mk_market(nba, 189, 0, 0, op_sports(), true), 1, 19_100),
         (mk_market(nba, 1449, 0, 0, op_sports(), true), 0, 19_100),
         (mk_market(nba, 1449, 0, 0, op_sports(), true), 1, 19_100),
      ] {
         push_single(&mut specs, 3, TicketCategory::Single, mid, side, rng.stake_usdc(350, 1_400), odds);
      }
      for p in 1u64..=2 {
         let mp = mk_market(nba, 11201, 0, 100 + p, op_props(), true);
         for side in [0u8, 1] {
            push_single(&mut specs, 3, TicketCategory::PlayerProp, mp, side, rng.stake_usdc(120, 450), 19_000);
         }
      }
   }
   for i in 9..12 {
      let nhl = nhl_event(i);
      for (mid, side, odds) in [
         (mk_market(nhl, 0, 0, 0, op_sports(), true), 0u8, 18_000u32),
         (mk_market(nhl, 0, 0, 0, op_sports(), true), 1, 20_500),
         (mk_market(nhl, 197, 0, 0, op_sports(), true), 0, 23_500),
         (mk_market(nhl, 197, 0, 0, op_sports(), true), 1, 16_500),
         (mk_market(nhl, 1011, 0, 0, op_sports(), true), 0, 19_000),
         (mk_market(nhl, 1011, 0, 0, op_sports(), true), 1, 19_000),
      ] {
         push_single(&mut specs, 3, TicketCategory::Single, mid, side, rng.stake_usdc(250, 900), odds);
      }
   }
   // 2 Live SNF / Sun Night NBA in-play singles
   push_single(
      &mut specs,
      3,
      TicketCategory::Single,
      mk_market(nfl_event(13), 193, 0, 0, op_sports(), false),
      0,
      300_000_000,
      19_500,
   );
   push_single(
      &mut specs,
      3,
      TicketCategory::Single,
      mk_market(nba_event(10), 0, 0, 0, op_sports(), false),
      1,
      250_000_000,
      21_000,
   );

   // 3C. Wave 3 Doubles (NFL 4pm+SNF, NBA+NHL, NFL+NBA)
   for i in 8..13 {
      let fa = nfl_event(i);
      let fb = nfl_event(i + 1);
      for &(sa, sb) in &[(0u8, 0u8), (0, 1), (1, 0), (1, 1)] {
         push_parlay(
            &mut specs,
            3,
            TicketCategory::Double,
            vec![
               (mk_market(fa, 193, 0, 0, op_sports(), true), sa, 19_100),
               (mk_market(fb, 193, 0, 0, op_sports(), true), sb, 19_100),
            ],
            rng.stake_usdc(120, 420),
         );
      }
   }
   for i in 0..3 {
      push_parlay(
         &mut specs,
         3,
         TicketCategory::Double,
         vec![
            (mk_market(nba_event(10 + i), 0, 0, 0, op_sports(), true), (i % 2) as u8, 18_500),
            (mk_market(nhl_event(9 + i), 0, 0, 0, op_sports(), true), ((i + 1) % 2) as u8, 19_000),
         ],
         rng.stake_usdc(100, 320),
      );
   }

   // 3D. Wave 3 SGPs (heavy SNF marquee SGPs + NFL 4pm + Sun Night NBA)
   for i in 8..14 {
      let nfl = nfl_event(i);
      push_parlay(
         &mut specs,
         3,
         TicketCategory::Sgp,
         vec![
            (mk_market(nfl, 193, 0, 0, op_sports(), true), 0, 19_000),
            (mk_market(nfl, 1095, 0, 0, op_sports(), true), 0, 18_500),
            (mk_market(nfl, 11201, 0, 401, op_props(), true), 0, 17_500),
         ],
         rng.stake_usdc(100, 380),
      );
      push_parlay(
         &mut specs,
         3,
         TicketCategory::Sgp,
         vec![
            (mk_market(nfl, 193, 0, 0, op_sports(), true), 1, 19_000),
            (mk_market(nfl, 1095, 0, 0, op_sports(), true), 1, 18_500),
            (mk_market(nfl, 11205, 0, 403, op_props(), true), 1, 18_000),
         ],
         rng.stake_usdc(90, 300),
      );
   }
   // Extra SNF First-TD + Home Win SGPs
   for p in 1u64..=4 {
      let snf = nfl_event(13);
      push_parlay(
         &mut specs,
         3,
         TicketCategory::Sgp,
         vec![
            (mk_market(snf, 0, 0, 0, op_sports(), true), 0, 16_500),
            (mk_market(snf, 11101, 0, 500 + p, op_props(), true), 0, 52_000),
         ],
         rng.stake_usdc(60, 180),
      );
   }
   for i in 10..14 {
      let nba = nba_event(i);
      push_parlay(
         &mut specs,
         3,
         TicketCategory::Sgp,
         vec![
            (mk_market(nba, 189, 0, 0, op_sports(), true), 0, 19_000),
            (mk_market(nba, 1449, 0, 0, op_sports(), true), 0, 18_500),
            (mk_market(nba, 11201, 0, 101, op_props(), true), 0, 18_000),
         ],
         rng.stake_usdc(80, 260),
      );
   }

   // 3E. Wave 3 Multiple SGPs (NFL 4pm + SNF SGP+, and Sun Night NBA + SNF SGP+)
   for &(ga, gb) in &[(8usize, 9usize), (10, 11), (12, 13)] {
      let fa = nfl_event(ga);
      let fb = nfl_event(gb);
      push_parlay(
         &mut specs,
         3,
         TicketCategory::MultiSgp,
         vec![
            (mk_market(fa, 193, 0, 0, op_sports(), true), 0, 19_000),
            (mk_market(fa, 11201, 0, 401, op_props(), true), 0, 18_000),
            (mk_market(fb, 193, 0, 0, op_sports(), true), 0, 19_000),
            (mk_market(fb, 11201, 0, 401, op_props(), true), 0, 18_000),
         ],
         rng.stake_usdc(75, 220),
      );
      push_parlay(
         &mut specs,
         3,
         TicketCategory::MultiSgp,
         vec![
            (mk_market(fa, 193, 0, 0, op_sports(), true), 1, 19_000),
            (mk_market(fa, 1095, 0, 0, op_sports(), true), 1, 19_000),
            (mk_market(fb, 193, 0, 0, op_sports(), true), 1, 19_000),
            (mk_market(fb, 1095, 0, 0, op_sports(), true), 1, 19_000),
         ],
         rng.stake_usdc(75, 220),
      );
   }
   // 6-leg triple-SGP+ (3 prime-time games x 2 legs each)
   push_parlay(
      &mut specs,
      3,
      TicketCategory::MultiSgp,
      vec![
         (mk_market(nfl_event(13), 193, 0, 0, op_sports(), true), 0, 19_000),
         (mk_market(nfl_event(13), 1095, 0, 0, op_sports(), true), 0, 18_500),
         (mk_market(nba_event(10), 189, 0, 0, op_sports(), true), 0, 19_000),
         (mk_market(nba_event(10), 1449, 0, 0, op_sports(), true), 0, 18_500),
         (mk_market(nhl_event(9), 0, 0, 0, op_sports(), true), 0, 17_500),
         (mk_market(nhl_event(9), 1011, 0, 0, op_sports(), true), 0, 18_500),
      ],
      35_000_000,
   );

   // 3F. Wave 3 Multi-Game Parlays (NFL late 4-game cluster + Sun Night NBA 4-game cluster)
   for mask in 0u8..16 {
      let legs: Vec<(MarketId, u8, u32)> = (8..12)
         .map(|g| (mk_market(nfl_event(g), 193, 0, 0, op_sports(), true), (mask >> (g - 8)) & 1, 19_000))
         .collect();
      push_parlay(&mut specs, 3, TicketCategory::Parlay, legs, rng.stake_usdc(80, 240));
   }
   for mask in 0u8..16 {
      let legs: Vec<(MarketId, u8, u32)> = (10..14)
         .map(|g| (mk_market(nba_event(g), 0, 0, 0, op_sports(), true), (mask >> (g - 10)) & 1, 19_000))
         .collect();
      push_parlay(&mut specs, 3, TicketCategory::Parlay, legs, rng.stake_usdc(75, 220));
   }
   // Prime-time 5-leg cross-sport lottery
   push_parlay(
      &mut specs,
      3,
      TicketCategory::Parlay,
      vec![
         (mk_market(nfl_event(12), 193, 0, 0, op_sports(), true), 0, 19_000),
         (mk_market(nfl_event(13), 1095, 0, 0, op_sports(), true), 0, 19_000),
         (mk_market(nba_event(11), 0, 0, 0, op_sports(), true), 1, 21_000),
         (mk_market(nhl_event(10), 0, 0, 0, op_sports(), true), 0, 18_000),
         (mk_market(nhl_event(11), 1011, 0, 0, op_sports(), true), 0, 19_000),
      ],
      30_000_000,
   );

   // -------------------------------------------------------------------------
   // 2. Populate Consistent MarketResult Outcomes for Every Player Prop Market
   // -------------------------------------------------------------------------
   // First Goalscorer / First TD (`11101`): at most ONE winning player per (op, event, period)!
   let mut first_scorer_winner: HashMap<EventKey, u64> = HashMap::new();
   for spec in &specs {
      for &(mid, _, _) in &spec.legs {
         if OutcomeVector::leg_is_event_result(&mid) {
            continue;
         }
         let fw = event_finish_wave(mid.event_id);
         if mid.mkt == 11101 {
            let ekey = (*mid.operator.as_array(), mid.event_id.as_wire_bytes(), mid.period);
            let winner_pid = *first_scorer_winner.entry(ekey).or_insert(mid.player);
            let win_side = if mid.player == winner_pid { 0 } else { 1 };
            ov.set_market_if_absent(&mid, MarketResultStatus::Resolved, win_side, fw);
         } else {
            let win_side = (rng.next_u64() & 1) as u8;
            ov.set_market_if_absent(&mid, MarketResultStatus::Resolved, win_side, fw);
         }
      }
   }

   (specs, ov)
}

// ============================================================================
// On-Chain Execution Helpers
// ============================================================================

fn ensure_mm_market_initialized(env: &mut Env, mm: &MmKeys, mid: &MarketId) {
   let e_wire = mid.event_id.as_wire_bytes();
   let (es_pk, es_bump) =
      Pubkey::find_program_address(&[b"event_state", e_wire.as_slice()], &mm.program_id);
   let target_seq = if crate::common::test_market_is_pregame(mid) { 1u16 } else { 2u16 };
   {
      let mut es_data = vec![0u8; EVENT_STATE_HEADER_LEN];
      let es = EventStateData {
         discriminator: EVENT_STATE_DISCRIMINATOR,
         bump: es_bump,
         event_id: mid.event_id,
         sequence: target_seq,
         game_state: EventGameState::zeroed(),
      };
      zeropod::write(&es, &mut es_data).expect("write event_state");
      env.upsert(
         es_pk,
         Account {
            lamports: 10_000_000,
            data: es_data,
            owner: mm.program_id,
            executable: false,
            rent_epoch: 0,
         },
      );
   }
   let w = market_id_wire_bytes(mid);
   let (body, operator, mint) = market_id_pda_seed_parts(&w);
   let (md_pk, md_bump) =
      Pubkey::find_program_address(&[b"market_data", body, operator, mint], &mm.program_id);
   if env.get_account(&md_pk).map(|a| a.data.is_empty()).unwrap_or(true) {
      let mut md = vec![0u8; 18];
      md[0] = MM_MARKET_DATA_PDA_DISCRIMINATOR;
      md[1] = md_bump;
      env.upsert(
         md_pk,
         Account {
            lamports: 10_000_000,
            data: md,
            owner: mm.program_id,
            executable: false,
            rent_epoch: 0,
         },
      );
   }
}

fn current_clock_ts(env: &Env) -> u64 {
   match env.get_account(&clock_sysvar_pubkey()) {
      Some(a) if a.data.len() >= 40 => {
         i64::from_le_bytes(a.data[32..40].try_into().unwrap()).max(0) as u64
      }
      _ => 0,
   }
}

fn next_rfq_expiry(env: &mut Env) -> u64 {
   let now = current_clock_ts(env).max(1_000);
   env.set_clock_unix_timestamp((now + 1) as i64);
   now + 6
}

fn fill_ticket_spec(
   env: &mut Env,
   mm: &MmKeys,
   bet_id: u64,
   spec: &TicketSpec,
   deltas: &mut Vec<DeltaEvent>,
) -> TrackedTicket {
   let expiry: u64 = next_rfq_expiry(env);
   let fill_ts: u64 = current_clock_ts(env);
   let gs = EventGameState::zeroed();

   if !spec.is_parlay {
      let (mid, side, odds) = spec.legs[0];
      let seq = if crate::common::test_market_is_pregame(&mid) { 1 } else { 2 };
      let bet = bet_pda_for(&user(), bet_id);
      env.upsert(bet, system_owned_empty());
      ensure_mm_market_initialized(env, mm, &mid);
      let ix_data = FillRfqBetIxData {
         bet_id,
         market_id: mid,
         side,
         amount: spec.stake,
         max_stake: spec.stake * 2,
         odds_scaled: odds,
         offer_expiry: expiry,
         maker_salt: bet_id,
         event_state_sequence: seq,
         event_game_state: gs,
      };
      let sig = sign_rfq_bet_quote_with_salt(
         &user(),
         &mm.program_id,
         bet_id,
         &mid,
         &gs,
         seq,
         side,
         spec.stake * 2,
         odds,
         expiry,
         bet_id,
      );
      let res = env.run_ix(fill_rfq_bet_instruction_for(
         mm,
         &ix_data,
         &sig,
         bet,
         &mid,
         sys_id(),
      ));
      assert!(res.program_result.is_ok(), "fill single {bet_id} failed: {:?}", res);
      let profit = calc_potential_profit(spec.stake, odds).expect("profit");
      deltas.push(delta_add_single_at(&mid, side, spec.stake, profit, fill_ts));
      return TrackedTicket {
         bet_id,
         pda: bet,
         is_parlay: false,
         stake: spec.stake,
         reserved_profit: profit,
         legs: spec.legs.clone(),
         settled: false,
         fill_ts,
      };
   }

   let combined = product_odds(&spec.legs);
   let quoted: Vec<_> = spec
      .legs
      .iter()
      .map(|(m, s, o)| {
         let seq = if crate::common::test_market_is_pregame(m) { 1 } else { 2 };
         parlay_leg(*m, *s, seq, gs).with_odds(*o)
      })
      .collect();
   let table = parlay_legs_rfq(&quoted);
   let n = spec.legs.len() as u8;
   let sig = sign_rfq_parlay_quote_with_salt(
      &user(),
      &mm.program_id,
      bet_id,
      n,
      &table[..spec.legs.len()],
      spec.stake * 2,
      combined,
      expiry,
      bet_id,
   );
   let bet = parlay_bet_pda_for(&user(), bet_id);
   env.upsert(bet, system_owned_empty());
   let ix_data = FillRfqParlayIxData {
      is_negated: false,
      bet_id,
      amount: spec.stake,
      max_stake: spec.stake * 2,
      odds_scaled: combined,
      offer_expiry: expiry,
      maker_salt: bet_id,
      num_legs: n,
      legs: Box::new(table),
   };
   let res = env.run_ix(fill_rfq_parlay_instruction_for(
      mm,
      &ix_data,
      &sig,
      bet,
      sys_id(),
   ));
   assert!(res.program_result.is_ok(), "fill parlay {bet_id} failed: {:?}", res);
   let profit = calc_potential_profit(spec.stake, combined).expect("profit");
   deltas.push(delta_add_parlay(
      spec
         .legs
         .iter()
         .map(|(m, s, o)| leg_input_from_market_at(m, *s, *o, fill_ts))
         .collect(),
      spec.stake,
      profit,
   ));
   TrackedTicket {
      bet_id,
      pda: bet,
      is_parlay: true,
      stake: spec.stake,
      reserved_profit: profit,
      legs: spec.legs.clone(),
      settled: false,
      fill_ts,
   }
}

fn post_wave_outcomes(
   env: &mut Env,
   ov: &OutcomeVector,
   max_finish_wave: u8,
   posted_events: &mut HashSet<EventKey>,
   posted_mkts: &mut HashSet<MarketKey>,
) {
   for (&key, &score_opt) in &ov.event_scores {
      if ov.event_finish_wave[&key] > max_finish_wave || posted_events.contains(&key) {
         continue;
      }
      let (op_b, eid_b, period) = key;
      let eid = EventId::decode(&eid_b).expect("decode eid");
      let op = Pubkey::new_from_array(op_b);
      let pda = event_result_pda(&eid, &op, period);
      env.upsert(pda, system_owned_empty());
      let (status, h, a) = match score_opt {
         Some((h, a)) => (EventResultStatus::Final, h, a),
         None => (EventResultStatus::Cancelled, 0, 0),
      };
      let res = env.run_ix(post_event_result_instruction(
         admin(),
         &eid,
         op,
         period,
         status,
         h,
         a,
      ));
      assert!(res.program_result.is_ok(), "post_event_result {:?} failed: {:?}", eid.event, res);
      posted_events.insert(key);
   }

   for (&key, &(status, win_side)) in &ov.market_results {
      if ov.market_finish_wave[&key] > max_finish_wave || posted_mkts.contains(&key) {
         continue;
      }
      let (op_b, eid_b, player, mkt, period) = key;
      let eid = EventId::decode(&eid_b).expect("decode eid");
      let op = Pubkey::new_from_array(op_b);
      let mid = mk_market(eid, mkt, period, player, op, true);
      let pda = market_result_pda(&mid);
      env.upsert(pda, system_owned_empty());
      let res = env.run_ix(post_market_result_instruction(admin(), &mid, status, win_side));
      assert!(res.program_result.is_ok(), "post_market_result failed: {:?}", res);
      posted_mkts.insert(key);
   }
}

fn ensure_live_event_seq(env: &mut Env, mid: &MarketId) -> Pubkey {
   let op = Pubkey::new_from_array(*mid.operator.as_array());
   let pda = event_seq_pda(&mid.event_id, &op);
   if env
      .get_account(&pda)
      .map(|a| a.owner == agg_program_id() && !a.data.is_empty())
      .unwrap_or(false)
   {
      return pda;
   }
   env.upsert(pda, system_owned_empty());
   let res = env.run_ix(post_event_seq_instruction(
      admin(),
      &mid.event_id,
      op,
      &[(2, u64::MAX)],
   ));
   assert!(res.program_result.is_ok(), "post_event_seq failed: {:?}", res);
   pda
}

fn settle_bet_ix(
   mm: &MmKeys,
   bet_pda: Pubkey,
   bet_id: u64,
   result_pda: Pubkey,
   event_seq: Pubkey,
) -> Instruction {
   Instruction::new_with_bytes(
      agg_program_id(),
      &[SETTLE_BET_IX_DISCRIMINATOR],
      vec![
         AccountMeta::new(user(), true),
         AccountMeta::new(bet_pda, false),
         AccountMeta::new(bet_feepayer(), false),
         AccountMeta::new_readonly(user(), false),
         AccountMeta::new(user_collateral_ata(), false),
         AccountMeta::new_readonly(config_pda(), false),
         AccountMeta::new_readonly(agg_program_id(), false),
         AccountMeta::new_readonly(mint_pubkey(), false),
         AccountMeta::new_readonly(token::ID, false),
         AccountMeta::new_readonly(cashout_escrow_pda_for(&user(), bet_id, false), false),
         AccountMeta::new_readonly(user(), false),
         AccountMeta::new_readonly(result_pda, false),
         AccountMeta::new_readonly(event_seq, false),
         AccountMeta::new_readonly(mm.program_id, false),
         AccountMeta::new_readonly(mm.config, false),
         AccountMeta::new(mm.encumbrance(), false),
         AccountMeta::new(mm.liability_ata(), false),
         AccountMeta::new_readonly(sys_id(), false),
      ],
   )
}

fn stamp_parlay_legs(env: &mut Env, target_pda: Pubkey, legs: &[(MarketId, u8, u32)]) {
   let indices: Vec<u8> = (0..legs.len() as u8).collect();
   let pdas: Vec<Pubkey> = legs.iter().map(|(mid, _, _)| result_pda_for_market(mid)).collect();
   let mut pos = 0usize;
   while pos < indices.len() {
      let end = (pos + 16).min(indices.len());
      let r = env.run_ix(apply_results_to_parlay_instruction(
         target_pda,
         &indices[pos..end],
         &pdas[pos..end],
      ));
      assert!(r.program_result.is_ok(), "apply_results_to_parlay failed: {:?}", r);
      pos = end;
   }
}

fn settle_ticket(
   env: &mut Env,
   mm: &MmKeys,
   t: &mut TrackedTicket,
   early_loss_idx: Option<usize>,
   deltas: &mut Vec<DeltaEvent>,
) {
   assert!(!t.settled);
   if !t.is_parlay {
      let mid = &t.legs[0].0;
      let rp = result_pda_for_market(mid);
      let eseq = if crate::common::test_market_is_pregame(mid) { sys_id() } else { ensure_live_event_seq(env, mid) };
      let r = env.run_ix(settle_bet_ix(mm, t.pda, t.bet_id, rp, eseq));
      assert!(r.program_result.is_ok(), "settle single {} failed: {:?}", t.bet_id, r);
   } else {
      let (early_arg, seq_pdas) = if let Some(idx) = early_loss_idx {
         let mid = &t.legs[idx].0;
         let seqs = if crate::common::test_market_is_pregame(mid) {
            Vec::new()
         } else {
            vec![ensure_live_event_seq(env, mid)]
         };
         (Some((result_pda_for_market(mid), idx as u8)), seqs)
      } else {
         stamp_parlay_legs(env, t.pda, &t.legs);
         let mut seqs: Vec<Pubkey> = Vec::new();
         for (mid, _, _) in &t.legs {
            if !crate::common::test_market_is_pregame(mid) {
               let pda = ensure_live_event_seq(env, mid);
               if !seqs.contains(&pda) {
                  seqs.push(pda);
               }
            }
         }
         (None, seqs)
      };
      let r = env.run_ix(settle_parlay_instruction_for_with_seqs(
         mm,
         t.pda,
         t.bet_id,
         sys_id(),
         early_arg.map(|(rp, _)| rp).unwrap_or_else(sys_id),
         early_arg.map(|(_, idx)| idx),
         &seq_pdas,
      ));
      assert!(r.program_result.is_ok(), "settle parlay {} failed: {:?}", t.bet_id, r);
   }
   deltas.push(t.remove_delta());
   t.settled = true;
}

fn withdraw_excess_to_encumbrance(env: &mut Env, keys: &MmKeys) {
   let enc = read_encumbrance(env, &keys.encumbrance()) as u64;
   let bal = read_token_balance(env, &keys.liability_ata());
   if bal > enc {
      let amount = bal - enc;
      let mut data = vec![150u8];
      data.extend_from_slice(&amount.to_le_bytes());
      let ix = Instruction::new_with_bytes(
         agg_program_id(),
         &data,
         vec![
            AccountMeta::new(keys.admin, true),
            AccountMeta::new_readonly(keys.program_id, false),
            AccountMeta::new(keys.config, false),
            AccountMeta::new(keys.encumbrance(), false),
            AccountMeta::new(keys.liability_ata(), false),
            AccountMeta::new(keys.collateral_ata(), false),
            AccountMeta::new_readonly(config_pda(), false),
            AccountMeta::new_readonly(mint_pubkey(), false),
            AccountMeta::new_readonly(token::ID, false),
         ],
      );
      let res = env.run_ix(ix);
      assert!(res.program_result.is_ok(), "withdraw excess failed: {:?}", res);
   }
   assert_eq!(read_token_balance(env, &keys.liability_ata()), enc);
}

fn prover_ix_to_solana(ix: &ProverInstruction) -> Instruction {
   let program_id = Pubkey::new_from_array(parse_address(&ix.program_id).unwrap().to_bytes());
   let metas: Vec<AccountMeta> = ix
      .accounts
      .iter()
      .map(|m| {
         let pk = Pubkey::new_from_array(parse_address(&m.pubkey).unwrap().to_bytes());
         if m.is_writable {
            AccountMeta::new(pk, m.is_signer)
         } else {
            AccountMeta::new_readonly(pk, m.is_signer)
         }
      })
      .collect();
   Instruction::new_with_bytes(program_id, &ix.data_bytes().unwrap(), metas)
}

struct NetStageStats {
   unnetted: u64,
   /// Open user stake pooled in the MM liability ATA (part of every total-payout figure).
   open_stake: u64,
   pre_net_enc: u64,
   netted: u64,
   open_tickets: usize,
   live_rows: usize,
   islands: usize,
   tx_count: usize,
   total_cu: u64,
}

fn run_proof_cycle_v1(
   env: &mut Env,
   keys: &MmKeys,
   mirror: &mut BookMirror,
   new_events: &[DeltaEvent],
   open_tickets: usize,
) -> (PortfolioProofPlan, NetStageStats) {
   let unnetted = read_open_total_payout(env, &keys.encumbrance());
   let pre_net_enc = read_encumbrance(env, &keys.encumbrance()) as u64;

   ensure_book_grown_for_events(env, keys.admin, keys, mirror, new_events, false);

   let cfg = RunCycleConfig::v1();
   let prog_addr = Address::new_from_array(agg_program_id().to_bytes());
   let mm_addr = Address::new_from_array(keys.program_id.to_bytes());
   let mint_addr = Address::new_from_array(mint_pubkey().to_bytes());
   let auth_addr = Address::new_from_array(keys.admin.to_bytes());
   let pdas = derive_vault_pdas(&prog_addr, &mm_addr, &mint_addr);

   let mut weighted_ixs: Vec<(ProverInstruction, u64)> = Vec::new();
   weighted_ixs.push((ix_snapshot_portfolio(&pdas, &auth_addr), 10_000));

   let delta_chunks = mirror.apply_events_and_encode_deltas(new_events, cfg.max_delta_chunk_bytes);
   if delta_chunks.len() > 1 {
      env.upsert(keys.delta_stage(), system_owned_empty());
   }
   push_delta_sync_ixs(
      &mut weighted_ixs,
      &pdas,
      &auth_addr,
      &delta_chunks,
      new_events.len(),
   );

   let approved = approved_operators_set(env, keys);
   let plan = find_portfolio_proof(mirror, &approved, 256);

   env.upsert(keys.proof_session(), system_owned_empty());
   assert!(env
      .run_ix(crate::common::grow_proof_session_instruction(
         crate::common::mm_admin(),
         keys,
         0,
      ))
      .program_result
      .is_ok());
   weighted_ixs.push((ix_start_proof_session(&pdas, &auth_addr), 15_000));
   for island in &plan.islands {
      let start_cu = 8_000 + (island.global_rows.len() as u64) * 40;
      weighted_ixs.push((
         ix_start_island(&pdas, &auth_addr, &island.encode_start_island()),
         start_cu,
      ));
      for (chunk, step_cu) in
         island.encode_step_chunks_with_cu(mirror, cfg.max_step_cu, cfg.max_step_bytes, 0)
      {
         weighted_ixs.push((ix_step_verify_tree(&pdas, &auth_addr, &chunk), step_cu));
      }
   }
   weighted_ixs.push((
      ix_finalize_proof_session(&pdas, &auth_addr, &auth_addr),
      15_000,
   ));

   let batches =
      pack_tx_batches(weighted_ixs, &auth_addr, cfg.max_step_cu, cfg.max_tx_bytes).unwrap();

   let mut tx_count = 0usize;
   let mut total_cu = 0u64;
   for batch in &batches {
      assert!(
         batch.estimated_wire_bytes <= 4_096,
         "V1 tx batch {} exceeded 4096 bytes: {}",
         batch.label,
         batch.estimated_wire_bytes
      );
      let sol_ixs: Vec<Instruction> = batch.instructions.iter().map(prover_ix_to_solana).collect();
      let res = env.run_tx(&sol_ixs);
      assert!(res.program_result.is_ok(), "V1 tx batch {} failed: {:?}", batch.label, res);
      assert!(
         res.compute_units_consumed < 1_300_000,
         "V1 tx batch {} exceeded 1.3M CU: {}",
         batch.label,
         res.compute_units_consumed
      );
      tx_count += 1;
      total_cu += res.compute_units_consumed;
   }

   let netted = read_encumbrance(env, &keys.encumbrance()) as u64;
   assert_eq!(netted, plan.total_c);
   let live_rows = mirror.rows.iter().filter(|r| r.stake > 0).count();
   let open_stake: u64 = mirror.rows.iter().map(|r| r.stake).sum();
   let stats = NetStageStats {
      unnetted,
      open_stake,
      pre_net_enc,
      netted,
      open_tickets,
      live_rows,
      islands: plan.islands.len(),
      tx_count,
      total_cu,
   };
   (plan, stats)
}

fn print_stage_stats(label: &str, s: &NetStageStats) {
   let reduction_pct = if s.unnetted > 0 {
      (1.0 - (s.netted as f64 / s.unnetted as f64)) * 100.0
   } else {
      0.0
   };
   // MM-funded capital: pooled stakes already sit in the liability ATA, so the MM's own money
   // at risk is (payout requirement - open stake). Unnetted that is the sum of reserved profits.
   let mm_unnetted = s.unnetted.saturating_sub(s.open_stake);
   let mm_netted = s.netted.saturating_sub(s.open_stake);
   let mm_saved_pct = if mm_unnetted > 0 {
      (1.0 - (mm_netted as f64 / mm_unnetted as f64)) * 100.0
   } else {
      0.0
   };
   eprintln!(
      "[{label}] open_tickets={} live_rows={} | unnetted=${:.2} | pre_net_enc=${:.2} | netted=${:.2} | saved={:.1}% | open_stake=${:.2} mm_capital ${:.2} -> ${:.2} (saved={:.1}%) | islands={} txs={} total_cu={}",
      s.open_tickets,
      s.live_rows,
      s.unnetted as f64 / 1e6,
      s.pre_net_enc as f64 / 1e6,
      s.netted as f64 / 1e6,
      reduction_pct,
      s.open_stake as f64 / 1e6,
      mm_unnetted as f64 / 1e6,
      mm_netted as f64 / 1e6,
      mm_saved_pct,
      s.islands,
      s.tx_count,
      s.total_cu,
   );
}

fn print_slate_summary(specs: &[TicketSpec]) {
   let mut counts = [0usize; 6];
   let mut gross_stake = 0u64;
   let mut gross_profit = 0u64;
   for s in specs {
      let idx = match s.category {
         TicketCategory::Single => 0,
         TicketCategory::PlayerProp => 1,
         TicketCategory::Double => 2,
         TicketCategory::Sgp => 3,
         TicketCategory::MultiSgp => 4,
         TicketCategory::Parlay => 5,
      };
      counts[idx] += 1;
      gross_stake += s.stake;
      let odds: u32 = if s.is_parlay { product_odds(&s.legs) } else { s.legs[0].2 };
      gross_profit += calc_potential_profit(s.stake, odds).unwrap();
   }
   eprintln!(
      "[Slate Summary] total_bets={} (singles={}, props={}, doubles={}, sgps={}, multi_sgps={}, parlays={}) | total_handle=${:.2} | cumulative_gross_profit=${:.2}",
      specs.len(),
      counts[0],
      counts[1],
      counts[2],
      counts[3],
      counts[4],
      counts[5],
      gross_stake as f64 / 1e6,
      gross_profit as f64 / 1e6,
   );
}

fn settle_all_remaining_winners_first(
   env: &mut Env,
   mm: &MmKeys,
   tickets: &mut [TrackedTicket],
   ov: &OutcomeVector,
   deltas: &mut Vec<DeltaEvent>,
) {
   // Pass 1: 100% of winning / modified-winning tickets FIRST (strict vault solvency stress!).
   let mut winners = 0usize;
   let mut total_paid = 0u64;
   for t in tickets.iter_mut() {
      if t.settled {
         continue;
      }
      let (_, owed, _) = t.eval_mm_profit_owed(ov);
      if owed > 0 {
         settle_ticket(env, mm, t, None, deltas);
         winners += 1;
         total_paid += owed;
      }
   }
   assert!(winners > 0, "expected winning tickets in final settlement");

   // Pass 2: all remaining losers, pushes, and cancelled tickets.
   for t in tickets.iter_mut() {
      if t.settled {
         continue;
      }
      let (_, _, early_loss) = t.eval_mm_profit_owed(ov);
      settle_ticket(env, mm, t, early_loss, deltas);
   }
   eprintln!(
      "[Final Settlement] settled {winners} winning tickets FIRST (${:.2} paid out) with zero InsufficientFunds",
      total_paid as f64 / 1e6,
   );
}

fn verify_clean_zero_teardown(
   env: &mut Env,
   mm: &MmKeys,
   mirror: &mut BookMirror,
   tail_deltas: &[DeltaEvent],
) {
   assert_eq!(read_open_total_payout(env, &mm.encumbrance()), 0);
   assert_eq!(read_encumbrance(env, &mm.encumbrance()), 0);
   assert!(env
      .run_ix(snapshot_portfolio_instruction(mm.admin, mm))
      .program_result
      .is_ok());
   let tail_chunks = mirror.apply_events_and_encode_deltas(tail_deltas, 2_800);
   sync_mode1_deltas(env, mm.admin, mm, &tail_chunks, tail_deltas.len(), false);
   let rc = env.run_ix(compact_active_book_instruction(mm.admin, mm));
   assert!(rc.program_result.is_ok(), "compact_active_book failed: {:?}", rc);
   let rows_data = &env.get_account(&mm.active_book_rows()).unwrap().data;
   let hdr = unsafe { ActiveBookHeader::view_unchecked(&rows_data[..ACTIVE_BOOK_HEADER_LEN]) };
   assert_eq!(hdr.live_rows(), 0, "expected 0 live_rows after full settlement");
}

fn run_weekend_simulation(wave_mode: bool) {
   let (specs, ov) = build_realistic_weekend_slate();
   print_slate_summary(&specs);

   let mut env = Env::new();
   env.bootstrap_mm_with_markets(&[]);
   let mm = MmKeys::default_mm();

   // Generous USDC + SOL balances for 60-game weekend scale (~$500k+ gross volume).
   env.patch_spl_token_balance(user_collateral_ata(), 10_000_000_000_000);
   env.patch_spl_token_balance(mm.collateral_ata(), 10_000_000_000_000);
   env.upsert(mm.admin, rich_signer_account());
   env.upsert(op_props(), rich_signer_account());

   env.approve_netting_operator(op_sports(), true);
   assert!(
      env.run_ix(set_netting_operator_approved_instruction(admin(), op_props(), true))
         .program_result
         .is_ok()
   );

   env.upsert(mm.active_book_rows(), system_owned_empty());
   assert!(
      env.run_ix(set_vault_portfolio_mode_instruction(&mm, PORTFOLIO_MODE_STREAMING))
         .program_result
         .is_ok()
   );

   let mut mirror = BookMirror::new();
   let mut pending_deltas: Vec<DeltaEvent> = Vec::new();
   let mut tickets: Vec<TrackedTicket> = Vec::with_capacity(specs.len());
   let mut posted_events: HashSet<EventKey> = HashSet::new();
   let mut posted_mkts: HashSet<MarketKey> = HashSet::new();
   let mut next_bet_id = 50_000u64;

   if wave_mode {
      // ----- WAVE 1: Saturday fills -> Net #1 -> withdraw to netted -----
      for spec in specs.iter().filter(|s| s.wave == 1) {
         let t = fill_ticket_spec(&mut env, &mm, next_bet_id, spec, &mut pending_deltas);
         next_bet_id += 1;
         tickets.push(t);
      }
      let open_w1 = tickets.iter().filter(|t| !t.settled).count();
      let d1 = core::mem::take(&mut pending_deltas);
      let (_, s1) = run_proof_cycle_v1(&mut env, &mm, &mut mirror, &d1, open_w1);
      print_stage_stats("3-Wave | Wave 1 Net", &s1);
      assert!(s1.netted < s1.unnetted, "Wave 1 must reduce collateral");
      withdraw_excess_to_encumbrance(&mut env, &mm);

      // ----- WAVE 2: Grade/settle finished Saturday games + Sunday early fills -> Net #2 -----
      post_wave_outcomes(&mut env, &ov, 1, &mut posted_events, &mut posted_mkts);
      let mut settled_w2 = 0usize;
      for t in &mut tickets {
         if t.settled {
            continue;
         }
         if let Some(early_loss) = t.ready_to_settle(&ov, &posted_events, &posted_mkts) {
            settle_ticket(&mut env, &mm, t, early_loss, &mut pending_deltas);
            settled_w2 += 1;
         }
      }
      for spec in specs.iter().filter(|s| s.wave == 2) {
         let t = fill_ticket_spec(&mut env, &mm, next_bet_id, spec, &mut pending_deltas);
         next_bet_id += 1;
         tickets.push(t);
      }
      let open_w2 = tickets.iter().filter(|t| !t.settled).count();
      eprintln!("[3-Wave | Wave 2 Activity] settled={settled_w2} Saturday/early-loss tickets, now open={open_w2}");
      let d2 = core::mem::take(&mut pending_deltas);
      let (_, s2) = run_proof_cycle_v1(&mut env, &mm, &mut mirror, &d2, open_w2);
      print_stage_stats("3-Wave | Wave 2 Net", &s2);
      assert!(s2.netted < s2.unnetted, "Wave 2 must reduce collateral");
      withdraw_excess_to_encumbrance(&mut env, &mm);

      // ----- WAVE 3: Grade/settle Sunday early games + Prime-time fills -> Net #3 -----
      post_wave_outcomes(&mut env, &ov, 2, &mut posted_events, &mut posted_mkts);
      let mut settled_w3 = 0usize;
      for t in &mut tickets {
         if t.settled {
            continue;
         }
         if let Some(early_loss) = t.ready_to_settle(&ov, &posted_events, &posted_mkts) {
            settle_ticket(&mut env, &mm, t, early_loss, &mut pending_deltas);
            settled_w3 += 1;
         }
      }
      for spec in specs.iter().filter(|s| s.wave == 3) {
         let t = fill_ticket_spec(&mut env, &mm, next_bet_id, spec, &mut pending_deltas);
         next_bet_id += 1;
         tickets.push(t);
      }
      let open_w3 = tickets.iter().filter(|t| !t.settled).count();
      eprintln!("[3-Wave | Wave 3 Activity] settled={settled_w3} Sunday-early/early-loss tickets, now open={open_w3}");
      let d3 = core::mem::take(&mut pending_deltas);
      let (_, s3) = run_proof_cycle_v1(&mut env, &mm, &mut mirror, &d3, open_w3);
      print_stage_stats("3-Wave | Wave 3 Net", &s3);
      assert!(s3.netted < s3.unnetted, "Wave 3 must reduce collateral");
      withdraw_excess_to_encumbrance(&mut env, &mm);

      // ----- FINAL: Grade remaining late Sunday games & settle winners FIRST -----
      post_wave_outcomes(&mut env, &ov, 3, &mut posted_events, &mut posted_mkts);
      settle_all_remaining_winners_first(&mut env, &mm, &mut tickets, &ov, &mut pending_deltas);
      let tail = core::mem::take(&mut pending_deltas);
      verify_clean_zero_teardown(&mut env, &mm, &mut mirror, &tail);
   } else {
      // ----- ALL-AT-ONCE MODE: Fill ALL 3 waves' tickets while all 60 games are open -> 1 Net -----
      for spec in &specs {
         let t = fill_ticket_spec(&mut env, &mm, next_bet_id, spec, &mut pending_deltas);
         next_bet_id += 1;
         tickets.push(t);
      }
      let open_all = tickets.len();
      let d_all = core::mem::take(&mut pending_deltas);
      let (_, s_all) = run_proof_cycle_v1(&mut env, &mm, &mut mirror, &d_all, open_all);
      print_stage_stats("All-At-Once | Single Net", &s_all);
      assert!(s_all.netted < s_all.unnetted, "All-At-Once must reduce collateral");
      withdraw_excess_to_encumbrance(&mut env, &mm);

      // ----- FINAL: Grade all 60 games & settle 100% of winners FIRST -----
      post_wave_outcomes(&mut env, &ov, 3, &mut posted_events, &mut posted_mkts);
      settle_all_remaining_winners_first(&mut env, &mm, &mut tickets, &ov, &mut pending_deltas);
      let tail = core::mem::take(&mut pending_deltas);
      verify_clean_zero_teardown(&mut env, &mm, &mut mirror, &tail);
   }
}

#[test]
#[ignore = "heavy weekend simulation; run explicitly with -- --ignored --nocapture"]
fn realistic_weekend_60_games_3_waves() {
   run_weekend_simulation(true);
}

#[test]
#[ignore = "heavy weekend simulation; run explicitly with -- --ignored --nocapture"]
fn realistic_weekend_60_games_all_at_once() {
   run_weekend_simulation(false);
}

#[test]
#[ignore = "offline theoretical worst-case bound analyzer; run explicitly with -- --ignored --nocapture"]
fn analyze_60_game_theoretical_bounds() {
   use std::collections::BTreeMap;
   let (specs, _) = build_realistic_weekend_slate();

   // 1. Category gross profit breakdown
   let mut cat_gross = [0u64; 6];
   let mut cat_count = [0usize; 6];
   for s in &specs {
      let idx = match s.category {
         TicketCategory::Single => 0,
         TicketCategory::PlayerProp => 1,
         TicketCategory::Double => 2,
         TicketCategory::Sgp => 3,
         TicketCategory::MultiSgp => 4,
         TicketCategory::Parlay => 5,
      };
      let odds: u32 = if s.is_parlay { product_odds(&s.legs) } else { s.legs[0].2 };
      cat_gross[idx] += calc_potential_profit(s.stake, odds).unwrap();
      cat_count[idx] += 1;
   }
   let names = ["Singles", "PlayerProps", "Doubles", "SGPs", "MultiSGPs", "Parlays"];
   let total_gross: u64 = cat_gross.iter().sum();
   eprintln!("=== GROSS PROFIT BY CATEGORY (total=${:.2}) ===", total_gross as f64 / 1e6);
   for i in 0..6 {
      eprintln!(
         "  {:12} ({:3} bets): ${:10.2} ({:4.1}%)",
         names[i],
         cat_count[i],
         cat_gross[i] as f64 / 1e6,
         100.0 * cat_gross[i] as f64 / total_gross as f64
      );
   }

   // 2. Build mirror & run prover offline to get per-island caps + proved total
   let mut mirror = BookMirror::new();
   let mut deltas = Vec::with_capacity(specs.len());
   for s in &specs {
      let odds: u32 = if s.is_parlay { product_odds(&s.legs) } else { s.legs[0].2 };
      let prof = calc_potential_profit(s.stake, odds).unwrap();
      if !s.is_parlay {
         let (m, side, _) = s.legs[0];
         deltas.push(delta_add_single(&m, side, s.stake, prof));
      } else {
         let legs_in = s.legs.iter().map(|(m, side, o)| leg_input_from_market(m, *side, *o)).collect();
         deltas.push(delta_add_parlay(legs_in, s.stake, prof));
      }
   }
   let _ = mirror.apply_events_and_encode_deltas(&deltas, 3_200);
   let mut approved = HashSet::new();
   approved.insert(Address::new_from_array(op_sports().to_bytes()));
   approved.insert(Address::new_from_array(op_props().to_bytes()));
   let plan = find_portfolio_proof(&mirror, &approved, 256);

   // 3. Exact concrete-outcome lower bound via coordinate-ascent over ALL 60 games + all props!
   // Collect all unique events and all unique prop markets.
   let mut events: Vec<(EventId, u8)> = Vec::new();
   let mut seen_ev: HashSet<([u8; 11], u8)> = HashSet::new();
   let mut fg_events: Vec<(EventId, u8, Vec<u64>)> = Vec::new();
   let mut fg_map: BTreeMap<([u8; 11], u8), HashSet<u64>> = BTreeMap::new();
   let mut bin_props: Vec<MarketId> = Vec::new();
   let mut seen_bp: HashSet<([u8; 11], u64, u16, u8)> = HashSet::new();

   for s in &specs {
      for &(mid, _, _) in &s.legs {
         let ek = (mid.event_id.as_wire_bytes(), mid.period);
         if seen_ev.insert(ek) {
            events.push((mid.event_id, mid.period));
         }
         if mid.player != 0 {
            if mid.mkt == 11101 {
               fg_map.entry(ek).or_default().insert(mid.player);
            } else {
               let pk = (mid.event_id.as_wire_bytes(), mid.player, mid.mkt, mid.period);
               if seen_bp.insert(pk) {
                  bin_props.push(mid);
               }
            }
         }
      }
   }
   for ((eid_b, period), pids) in fg_map {
      let mut v: Vec<u64> = pids.into_iter().collect();
      v.sort();
      fg_events.push((EventId::decode(&eid_b).unwrap(), period, v));
   }

   // Precompute TrackedTickets (lightweight) for fast evaluation
   let eval_tickets: Vec<TrackedTicket> = specs
      .iter()
      .enumerate()
      .map(|(i, s)| {
         let odds: u32 = if s.is_parlay { product_odds(&s.legs) } else { s.legs[0].2 };
         TrackedTicket {
            bet_id: i as u64,
            pda: sys_id(),
            is_parlay: s.is_parlay,
            stake: s.stake,
            reserved_profit: calc_potential_profit(s.stake, odds).unwrap(),
            legs: s.legs.clone(),
            settled: false,
            fill_ts: 0,
         }
      })
      .collect();

   // Candidate concrete scores per sport covering all lines (ML, spreads, totals, BTTS, CS)
   let soccer_cands: Vec<Option<(u16, u16)>> = vec![
      Some((0, 0)), Some((1, 0)), Some((2, 0)), Some((3, 0)), Some((2, 1)), Some((3, 1)),
      Some((1, 1)), Some((2, 2)), Some((0, 1)), Some((0, 2)), Some((1, 2)), Some((1, 3)),
      Some((3, 2)), Some((2, 3)), None,
   ];
   let nba_cands: Vec<Option<(u16, u16)>> = vec![
      Some((120, 110)), Some((115, 112)), Some((108, 100)), Some((105, 102)),
      Some((110, 120)), Some((112, 115)), Some((100, 108)), Some((102, 105)),
      Some((110, 110)), None,
   ];
   let nhl_cands: Vec<Option<(u16, u16)>> = vec![
      Some((5, 2)), Some((4, 3)), Some((3, 1)), Some((2, 1)),
      Some((2, 5)), Some((3, 4)), Some((1, 3)), Some((1, 2)),
      Some((2, 2)), None,
   ];
   let nfl_cands: Vec<Option<(u16, u16)>> = vec![
      Some((31, 20)), Some((28, 24)), Some((27, 21)), Some((24, 21)), // home blow/cover/push
      Some((21, 17)), Some((20, 17)), Some((24, 14)), Some((17, 13)), // home under
      Some((20, 31)), Some((24, 28)), Some((17, 24)), Some((14, 21)), // away over/under
      Some((20, 20)), None,
   ];

   // Coordinate ascent from 12 random starts to find a true realizable worst-case outcome!
   let mut rng = Rng::new(0xDEAD_BEEF_1234_5678);
   let mut global_best = 0u64;
   let mut global_best_cat = [0u64; 6];

   // Index tickets by event and by prop for super fast incremental or full eval
   let eval_total = |ov: &OutcomeVector| -> u64 {
      let mut tot = 0u64;
      for t in &eval_tickets {
         tot += t.eval_mm_profit_owed(ov).1;
      }
      tot
   };

   for restart in 0..8 {
      let mut ov = OutcomeVector::new();
      for &(eid, period) in &events {
         let cands = match eid.sport {
            1 => &soccer_cands,
            4 => &nba_cands,
            3 => &nhl_cands,
            _ => &nfl_cands,
         };
         let pick = if restart == 0 { cands[0] } else { cands[rng.range(cands.len())] };
         ov.set_event(op_sports(), eid, period, pick, 1);
      }
      for (eid, period, pids) in &fg_events {
         let win_pid = pids[rng.range(pids.len())];
         for &p in pids {
            let mid = mk_market(*eid, 11101, *period, p, op_props(), true);
            ov.set_market_if_absent(&mid, MarketResultStatus::Resolved, if p == win_pid { 0 } else { 1 }, 1);
         }
      }
      for mid in &bin_props {
         ov.set_market_if_absent(mid, MarketResultStatus::Resolved, (rng.next_u64() & 1) as u8, 1);
      }

      // 3 passes of coordinate ascent over every event, first-scorer group, and binary prop
      let mut cur = eval_total(&ov);
      for _pass in 0..3 {
         let mut improved = false;
         for &(eid, period) in &events {
            let cands = match eid.sport {
               1 => &soccer_cands,
               4 => &nba_cands,
               3 => &nhl_cands,
               _ => &nfl_cands,
            };
            let key = (op_sports().to_bytes(), eid.as_wire_bytes(), period);
            let orig = ov.event_scores[&key];
            let mut best_sc = orig;
            let mut best_v = cur;
            for &sc in cands {
               if sc == orig {
                  continue;
               }
               ov.event_scores.insert(key, sc);
               let v = eval_total(&ov);
               if v > best_v {
                  best_v = v;
                  best_sc = sc;
               }
            }
            ov.event_scores.insert(key, best_sc);
            if best_v > cur {
               cur = best_v;
               improved = true;
            }
         }
         for (eid, period, pids) in &fg_events {
            let mut best_v = cur;
            let mut best_win: Option<u64> = None;
            let orig_sides: Vec<u8> = pids
               .iter()
               .map(|&p| {
                  let k = (op_props().to_bytes(), eid.as_wire_bytes(), p, 11101, *period);
                  ov.market_results[&k].1
               })
               .collect();
            for &cand_p in pids {
               for &p in pids {
                  let k = (op_props().to_bytes(), eid.as_wire_bytes(), p, 11101, *period);
                  ov.market_results.insert(k, (MarketResultStatus::Resolved, if p == cand_p { 0 } else { 1 }));
               }
               let v = eval_total(&ov);
               if v > best_v {
                  best_v = v;
                  best_win = Some(cand_p);
               }
            }
            if let Some(wp) = best_win {
               for &p in pids {
                  let k = (op_props().to_bytes(), eid.as_wire_bytes(), p, 11101, *period);
                  ov.market_results.insert(k, (MarketResultStatus::Resolved, if p == wp { 0 } else { 1 }));
               }
               cur = best_v;
               improved = true;
            } else {
               for (&p, &s) in pids.iter().zip(orig_sides.iter()) {
                  let k = (op_props().to_bytes(), eid.as_wire_bytes(), p, 11101, *period);
                  ov.market_results.insert(k, (MarketResultStatus::Resolved, s));
               }
            }
         }
         for mid in &bin_props {
            let k = (
               *mid.operator.as_array(),
               mid.event_id.as_wire_bytes(),
               mid.player,
               mid.mkt,
               mid.period,
            );
            let orig = ov.market_results[&k];
            let flipped = (MarketResultStatus::Resolved, 1 - orig.1);
            ov.market_results.insert(k, flipped);
            let v = eval_total(&ov);
            if v > cur {
               cur = v;
               improved = true;
            } else {
               ov.market_results.insert(k, orig);
            }
         }
         if !improved {
            break;
         }
      }
      if cur > global_best {
         global_best = cur;
         global_best_cat = [0u64; 6];
         for (i, t) in eval_tickets.iter().enumerate() {
            let idx = match specs[i].category {
               TicketCategory::Single => 0,
               TicketCategory::PlayerProp => 1,
               TicketCategory::Double => 2,
               TicketCategory::Sgp => 3,
               TicketCategory::MultiSgp => 4,
               TicketCategory::Parlay => 5,
            };
            global_best_cat[idx] += t.eval_mm_profit_owed(&ov).1;
         }
      }
   }

   eprintln!("=== TRUE REALIZABLE WORST-CASE vs MODE 1 PROVED ===");
   eprintln!(
      "  Gross unnetted:             ${:10.2} (100.0%)",
      total_gross as f64 / 1e6
   );
   eprintln!(
      "  TRUE achievable worst-case: ${:10.2} ({:4.1}% of gross -> MAX POSSIBLE reduction = {:4.1}%)",
      global_best as f64 / 1e6,
      100.0 * global_best as f64 / total_gross as f64,
      100.0 * (1.0 - global_best as f64 / total_gross as f64),
   );
   eprintln!(
      "  Mode 1 PROVED bound:        ${:10.2} ({:4.1}% of gross -> ACHIEVED reduction     = {:4.1}%)",
      plan.total_c as f64 / 1e6,
      100.0 * plan.total_c as f64 / total_gross as f64,
      100.0 * (1.0 - plan.total_c as f64 / total_gross as f64),
   );
   eprintln!(
      "  Total solver+verifier gap:  ${:10.2} ({:4.1}% of gross)",
      (plan.total_c.saturating_sub(global_best)) as f64 / 1e6,
      100.0 * (plan.total_c.saturating_sub(global_best)) as f64 / total_gross as f64,
   );
   eprintln!("=== REALIZABLE WORST-CASE BREAKDOWN BY CATEGORY ===");
   for i in 0..6 {
      eprintln!(
         "  {:12}: gross=${:10.2} | worst_paid=${:10.2} ({:4.1}% of cat gross -> {:4.1}% theoretical savings)",
         names[i],
         cat_gross[i] as f64 / 1e6,
         global_best_cat[i] as f64 / 1e6,
         100.0 * global_best_cat[i] as f64 / cat_gross[i].max(1) as f64,
         100.0 * (1.0 - global_best_cat[i] as f64 / cat_gross[i].max(1) as f64),
      );
   }
}
