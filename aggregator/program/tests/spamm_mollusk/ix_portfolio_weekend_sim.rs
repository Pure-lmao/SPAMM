//! Suite 4: Full Big Weekend Simulation (EPL + NBA + NFL, 24 games, Mode 1 + Mode 0 side-by-side).
//!
//! Exercises:
//! - MM1 (`portfolio_mode = 1`): ~220 tickets (singles, SGPs, First Scorer cliques, multi-game
//!   parlays with 25 duplicates collapsing into 3 `BookRow`s, cross-league parlays, 15-leg RFQ
//!   longshot, cross-operator parlays touching approved `OpProps` & unapproved `OpRogue`, 2 partial
//!   cashouts, 2 live parlay leg rollbacks continuing as `ModifiedWin`, 2 freebets, 2 boosted parlays).
//! - MM2 (`portfolio_mode = 0`): ~60 moving-line singles & SGPs using `FixedScorelineGrid` on EPL
//!   and `Dynamic2DStaircase` on NBA/NFL.
//! - Wave 1 pre-kickoff fills + MM1 Proof Cycle #1 (`>= 40%` collateral savings, `< 1_000_000` CU/tx,
//!   MM1 withdraws down to netted encumbrance).
//! - Wave 2 EPL results (incl. `0-0`, `4-2`, `.25` half-win/half-loss, and `Cancelled`) + Sunday
//!   NBA/NFL fills (incl. moving lines on MM2) + Proof Cycle #2 with mid-proof fills, partial
//!   cashouts, live rollbacks, and mixed winner/loser settles verifying exact async catch-up.
//! - Wave 3 2,000-outcome adversarial Monte Carlo check over all remaining open MM1 tickets
//!   asserting `total_winning_profit(outcome) <= proved_encumbrance` on 100% of outcomes, followed
//!   by posting the single worst-case outcome on-chain, settling 100% of winners FIRST across both
//!   MM1 and MM2 with zero `InsufficientFunds`, settling losers via 1-Result-PDA early-loss fast
//!   path, and tearing down ActiveBook, NettingPdas, and MM vaults to exact zero.

use std::collections::HashMap;

use mollusk_svm_programs_token::{associated_token, token};
use pinocchio::Address;
use solana_account::Account;
use solana_instruction::{AccountMeta, Instruction};
use solana_pubkey::Pubkey;
use zeropod::Layout;

use spamm_aggregator::{
   constants::{MAX_PROMO_ALLOWED_MMS, MAX_PROMO_ALLOWED_OPERATORS},
   helpers::{calc_potential_profit, compute_modified_parlay_settlement},
   instructions::{
      BOOSTED_FILL_RFQ_PARLAY_IX_DISCRIMINATOR, FillRfqBetIxData, FillRfqParlayCashoutIxData,
      FillRfqParlayIxData, ISSUE_BOOST_IX_DISCRIMINATOR, SETTLE_BET_IX_DISCRIMINATOR,
      SETTLE_BOOSTED_PARLAY_IX_DISCRIMINATOR,
   },
   state::{
      ACTIVE_BOOK_HEADER_LEN, ActiveBookHeader, BOOST_ACCOUNT_SEED, CashoutSnapshot,
      EVENT_STATE_DISCRIMINATOR, EVENT_STATE_HEADER_LEN, EventGameState, EventId,
      EventResultStatus, EventStateData, ISSUE_BOOST_IX_HEADER_LEN, IssueBoostIxData,
      MM_MARKET_DATA_PDA_DISCRIMINATOR, MarketId, MarketResultStatus, NettingKind,
      PORTFOLIO_MODE_GRIDS, PORTFOLIO_MODE_STREAMING, ParlayLegSettleView, account_bet::BetResult,
      evaluate_score_market, market_id_pda_seed_parts,
   },
};

use crate::common::{
   Env, FREEBET_EXPIRY, MmKeys, admin, agg_program_id,
   apply_results_to_parlay_instruction, approved_operators_set,
   assert_account_closed_or_system_empty, bet_feepayer, bet_pda_for, bet_token_ata,
   cashout_escrow_pda_for, cashout_escrow_placeholder, cashout_parlay_pda_for,
   cashout_parlay_quote_legs,
   clock_sysvar_pubkey, close_active_book_instruction, close_netting_account_instruction,
   compact_active_book_instruction, config_pda, create_netting_account_instruction,
   create_promo_issuer_ata_instruction, decode_parlay_bet, delta_add_parlay, delta_add_single,
   delta_remove_parlay, delta_remove_single_at, ensure_book_grown_for_events, event_result_pda,
   fill_rfq_bet_instruction_for, fill_rfq_parlay_cashout_instruction,
   fill_rfq_parlay_instruction_for, fill_rfq_parlay_metas_for, finalize_proof_session_instruction,
   freebet_fill_rfq_bet_instruction, freebet_fill_rfq_parlay_instruction, freebet_pda,
   init_freebet_issuer_instruction, issue_freebet_instruction, issuer_ata, issuer_auth,
   issuer_pda, leg_input_from_market, leg_input_from_market_at, market_operator, market_result_pda, mint_pubkey,
   netting_pda_for_scope, parlay_bet_pda_for, parlay_leg, parlay_legs_rfq,
   portfolio_finder::{
      BookMirror, DeltaEvent, PortfolioProofPlan, ProverInstruction, RunCycleConfig,
      derive_vault_pdas, find_portfolio_proof, ix_finalize_proof_session,
      ix_snapshot_portfolio, ix_start_island, ix_start_proof_session, ix_step_verify_tree,
      pack_tx_batches, parse_address, push_delta_sync_ixs,
   },
   post_event_result_instruction, post_market_result_instruction, read_encumbrance,
   read_netting_kind_and_peak, read_open_total_payout, read_token_balance, rent_sysvar_pubkey,
   result_pda_for_market, rfq_parlay_cashout_snapshots, rich_signer_account,
   rollback_bet_instruction, set_netting_operator_approved_instruction,
   set_vault_portfolio_mode_instruction, settle_cashout_parlay_instruction_for,
   settle_freebet_instruction_with_result, settle_freebet_parlay_instruction_with_result,
   snapshot_portfolio_instruction, sync_mode1_deltas,
   settle_parlay_instruction_for, sign_rfq_bet_quote_with_salt,
   sign_rfq_cashout_parlay_quote_with_salt, sign_rfq_parlay_quote_with_salt, system_owned_empty,
   upsert_cashout_accounts, user, user_collateral_ata,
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

   fn gen_range(&mut self, bound: usize) -> usize {
      (self.next_u64() as usize) % bound
   }
}

// ============================================================================
// Helpers: Operators, Events, Markets, Multi-MM RFQ & Settlement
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

fn op_rogue() -> Pubkey {
   Pubkey::new_from_array([0xDD; 32])
}

fn epl_event(idx: usize) -> EventId {
   EventId {
      event: 101 + idx as u64,
      league: 10,
      sport: 1,
   }
}

fn nba_event(idx: usize) -> EventId {
   EventId {
      event: 201 + idx as u64,
      league: 20,
      sport: 4,
   }
}

fn nfl_event(idx: usize) -> EventId {
   EventId {
      event: 301 + idx as u64,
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

fn boost_pda_for(boost_id: u32) -> Pubkey {
   Pubkey::find_program_address(
      &[
         BOOST_ACCOUNT_SEED,
         issuer_auth().as_ref(),
         mint_pubkey().as_ref(),
         &boost_id.to_le_bytes(),
      ],
      &agg_program_id(),
   )
   .0
}

fn issue_boost_ix(boost_id: u32, max_stake: u64, boost_bps: u32) -> Instruction {
   let parsed = IssueBoostIxData {
      boost_id,
      expiry: FREEBET_EXPIRY,
      max_stake,
      min_odds_scaled: 10_000,
      max_odds_scaled: 1_000_000,
      boost_bps,
      min_legs: 2,
      num_mms: 0,
      num_operators: 0,
      allowed_mms: [Address::default(); MAX_PROMO_ALLOWED_MMS],
      allowed_operators: [Address::default(); MAX_PROMO_ALLOWED_OPERATORS],
   };
   let mut body = vec![0u8; ISSUE_BOOST_IX_HEADER_LEN];
   parsed.write_wire(&mut body).expect("issue boost wire");
   let mut buf = vec![ISSUE_BOOST_IX_DISCRIMINATOR];
   buf.extend_from_slice(&body);
   Instruction::new_with_bytes(
      agg_program_id(),
      &buf,
      vec![
         AccountMeta::new(issuer_auth(), true),
         AccountMeta::new(issuer_pda(), false),
         AccountMeta::new_readonly(user(), false),
         AccountMeta::new(boost_pda_for(boost_id), false),
         AccountMeta::new_readonly(mint_pubkey(), false),
         AccountMeta::new_readonly(rent_sysvar_pubkey(), false),
         AccountMeta::new_readonly(sys_id(), false),
         AccountMeta::new_readonly(clock_sysvar_pubkey(), false),
      ],
   )
}

fn withdraw_for_mm_ix(keys: &MmKeys, amount: u64) -> Instruction {
   let mut data = vec![150u8];
   data.extend_from_slice(&amount.to_le_bytes());
   Instruction::new_with_bytes(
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
   )
}

fn close_mm_mint_vault_ix(keys: &MmKeys) -> Instruction {
   Instruction::new_with_bytes(
      agg_program_id(),
      &[5u8],
      vec![
         AccountMeta::new(keys.admin, true),
         AccountMeta::new(keys.admin, false),
         AccountMeta::new_readonly(keys.program_id, false),
         AccountMeta::new_readonly(keys.config, false),
         AccountMeta::new_readonly(config_pda(), false),
         AccountMeta::new(keys.encumbrance(), false),
         AccountMeta::new(keys.liability_ata(), false),
         AccountMeta::new(keys.collateral_ata(), false),
         AccountMeta::new_readonly(mint_pubkey(), false),
         AccountMeta::new_readonly(token::ID, false),
         AccountMeta::new_readonly(associated_token::ID, false),
         AccountMeta::new_readonly(sys_id(), false),
         AccountMeta::new(keys.mm_info(), false),
         AccountMeta::new(keys.active_book_rows(), false),
         AccountMeta::new(keys.active_book_legs(), false),
         AccountMeta::new(keys.proof_session(), false),
         AccountMeta::new(keys.delta_stage(), false),
      ],
   )
}

fn ensure_mm_market_initialized(env: &mut Env, mm: &MmKeys, mid: &MarketId) {
   let e_wire = mid.event_id.as_wire_bytes();
   let (es_pk, es_bump) =
      Pubkey::find_program_address(&[b"event_state", e_wire.as_slice()], &mm.program_id);
   if env.get_account(&es_pk).map(|a| a.data.is_empty()).unwrap_or(true) {
      let mut es_data = vec![0u8; EVENT_STATE_HEADER_LEN];
      let es = EventStateData {
         discriminator: EVENT_STATE_DISCRIMINATOR,
         bump: es_bump,
         event_id: mid.event_id,
         sequence: 1,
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
   let w = crate::common::market_id_wire_bytes(mid);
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
   let acct = env.get_account(&clock_sysvar_pubkey());
   match acct {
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

fn fill_rfq_single_for_mm(
   env: &mut Env,
   mm: &MmKeys,
   bet_id: u64,
   mid: MarketId,
   side: u8,
   stake: u64,
   odds: u32,
   netting_pda: Pubkey,
) -> (Pubkey, Pubkey, u64) {
   let expiry: u64 = next_rfq_expiry(env);
   let seq = if crate::common::test_market_is_pregame(&mid) { 1 } else { 2 };
   let gs = EventGameState::zeroed();
   let bet = bet_pda_for(&user(), bet_id);
   let bat = bet_token_ata(&bet);
   env.upsert(bet, system_owned_empty());
   ensure_mm_market_initialized(env, mm, &mid);
   let ix_data = FillRfqBetIxData {
      bet_id,
      market_id: mid,
      side,
      amount: stake,
      max_stake: stake * 2,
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
      stake * 2,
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
      netting_pda,
   ));
   assert!(res.program_result.is_ok(), "fill_rfq_single {bet_id} failed: {:?}", res);
   let profit = calc_potential_profit(stake, odds).expect("profit");
   (bet, bat, profit)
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

fn fill_rfq_parlay_for_mm(
   env: &mut Env,
   mm: &MmKeys,
   bet_id: u64,
   legs: &[(MarketId, u8, u32)],
   stake: u64,
   netting_pda: Pubkey,
) -> (Pubkey, Pubkey, u64, u32) {
   let expiry: u64 = next_rfq_expiry(env);
   let combined = product_odds(legs);
   let gs = EventGameState::zeroed();
   let quoted: Vec<_> = legs
      .iter()
      .map(|(m, s, o)| {
         let seq = if crate::common::test_market_is_pregame(m) { 1 } else { 2 };
         parlay_leg(*m, *s, seq, gs).with_odds(*o)
      })
      .collect();
   let table = parlay_legs_rfq(&quoted);
   let n = legs.len() as u8;
   let sig = sign_rfq_parlay_quote_with_salt(
      &user(),
      &mm.program_id,
      bet_id,
      n,
      &table[..legs.len()],
      stake * 2,
      combined,
      expiry,
      bet_id,
   );
   let bet = parlay_bet_pda_for(&user(), bet_id);
   let bat = bet_token_ata(&bet);
   env.upsert(bet, system_owned_empty());
   let ix_data = FillRfqParlayIxData {
      is_negated: false,
      bet_id,
      amount: stake,
      max_stake: stake * 2,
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
      netting_pda,
   ));
   assert!(res.program_result.is_ok(), "fill_rfq_parlay {bet_id} failed: {:?}", res);
   let profit = calc_potential_profit(stake, combined).expect("profit");
   (bet, bat, profit, combined)
}

fn fill_boosted_rfq_parlay_mm1(
   env: &mut Env,
   mm1: &MmKeys,
   boost_id: u32,
   bet_id: u64,
   legs: &[(MarketId, u8, u32)],
   stake: u64,
) -> (Pubkey, Pubkey, u64, u32) {
   let expiry: u64 = next_rfq_expiry(env);
   let combined = product_odds(legs);
   let gs = EventGameState::zeroed();
   let quoted: Vec<_> = legs
      .iter()
      .map(|(m, s, o)| {
         let seq = if crate::common::test_market_is_pregame(m) { 1 } else { 2 };
         parlay_leg(*m, *s, seq, gs).with_odds(*o)
      })
      .collect();
   let table = parlay_legs_rfq(&quoted);
   let n = legs.len() as u8;
   let sig = sign_rfq_parlay_quote_with_salt(
      &user(),
      &mm1.program_id,
      bet_id,
      n,
      &table[..legs.len()],
      stake * 2,
      combined,
      expiry,
      bet_id,
   );
   let bet = parlay_bet_pda_for(&user(), bet_id);
   let bat = bet_token_ata(&bet);
   env.upsert(bet, system_owned_empty());
   let ix_data = FillRfqParlayIxData {
      is_negated: false,
      bet_id,
      amount: stake,
      max_stake: stake * 2,
      odds_scaled: combined,
      offer_expiry: expiry,
      maker_salt: bet_id,
      num_legs: n,
      legs: Box::new(table),
   };
   let mut wire = vec![0u8; FillRfqParlayIxData::wire_len(legs.len())];
   ix_data
      .write_wire_with_signature(&sig, &mut wire)
      .expect("boosted rfq parlay wire");
   let mut data = Vec::with_capacity(5 + wire.len());
   data.push(BOOSTED_FILL_RFQ_PARLAY_IX_DISCRIMINATOR);
   data.extend_from_slice(&boost_id.to_le_bytes());
   data.extend_from_slice(&wire);
   let mut metas = fill_rfq_parlay_metas_for(mm1, bet, sys_id());
   metas.splice(
      4..4,
      [
         AccountMeta::new_readonly(issuer_pda(), false),
         AccountMeta::new_readonly(issuer_ata(), false),
         AccountMeta::new(boost_pda_for(boost_id), false),
      ],
   );
   let res = env.run_ix(Instruction::new_with_bytes(agg_program_id(), &data, metas));
   assert!(res.program_result.is_ok(), "boosted_fill_rfq_parlay {bet_id} failed: {:?}", res);
   let profit = calc_potential_profit(stake, combined).expect("profit");
   (bet, bat, profit, combined)
}

fn settle_bet_for_mm_ix(
   mm: &MmKeys,
   bet_pda: Pubkey,
   bet_id: u64,
   result_pda: Pubkey,
   netting_pda: Pubkey,
) -> Instruction {
   let netting_meta = if netting_pda == sys_id() {
      AccountMeta::new_readonly(sys_id(), false)
   } else {
      AccountMeta::new(netting_pda, false)
   };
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
         AccountMeta::new_readonly(sys_id(), false),
         AccountMeta::new_readonly(mm.program_id, false),
         AccountMeta::new_readonly(mm.config, false),
         AccountMeta::new(mm.encumbrance(), false),
         AccountMeta::new(mm.liability_ata(), false),
         netting_meta,
      ],
   )
}

fn settle_boosted_parlay_mm1_ix(
   mm1: &MmKeys,
   boost_id: u32,
   bet_pda: Pubkey,
   early_loss: Option<(Pubkey, u8)>,
) -> Instruction {
   let mut data = vec![SETTLE_BOOSTED_PARLAY_IX_DISCRIMINATOR];
   let early_pda = match early_loss {
      Some((rp, idx)) => {
         data.push(idx);
         rp
      }
      None => sys_id(),
   };
   Instruction::new_with_bytes(
      agg_program_id(),
      &data,
      vec![
         AccountMeta::new(user(), true),
         AccountMeta::new(bet_pda, false),
         AccountMeta::new(bet_feepayer(), false),
         AccountMeta::new_readonly(user(), false),
         AccountMeta::new(user_collateral_ata(), false),
         AccountMeta::new(issuer_auth(), false),
         AccountMeta::new(issuer_pda(), false),
         AccountMeta::new(issuer_ata(), false),
         AccountMeta::new(boost_pda_for(boost_id), false),
         AccountMeta::new_readonly(config_pda(), false),
         AccountMeta::new_readonly(agg_program_id(), false),
         AccountMeta::new_readonly(mint_pubkey(), false),
         AccountMeta::new_readonly(token::ID, false),
         AccountMeta::new_readonly(clock_sysvar_pubkey(), false),
         AccountMeta::new_readonly(mm1.program_id, false),
         AccountMeta::new_readonly(mm1.config, false),
         AccountMeta::new(mm1.encumbrance(), false),
         AccountMeta::new(mm1.liability_ata(), false),
         AccountMeta::new_readonly(sys_id(), false),
         AccountMeta::new_readonly(early_pda, false),
      ],
   )
}

// ============================================================================
// Outcome Model & Exact Off-Chain Ticket Evaluator (for 2,000-Outcome Audit)
// ============================================================================

#[derive(Clone)]
struct OutcomeVector {
   event_scores: HashMap<([u8; 32], [u8; 11], u8), Option<(u16, u16)>>,
   market_results: HashMap<([u8; 32], [u8; 11], u64, u16, u8), (MarketResultStatus, u8)>,
}

impl OutcomeVector {
   fn grade_leg(&self, mid: &MarketId, side: u8) -> BetResult {
      let op_b = *mid.operator.as_array();
      let eid_b = mid.event_id.as_wire_bytes();
      if mid.player == 0 && !(mid.event_id.sport == 1 && mid.mkt == 0) {
         match self.event_scores.get(&(op_b, eid_b, mid.period)) {
            Some(None) => BetResult::Cancelled,
            Some(Some((h, a))) => evaluate_score_market(mid.mkt, side, *h, *a).expect("eval score"),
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

#[derive(Clone, Copy, Eq, PartialEq)]
enum TicketPromo {
   Regular,
   Freebet(u32),
   Boost(u32),
}

#[derive(Clone)]
struct TrackedTicket {
   bet_id: u64,
   mm_is_mode1: bool,
   pda: Pubkey,
   netting_pda: Pubkey,
   is_parlay: bool,
   promo: TicketPromo,
   stake: u64,
   reserved_profit: u64,
   legs: Vec<(MarketId, u8, u32)>,
   rolled_back_legs: Vec<usize>,
   settled: bool,
   /// Self-cashout slice held by MM1 (`co_pda, co_ata, co_stake, co_profit`).
   cashout_child: Option<(Pubkey, Pubkey, u64, u64)>,
   cashout_settled: bool,
   /// Clock at fill time; live legs derive their rollback deadline from it.
   fill_ts: u64,
}

impl TrackedTicket {
   fn is_epl_only(&self) -> bool {
      self.legs.iter().all(|(m, _, _)| m.event_id.sport == 1)
   }

   /// Profit MM1 actually pays out to the user (note: self-cashed-out slice pays 0 net profit out).
   /// Total payout (stake + profit) the MM liability ATA owes this ticket under ¤ov¤.
   fn eval_mm_payout_owed(&self, ov: &OutcomeVector) -> (BetResult, u64, Option<usize>) {
      let effective_stake = match self.cashout_child {
         Some((_, _, co_s, _)) => self.stake - co_s,
         None => self.stake,
      };
      let effective_profit = match self.cashout_child {
         Some((_, _, _, co_p)) => self.reserved_profit - co_p,
         None => self.reserved_profit,
      };
      if !self.is_parlay {
         let (mid, side, _) = self.legs[0];
         let r = ov.grade_leg(&mid, side);
         let p = match r {
            BetResult::Won => effective_stake + effective_profit,
            BetResult::HalfWon => effective_stake + effective_profit / 2,
            BetResult::Lost => 0,
            BetResult::HalfLost => effective_stake / 2,
            _ => effective_stake,
         };
         return (r, p, if r == BetResult::Lost { Some(0) } else { None });
      }

      let mut leg_views = Vec::with_capacity(self.legs.len());
      let mut any_lost = None;
      let mut all_won = true;
      let mut all_void = true;
      for (i, &(mid, side, odds)) in self.legs.iter().enumerate() {
         let r = if self.rolled_back_legs.contains(&i) {
            BetResult::RolledBack
         } else {
            ov.grade_leg(&mid, side)
         };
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
         return (BetResult::Cancelled, effective_stake, None);
      }
      if all_won {
         return (BetResult::Won, effective_stake + effective_profit, None);
      }
      let (ret, _) =
         compute_modified_parlay_settlement(effective_stake, self.legs.len(), &leg_views)
            .expect("mod parlay settle");
      (BetResult::ModifiedWin, ret.min(effective_stake + effective_profit), None)
   }

   /// Mirror legs as currently keyed on chain: live legs carry the fill-time rollback deadline,
   /// rolled-back legs carry ¤u64::MAX¤.
   fn legs_in(&self) -> Vec<crate::common::portfolio_finder::MirrorLegInput> {
      self.legs
         .iter()
         .enumerate()
         .map(|(i, (m, s, o))| {
            let mut l = leg_input_from_market_at(m, *s, *o, self.fill_ts);
            if self.rolled_back_legs.contains(&i) {
               l.rollback_deadline = u64::MAX;
            }
            l
         })
         .collect()
   }

   fn remove_deltas(&self) -> Vec<DeltaEvent> {
      if !self.is_parlay {
         let (m, s, _) = self.legs[0];
         return vec![delta_remove_single_at(&m, s, self.stake, self.reserved_profit, self.fill_ts)];
      }
      let legs_in = self.legs_in();
      match self.cashout_child {
         Some((_, _, co_s, co_p)) => vec![
            delta_remove_parlay(legs_in.clone(), self.stake - co_s, self.reserved_profit - co_p),
            delta_remove_parlay(legs_in, co_s, co_p),
         ],
         None => vec![delta_remove_parlay(legs_in, self.stake, self.reserved_profit)],
      }
   }
}

fn post_outcome_to_chain(
   env: &mut Env,
   ov: &OutcomeVector,
   posted_events: &mut HashMap<([u8; 32], [u8; 11], u8), Pubkey>,
   posted_mkts: &mut HashMap<([u8; 32], [u8; 11], u64, u16, u8), Pubkey>,
   filter_sport: Option<u8>,
) {
   for (&(op_b, eid_b, period), &score_opt) in &ov.event_scores {
      let eid = EventId::decode(&eid_b).expect("decode eid");
      if let Some(s) = filter_sport {
         if eid.sport != s {
            continue;
         }
      }
      if posted_events.contains_key(&(op_b, eid_b, period)) {
         continue;
      }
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
      assert!(res.program_result.is_ok(), "post_event_result event={} failed: {:?}", eid.event, res);
      posted_events.insert((op_b, eid_b, period), pda);
   }

   for (&(op_b, eid_b, player, mkt, period), &(status, win_side)) in &ov.market_results {
      let eid = EventId::decode(&eid_b).expect("decode eid");
      if let Some(s) = filter_sport {
         if eid.sport != s {
            continue;
         }
      }
      if posted_mkts.contains_key(&(op_b, eid_b, player, mkt, period)) {
         continue;
      }
      let op = Pubkey::new_from_array(op_b);
      let mid = mk_market(eid, mkt, period, player, op, true);
      let pda = market_result_pda(&mid);
      env.upsert(pda, system_owned_empty());
      let res = env.run_ix(post_market_result_instruction(admin(), &mid, status, win_side));
      assert!(res.program_result.is_ok(), "post_market_result failed: {:?}", res);
      posted_mkts.insert((op_b, eid_b, player, mkt, period), pda);
   }
}

fn stamp_parlay_legs(env: &mut Env, target_pda: Pubkey, legs: &[(MarketId, u8, u32)], skip: &[usize]) {
   let mut indices: Vec<u8> = Vec::new();
   let mut pdas: Vec<Pubkey> = Vec::new();
   for (i, (mid, _, _)) in legs.iter().enumerate() {
      if skip.contains(&i) {
         continue;
      }
      indices.push(i as u8);
      pdas.push(result_pda_for_market(mid));
   }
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

fn settle_tracked_ticket(
   env: &mut Env,
   mm1: &MmKeys,
   mm2: &MmKeys,
   t: &mut TrackedTicket,
   ov: &OutcomeVector,
) {
   assert!(!t.settled);
   let mm = if t.mm_is_mode1 { mm1 } else { mm2 };
   let (res_kind, _owed, early_loss_idx) = t.eval_mm_payout_owed(ov);

   if !t.is_parlay {
      let (mid, _, _) = t.legs[0];
      let rp = result_pda_for_market(&mid);
      let ix = match t.promo {
         TicketPromo::Freebet(fb_id) => {
            settle_freebet_instruction_with_result(t.pda, fb_id, rp)
         }
         _ => settle_bet_for_mm_ix(mm, t.pda, t.bet_id, rp, t.netting_pda),
      };
      let r = env.run_ix(ix);
      assert!(
         r.program_result.is_ok(),
         "settle single bet {} (mm1={}) failed: {:?}",
         t.bet_id,
         t.mm_is_mode1,
         r
      );
      t.settled = true;
      return;
   }

   // Parlay: if early loss, use the 1-Result-PDA early-loss fast path!
   let early_arg = if res_kind == BetResult::Lost {
      let idx = early_loss_idx.expect("losing leg idx");
      let rp = result_pda_for_market(&t.legs[idx].0);
      Some((rp, idx as u8))
   } else {
      stamp_parlay_legs(env, t.pda, &t.legs, &t.rolled_back_legs);
      None
   };

   let ix = match t.promo {
      TicketPromo::Freebet(fb_id) => settle_freebet_parlay_instruction_with_result(
         t.pda,
         fb_id,
         early_arg.map(|(rp, _)| rp).unwrap_or_else(sys_id),
         early_arg.map(|(_, idx)| idx),
      ),
      TicketPromo::Boost(b_id) => settle_boosted_parlay_mm1_ix(mm1, b_id, t.pda, early_arg),
      TicketPromo::Regular => settle_parlay_instruction_for(
         mm,
         t.pda,
         t.bet_id,
         t.netting_pda,
         early_arg.map(|(rp, _)| rp).unwrap_or_else(sys_id),
         early_arg.map(|(_, idx)| idx),
      ),
   };
   let r = env.run_ix(ix);
   assert!(
      r.program_result.is_ok(),
      "settle parlay bet {} (mm1={}, res={}) failed: {:?}",
      t.bet_id,
      t.mm_is_mode1,
      res_kind as u8,
      r
   );

   // Settle any partial self-cashout slice right alongside its parent.
   if let Some((co_pda, _co_ata, _, _)) = t.cashout_child {
      if !t.cashout_settled {
         if early_arg.is_none() {
            stamp_parlay_legs(env, co_pda, &t.legs, &t.rolled_back_legs);
         }
         let co_res = env.run_ix(settle_cashout_parlay_instruction_for(
            mm1,
            mm1,
            co_pda,
            t.bet_id,
            sys_id(),
            early_arg.map(|(rp, _)| rp).unwrap_or_else(sys_id),
            early_arg.map(|(_, idx)| idx),
         ));
         assert!(
            co_res.program_result.is_ok(),
            "settle cashout child for bet {} failed: {:?}",
            t.bet_id,
            co_res
         );
         t.cashout_settled = true;
      }
   }

   t.settled = true;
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

/// Run a Mode 1 proof cycle using V1 (4 KB) + CU-aware multi-instruction tx batching, verifying
/// every bundled transaction fits strictly within V1 wire size (`<= 4,096 B`) and CU (`< 1.3M`).
fn run_proof_cycle_checked(
   env: &mut Env,
   keys: &MmKeys,
   mirror: &mut BookMirror,
   new_events: &[DeltaEvent],
) -> (PortfolioProofPlan, usize, u64) {
   ensure_book_grown_for_events(env, keys.admin, keys, mirror, new_events, false);

   let cfg = RunCycleConfig::v1();
   let prog_addr = pinocchio::Address::new_from_array(agg_program_id().to_bytes());
   let mm_addr = pinocchio::Address::new_from_array(keys.program_id.to_bytes());
   let mint_addr = pinocchio::Address::new_from_array(mint_pubkey().to_bytes());
   let auth_addr = pinocchio::Address::new_from_array(keys.admin.to_bytes());
   let pdas = derive_vault_pdas(&prog_addr, &mm_addr, &mint_addr);

   let mut weighted_ixs: Vec<(ProverInstruction, u64)> = Vec::new();
   weighted_ixs.push((ix_snapshot_portfolio(&pdas, &auth_addr), 10_000));

   let delta_chunks =
      mirror.apply_events_and_encode_deltas(new_events, cfg.max_delta_chunk_bytes);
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
      let start_island_cu = 8_000 + (island.global_rows.len() as u64) * 40;
      weighted_ixs.push((
         ix_start_island(&pdas, &auth_addr, &island.encode_start_island()),
         start_island_cu,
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
      assert!(
         res.program_result.is_ok(),
         "V1 tx batch {} failed: {:?}",
         batch.label,
         res
      );
      assert!(
         res.compute_units_consumed < 1_300_000,
         "V1 tx batch {} exceeded 1.3M CU: {}",
         batch.label,
         res.compute_units_consumed
      );
      tx_count += 1;
      total_cu += res.compute_units_consumed;
   }

   (plan, tx_count, total_cu)
}

// ============================================================================
// Full Weekend Simulation Test
// ============================================================================

#[test]
#[ignore = "heavy weekend simulation; run explicitly with -- --ignored --nocapture"]
fn weekend_sim_24_games_mode1_and_mode0_full_lifecycle() {
   let mut env = Env::new();
   env.bootstrap_mm_with_markets(&[]);
   let mm1 = MmKeys::default_mm();
   let mm2 = MmKeys::extra(1);
   env.bootstrap_extra_mm(&mm2, &[]);

   // Fund user and both MMs generously for full weekend volume.
   env.patch_spl_token_balance(user_collateral_ata(), 100_000_000_000);
   env.patch_spl_token_balance(mm1.collateral_ata(), 100_000_000_000);
   env.patch_spl_token_balance(mm2.collateral_ata(), 100_000_000_000);

   // Approve OpSports + OpProps for netting; leave OpRogue unapproved!
   env.upsert(op_props(), rich_signer_account());
   env.upsert(op_rogue(), rich_signer_account());
   env.approve_netting_operator(op_sports(), true);
   assert!(env
      .run_ix(set_netting_operator_approved_instruction(admin(), op_props(), true))
      .program_result
      .is_ok());

   // Switch MM1 -> Mode 1 Streaming Portfolio; keep MM2 -> Mode 0 Grids/Staircases.
   env.upsert(mm1.active_book_rows(), system_owned_empty());
   assert!(env
      .run_ix(set_vault_portfolio_mode_instruction(&mm1, PORTFOLIO_MODE_STREAMING))
      .program_result
      .is_ok());

   // Init Promo Issuer (for 2 freebets + 2 boosted parlays).
   env.upsert(issuer_auth(), rich_signer_account());
   env.upsert(issuer_pda(), system_owned_empty());
   env.upsert(issuer_ata(), system_owned_empty());
   assert!(env.run_ix(init_freebet_issuer_instruction()).program_result.is_ok());
   assert!(env.run_ix(create_promo_issuer_ata_instruction()).program_result.is_ok());
   env.patch_spl_token_balance(issuer_ata(), 5_000_000_000);

   // Create Mode 0 NettingPdas on MM2: 4 EPL FixedScorelineGrid + 4 NBA & 4 NFL Dynamic2DStaircase.
   let mut mm2_netting_pdas: Vec<(EventId, u8, Pubkey)> = Vec::new();
   for i in 0..4 {
      let eid = epl_event(i);
      let np = netting_pda_for_scope(&mm2.program_id, &eid, 1, &op_sports(), &mint_pubkey());
      env.upsert(np, system_owned_empty());
      assert!(env
         .run_ix(create_netting_account_instruction(
            &mm2,
            &eid,
            1,
            op_sports(),
            mint_pubkey(),
            NettingKind::FixedScorelineGrid,
         ))
         .program_result
         .is_ok());
      mm2_netting_pdas.push((eid, 1, np));
   }
   for i in 0..4 {
      let eid = nba_event(i);
      let np = netting_pda_for_scope(&mm2.program_id, &eid, 0, &op_sports(), &mint_pubkey());
      env.upsert(np, system_owned_empty());
      assert!(env
         .run_ix(create_netting_account_instruction(
            &mm2,
            &eid,
            0,
            op_sports(),
            mint_pubkey(),
            NettingKind::Dynamic2DStaircase,
         ))
         .program_result
         .is_ok());
      mm2_netting_pdas.push((eid, 0, np));
   }
   for i in 0..4 {
      let eid = nfl_event(i);
      let np = netting_pda_for_scope(&mm2.program_id, &eid, 0, &op_sports(), &mint_pubkey());
      env.upsert(np, system_owned_empty());
      assert!(env
         .run_ix(create_netting_account_instruction(
            &mm2,
            &eid,
            0,
            op_sports(),
            mint_pubkey(),
            NettingKind::Dynamic2DStaircase,
         ))
         .program_result
         .is_ok());
      mm2_netting_pdas.push((eid, 0, np));
   }

   let mut rng = Rng::new(0x5A70_501A_2026_0001);
   let mut next_bet_id = 10_000u64;
   let mut tickets: Vec<TrackedTicket> = Vec::new();
   let mut mm1_pending_deltas: Vec<DeltaEvent> = Vec::new();
   let mut mm2_gross_wave1 = 0u64; // total payout (stake + profit), the same terms encumbrance is reserved in

   // =========================================================================
   // WAVE 1 — Saturday Pre-Kickoff Fills (MM1 ~165 tickets, MM2 52 tickets)
   // =========================================================================

   // 1A. MM1 EPL balanced singles (1X2, OU 2.5, BTTS, plus .25 lines on EPL #4).
   for i in 0..8 {
      let eid = epl_event(i);
      let m_1x2 = mk_market(eid, 1, 1, 0, op_sports(), true);
      let m_ou25 = mk_market(eid, 1005, 1, 0, op_sports(), true);
      let m_btts = mk_market(eid, 4, 1, 0, op_sports(), true);
      let m_ou225 = mk_market(eid, 59, 1, 0, op_sports(), true);
      let m_ah_q = mk_market(eid, 399, 1, 0, op_sports(), true);

      for (mid, side, odds) in [
         (m_1x2, 0u8, 22_000u32),
         (m_1x2, 1, 30_000),
         (m_1x2, 2, 32_000),
         (m_ou25, 0, 19_000),
         (m_ou25, 1, 19_500),
         (m_btts, 0, 18_500),
         (m_btts, 1, 20_000),
      ] {
         let stake = 25_000_000 + (rng.gen_range(4) as u64) * 5_000_000;
         let bid = next_bet_id;
         next_bet_id += 1;
         let (pda, _ata, prof) =
            fill_rfq_single_for_mm(&mut env, &mm1, bid, mid, side, stake, odds, sys_id());
         mm1_pending_deltas.push(delta_add_single(&mid, side, stake, prof));
         tickets.push(TrackedTicket {
            bet_id: bid,
            mm_is_mode1: true,
            pda,
            netting_pda: sys_id(),
            is_parlay: false,
            promo: TicketPromo::Regular,
            stake,
            reserved_profit: prof,
            legs: vec![(mid, side, odds)],
            rolled_back_legs: vec![],
            settled: false,
            cashout_child: None,
            cashout_settled: false,
            fill_ts: 0,
         });
      }
      if i == 4 {
         for (mid, side) in [(m_ou225, 0), (m_ou225, 1), (m_ah_q, 0), (m_ah_q, 1)] {
            let bid = next_bet_id;
            next_bet_id += 1;
            let (pda, _ata, prof) =
               fill_rfq_single_for_mm(&mut env, &mm1, bid, mid, side, 20_000_000, 20_000, sys_id());
            mm1_pending_deltas.push(delta_add_single(&mid, side, 20_000_000, prof));
            tickets.push(TrackedTicket {
               bet_id: bid,
               mm_is_mode1: true,
               pda,
               netting_pda: sys_id(),
               is_parlay: false,
               promo: TicketPromo::Regular,
               stake: 20_000_000,
               reserved_profit: prof,
               legs: vec![(mid, side, 20_000)],
               rolled_back_legs: vec![],
               settled: false,
               cashout_child: None,
               cashout_settled: false,
               fill_ts: 0,
            });
         }
      }
   }

   // 1B. Marquee EPL #0: 6 First Goalscorer (`11101`) SGPs + CS 2-1 + Draw&Under SGP.
   {
      let eid0 = epl_event(0);
      let m_1x2 = mk_market(eid0, 1, 1, 0, op_sports(), true);
      let m_ou25 = mk_market(eid0, 1005, 1, 0, op_sports(), true);
      let m_cs21 = mk_market(eid0, 10201, 1, 0, op_sports(), true);
      for p in 1u64..=6 {
         let m_fg = mk_market(eid0, 11101, 1, p, op_props(), true);
         let legs = vec![(m_1x2, 0, 20_000), (m_fg, 0, 35_000)];
         let bid = next_bet_id;
         next_bet_id += 1;
         let (pda, _ata, prof, _) =
            fill_rfq_parlay_for_mm(&mut env, &mm1, bid, &legs, 10_000_000, sys_id());
         mm1_pending_deltas.push(delta_add_parlay(
            legs.iter().map(|(m, s, o)| leg_input_from_market(m, *s, *o)).collect(),
            10_000_000,
            prof,
         ));
         tickets.push(TrackedTicket {
            bet_id: bid,
            mm_is_mode1: true,
            pda,
            netting_pda: sys_id(),
            is_parlay: true,
            promo: TicketPromo::Regular,
            stake: 10_000_000,
            reserved_profit: prof,
            legs,
            rolled_back_legs: vec![],
            settled: false,
            cashout_child: None,
            cashout_settled: false,
            fill_ts: 0,
         });
      }
      let bid_cs = next_bet_id;
      next_bet_id += 1;
      let (pda, _ata, prof) =
         fill_rfq_single_for_mm(&mut env, &mm1, bid_cs, m_cs21, 0, 15_000_000, 80_000, sys_id());
      mm1_pending_deltas.push(delta_add_single(&m_cs21, 0, 15_000_000, prof));
      tickets.push(TrackedTicket {
         bet_id: bid_cs,
         mm_is_mode1: true,
         pda,
         netting_pda: sys_id(),
         is_parlay: false,
         promo: TicketPromo::Regular,
         stake: 15_000_000,
         reserved_profit: prof,
         legs: vec![(m_cs21, 0, 80_000)],
         rolled_back_legs: vec![],
         settled: false,
         cashout_child: None,
         cashout_settled: false,
         fill_ts: 0,
      });

      let sgp_legs = vec![(m_1x2, 2, 30_000), (m_ou25, 1, 18_000)];
      let bid_du = next_bet_id;
      next_bet_id += 1;
      let (pda, _ata, prof, _) =
         fill_rfq_parlay_for_mm(&mut env, &mm1, bid_du, &sgp_legs, 15_000_000, sys_id());
      mm1_pending_deltas.push(delta_add_parlay(
         sgp_legs.iter().map(|(m, s, o)| leg_input_from_market(m, *s, *o)).collect(),
         15_000_000,
         prof,
      ));
      tickets.push(TrackedTicket {
         bet_id: bid_du,
         mm_is_mode1: true,
         pda,
         netting_pda: sys_id(),
         is_parlay: true,
         promo: TicketPromo::Regular,
         stake: 15_000_000,
         reserved_profit: prof,
         legs: sgp_legs,
         rolled_back_legs: vec![],
         settled: false,
         cashout_child: None,
         cashout_settled: false,
         fill_ts: 0,
      });
   }

   // 1C. 25 duplicated popular 3-leg EPL parlays (collapsing into 3 BookRows!).
   let pop_templates = [
      vec![
         (mk_market(epl_event(0), 1, 1, 0, op_sports(), true), 0u8, 20_000u32),
         (mk_market(epl_event(1), 1, 1, 0, op_sports(), true), 1, 22_000),
         (mk_market(epl_event(2), 1005, 1, 0, op_sports(), true), 1, 18_000),
      ],
      vec![
         (mk_market(epl_event(0), 1, 1, 0, op_sports(), true), 1, 28_000),
         (mk_market(epl_event(1), 1, 1, 0, op_sports(), true), 0, 20_000),
         (mk_market(epl_event(2), 1005, 1, 0, op_sports(), true), 0, 19_000),
      ],
      vec![
         (mk_market(epl_event(3), 4, 1, 0, op_sports(), true), 0, 18_000),
         (mk_market(epl_event(5), 1, 1, 0, op_sports(), true), 0, 17_000),
         (mk_market(epl_event(7), 1, 1, 0, op_sports(), true), 0, 21_000), // EPL #7 Cancelled!
      ],
   ];
   for d in 0..25 {
      let legs = pop_templates[d % 3].clone();
      let bid = next_bet_id;
      next_bet_id += 1;
      let (pda, _ata, prof, _) =
         fill_rfq_parlay_for_mm(&mut env, &mm1, bid, &legs, 5_000_000, sys_id());
      mm1_pending_deltas.push(delta_add_parlay(
         legs.iter().map(|(m, s, o)| leg_input_from_market(m, *s, *o)).collect(),
         5_000_000,
         prof,
      ));
      tickets.push(TrackedTicket {
         bet_id: bid,
         mm_is_mode1: true,
         pda,
         netting_pda: sys_id(),
         is_parlay: true,
         promo: TicketPromo::Regular,
         stake: 5_000_000,
         reserved_profit: prof,
         legs,
         rolled_back_legs: vec![],
         settled: false,
         cashout_child: None,
         cashout_settled: false,
         fill_ts: 0,
      });
   }

   // 1D. Balanced 4-game NBA ML binary parlays (all 16 combos on NBA 0..4!).
   for mask in 0u8..16 {
      let legs: Vec<(MarketId, u8, u32)> = (0..4)
         .map(|g| (mk_market(nba_event(g), 0, 0, 0, op_sports(), true), (mask >> g) & 1, 20_000))
         .collect();
      let bid = next_bet_id;
      next_bet_id += 1;
      let (pda, _ata, prof, _) =
         fill_rfq_parlay_for_mm(&mut env, &mm1, bid, &legs, 10_000_000, sys_id());
      mm1_pending_deltas.push(delta_add_parlay(
         legs.iter().map(|(m, s, o)| leg_input_from_market(m, *s, *o)).collect(),
         10_000_000,
         prof,
      ));
      tickets.push(TrackedTicket {
         bet_id: bid,
         mm_is_mode1: true,
         pda,
         netting_pda: sys_id(),
         is_parlay: true,
         promo: TicketPromo::Regular,
         stake: 10_000_000,
         reserved_profit: prof,
         legs,
         rolled_back_legs: vec![],
         settled: false,
         cashout_child: None,
         cashout_settled: false,
         fill_ts: 0,
      });
   }

   // 1E. Balanced 4-game NFL Spread -3.5 (`193`) parlays (all 16 combos on NFL 0..4!).
   for mask in 0u8..16 {
      let legs: Vec<(MarketId, u8, u32)> = (0..4)
         .map(|g| (mk_market(nfl_event(g), 193, 0, 0, op_sports(), true), (mask >> g) & 1, 19_000))
         .collect();
      let bid = next_bet_id;
      next_bet_id += 1;
      let (pda, _ata, prof, _) =
         fill_rfq_parlay_for_mm(&mut env, &mm1, bid, &legs, 10_000_000, sys_id());
      mm1_pending_deltas.push(delta_add_parlay(
         legs.iter().map(|(m, s, o)| leg_input_from_market(m, *s, *o)).collect(),
         10_000_000,
         prof,
      ));
      tickets.push(TrackedTicket {
         bet_id: bid,
         mm_is_mode1: true,
         pda,
         netting_pda: sys_id(),
         is_parlay: true,
         promo: TicketPromo::Regular,
         stake: 10_000_000,
         reserved_profit: prof,
         legs,
         rolled_back_legs: vec![],
         settled: false,
         cashout_child: None,
         cashout_settled: false,
         fill_ts: 0,
      });
   }

   // 1F. Cross-league parlays (EPL + NBA + NFL), 15-leg RFQ longshot, 5 OpRogue singles, 5 cross-op parlays.
   for c in 0..10 {
      let side_e = (c % 2) as u8;
      let side_b = ((c / 2) % 2) as u8;
      let side_f = ((c / 4) % 2) as u8;
      let legs = vec![
         (mk_market(epl_event(c % 6), 1005, 1, 0, op_sports(), true), side_e, 19_000),
         (mk_market(nba_event(4 + (c % 4)), 0, 0, 0, op_sports(), true), side_b, 20_000),
         (mk_market(nfl_event(4 + (c % 4)), 193, 0, 0, op_sports(), true), side_f, 19_500),
      ];
      let bid = next_bet_id;
      next_bet_id += 1;
      let (pda, _ata, prof, _) =
         fill_rfq_parlay_for_mm(&mut env, &mm1, bid, &legs, 8_000_000, sys_id());
      mm1_pending_deltas.push(delta_add_parlay(
         legs.iter().map(|(m, s, o)| leg_input_from_market(m, *s, *o)).collect(),
         8_000_000,
         prof,
      ));
      tickets.push(TrackedTicket {
         bet_id: bid,
         mm_is_mode1: true,
         pda,
         netting_pda: sys_id(),
         is_parlay: true,
         promo: TicketPromo::Regular,
         stake: 8_000_000,
         reserved_profit: prof,
         legs,
         rolled_back_legs: vec![],
         settled: false,
         cashout_child: None,
         cashout_settled: false,
         fill_ts: 0,
      });
   }

   // 15-leg RFQ longshot across NBA + NFL!
   {
      let mut legs = Vec::new();
      for g in 0..8 {
         legs.push((mk_market(nba_event(g), 0, 0, 0, op_sports(), true), (g % 2) as u8, 12_000));
      }
      for g in 0..7 {
         legs.push((mk_market(nfl_event(g), 193, 0, 0, op_sports(), true), (g % 2) as u8, 12_000));
      }
      let bid = next_bet_id;
      next_bet_id += 1;
      let (pda, _ata, prof, _) =
         fill_rfq_parlay_for_mm(&mut env, &mm1, bid, &legs, 1_000_000, sys_id());
      mm1_pending_deltas.push(delta_add_parlay(
         legs.iter().map(|(m, s, o)| leg_input_from_market(m, *s, *o)).collect(),
         1_000_000,
         prof,
      ));
      tickets.push(TrackedTicket {
         bet_id: bid,
         mm_is_mode1: true,
         pda,
         netting_pda: sys_id(),
         is_parlay: true,
         promo: TicketPromo::Regular,
         stake: 1_000_000,
         reserved_profit: prof,
         legs,
         rolled_back_legs: vec![],
         settled: false,
         cashout_child: None,
         cashout_settled: false,
         fill_ts: 0,
      });
   }

   // 5 OpRogue (unapproved) side bets + 5 cross-operator parlays (OpSports + OpProps).
   for r_i in 0..5 {
      let m_rogue = mk_market(nba_event(r_i), 11201, 0, 99 + r_i as u64, op_rogue(), true);
      let bid = next_bet_id;
      next_bet_id += 1;
      let (pda, _ata, prof) =
         fill_rfq_single_for_mm(&mut env, &mm1, bid, m_rogue, 0, 5_000_000, 20_000, sys_id());
      mm1_pending_deltas.push(delta_add_single(&m_rogue, 0, 5_000_000, prof));
      tickets.push(TrackedTicket {
         bet_id: bid,
         mm_is_mode1: true,
         pda,
         netting_pda: sys_id(),
         is_parlay: false,
         promo: TicketPromo::Regular,
         stake: 5_000_000,
         reserved_profit: prof,
         legs: vec![(m_rogue, 0, 20_000)],
         rolled_back_legs: vec![],
         settled: false,
         cashout_child: None,
         cashout_settled: false,
         fill_ts: 0,
      });

      let m_prop = mk_market(nfl_event(r_i), 11201, 0, 20 + r_i as u64, op_props(), true);
      let m_main = mk_market(nfl_event(r_i), 193, 0, 0, op_sports(), true);
      let legs = vec![(m_main, (r_i % 2) as u8, 19_000), (m_prop, 0, 20_000)];
      let bid_x = next_bet_id;
      next_bet_id += 1;
      let (pda, _ata, prof, _) =
         fill_rfq_parlay_for_mm(&mut env, &mm1, bid_x, &legs, 8_000_000, sys_id());
      mm1_pending_deltas.push(delta_add_parlay(
         legs.iter().map(|(m, s, o)| leg_input_from_market(m, *s, *o)).collect(),
         8_000_000,
         prof,
      ));
      tickets.push(TrackedTicket {
         bet_id: bid_x,
         mm_is_mode1: true,
         pda,
         netting_pda: sys_id(),
         is_parlay: true,
         promo: TicketPromo::Regular,
         stake: 8_000_000,
         reserved_profit: prof,
         legs,
         rolled_back_legs: vec![],
         settled: false,
         cashout_child: None,
         cashout_settled: false,
         fill_ts: 0,
      });
   }

   // 1G. 2 Live parlays (Live leg 0 + Pregame leg 1) to test live rollback -> ModifiedWin!
   let mut live_parlay_indices = Vec::new();
   for k in 0..2 {
      let m_live = mk_market(nba_event(5 + k), 0, 0, 0, op_sports(), false);
      let m_pre = mk_market(nfl_event(5 + k), 193, 0, 0, op_sports(), true);
      let legs = vec![(m_live, 0, 15_000), (m_pre, 0, 30_000)];
      let bid = next_bet_id;
      next_bet_id += 1;
      let (pda, _ata, prof, _) =
         fill_rfq_parlay_for_mm(&mut env, &mm1, bid, &legs, 10_000_000, sys_id());
      let fill_ts: u64 = current_clock_ts(&env);
      mm1_pending_deltas.push(delta_add_parlay(
         legs.iter().map(|(m, s, o)| leg_input_from_market_at(m, *s, *o, fill_ts)).collect(),
         10_000_000,
         prof,
      ));
      live_parlay_indices.push(tickets.len());
      tickets.push(TrackedTicket {
         bet_id: bid,
         mm_is_mode1: true,
         pda,
         netting_pda: sys_id(),
         is_parlay: true,
         promo: TicketPromo::Regular,
         stake: 10_000_000,
         reserved_profit: prof,
         legs,
         rolled_back_legs: vec![],
         settled: false,
         cashout_child: None,
         cashout_settled: false,
         fill_ts,
      });
   }

   // 1H. 2 Freebets (1 single + 1 parlay) + 2 Boosted parlays on MM1!
   {
      let fb_single_id = 701u32;
      let fb_parlay_id = 702u32;
      env.upsert(freebet_pda(fb_single_id), system_owned_empty());
      env.upsert(freebet_pda(fb_parlay_id), system_owned_empty());
      assert!(env
         .run_ix(issue_freebet_instruction(
            fb_single_id,
            FREEBET_EXPIRY,
            10_000_000,
            10_000,
            100_000,
            1,
            &[],
            &[],
         ))
         .program_result
         .is_ok());
      assert!(env
         .run_ix(issue_freebet_instruction(
            fb_parlay_id,
            FREEBET_EXPIRY,
            10_000_000,
            10_000,
            100_000,
            2,
            &[],
            &[],
         ))
         .program_result
         .is_ok());

      let m_fb = mk_market(nba_event(6), 0, 0, 0, op_sports(), true);
      let bid_fbs = next_bet_id;
      next_bet_id += 1;
      let bet_fbs = bet_pda_for(&user(), bid_fbs);
      env.upsert(bet_fbs, system_owned_empty());
      ensure_mm_market_initialized(&mut env, &mm1, &m_fb);
      let fbs_expiry: u64 = next_rfq_expiry(&mut env);
      let fbs_ix = FillRfqBetIxData {
         bet_id: bid_fbs,
         market_id: m_fb,
         side: 0,
         amount: 10_000_000,
         max_stake: 20_000_000,
         odds_scaled: 25_000,
         offer_expiry: fbs_expiry,
         maker_salt: bid_fbs,
         event_state_sequence: 1,
         event_game_state: EventGameState::zeroed(),
      };
      let fbs_sig = sign_rfq_bet_quote_with_salt(
         &user(),
         &mm1.program_id,
         bid_fbs,
         &m_fb,
         &EventGameState::zeroed(),
         1,
         0,
         20_000_000,
         25_000,
         fbs_expiry,
         bid_fbs,
      );
      assert!(env
         .run_ix(freebet_fill_rfq_bet_instruction(
            fb_single_id,
            &fbs_ix,
            &fbs_sig,
            bet_fbs,
            &m_fb,
            sys_id(),
         ))
         .program_result
         .is_ok());
      let fbs_prof = calc_potential_profit(10_000_000, 25_000).unwrap();
      mm1_pending_deltas.push(delta_add_single(&m_fb, 0, 10_000_000, fbs_prof));
      tickets.push(TrackedTicket {
         bet_id: bid_fbs,
         mm_is_mode1: true,
         pda: bet_fbs,
         netting_pda: sys_id(),
         is_parlay: false,
         promo: TicketPromo::Freebet(fb_single_id),
         stake: 10_000_000,
         reserved_profit: fbs_prof,
         legs: vec![(m_fb, 0, 25_000)],
         rolled_back_legs: vec![],
         settled: false,
         cashout_child: None,
         cashout_settled: false,
         fill_ts: 0,
      });

      let fbp_legs = vec![
         (mk_market(nba_event(7), 0, 0, 0, op_sports(), true), 0u8, 20_000u32),
         (mk_market(nfl_event(7), 193, 0, 0, op_sports(), true), 1, 20_000),
      ];
      let bid_fbp = next_bet_id;
      next_bet_id += 1;
      let bet_fbp = parlay_bet_pda_for(&user(), bid_fbp);
      env.upsert(bet_fbp, system_owned_empty());
      let quoted_fbp: Vec<_> = fbp_legs
         .iter()
         .map(|(m, s, o)| parlay_leg(*m, *s, 1, EventGameState::zeroed()).with_odds(*o))
         .collect();
      let table_fbp = parlay_legs_rfq(&quoted_fbp);
      let fbp_expiry: u64 = next_rfq_expiry(&mut env);
      let fbp_sig = sign_rfq_parlay_quote_with_salt(
         &user(),
         &mm1.program_id,
         bid_fbp,
         2,
         &table_fbp[..2],
         20_000_000,
         40_000,
         fbp_expiry,
         bid_fbp,
      );
      let fbp_ix = FillRfqParlayIxData {
         is_negated: false,
         bet_id: bid_fbp,
         amount: 10_000_000,
         max_stake: 20_000_000,
         odds_scaled: 40_000,
         offer_expiry: fbp_expiry,
         maker_salt: bid_fbp,
         num_legs: 2,
         legs: Box::new(table_fbp),
      };
      assert!(env
         .run_ix(freebet_fill_rfq_parlay_instruction(
            fb_parlay_id,
            &fbp_ix,
            &fbp_sig,
            bet_fbp,
         ))
         .program_result
         .is_ok());
      let fbp_prof = calc_potential_profit(10_000_000, 40_000).unwrap();
      mm1_pending_deltas.push(delta_add_parlay(
         fbp_legs.iter().map(|(m, s, o)| leg_input_from_market(m, *s, *o)).collect(),
         10_000_000,
         fbp_prof,
      ));
      tickets.push(TrackedTicket {
         bet_id: bid_fbp,
         mm_is_mode1: true,
         pda: bet_fbp,
         netting_pda: sys_id(),
         is_parlay: true,
         promo: TicketPromo::Freebet(fb_parlay_id),
         stake: 10_000_000,
         reserved_profit: fbp_prof,
         legs: fbp_legs,
         rolled_back_legs: vec![],
         settled: false,
         cashout_child: None,
         cashout_settled: false,
         fill_ts: 0,
      });

      // 2 Boosted parlays (25% boost = 2500 bps)
      for b_idx in 0u32..2 {
         let boost_id = 801 + b_idx;
         env.upsert(boost_pda_for(boost_id), system_owned_empty());
         assert!(env
            .run_ix(issue_boost_ix(boost_id, 10_000_000, 2_500))
            .program_result
            .is_ok());
         let legs = vec![
            (mk_market(nba_event(b_idx as usize), 0, 0, 0, op_sports(), true), b_idx as u8, 20_000),
            (mk_market(nfl_event(b_idx as usize), 193, 0, 0, op_sports(), true), b_idx as u8, 20_000),
         ];
         let bid = next_bet_id;
         next_bet_id += 1;
         let (pda, _ata, prof, _) =
            fill_boosted_rfq_parlay_mm1(&mut env, &mm1, boost_id, bid, &legs, 10_000_000);
         mm1_pending_deltas.push(delta_add_parlay(
            legs.iter().map(|(m, s, o)| leg_input_from_market(m, *s, *o)).collect(),
            10_000_000,
            prof,
         ));
         tickets.push(TrackedTicket {
            bet_id: bid,
            mm_is_mode1: true,
            pda,
            netting_pda: sys_id(),
            is_parlay: true,
            promo: TicketPromo::Boost(boost_id),
            stake: 10_000_000,
            reserved_profit: prof,
            legs,
            rolled_back_legs: vec![],
            settled: false,
            cashout_child: None,
            cashout_settled: false,
            fill_ts: 0,
         });
      }
   }

   // 1I. MM2 (Mode 0) Wave 1 fills: 4 EPL FixedScorelineGrid + 4 NBA & 4 NFL Dynamic2DStaircase!
   for i in 0..4 {
      let eid = epl_event(i);
      let np = netting_pda_for_scope(&mm2.program_id, &eid, 1, &op_sports(), &mint_pubkey());
      for (mkt_code, side, odds) in [(1u16, 0u8, 20_000u32), (1, 1, 25_000), (1005, 0, 20_000), (1005, 1, 20_000)] {
         let mid = mk_market(eid, mkt_code, 1, 0, op_sports(), true);
         let bid = next_bet_id;
         next_bet_id += 1;
         let (pda, _ata, prof) =
            fill_rfq_single_for_mm(&mut env, &mm2, bid, mid, side, 40_000_000, odds, np);
         mm2_gross_wave1 += 40_000_000 + prof;
         tickets.push(TrackedTicket {
            bet_id: bid,
            mm_is_mode1: false,
            pda,
            netting_pda: np,
            is_parlay: false,
            promo: TicketPromo::Regular,
            stake: 40_000_000,
            reserved_profit: prof,
            legs: vec![(mid, side, odds)],
            rolled_back_legs: vec![],
            settled: false,
            cashout_child: None,
            cashout_settled: false,
            fill_ts: 0,
         });
      }
      let sgp_legs = vec![
         (mk_market(eid, 1, 1, 0, op_sports(), true), 0, 20_000),
         (mk_market(eid, 1005, 1, 0, op_sports(), true), 0, 20_000),
      ];
      let bid = next_bet_id;
      next_bet_id += 1;
      let (pda, _ata, prof, _) =
         fill_rfq_parlay_for_mm(&mut env, &mm2, bid, &sgp_legs, 20_000_000, np);
      mm2_gross_wave1 += 20_000_000 + prof;
      tickets.push(TrackedTicket {
         bet_id: bid,
         mm_is_mode1: false,
         pda,
         netting_pda: np,
         is_parlay: true,
         promo: TicketPromo::Regular,
         stake: 20_000_000,
         reserved_profit: prof,
         legs: sgp_legs,
         rolled_back_legs: vec![],
         settled: false,
         cashout_child: None,
         cashout_settled: false,
         fill_ts: 0,
      });
   }
   for i in 0..4 {
      let eid = nba_event(i);
      let np = netting_pda_for_scope(&mm2.program_id, &eid, 0, &op_sports(), &mint_pubkey());
      for (mkt_code, side) in [(189u16, 0u8), (189, 1), (1441, 0), (1441, 1)] {
         let mid = mk_market(eid, mkt_code, 0, 0, op_sports(), true);
         let bid = next_bet_id;
         next_bet_id += 1;
         let (pda, _ata, prof) =
            fill_rfq_single_for_mm(&mut env, &mm2, bid, mid, side, 30_000_000, 20_000, np);
         mm2_gross_wave1 += 30_000_000 + prof;
         tickets.push(TrackedTicket {
            bet_id: bid,
            mm_is_mode1: false,
            pda,
            netting_pda: np,
            is_parlay: false,
            promo: TicketPromo::Regular,
            stake: 30_000_000,
            reserved_profit: prof,
            legs: vec![(mid, side, 20_000)],
            rolled_back_legs: vec![],
            settled: false,
            cashout_child: None,
            cashout_settled: false,
            fill_ts: 0,
         });
      }
   }
   for i in 0..4 {
      let eid = nfl_event(i);
      let np = netting_pda_for_scope(&mm2.program_id, &eid, 0, &op_sports(), &mint_pubkey());
      for (mkt_code, side) in [(193u16, 0u8), (193, 1), (1089, 0), (1089, 1)] {
         let mid = mk_market(eid, mkt_code, 0, 0, op_sports(), true);
         let bid = next_bet_id;
         next_bet_id += 1;
         let (pda, _ata, prof) =
            fill_rfq_single_for_mm(&mut env, &mm2, bid, mid, side, 30_000_000, 20_000, np);
         mm2_gross_wave1 += 30_000_000 + prof;
         tickets.push(TrackedTicket {
            bet_id: bid,
            mm_is_mode1: false,
            pda,
            netting_pda: np,
            is_parlay: false,
            promo: TicketPromo::Regular,
            stake: 30_000_000,
            reserved_profit: prof,
            legs: vec![(mid, side, 20_000)],
            rolled_back_legs: vec![],
            settled: false,
            cashout_child: None,
            cashout_settled: false,
            fill_ts: 0,
         });
      }
   }

   // Assert MM2 Mode 0 grids saved substantial collateral instantly on fill!
   let mm2_enc_w1 = read_encumbrance(&env, &mm2.encumbrance()) as u64;
   assert!(
      mm2_enc_w1 * 100 <= mm2_gross_wave1 * 65,
      "MM2 Mode 0 expected >= 35% instant savings: gross={mm2_gross_wave1}, enc={mm2_enc_w1}"
   );

   // Run MM1 Proof Cycle #1!
   let mm1_gross_w1 = read_open_total_payout(&env, &mm1.encumbrance());
   let mut mirror = BookMirror::new();
   let w1_deltas = core::mem::take(&mut mm1_pending_deltas);
   let (plan1, txs1, cus1) = run_proof_cycle_checked(&mut env, &mm1, &mut mirror, &w1_deltas);
   let mm1_enc_w1 = read_encumbrance(&env, &mm1.encumbrance()) as u64;
   assert_eq!(mm1_enc_w1, plan1.total_c);
   let saved_pct_w1 = (mm1_gross_w1 - mm1_enc_w1) * 100 / mm1_gross_w1;
   assert!(
      saved_pct_w1 >= 40,
      "Wave 1 collateral reduction expected >= 40%, got {saved_pct_w1}% (gross={mm1_gross_w1}, net={mm1_enc_w1})"
   );
   eprintln!(
      "[Weekend Sim Wave 1] MM1 gross=${:.2} -> net=${:.2} ({saved_pct_w1}% saved), {} txs, {} total CUs, live_rows={}",
      mm1_gross_w1 as f64 / 1e6,
      mm1_enc_w1 as f64 / 1e6,
      txs1,
      cus1,
      mirror.rows.iter().filter(|r| r.reserved_profit > 0).count()
   );

   // MM1 withdraws excess down to exact `mm1_enc_w1`!
   let mm1_liab_w1 = read_token_balance(&env, &mm1.liability_ata());
   if mm1_liab_w1 > mm1_enc_w1 {
      assert!(env
         .run_ix(withdraw_for_mm_ix(&mm1, mm1_liab_w1 - mm1_enc_w1))
         .program_result
         .is_ok());
   }
   assert_eq!(read_token_balance(&env, &mm1.liability_ata()), mm1_enc_w1);

   // =========================================================================
   // WAVE 2 — EPL Results + Moving Sunday Lines + Mid-Proof Race (Cycle #2)
   // =========================================================================

   let mut base_ov = OutcomeVector {
      event_scores: HashMap::new(),
      market_results: HashMap::new(),
   };
   let epl_scores: [Option<(u16, u16)>; 8] = [
      Some((2, 1)), // EPL 0: Home win + CS 2-1 + Over 2.5 + BTTS!
      Some((0, 2)), // EPL 1: Away win
      Some((0, 0)), // EPL 2: 0-0 Draw
      Some((4, 2)), // EPL 3: 4-2 shootout
      Some((1, 1)), // EPL 4: 1-1 (.25 half-win / half-loss!)
      Some((1, 0)), // EPL 5: Home win
      Some((3, 1)), // EPL 6: Home win
      None,         // EPL 7: CANCELLED!
   ];
   for (i, &sc) in epl_scores.iter().enumerate() {
      let eid = epl_event(i);
      base_ov
         .event_scores
         .insert((*Address::new_from_array(op_sports().to_bytes()).as_array(), eid.as_wire_bytes(), 1), sc);
   }
   for p in 1u64..=6 {
      base_ov.market_results.insert(
         (
            *Address::new_from_array(op_props().to_bytes()).as_array(),
            epl_event(0).as_wire_bytes(),
            p,
            11101,
            1,
         ),
         (MarketResultStatus::Resolved, if p == 2 { 0 } else { 1 }),
      );
   }

   let mut posted_events = HashMap::new();
   let mut posted_mkts = HashMap::new();
   post_outcome_to_chain(&mut env, &base_ov, &mut posted_events, &mut posted_mkts, Some(1));

   // Sunday moving lines on MM2: NBA Spread -3.5 (`193`) + Total 224.5 (`1449`), NFL Total 47.5 (`1095`).
   for i in 0..4 {
      let eid_b = nba_event(i);
      let np_b = netting_pda_for_scope(&mm2.program_id, &eid_b, 0, &op_sports(), &mint_pubkey());
      for (mkt_code, side) in [(193u16, 0u8), (1449, 1)] {
         let mid = mk_market(eid_b, mkt_code, 0, 0, op_sports(), true);
         let bid = next_bet_id;
         next_bet_id += 1;
         let (pda, _ata, prof) =
            fill_rfq_single_for_mm(&mut env, &mm2, bid, mid, side, 25_000_000, 20_000, np_b);
         tickets.push(TrackedTicket {
            bet_id: bid,
            mm_is_mode1: false,
            pda,
            netting_pda: np_b,
            is_parlay: false,
            promo: TicketPromo::Regular,
            stake: 25_000_000,
            reserved_profit: prof,
            legs: vec![(mid, side, 20_000)],
            rolled_back_legs: vec![],
            settled: false,
            cashout_child: None,
            cashout_settled: false,
            fill_ts: 0,
         });
      }

      let eid_f = nfl_event(i);
      let np_f = netting_pda_for_scope(&mm2.program_id, &eid_f, 0, &op_sports(), &mint_pubkey());
      let mid = mk_market(eid_f, 1095, 0, 0, op_sports(), true);
      let bid = next_bet_id;
      next_bet_id += 1;
      let (pda, _ata, prof) =
         fill_rfq_single_for_mm(&mut env, &mm2, bid, mid, 0, 25_000_000, 20_000, np_f);
      tickets.push(TrackedTicket {
         bet_id: bid,
         mm_is_mode1: false,
         pda,
         netting_pda: np_f,
         is_parlay: false,
         promo: TicketPromo::Regular,
         stake: 25_000_000,
         reserved_profit: prof,
         legs: vec![(mid, 0, 20_000)],
         rolled_back_legs: vec![],
         settled: false,
         cashout_child: None,
         cashout_settled: false,
         fill_ts: 0,
      });
   }

   // Sunday fills on MM1 (32 balanced NBA/NFL singles including integer NFL -3.0 `194`!).
   for g in 0..8 {
      for (mid, side) in [
         (mk_market(nba_event(g), 0, 0, 0, op_sports(), true), 0u8),
         (mk_market(nba_event(g), 0, 0, 0, op_sports(), true), 1),
         (mk_market(nfl_event(g), 194, 0, 0, op_sports(), true), 0),
         (mk_market(nfl_event(g), 194, 0, 0, op_sports(), true), 1),
      ] {
         let bid = next_bet_id;
         next_bet_id += 1;
         let (pda, _ata, prof) =
            fill_rfq_single_for_mm(&mut env, &mm1, bid, mid, side, 20_000_000, 20_000, sys_id());
         mm1_pending_deltas.push(delta_add_single(&mid, side, 20_000_000, prof));
         tickets.push(TrackedTicket {
            bet_id: bid,
            mm_is_mode1: true,
            pda,
            netting_pda: sys_id(),
            is_parlay: false,
            promo: TicketPromo::Regular,
            stake: 20_000_000,
            reserved_profit: prof,
            legs: vec![(mid, side, 20_000)],
            rolled_back_legs: vec![],
            settled: false,
            cashout_child: None,
            cashout_settled: false,
            fill_ts: 0,
         });
      }
   }

   // Start Proof Cycle #2 and inject MID-PROOF fills, partial cashouts, live rollbacks & EPL settles!
   let pre_c2_deltas = core::mem::take(&mut mm1_pending_deltas);
   ensure_book_grown_for_events(&mut env, mm1.admin, &mm1, &mut mirror, &pre_c2_deltas, false);
   let v1_cfg = RunCycleConfig::v1();
   let prog_addr = pinocchio::Address::new_from_array(agg_program_id().to_bytes());
   let mm1_addr = pinocchio::Address::new_from_array(mm1.program_id.to_bytes());
   let mint_addr = pinocchio::Address::new_from_array(mint_pubkey().to_bytes());
   let mm1_auth = pinocchio::Address::new_from_array(mm1.admin.to_bytes());
   let mm1_pdas = derive_vault_pdas(&prog_addr, &mm1_addr, &mint_addr);

   let mut w2_items: Vec<(ProverInstruction, u64)> = Vec::new();
   w2_items.push((ix_snapshot_portfolio(&mm1_pdas, &mm1_auth), 10_000));
   let w2_chunks =
      mirror.apply_events_and_encode_deltas(&pre_c2_deltas, v1_cfg.max_delta_chunk_bytes);
   if w2_chunks.len() > 1 {
      env.upsert(mm1.delta_stage(), system_owned_empty());
   }
   push_delta_sync_ixs(
      &mut w2_items,
      &mm1_pdas,
      &mm1_auth,
      &w2_chunks,
      pre_c2_deltas.len(),
   );
   let approved2 = approved_operators_set(&env, &mm1);
   let plan2 = find_portfolio_proof(&mirror, &approved2, 256);
   env.upsert(mm1.proof_session(), system_owned_empty());
   assert!(env
      .run_ix(crate::common::grow_proof_session_instruction(
         crate::common::mm_admin(),
         &mm1,
         0,
      ))
      .program_result
      .is_ok());
   w2_items.push((ix_start_proof_session(&mm1_pdas, &mm1_auth), 15_000));
   for island in &plan2.islands {
      let start_cu = 8_000 + (island.global_rows.len() as u64) * 40;
      w2_items.push((
         ix_start_island(&mm1_pdas, &mm1_auth, &island.encode_start_island()),
         start_cu,
      ));
      for (chunk, step_cu) in
         island.encode_step_chunks_with_cu(&mirror, v1_cfg.max_step_cu, v1_cfg.max_step_bytes, 0)
      {
         w2_items.push((ix_step_verify_tree(&mm1_pdas, &mm1_auth, &chunk), step_cu));
      }
   }
   let w2_batches = pack_tx_batches(
      w2_items,
      &mm1_auth,
      v1_cfg.max_step_cu,
      v1_cfg.max_tx_bytes,
   )
   .unwrap();
   for batch in &w2_batches {
      let sol_ixs: Vec<Instruction> = batch.instructions.iter().map(prover_ix_to_solana).collect();
      let res = env.run_tx(&sol_ixs);
      assert!(res.program_result.is_ok(), "wave2 batch {} failed: {:?}", batch.label, res);
      assert!(res.compute_units_consumed < 1_300_000);
   }

   // --- MID-PROOF CONCURRENT ACTIVITY ---
   let mut mid_proof_added = 0u64;
   let mut mid_proof_paid = 0u64;

   // (a) 10 last-minute NBA O/U fills on MM1
   for k in 0..10 {
      let mid = mk_market(nba_event(k % 8), 1441, 0, 0, op_sports(), true);
      let side = (k % 2) as u8;
      let bid = next_bet_id;
      next_bet_id += 1;
      let (pda, _ata, prof) =
         fill_rfq_single_for_mm(&mut env, &mm1, bid, mid, side, 15_000_000, 20_000, sys_id());
      mid_proof_added += 15_000_000 + prof;
      mm1_pending_deltas.push(delta_add_single(&mid, side, 15_000_000, prof));
      tickets.push(TrackedTicket {
         bet_id: bid,
         mm_is_mode1: true,
         pda,
         netting_pda: sys_id(),
         is_parlay: false,
         promo: TicketPromo::Regular,
         stake: 15_000_000,
         reserved_profit: prof,
         legs: vec![(mid, side, 20_000)],
         rolled_back_legs: vec![],
         settled: false,
         cashout_child: None,
         cashout_settled: false,
         fill_ts: 0,
      });
   }

   // (b) 2 Partial cashouts (40%) on 2 open NBA 4-leg parlays!
   let mut co_done = 0usize;
   for t in &mut tickets {
      if co_done >= 2 {
         break;
      }
      if t.mm_is_mode1
         && t.is_parlay
         && t.promo == TicketPromo::Regular
         && t.legs.len() == 4
         && t.legs[0].0.event_id.sport == 4
         && t.cashout_child.is_none()
      {
         let pd = decode_parlay_bet(&env, &t.pda);
         let co_id = 90_000 + co_done as u64;
         let co_pda = cashout_parlay_pda_for(&mm1.program_id, co_id);
         upsert_cashout_accounts(&mut env, co_pda, cashout_escrow_placeholder());
         let snaps = [
            CashoutSnapshot {
               event_state_sequence: 1,
               event_game_state: EventGameState::zeroed(),
            };
            4
         ];
         let qlegs = cashout_parlay_quote_legs(&pd.legs, &snaps);
         let co_amount = 4_000_000u64; // 40% of 10M stake
         let max_payment = 5_000_000u64;
         let co_expiry: u64 = next_rfq_expiry(&mut env);
         let sig = sign_rfq_cashout_parlay_quote_with_salt(
            &user(),
            &mm1.program_id,
            t.bet_id,
            co_id,
            co_amount,
            max_payment,
            co_expiry,
            co_id,
            &mm1.program_id,
            pd.amount,
            pd.payout,
            pd.timestamp,
            4,
            &qlegs,
         );
         let co_data = FillRfqParlayCashoutIxData {
            orig_bet_id: t.bet_id,
            cashout_id: co_id,
            amount: co_amount,
            min_payout: 1,
            max_payment,
            offer_expiry: co_expiry,
            maker_salt: co_id,
            num_legs: 4,
            snapshots: rfq_parlay_cashout_snapshots(4, 1),
         };
         let mids: Vec<MarketId> = t.legs.iter().map(|(m, _, _)| *m).collect();
         let r_co = env.run_ix(fill_rfq_parlay_cashout_instruction(
            &co_data,
            &sig,
            t.pda,
            co_pda,
            cashout_escrow_placeholder(),
            cashout_escrow_placeholder(),
            &mids,
         ));
         assert!(r_co.program_result.is_ok(), "rfq parlay cashout {co_id} failed: {:?}", r_co);
         let co_profit = (t.reserved_profit as u128 * co_amount as u128 / t.stake as u128) as u64;
         // Pregame self-fill burns the cashed-out slice directly on `t.pda` and logs LOG_OP_REMOVE.
         mm1_pending_deltas.push(delta_remove_parlay(t.legs_in(), co_amount, co_profit));
         t.stake -= co_amount;
         t.reserved_profit -= co_profit;
         co_done += 1;
      }
   }
   assert_eq!(co_done, 2);

   // (c) 2 Live rollbacks on the live leg (leg 0) of our 2 live parlays (continuing as ModifiedWin!).
   for &ti in &live_parlay_indices {
      let t = &mut tickets[ti];
      let r = env.run_ix(rollback_bet_instruction(op_sports(), t.pda, &[0]));
      assert!(r.program_result.is_ok(), "live rollback_bet failed: {:?}", r);
      // Mode 1 atomically re-keys the ticket on chain via LOG_OP_ROLLBACK.
      let old_legs = t.legs_in();
      let old_tth = spamm_aggregator::state::compute_parlay_ticket_type_hash_with(
         t.legs.len(),
         false,
         |i| {
            let (mid, side, odds) = t.legs[i];
            Ok((mid, side, old_legs[i].rollback_deadline, odds))
         },
      )
      .expect("old parlay tth");
      t.rolled_back_legs.push(0);
      mm1_pending_deltas.push(DeltaEvent::Rollback {
         from_ticket_type_hash: old_tth,
         kind: spamm_aggregator::state::TICKET_KIND_PARLAY,
         stake: t.stake,
         reserved_profit: t.reserved_profit,
         legs: t.legs_in(),
      });
   }

   // (d) Settle half of EPL-only tickets mid-proof (mixing winners-first & losers-first!).
   let mut epl_settled_mid = 0usize;
   for t in &mut tickets {
      if !t.is_epl_only() || t.settled {
         continue;
      }
      if epl_settled_mid % 2 == 0 {
         let (_, owed, _) = t.eval_mm_payout_owed(&base_ov);
         settle_tracked_ticket(&mut env, &mm1, &mm2, t, &base_ov);
         if t.mm_is_mode1 {
            mid_proof_paid += owed;
            mm1_pending_deltas.extend(t.remove_deltas());
         }
      }
      epl_settled_mid += 1;
   }

   // Finalize Proof Cycle #2 -> assert exact async catch-up!
   assert!(env
      .run_ix(finalize_proof_session_instruction(mm1.admin, mm1.admin, &mm1))
      .program_result
      .is_ok());
   let expected_catchup = (plan2.total_c + mid_proof_added).saturating_sub(mid_proof_paid);
   assert_eq!(
      read_encumbrance(&env, &mm1.encumbrance()) as u64,
      expected_catchup,
      "Proof Cycle #2 async catch-up mismatch!"
   );

   // Settle remaining EPL-only tickets.
   for t in &mut tickets {
      if t.is_epl_only() && !t.settled {
         settle_tracked_ticket(&mut env, &mm1, &mm2, t, &base_ov);
         if t.mm_is_mode1 {
            mm1_pending_deltas.extend(t.remove_deltas());
         }
      }
   }

   // Run Proof Cycle #3 to net the remaining open NBA + NFL + cross-league book tightly,
   // then withdraw MM1's excess right down to exact `proved_enc_w3`!
   let c3_deltas = core::mem::take(&mut mm1_pending_deltas);
   let (plan3, _, _) = run_proof_cycle_checked(&mut env, &mm1, &mut mirror, &c3_deltas);
   let proved_enc_w3 = read_encumbrance(&env, &mm1.encumbrance()) as u64;
   assert_eq!(proved_enc_w3, plan3.total_c);
   let mm1_liab_pre_w3 = read_token_balance(&env, &mm1.liability_ata());
   if mm1_liab_pre_w3 > proved_enc_w3 {
      assert!(env
         .run_ix(withdraw_for_mm_ix(&mm1, mm1_liab_pre_w3 - proved_enc_w3))
         .program_result
         .is_ok());
   }
   assert_eq!(read_token_balance(&env, &mm1.liability_ata()), proved_enc_w3);

   // =========================================================================
   // WAVE 3 — 2,000-Outcome Adversarial Audit + Worst-Case On-Chain Settlement
   // =========================================================================

   let nba_candidate_scores: [Option<(u16, u16)>; 7] = [
      Some((118, 108)), // Home -5.5/-3.5 + Over 224.5
      Some((112, 108)), // Home ML + Home -3.5 + Away +5.5 + Under 220.5
      Some((104, 114)), // Away + Under 220.5
      Some((115, 118)), // Away + Over 224.5
      Some((110, 110)), // Push ML + Under 220.5
      Some((121, 110)), // Home blowout + Over
      None,             // Cancelled!
   ];
   let nfl_candidate_scores: [Option<(u16, u16)>; 7] = [
      Some((27, 21)), // Home -3.5/-3.0 + Over 47.5
      Some((24, 21)), // Home -3.0 PUSH! Away +3.5 + Over 44.5
      Some((20, 27)), // Away + Over 44.5
      Some((17, 13)), // Home -3.5 + Under 44.5
      Some((14, 24)), // Away + Under 44.5
      Some((31, 20)), // Home blowout + Over 47.5
      None,           // Cancelled!
   ];

   let mut worst_payout = 0u64;
   let mut worst_ov: Option<OutcomeVector> = None;

   for trial in 0..2_000usize {
      let mut ov = base_ov.clone();
      for g in 0..8 {
         let b_idx = if trial == g {
            6
         } else {
            rng.gen_range(if trial % 25 == 0 { 7 } else { 6 })
         };
         let f_idx = if trial == 8 + g {
            6
         } else {
            rng.gen_range(if trial % 25 == 1 { 7 } else { 6 })
         };
         ov.event_scores.insert(
            (*Address::new_from_array(op_sports().to_bytes()).as_array(), nba_event(g).as_wire_bytes(), 0),
            nba_candidate_scores[b_idx],
         );
         ov.event_scores.insert(
            (*Address::new_from_array(op_sports().to_bytes()).as_array(), nfl_event(g).as_wire_bytes(), 0),
            nfl_candidate_scores[f_idx],
         );
      }
      for r_i in 0..5 {
         ov.market_results.insert(
            (
               *Address::new_from_array(op_rogue().to_bytes()).as_array(),
               nba_event(r_i).as_wire_bytes(),
               99 + r_i as u64,
               11201,
               0,
            ),
            (MarketResultStatus::Resolved, (rng.next_u64() & 1) as u8),
         );
         ov.market_results.insert(
            (
               *Address::new_from_array(op_props().to_bytes()).as_array(),
               nfl_event(r_i).as_wire_bytes(),
               20 + r_i as u64,
               11201,
               0,
            ),
            (MarketResultStatus::Resolved, (rng.next_u64() & 1) as u8),
         );
      }

      let mut total_mm1_owed = 0u64;
      for t in &tickets {
         if t.mm_is_mode1 && !t.settled {
            let (_, owed, _) = t.eval_mm_payout_owed(&ov);
            total_mm1_owed += owed;
         }
      }
      assert!(
         total_mm1_owed <= proved_enc_w3,
         "SOLVENCY VIOLATION on trial {trial}: owed={total_mm1_owed} > proved_enc={proved_enc_w3}"
      );
      if total_mm1_owed >= worst_payout {
         worst_payout = total_mm1_owed;
         worst_ov = Some(ov);
      }
   }

   let chosen_ov = worst_ov.expect("worst outcome");
   eprintln!(
      "[Weekend Sim Wave 3] 2,000-outcome audit PASSED (0 violations). Worst outcome owed=${:.2} <= proved_enc=${:.2}",
      worst_payout as f64 / 1e6,
      proved_enc_w3 as f64 / 1e6
   );

   // Post the single highest-payout outcome on-chain!
   post_outcome_to_chain(&mut env, &chosen_ov, &mut posted_events, &mut posted_mkts, None);

   // Settle 100% of WINNING tickets FIRST across BOTH MM1 and MM2 before a single loser!
   let mut winners_settled = 0usize;
   for t in &mut tickets {
      if t.settled {
         continue;
      }
      let (_, owed, _) = t.eval_mm_payout_owed(&chosen_ov);
      if owed > 0 {
         settle_tracked_ticket(&mut env, &mm1, &mm2, t, &chosen_ov);
         if t.mm_is_mode1 {
            mm1_pending_deltas.extend(t.remove_deltas());
         }
         winners_settled += 1;
      }
   }
   assert!(winners_settled > 0, "expected winners in worst-case outcome");

   // Settle ALL remaining losing / push / cancelled tickets (1-Result-PDA early-loss fast path on parlays!).
   for t in &mut tickets {
      if !t.settled {
         settle_tracked_ticket(&mut env, &mm1, &mm2, t, &chosen_ov);
         if t.mm_is_mode1 {
            mm1_pending_deltas.extend(t.remove_deltas());
         }
      }
   }

   // =========================================================================
   // FINAL CLEANLINESS & FULL TEARDOWN ASSERTIONS (MM1 & MM2)
   // =========================================================================

   // MM1: open_reserved_profit == 0, encumbrance == 0, sync trailing removes + compact -> live_rows == 0!
   assert_eq!(read_open_total_payout(&env, &mm1.encumbrance()), 0);
   assert_eq!(read_encumbrance(&env, &mm1.encumbrance()), 0);
   let tail_deltas = core::mem::take(&mut mm1_pending_deltas);
   assert!(env
      .run_ix(snapshot_portfolio_instruction(mm1.admin, &mm1))
      .program_result
      .is_ok());
   let tail_chunks = mirror.apply_events_and_encode_deltas(&tail_deltas, 700);
   sync_mode1_deltas(&mut env, mm1.admin, &mm1, &tail_chunks, tail_deltas.len(), false);
   assert!(env
      .run_ix(compact_active_book_instruction(mm1.admin, &mm1))
      .program_result
      .is_ok());
   {
      let rows_data = &env.get_account(&mm1.active_book_rows()).unwrap().data;
      let hdr = unsafe { ActiveBookHeader::view_unchecked(&rows_data[..ACTIVE_BOOK_HEADER_LEN]) };
      assert_eq!(hdr.live_rows(), 0, "MM1 ActiveBook must have 0 live_rows after full settle");
      assert_eq!(hdr.num_rows(), 0);
   }
   let mm1_leftover = read_token_balance(&env, &mm1.liability_ata());
   if mm1_leftover > 0 {
      assert!(env
         .run_ix(withdraw_for_mm_ix(&mm1, mm1_leftover))
         .program_result
         .is_ok());
   }
   assert_eq!(read_token_balance(&env, &mm1.liability_ata()), 0);
   assert!(env
      .run_ix(close_active_book_instruction(mm1.admin, mm1.admin, &mm1))
      .program_result
      .is_ok());
   assert_account_closed_or_system_empty(&env, &mm1.active_book_rows());
   assert_account_closed_or_system_empty(&env, &mm1.active_book_legs());
   assert!(env
      .run_ix(set_vault_portfolio_mode_instruction(&mm1, PORTFOLIO_MODE_GRIDS))
      .program_result
      .is_ok());
   for pda in [
      mm1.active_book_rows(),
      mm1.active_book_legs(),
      mm1.proof_session(),
      mm1.delta_stage(),
   ] {
      if env.get_account(&pda).is_none() {
         env.upsert(pda, system_owned_empty());
      }
   }
   assert!(env.run_ix(close_mm_mint_vault_ix(&mm1)).program_result.is_ok());
   assert_account_closed_or_system_empty(&env, &mm1.encumbrance());

   // MM2: all Mode 0 grids/staircases unwind to peak == 0 -> close_netting_account -> withdraw -> close vault!
   for (eid, period, np) in &mm2_netting_pdas {
      let (_, peak) = read_netting_kind_and_peak(&env, np);
      assert_eq!(peak, 0, "MM2 NettingPda for event={} did not unwind to 0", eid.event);
      assert!(env
         .run_ix(close_netting_account_instruction(
            &mm2,
            eid,
            *period,
            op_sports(),
            mint_pubkey(),
         ))
         .program_result
         .is_ok());
      assert_account_closed_or_system_empty(&env, np);
   }
   assert_eq!(read_encumbrance(&env, &mm2.encumbrance()), 0);
   let mm2_leftover = read_token_balance(&env, &mm2.liability_ata());
   if mm2_leftover > 0 {
      assert!(env
         .run_ix(withdraw_for_mm_ix(&mm2, mm2_leftover))
         .program_result
         .is_ok());
   }
   assert_eq!(read_token_balance(&env, &mm2.liability_ata()), 0);
   for pda in [
      mm2.active_book_rows(),
      mm2.active_book_legs(),
      mm2.proof_session(),
      mm2.delta_stage(),
   ] {
      if env.get_account(&pda).is_none() {
         env.upsert(pda, system_owned_empty());
      }
   }
   assert!(env.run_ix(close_mm_mint_vault_ix(&mm2)).program_result.is_ok());
   assert_account_closed_or_system_empty(&env, &mm2.encumbrance());
}
