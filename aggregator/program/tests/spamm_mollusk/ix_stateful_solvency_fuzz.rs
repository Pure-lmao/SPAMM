//! Stateful, full-SBF invariant fuzzer with a completely independent, from-scratch oracle.
//!
//! Drives real compiled SBF instructions through Mollusk across:
//! - Multiple bettors (`user`, `user_b`) and multiple MMs (`default_mm`, `extra(1)`)
//! - Score-derived markets (1X2, spread, total, quarter-ball AH, quarter-ball O/U, BTTS)
//!   and non-score prop markets (`MarketResultPda`), both pregame and live
//! - All 3 vault portfolio modes (`Mode 0`, `Mode 1`, `Mode 2 Hybrid`)
//! - Standard & RFQ fills, 2–3 leg parlays (SGP, cross-game, negated), partial/full cashouts
//!   (self-fill and cross-MM with `CashoutEscrow`), `claim_cashout_escrow`, `revert_cashout`,
//!   `crank_live_netting`, `rollback_bet` (in-window and late), Mode 2 freeze/bidirectional
//!   migrations, full async Mode 1 proof cycles interleaved with live mutations, greedy
//!   `withdraw_from_liability_account` (+ 1-atom over-withdraw rejection), and adversarial
//!   end-of-slate settlement drain.

use core::mem::MaybeUninit;
use std::collections::{HashMap, HashSet};

use pinocchio::Address;
use solana_instruction::{AccountMeta, Instruction};
use solana_pubkey::Pubkey;

use mollusk_svm_programs_token::token;
use spamm_aggregator::constants::{
   DEFAULT_LIVE_ROLLBACK_BUCKET_SECS, MAX_NUMBER_OF_MMS, MAX_RFQ_PARLAY_LEGS, ODDS_SCALE,
};
use spamm_aggregator::instructions::{
   CRANK_LIVE_NETTING_IX_DISCRIMINATOR, FillBetIxData, FillCashoutIxData, FillRfqParlayIxData,
   FILL_CASHOUT_IX_DATA_LEN, FILL_CASHOUT_IX_DISCRIMINATOR,
   MIGRATE_BET_MODE0_TO_MODE1_IX_DISCRIMINATOR, MIGRATE_BET_MODE1_TO_MODE0_IX_DISCRIMINATOR,
   ROLLBACK_BET_IX_DISCRIMINATOR, SET_LIVE_CASHOUT_DELAY_IX_DISCRIMINATOR,
   SET_NETTING_ROUTE_FREEZE_IX_DISCRIMINATOR, SETTLE_BET_IX_DISCRIMINATOR,
   WITHDRAW_FROM_LIABILITY_ACCOUNT_IX_DISCRIMINATOR,
};
use spamm_aggregator::state::account_bet::{
   BetAccountData, BetFiller, BetResult, NETTING_ROUTE_MODE0_NETTED, NETTING_ROUTE_MODE1_STREAMING,
};
use spamm_aggregator::state::account_parlay_bet::ParlayBetAccountData;
use spamm_aggregator::state::{
   CashoutAccountData, CashoutEscrow, CashoutParlayAccountData, CashoutParlayLeg,
   EventGameState, EventId, EventResultStatus, MarketId, MarketResultStatus, MmEncumbrancePdaData,
   NettingKind, NettingScopeIxData, ParlayLegQuoted, ParlayLegWire,
   CASHOUT_ESCROW_DISCRIMINATOR, NETTING_SCOPE_IX_LEN, PORTFOLIO_MODE_GRIDS,
   PORTFOLIO_MODE_HYBRID, PORTFOLIO_MODE_STREAMING, TICKET_KIND_SINGLE,
   build_rfq_parlay_message, market_uses_event_result, rfq_parlay_message_len,
};

use crate::common::portfolio_finder::{BookMirror, DeltaEvent};
use crate::common::rfq::sign_rfq_message;
use crate::common::{
   Env, MmKeys, RFQ_OFFER_EXPIRY,
   admin, agg_program_id, apply_results_to_parlay_instruction, bet_feepayer, bet_pda_for,
   bet_token_ata,
   cashout_escrow_pda_for, cashout_escrow_placeholder, cashout_parlay_pda_for, cashout_pda_for,
   claim_cashout_escrow_instruction_with_event_seqs, clock_sysvar_pubkey,
   compact_active_book_instruction, config_pda, create_netting_account_instruction, decode_bet,
   decode_parlay_bet, event_id_soccer, event_id_soccer_b, event_result_pda, event_seq_pda,
   fill_bet_instruction_mms_for, fill_bet_netting_placeholder, fill_rfq_parlay_instruction_for,
   leg_input_from_market_at, market_operator, market_result_pda, mint_pubkey,
   oracle_body_three_outcome, oracle_body_two_outcome, parlay_bet_pda_for, parlay_legs_rfq,
   post_event_result_instruction, post_event_seq_instruction, post_market_result_instruction, read_token_balance,
   rent_sysvar_pubkey, run_mode1_proof_cycle, set_vault_portfolio_mode_instruction,
   settle_bet_instruction_mms_with_result, settle_cashout_metas_for_with_seq,
   settle_cashout_parlay_instruction_for, settle_parlay_instruction_for_with_seqs,
   system_owned_empty, upsert_cashout_accounts, user, user_b, user_b_collateral_ata,
   user_collateral_ata,
};

const START_TS: u64 = 1_000;
const CASHOUT_DELAY_SECS: u32 = 30;
const MAX_SCORE: u16 = 3;

#[derive(Clone, Copy)]
struct Rng(u64);

impl Rng {
   fn new(seed: u64) -> Self {
      Self(seed.wrapping_add(0x9E37_79B9_7F4A_7C15))
   }

   fn next_u64(&mut self) -> u64 {
      let mut x = self.0;
      x ^= x >> 12;
      x ^= x << 25;
      x ^= x >> 27;
      self.0 = x;
      x.wrapping_mul(0x2545_F491_4F6C_DD1D)
   }

   fn gen_range(&mut self, bound: usize) -> usize {
      if bound <= 1 {
         return 0;
      }
      (self.next_u64() as usize) % bound
   }

   fn gen_bool(&mut self, numerator: u64, denominator: u64) -> bool {
      (self.next_u64() % denominator) < numerator
   }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum RefOutcome {
   Won,
   Lost,
   HalfWon,
   HalfLost,
   Push,
   Cancelled,
   RolledBack,
}

#[derive(Clone, Debug)]
struct World {
   scores: HashMap<(u64, u64, u8, u8), Option<(u16, u16)>>,
   prop_results: HashMap<(u64, u16, u8, u64), MarketResultStatus>,
   prop_winner: HashMap<(u64, u16, u8, u64), u8>,
}

fn ref_event_key(mid: &MarketId) -> (u64, u64, u8, u8) {
   (mid.event_id.event, mid.event_id.league as u64, mid.event_id.sport, mid.period)
}

fn ref_prop_key(mid: &MarketId) -> (u64, u16, u8, u64) {
   (mid.event_id.event, mid.mkt, mid.period, mid.player)
}

fn ref_grade_score_market(
   mkt: u16,
   side: u8,
   score: (u16, u16),
) -> RefOutcome {
   let h = score.0 as i32;
   let a = score.1 as i32;
   if mkt == 0 || mkt == 1 {
      return match (side, h.cmp(&a)) {
         (0, core::cmp::Ordering::Greater) => RefOutcome::Won,
         (1, core::cmp::Ordering::Less) => RefOutcome::Won,
         (2, core::cmp::Ordering::Equal) => RefOutcome::Won,
         (0, core::cmp::Ordering::Equal) | (1, core::cmp::Ordering::Equal) if mkt == 0 => {
            RefOutcome::Push
         }
         _ => RefOutcome::Lost,
      };
   }
   if mkt == 4 {
      let both = h > 0 && a > 0;
      return match (side, both) {
         (0, true) | (1, false) => RefOutcome::Won,
         _ => RefOutcome::Lost,
      };
   }
   if (50..=99).contains(&mkt) {
      let line_q = (mkt - 50) as i32;
      let val = 4 * (h + a) - line_q;
      let s_val = if side == 0 { val } else { -val };
      return if s_val >= 2 {
         RefOutcome::Won
      } else if s_val == 1 {
         RefOutcome::HalfWon
      } else if s_val == 0 {
         RefOutcome::Push
      } else if s_val == -1 {
         RefOutcome::HalfLost
      } else {
         RefOutcome::Lost
      };
   }
   if (100..=299).contains(&mkt) {
      let off = mkt as i32 - 200;
      let val = 2 * (h - a) + off;
      let s_val = if side == 0 { val } else { -val };
      return match s_val.cmp(&0) {
         core::cmp::Ordering::Greater => RefOutcome::Won,
         core::cmp::Ordering::Less => RefOutcome::Lost,
         core::cmp::Ordering::Equal => RefOutcome::Push,
      };
   }
   if (300..=499).contains(&mkt) {
      let off = mkt as i32 - 400;
      let val = 4 * (h - a) + off;
      let s_val = if side == 0 { val } else { -val };
      return if s_val >= 2 {
         RefOutcome::Won
      } else if s_val == 1 {
         RefOutcome::HalfWon
      } else if s_val == 0 {
         RefOutcome::Push
      } else if s_val == -1 {
         RefOutcome::HalfLost
      } else {
         RefOutcome::Lost
      };
   }
   if (1000..=1999).contains(&mkt) {
      let line2 = (mkt - 1000) as i32;
      let val = 2 * (h + a) - line2;
      let s_val = if side == 0 { val } else { -val };
      return match s_val.cmp(&0) {
         core::cmp::Ordering::Greater => RefOutcome::Won,
         core::cmp::Ordering::Less => RefOutcome::Lost,
         core::cmp::Ordering::Equal => RefOutcome::Push,
      };
   }
   panic!("oracle unsupported market mkt={mkt}");
}

fn ref_grade_market(
   world: &World,
   mid: &MarketId,
   side: u8,
) -> RefOutcome {
   if market_uses_event_result(mid) {
      match world.scores.get(&ref_event_key(mid)).copied().flatten() {
         None => RefOutcome::Cancelled,
         Some(score) => ref_grade_score_market(mid.mkt, side, score),
      }
   } else {
      let key = ref_prop_key(mid);
      match world.prop_results.get(&key).copied() {
         Some(MarketResultStatus::Cancelled) | None => RefOutcome::Cancelled,
         Some(MarketResultStatus::Push) => RefOutcome::Push,
         Some(MarketResultStatus::HalfWin) => {
            if world.prop_winner.get(&key).copied().unwrap_or(0) == side {
               RefOutcome::HalfWon
            } else {
               RefOutcome::HalfLost
            }
         }
         Some(MarketResultStatus::Resolved) => {
            if world.prop_winner.get(&key).copied().unwrap_or(0) == side {
               RefOutcome::Won
            } else {
               RefOutcome::Lost
            }
         }
      }
   }
}

fn ref_single_payout(
   outcome: RefOutcome,
   stake: u64,
   reserved_profit: u64,
) -> u64 {
   let gross = stake.saturating_add(reserved_profit);
   match outcome {
      RefOutcome::Won => gross,
      RefOutcome::HalfWon => stake.saturating_add(reserved_profit / 2),
      RefOutcome::Push | RefOutcome::Cancelled | RefOutcome::RolledBack => stake,
      RefOutcome::HalfLost => stake / 2,
      RefOutcome::Lost => 0,
   }
}

fn ref_parlay_payout(
   outcomes: &[RefOutcome],
   leg_odds: &[u32],
   stake: u64,
   gross_payout: u64,
   is_negated: bool,
) -> u64 {
   if outcomes.is_empty() {
      return 0;
   }
   if is_negated {
      let mut any_lost = false;
      let mut any_void = false;
      for &o in outcomes {
         match o {
            RefOutcome::Won => {}
            RefOutcome::Lost => {
               any_lost = true;
            }
            RefOutcome::Cancelled | RefOutcome::Push | RefOutcome::RolledBack | RefOutcome::HalfWon | RefOutcome::HalfLost => {
               any_void = true;
            }
         }
      }
      // Precedence 2: void/half outcomes refund stake even when another leg lost.
      if any_void {
         return stake;
      }
      if any_lost {
         return gross_payout;
      }
      return 0;
   }

   let mut all_won = true;
   let mut mult_num: u128 = stake as u128;
   let mut mult_den: u128 = 1;
   for (i, &o) in outcomes.iter().enumerate() {
      let odds = leg_odds[i] as u128;
      match o {
         RefOutcome::Won => {
            mult_num = mult_num.saturating_mul(odds);
            mult_den = mult_den.saturating_mul(ODDS_SCALE);
         }
         RefOutcome::Lost => return 0,
         RefOutcome::Push | RefOutcome::Cancelled | RefOutcome::RolledBack => {
            all_won = false;
         }
         RefOutcome::HalfWon => {
            all_won = false;
            let eff = ODDS_SCALE.saturating_add(odds);
            mult_num = mult_num.saturating_mul(eff);
            mult_den = mult_den.saturating_mul(2 * ODDS_SCALE);
         }
         RefOutcome::HalfLost => {
            all_won = false;
            mult_den = mult_den.saturating_mul(2);
         }
      }
   }
   if all_won {
      gross_payout
   } else {
      let computed = mult_num.checked_div(mult_den).unwrap_or(0) as u64;
      computed.min(gross_payout)
   }
}

fn read_enc_fields(env: &Env, enc_pda: &Pubkey) -> (u64, u64, u64, u32, u8, u64) {
   let data = &env
      .get_account(enc_pda)
      .unwrap_or_else(|| panic!("missing encumbrance {enc_pda}"))
      .data;
   let v = MmEncumbrancePdaData::view_checked(data).expect("decode MmEncumbrancePdaData");
   (
      v.encumbrance_mode0(),
      v.encumbrance_mode1(),
      v.open_total_payout_mode1(),
      v.open_cashout_tickets(),
      v.portfolio_mode(),
      v.seq(),
   )
}

fn ref_decode_bet_fillers(data: &[u8]) -> Vec<BetFiller> {
   let hdr = BetAccountData::decode_header(data).expect("decode bet hdr");
   let n = hdr.num_fillers as usize;
   let mut buf = [const { MaybeUninit::<BetFiller>::uninit() }; MAX_NUMBER_OF_MMS];
   BetAccountData::decode_fillers_into(data, n, &mut buf).expect("decode bet fillers");
   let mut out = Vec::with_capacity(n);
   for slot in buf.iter().take(n) {
      out.push(unsafe { slot.assume_init() });
   }
   out
}

fn ref_decode_cashout_fillers(data: &[u8]) -> Vec<BetFiller> {
   let hdr = CashoutAccountData::decode_header(data).expect("decode cashout hdr");
   let n = hdr.num_fillers as usize;
   let mut buf = [const { MaybeUninit::<BetFiller>::uninit() }; MAX_NUMBER_OF_MMS];
   CashoutAccountData::decode_fillers_into(data, n, &mut buf).expect("decode cashout fillers");
   let mut out = Vec::with_capacity(n);
   for slot in buf.iter().take(n) {
      out.push(unsafe { slot.assume_init() });
   }
   out
}

fn ref_decode_parlay_legs(data: &[u8]) -> Vec<ParlayLegWire> {
   let hdr = ParlayBetAccountData::decode_header(data).expect("decode parlay hdr");
   let n = hdr.num_legs as usize;
   let mut buf = [const { MaybeUninit::<ParlayLegWire>::uninit() }; MAX_RFQ_PARLAY_LEGS];
   ParlayBetAccountData::decode_legs_into(data, n, &mut buf).expect("decode parlay legs");
   let mut out = Vec::with_capacity(n);
   for slot in buf.iter().take(n) {
      out.push(unsafe { slot.assume_init() });
   }
   out
}

fn ref_decode_cashout_parlay_legs(data: &[u8]) -> Vec<CashoutParlayLeg> {
   let hdr = CashoutParlayAccountData::decode_header(data).expect("decode cashout parlay hdr");
   let n = hdr.num_legs as usize;
   let mut out = Vec::with_capacity(n);
   for i in 0..n {
      let leg_view = unsafe { CashoutParlayAccountData::leg_view_unchecked(data, i) };
      out.push(zeropod::ZeroPod::own(leg_view));
   }
   out
}

fn pubkey_from_addr(addr: &Address) -> Pubkey {
   Pubkey::new_from_array(addr.to_bytes())
}

#[derive(Clone)]
struct TrackedTicket {
   pda: Pubkey,
   kind: TicketKind,
   owner: Pubkey,
   orig_bet_id: u64,
   markets: Vec<MarketId>,
   #[allow(dead_code)]
   sides: Vec<u8>,
   is_live: bool,
   #[allow(dead_code)]
   is_negated: bool,
   closed: bool,
   escrow_pda: Option<Pubkey>,
   filler_mms: Vec<MmKeys>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[allow(dead_code)]
enum TicketKind {
   Single,
   Parlay,
   Cashout,
   CashoutParlay,
}

struct FuzzState {
   env: Env,
   now_ts: u64,
   mms: Vec<MmKeys>,
   events: Vec<EventId>,
   score_markets: Vec<MarketId>,
   prop_markets: Vec<MarketId>,
   tickets: Vec<TrackedTicket>,
   next_bet_id: u64,
   next_cashout_id: u64,
   mode1_mirrors: HashMap<Pubkey, BookMirror>,
   deferred_m1_shortfall_mms: HashSet<Pubkey>,
}

impl FuzzState {
   fn mm_by_pubkey(&self, pk: &Pubkey) -> Option<&MmKeys> {
      self.mms.iter().find(|m| m.program_id == *pk)
   }

   fn build_worlds(&self) -> Vec<World> {
      let mut event_keys = Vec::new();
      let mut seen_ev = HashSet::new();
      for mid in &self.score_markets {
         let k = ref_event_key(mid);
         if seen_ev.insert(k) {
            event_keys.push(k);
         }
      }
      let mut prop_keys = Vec::new();
      let mut seen_prop = HashSet::new();
      for mid in &self.prop_markets {
         let k = ref_prop_key(mid);
         if seen_prop.insert(k) {
            prop_keys.push(k);
         }
      }

      let mut score_opts: Vec<Option<(u16, u16)>> = vec![None];
      for h in 0..=MAX_SCORE {
         for a in 0..=MAX_SCORE {
            score_opts.push(Some((h, a)));
         }
      }
      // Keep world count bounded while covering win/draw/loss/0-0/1-1/high-scoring/cancel.
      if event_keys.len() > 1 {
         score_opts = vec![
            None,
            Some((0, 0)),
            Some((1, 0)),
            Some((0, 1)),
            Some((1, 1)),
            Some((2, 0)),
            Some((2, 1)),
            Some((0, 2)),
         ];
      }

      let mut worlds = vec![World {
         scores: HashMap::new(),
         prop_results: HashMap::new(),
         prop_winner: HashMap::new(),
      }];

      for ek in &event_keys {
         let mut next = Vec::with_capacity(worlds.len() * score_opts.len());
         for w in &worlds {
            for &opt in &score_opts {
               let mut nw = w.clone();
               nw.scores.insert(*ek, opt);
               next.push(nw);
            }
         }
         worlds = next;
      }

      for pk in &prop_keys {
         let prop_opts = [
            (MarketResultStatus::Resolved, 0u8),
            (MarketResultStatus::Resolved, 1u8),
            (MarketResultStatus::Push, 0u8),
            (MarketResultStatus::Cancelled, 0u8),
         ];
         let mut next = Vec::with_capacity(worlds.len() * prop_opts.len());
         for w in &worlds {
            for &(st, win) in &prop_opts {
               let mut nw = w.clone();
               nw.prop_results.insert(*pk, st);
               nw.prop_winner.insert(*pk, win);
               next.push(nw);
            }
         }
         worlds = next;
      }
      worlds
   }

   fn assert_oracle_invariants(&self, label: &str) {
      let worlds = self.build_worlds();
      let mut expected_open_m1: HashMap<Pubkey, u64> = HashMap::new();
      let mut expected_open_cashouts: HashMap<Pubkey, u32> = HashMap::new();
      for mm in &self.mms {
         expected_open_m1.insert(mm.program_id, 0);
         expected_open_cashouts.insert(mm.program_id, 0);
      }

      let mut max_mm_liability: HashMap<Pubkey, u64> = HashMap::new();
      for mm in &self.mms {
         max_mm_liability.insert(mm.program_id, 0);
      }

      // Accumulate exact open_total_payout_mode1 and open_cashout_tickets from raw on-chain bytes.
      for ticket in &self.tickets {
         if ticket.closed {
            continue;
         }
         let Some(acct) = self.env.get_account(&ticket.pda) else {
            continue;
         };
         if acct.data.is_empty() {
            continue;
         }
         match ticket.kind {
            TicketKind::Single => {
               let hdr = BetAccountData::decode_header(&acct.data).expect("decode bet");
               if hdr.result == BetResult::CashedOut {
                  continue;
               }
               let fillers = ref_decode_bet_fillers(&acct.data);
               for f in &fillers {
                  if f.netting_route == NETTING_ROUTE_MODE1_STREAMING {
                     let mm_pk = pubkey_from_addr(&f.mm_address);
                     *expected_open_m1.entry(mm_pk).or_insert(0) +=
                        f.amount.saturating_add(f.reserved_profit);
                  }
               }
            }
            TicketKind::Cashout => {
               let hdr = CashoutAccountData::decode_header(&acct.data).expect("decode cashout");
               let mm_pk = pubkey_from_addr(&hdr.mm);
               *expected_open_cashouts.entry(mm_pk).or_insert(0) += 1;
               let fillers = ref_decode_cashout_fillers(&acct.data);
               for f in &fillers {
                  if f.netting_route == NETTING_ROUTE_MODE1_STREAMING {
                     let f_mm_pk = pubkey_from_addr(&f.mm_address);
                     *expected_open_m1.entry(f_mm_pk).or_insert(0) +=
                        f.amount.saturating_add(f.reserved_profit);
                  }
               }
            }
            TicketKind::Parlay => {
               let hdr = ParlayBetAccountData::decode_header(&acct.data).expect("decode parlay");
               if hdr.result == BetResult::CashedOut {
                  continue;
               }
               if hdr.netting_mode_flags == NETTING_ROUTE_MODE1_STREAMING {
                  let mm_pk = pubkey_from_addr(&hdr.filler_address);
                  *expected_open_m1.entry(mm_pk).or_insert(0) += hdr.payout;
               }
            }
            TicketKind::CashoutParlay => {
               let hdr = CashoutParlayAccountData::decode_header(&acct.data)
                  .expect("decode cashout parlay");
               let mm_pk = pubkey_from_addr(&hdr.mm);
               *expected_open_cashouts.entry(mm_pk).or_insert(0) += 1;
               if hdr.netting_mode_flags == NETTING_ROUTE_MODE1_STREAMING {
                  let f_mm_pk = pubkey_from_addr(&hdr.original_filler_address);
                  *expected_open_m1.entry(f_mm_pk).or_insert(0) += hdr.payout;
               }
            }
         }
      }

      // Brute-force max payout across every outcome world (taking worst-case rollback per ticket).
      for world in &worlds {
         let mut world_liab: HashMap<Pubkey, u64> = HashMap::new();
         for ticket in &self.tickets {
            if ticket.closed {
               continue;
            }
            let Some(acct) = self.env.get_account(&ticket.pda) else {
               continue;
            };
            if acct.data.is_empty() {
               continue;
            }
            match ticket.kind {
               TicketKind::Single => {
                  let hdr = BetAccountData::decode_header(&acct.data).expect("decode bet");
                  if hdr.result == BetResult::CashedOut {
                     continue;
                  }
                  let can_rb = hdr.rollback_deadline == u64::MAX
                     || (hdr.rollback_deadline != 0 && self.now_ts <= hdr.rollback_deadline);
                  let base_out = if hdr.result == BetResult::RolledBack {
                     RefOutcome::RolledBack
                  } else {
                     ref_grade_market(world, &hdr.market_id, hdr.side)
                  };
                  let fillers = ref_decode_bet_fillers(&acct.data);
                  for f in &fillers {
                     let base_pay = ref_single_payout(base_out, f.amount, f.reserved_profit);
                     let worst_pay = if can_rb {
                        base_pay.max(ref_single_payout(
                           RefOutcome::RolledBack,
                           f.amount,
                           f.reserved_profit,
                        ))
                     } else {
                        base_pay
                     };
                     let mm_pk = pubkey_from_addr(&f.mm_address);
                     *world_liab.entry(mm_pk).or_insert(0) += worst_pay;
                  }
               }
               TicketKind::Cashout => {
                  let hdr = CashoutAccountData::decode_header(&acct.data).expect("decode cashout");
                  let can_rb = hdr.rollback_deadline == u64::MAX
                     || (hdr.rollback_deadline != 0 && self.now_ts <= hdr.rollback_deadline);
                  let base_out = if hdr.result == BetResult::RolledBack {
                     RefOutcome::RolledBack
                  } else {
                     ref_grade_market(world, &hdr.market_id, hdr.side)
                  };
                  let fillers = ref_decode_cashout_fillers(&acct.data);
                  for f in &fillers {
                     let base_pay = ref_single_payout(base_out, f.amount, f.reserved_profit);
                     let worst_pay = if can_rb {
                        base_pay.max(ref_single_payout(
                           RefOutcome::RolledBack,
                           f.amount,
                           f.reserved_profit,
                        ))
                     } else {
                        base_pay
                     };
                     let mm_pk = pubkey_from_addr(&f.mm_address);
                     *world_liab.entry(mm_pk).or_insert(0) += worst_pay;
                  }
               }
               TicketKind::Parlay => {
                  let hdr = ParlayBetAccountData::decode_header(&acct.data).expect("decode parlay");
                  if hdr.result == BetResult::CashedOut {
                     continue;
                  }
                  let legs = ref_decode_parlay_legs(&acct.data);
                  let leg_odds: Vec<u32> = legs.iter().map(|l| l.odds_scaled).collect();
                  let base_outcomes: Vec<RefOutcome> = legs
                     .iter()
                     .map(|l| match l.result {
                        BetResult::RolledBack => RefOutcome::RolledBack,
                        _ => ref_grade_market(world, &l.market_id, l.side),
                     })
                     .collect();
                  let mut worst = ref_parlay_payout(
                     &base_outcomes,
                     &leg_odds,
                     hdr.amount,
                     hdr.payout,
                     hdr.is_negated,
                  );
                  let rb_mask_count = legs.len().min(3);
                  let rb_eligible: Vec<bool> = legs
                     .iter()
                     .enumerate()
                     .map(|(i, l)| {
                        l.event_state_sequence >= 2
                           && ((hdr.late_rolled_back_mask & (1u64 << i)) != 0
                              || hdr.rollback_deadline == u64::MAX
                              || (hdr.rollback_deadline != 0
                                 && self.now_ts <= hdr.rollback_deadline))
                     })
                     .collect();
                  if rb_eligible.iter().any(|&b| b) {
                     let limit = 1usize << rb_mask_count;
                     for mask in 1..limit {
                        let mut alt = base_outcomes.clone();
                        let mut valid = true;
                        for i in 0..rb_mask_count {
                           if (mask & (1 << i)) != 0 {
                              if !rb_eligible[i] {
                                 valid = false;
                                 break;
                              }
                              alt[i] = RefOutcome::RolledBack;
                           }
                        }
                        if valid {
                           let p = ref_parlay_payout(
                              &alt,
                              &leg_odds,
                              hdr.amount,
                              hdr.payout,
                              hdr.is_negated,
                           );
                           if p > worst {
                              worst = p;
                           }
                        }
                     }
                  }
                  let mm_pk = pubkey_from_addr(&hdr.filler_address);
                  *world_liab.entry(mm_pk).or_insert(0) += worst;
               }
               TicketKind::CashoutParlay => {
                  let hdr = CashoutParlayAccountData::decode_header(&acct.data)
                     .expect("decode cashout parlay");
                  let legs = ref_decode_cashout_parlay_legs(&acct.data);
                  let leg_odds: Vec<u32> = legs.iter().map(|l| l.odds_scaled).collect();
                  let base_outcomes: Vec<RefOutcome> = legs
                     .iter()
                     .map(|l| match l.result {
                        BetResult::RolledBack => RefOutcome::RolledBack,
                        _ => ref_grade_market(world, &l.market_id, l.side),
                     })
                     .collect();
                  let mut worst = ref_parlay_payout(
                     &base_outcomes,
                     &leg_odds,
                     hdr.amount,
                     hdr.payout,
                     hdr.is_negated,
                  );
                  let rb_eligible: Vec<bool> = legs
                     .iter()
                     .enumerate()
                     .map(|(i, l)| {
                        l.orig_event_state_sequence >= 2
                           && ((hdr.late_rolled_back_mask & (1u64 << i)) != 0
                              || hdr.rollback_deadline == u64::MAX
                              || (hdr.rollback_deadline != 0
                                 && self.now_ts <= hdr.rollback_deadline))
                     })
                     .collect();
                  if rb_eligible.iter().any(|&b| b) {
                     let limit = 1usize << legs.len().min(3);
                     for mask in 1..limit {
                        let mut alt = base_outcomes.clone();
                        let mut valid = true;
                        for i in 0..legs.len().min(3) {
                           if (mask & (1 << i)) != 0 {
                              if !rb_eligible[i] {
                                 valid = false;
                                 break;
                              }
                              alt[i] = RefOutcome::RolledBack;
                           }
                        }
                        if valid {
                           let p = ref_parlay_payout(
                              &alt,
                              &leg_odds,
                              hdr.amount,
                              hdr.payout,
                              hdr.is_negated,
                           );
                           if p > worst {
                              worst = p;
                           }
                        }
                     }
                  }
                  let mm_pk = pubkey_from_addr(&hdr.original_filler_address);
                  *world_liab.entry(mm_pk).or_insert(0) += worst;
               }
            }
         }
         for (mm_pk, val) in world_liab {
            let entry = max_mm_liability.entry(mm_pk).or_insert(0);
            if val > *entry {
               *entry = val;
            }
         }
      }

      for mm in &self.mms {
         let (m0, m1, open_m1, open_co, _mode, _seq) =
            read_enc_fields(&self.env, &mm.encumbrance());
         let enc_total = m0.saturating_add(m1);
         let liab_bal = read_token_balance(&self.env, &mm.liability_ata());
         let exp_open_m1 = *expected_open_m1.get(&mm.program_id).unwrap_or(&0);
         let exp_open_co = *expected_open_cashouts.get(&mm.program_id).unwrap_or(&0);
         let worst_pay = *max_mm_liability.get(&mm.program_id).unwrap_or(&0);
         let deferred = self.deferred_m1_shortfall_mms.contains(&mm.program_id);

         assert_eq!(
            open_m1, exp_open_m1,
            "[{label}] mm slot {} open_total_payout_mode1 mismatch: onchain={open_m1} oracle={exp_open_m1}",
            mm.slot
         );
         assert_eq!(
            open_co, exp_open_co,
            "[{label}] mm slot {} open_cashout_tickets mismatch: onchain={open_co} oracle={exp_open_co}",
            mm.slot
         );
         if !deferred {
            assert!(
               liab_bal >= enc_total,
               "[{label}] mm slot {} vault shortfall: liab={liab_bal} < enc_total={enc_total} (m0={m0}, m1={m1})",
               mm.slot
            );
            assert!(
               enc_total >= worst_pay,
               "[{label}] mm slot {} UNDER-ENCUMBERED: enc_total={enc_total} (m0={m0}, m1={m1}) < oracle_max_world_payout={worst_pay}",
               mm.slot
            );
         }
         assert!(
            liab_bal >= worst_pay,
            "[{label}] mm slot {} TRUE INSOLVENCY: liab={liab_bal} < oracle_max_world_payout={worst_pay}",
            mm.slot
         );
      }
   }

   fn set_live_cashout_delay(&mut self, delay_secs: u32) {
      let ix = self.env.agg_ix(
         SET_LIVE_CASHOUT_DELAY_IX_DISCRIMINATOR,
         delay_secs.to_le_bytes().to_vec(),
         vec![
            AccountMeta::new_readonly(admin(), true),
            AccountMeta::new(config_pda(), false),
            AccountMeta::new_readonly(solana_sdk_ids::system_program::ID, false),
         ],
      );
      let r = self.env.run_ix(ix);
      assert!(r.program_result.is_ok(), "set_live_cashout_delay {:?}", r);
   }

   fn set_netting_route_freeze(
      &mut self,
      mm: &MmKeys,
      eid: &EventId,
      period: u8,
      frozen: u8,
   ) {
      let np = mm.netting_for_period(eid, period);
      let scope = NettingScopeIxData {
         event_id: *eid,
         period,
         operator: market_operator(),
         mint: mint_pubkey().to_bytes().into(),
      };
      let mut scope_buf = [0u8; NETTING_SCOPE_IX_LEN];
      zeropod::write(&scope, &mut scope_buf).unwrap();
      let mut data = Vec::with_capacity(1 + NETTING_SCOPE_IX_LEN + 1);
      data.push(SET_NETTING_ROUTE_FREEZE_IX_DISCRIMINATOR);
      data.extend_from_slice(&scope_buf);
      data.push(frozen);
      let ix = Instruction {
         program_id: agg_program_id(),
         accounts: vec![
            AccountMeta::new_readonly(mm.admin, true),
            AccountMeta::new_readonly(config_pda(), false),
            AccountMeta::new_readonly(mm.program_id, false),
            AccountMeta::new_readonly(mm.config, false),
            AccountMeta::new_readonly(mm.encumbrance(), false),
            AccountMeta::new(np, false),
         ],
         data,
      };
      let r = self.env.run_ix(ix);
      assert!(r.program_result.is_ok(), "set_netting_route_freeze {:?}", r);
   }

   fn try_greedy_withdraw_check(&mut self, mm: &MmKeys, label: &str) {
      let (m0, m1, _open_m1, _open_co, _mode, _seq) =
         read_enc_fields(&self.env, &mm.encumbrance());
      let enc_total = m0.saturating_add(m1);
      let liab_bal = read_token_balance(&self.env, &mm.liability_ata());
      let free = liab_bal.saturating_sub(enc_total);

      // Always attempt withdrawing 1 atom too much -> must be rejected.
      let over_amt = free.saturating_add(1);
      let over_ix = withdraw_ix(mm, over_amt);
      let r_over = self.env.run_ix(over_ix);
      crate::common::assert_program_err(
         &r_over,
         solana_program_error::ProgramError::InvalidInstructionData,
      );

      // If free > 0, withdraw half or full free balance and verify invariants hold.
      if free > 0 {
         let ok_ix = withdraw_ix(mm, free);
         let r_ok = self.env.run_ix(ok_ix);
         assert!(
            r_ok.program_result.is_ok(),
            "[{label}] greedy withdraw of {free} failed: {:?}",
            r_ok
         );
         self.assert_oracle_invariants(label);
      }
   }

   fn run_full_mode1_proof(
      &mut self,
      mm: &MmKeys,
      pending_events: &mut Vec<DeltaEvent>,
      label: &str,
   ) {
      let mirror = self
         .mode1_mirrors
         .entry(mm.program_id)
         .or_insert_with(BookMirror::new);
      let evs = core::mem::take(pending_events);
      run_mode1_proof_cycle(&mut self.env, mm.admin, mm, mirror, &evs, false);
      self.deferred_m1_shortfall_mms.remove(&mm.program_id);
      self.assert_oracle_invariants(label);
   }

   fn resolve_and_drain_all(
      &mut self,
      rng: &mut Rng,
      pending_m1: &mut HashMap<Pubkey, Vec<DeltaEvent>>,
      label: &str,
   ) {
      // Advance clock past all rollback windows and cashout delays.
      self.now_ts = self.now_ts.saturating_add(10_000);
      self.env.set_clock_unix_timestamp(self.now_ts as i64);

      // Pick random final scorelines and prop results and post them.
      let mut final_scores: HashMap<(u64, u64, u8, u8), (u16, u16)> = HashMap::new();
      let mut posted_events = HashSet::new();
      for mid in self.score_markets.clone() {
         let ek = ref_event_key(&mid);
         if posted_events.insert(ek) {
            let h = rng.gen_range((MAX_SCORE + 1) as usize) as u16;
            let a = rng.gen_range((MAX_SCORE + 1) as usize) as u16;
            final_scores.insert(ek, (h, a));
            let rp = event_result_pda(&mid.event_id, &mid.operator, mid.period);
            self.env.upsert(rp, system_owned_empty());
            let r = self.env.run_ix(post_event_result_instruction(
               admin(),
               &mid.event_id,
               mid.operator,
               mid.period,
               EventResultStatus::Final,
               h,
               a,
            ));
            assert!(r.program_result.is_ok(), "post_event_result {:?}", r);
         }
      }

      for mid in self.prop_markets.clone() {
         let win = rng.gen_range(2) as u8;
         let st = match rng.gen_range(4) {
            0 => MarketResultStatus::Resolved,
            1 => MarketResultStatus::Resolved,
            2 => MarketResultStatus::Push,
            _ => MarketResultStatus::Cancelled,
         };
         let rp = market_result_pda(&mid);
         self.env.upsert(rp, system_owned_empty());
         let r = self.env.run_ix(post_market_result_instruction(admin(), &mid, st, win));
         assert!(r.program_result.is_ok(), "post_market_result {:?}", r);
      }

      // 1. Claim all open cashout escrows first (clock is well past delay).
      for idx in 0..self.tickets.len() {
         if self.tickets[idx].closed {
            continue;
         }
         if let Some(escrow_pda) = self.tickets[idx].escrow_pda {
            let Some(esc_acc) = self.env.get_account(&escrow_pda) else {
               continue;
            };
            if esc_acc.data.len() == 0 || esc_acc.data[0] != CASHOUT_ESCROW_DISCRIMINATOR {
               continue;
            }
            let esc = CashoutEscrow::decode(&esc_acc.data).expect("decode escrow");
            let orig_pda = self.tickets[idx].pda;
            let co_mm = pubkey_from_addr(&esc.market_maker);
            let co_mm_keys = *self.mm_by_pubkey(&co_mm).expect("co_mm keys");
            let esc_user = pubkey_from_addr(&esc.owner);
            let esc_user_ata = if esc_user == user() {
               user_collateral_ata()
            } else {
               user_b_collateral_ata()
            };
            let co_pda = if esc.is_parlay {
               cashout_parlay_pda_for(&co_mm, esc.cashout_id)
            } else {
               cashout_pda_for(&co_mm, esc.cashout_id)
            };
            let escrow_ata = bet_token_ata(&escrow_pda);
            let mut ev_seqs = Vec::new();
            if self.tickets[idx].is_live {
               let mid = &self.tickets[idx].markets[0];
               let es = event_seq_pda(&mid.event_id, &mid.operator);
               if self.env.get_account(&es).is_none() {
                  self.env.upsert(es, system_owned_empty());
               }
               ev_seqs.push(es);
            }
            let mut ix = claim_cashout_escrow_instruction_with_event_seqs(
               escrow_pda,
               escrow_ata,
               orig_pda,
               co_pda,
               &ev_seqs,
            );
            ix.accounts[3] = AccountMeta::new_readonly(esc_user, false);
            ix.accounts[4] = AccountMeta::new(esc_user_ata, false);
            ix.accounts[15] = AccountMeta::new(co_mm_keys.encumbrance(), false);
            let mid = &self.tickets[idx].markets[0];
            if market_uses_event_result(mid) {
               let np = co_mm_keys.netting_for_period(&mid.event_id, mid.period);
               if self.env.get_account(&np).map_or(false, |a| !a.data.is_empty()) {
                  ix.accounts[16] = AccountMeta::new(np, false);
               }
            }
            let r = self.env.run_ix(ix);
            assert!(r.program_result.is_ok(), "[{label}] claim_cashout_escrow {:?}", r);
            self.tickets[idx].escrow_pda = None;
            self.assert_oracle_invariants(label);
         }
      }

      // 2. Apply results to all parlays / cashout parlays.
      for idx in 0..self.tickets.len() {
         if self.tickets[idx].closed {
            continue;
         }
         if matches!(self.tickets[idx].kind, TicketKind::Parlay | TicketKind::CashoutParlay) {
            let pda = self.tickets[idx].pda;
            let Some(acct) = self.env.get_account(&pda) else {
               continue;
            };
            if acct.data.is_empty() {
               continue;
            }
            let is_cashed = match self.tickets[idx].kind {
               TicketKind::Parlay => {
                  ParlayBetAccountData::decode_header(&acct.data).unwrap().result
                     == BetResult::CashedOut
               }
               TicketKind::CashoutParlay => {
                  CashoutParlayAccountData::decode_header(&acct.data).unwrap().result
                     == BetResult::CashedOut
               }
               _ => false,
            };
            if is_cashed {
               continue;
            }
            let mut leg_indices = Vec::new();
            let mut rpdas = Vec::new();
            for (li, mid) in self.tickets[idx].markets.iter().enumerate() {
               leg_indices.push(li as u8);
               let rp = if market_uses_event_result(mid) {
                  event_result_pda(&mid.event_id, &mid.operator, mid.period)
               } else {
                  market_result_pda(mid)
               };
               rpdas.push(rp);
            }
            let r = self.env.run_ix(apply_results_to_parlay_instruction(
               pda,
               &leg_indices,
               &rpdas,
            ));
            assert!(r.program_result.is_ok(), "[{label}] apply_results_to_parlay {:?}", r);
         }
      }

      // 3. Sort tickets adversarially: Cashout/CashoutParlay & non-winning singles first, winners last.
      let mut order: Vec<usize> = (0..self.tickets.len())
         .filter(|&i| !self.tickets[i].closed)
         .collect();
      order.sort_by_key(|&i| match self.tickets[i].kind {
         TicketKind::Cashout | TicketKind::CashoutParlay => 0u8,
         TicketKind::Single => 1u8,
         TicketKind::Parlay => 2u8,
      });

      for idx in order {
         let ticket = self.tickets[idx].clone();
         let Some(acct) = self.env.get_account(&ticket.pda) else {
            self.tickets[idx].closed = true;
            continue;
         };
         if acct.data.is_empty() {
            self.tickets[idx].closed = true;
            continue;
         }
         match ticket.kind {
            TicketKind::Single => {
               let hdr = BetAccountData::decode_header(&acct.data).expect("decode bet");
               if hdr.result == BetResult::CashedOut {
                  self.tickets[idx].closed = true;
                  continue;
               }
               let fillers = ref_decode_bet_fillers(&acct.data);
               let groups: Vec<(&MmKeys, Pubkey)> = fillers
                  .iter()
                  .map(|f| {
                     let mm_pk = pubkey_from_addr(&f.mm_address);
                     let mm_keys = self.mm_by_pubkey(&mm_pk).expect("mm keys");
                     let np = if f.netting_route == NETTING_ROUTE_MODE0_NETTED {
                        mm_keys.netting_for_period(&hdr.market_id.event_id, hdr.market_id.period)
                     } else {
                        solana_sdk_ids::system_program::ID
                     };
                     (mm_keys, np)
                  })
                  .collect();
               let rp = if hdr.result == BetResult::RolledBack {
                  solana_sdk_ids::system_program::ID
               } else if market_uses_event_result(&hdr.market_id) {
                  event_result_pda(
                     &hdr.market_id.event_id,
                     &hdr.market_id.operator,
                     hdr.market_id.period,
                  )
               } else {
                  market_result_pda(&hdr.market_id)
               };
               let user_ata = if ticket.owner == user() {
                  user_collateral_ata()
               } else {
                  user_b_collateral_ata()
               };
               let mut ix = settle_bet_instruction_mms_with_result(
                  ticket.owner,
                  user_ata,
                  ticket.pda,
                  ticket.orig_bet_id,
                  rp,
                  &groups,
               );
               if hdr.event_state_sequence >= 2 {
                  let es = event_seq_pda(&hdr.market_id.event_id, &hdr.market_id.operator);
                  if self.env.get_account(&es).map(|a| a.data.is_empty()).unwrap_or(true) {
                     self.env.upsert(es, system_owned_empty());
                     let r_seq = self.env.run_ix(post_event_seq_instruction(
                        admin(),
                        &hdr.market_id.event_id,
                        hdr.market_id.operator,
                        &[(2, u64::MAX)],
                     ));
                     assert!(r_seq.program_result.is_ok(), "[{label}] post_event_seq {:?}", r_seq);
                  }
                  ix.accounts[12] = AccountMeta::new_readonly(es, false);
               }
               let r = self.env.run_ix(ix);
               assert!(r.program_result.is_ok(), "[{label}] settle_bet {:?}", r);
               for f in &fillers {
                  if f.netting_route == NETTING_ROUTE_MODE1_STREAMING {
                     let mm_pk = pubkey_from_addr(&f.mm_address);
                     pending_m1.entry(mm_pk).or_default().push(DeltaEvent::Remove {
                  kind: TICKET_KIND_SINGLE,
                  stake: f.amount,
                  reserved_profit: f.reserved_profit,
                  legs: vec![leg_input_from_market_at(
                     &hdr.market_id,
                     hdr.side,
                     0,
                     hdr.timestamp,
                  )],
               });
                  }
               }
            }
            TicketKind::Cashout => {
               let hdr = CashoutAccountData::decode_header(&acct.data).expect("decode cashout");
               let fillers = ref_decode_cashout_fillers(&acct.data);
               let owner_mm = *self
                  .mm_by_pubkey(&pubkey_from_addr(&hdr.mm))
                  .expect("owner mm");
               let f0 = &fillers[0];
               let filler_mm = *self
                  .mm_by_pubkey(&pubkey_from_addr(&f0.mm_address))
                  .expect("filler mm");
               let np = if f0.netting_route == NETTING_ROUTE_MODE0_NETTED {
                  filler_mm.netting_for_period(&hdr.market_id.event_id, hdr.market_id.period)
               } else {
                  solana_sdk_ids::system_program::ID
               };
               let rp = if hdr.result == BetResult::RolledBack {
                  solana_sdk_ids::system_program::ID
               } else if market_uses_event_result(&hdr.market_id) {
                  event_result_pda(
                     &hdr.market_id.event_id,
                     &hdr.market_id.operator,
                     hdr.market_id.period,
                  )
               } else {
                  market_result_pda(&hdr.market_id)
               };
               let co_ev_seq = if hdr.orig_event_state_sequence >= 2 {
                  let es = event_seq_pda(&hdr.market_id.event_id, &hdr.market_id.operator);
                  if self.env.get_account(&es).map(|a| a.data.is_empty()).unwrap_or(true) {
                     self.env.upsert(es, system_owned_empty());
                     let r_seq = self.env.run_ix(post_event_seq_instruction(
                        admin(),
                        &hdr.market_id.event_id,
                        hdr.market_id.operator,
                        &[(2, u64::MAX)],
                     ));
                     assert!(r_seq.program_result.is_ok(), "[{label}] post_event_seq {:?}", r_seq);
                  }
                  es
               } else {
                  solana_sdk_ids::system_program::ID
               };
               let orig_owner = pubkey_from_addr(&hdr.orig_owner);
               let escrow_pda = cashout_escrow_pda_for(&orig_owner, hdr.orig_bet_id, false);
               if self.env.get_account(&escrow_pda).is_none() {
                  self.env.upsert(escrow_pda, system_owned_empty());
               }
               let mut metas = settle_cashout_metas_for_with_seq(
                  &owner_mm,
                  &filler_mm,
                  ticket.pda,
                  hdr.orig_bet_id,
                  rp,
                  co_ev_seq,
                  np,
               );
               metas[9] = AccountMeta::new_readonly(escrow_pda, false);
               let ix = Instruction::new_with_bytes(
                  agg_program_id(),
                  &[SETTLE_BET_IX_DISCRIMINATOR],
                  metas,
               );
               let r = self.env.run_ix(ix);
               assert!(r.program_result.is_ok(), "[{label}] settle_cashout {:?}", r);
               if f0.netting_route == NETTING_ROUTE_MODE1_STREAMING {
                  let mm_pk = pubkey_from_addr(&f0.mm_address);
                  pending_m1.entry(mm_pk).or_default().push(DeltaEvent::Remove {
                     kind: TICKET_KIND_SINGLE,
                     stake: f0.amount,
                     reserved_profit: f0.reserved_profit,
                     legs: vec![leg_input_from_market_at(
                        &hdr.market_id,
                        hdr.side,
                        0,
                        hdr.orig_timestamp,
                     )],
                  });
               }
            }
            TicketKind::Parlay => {
               let hdr = ParlayBetAccountData::decode_header(&acct.data).expect("decode parlay");
               if hdr.result == BetResult::CashedOut {
                  self.tickets[idx].closed = true;
                  continue;
               }
               let filler_mm = self
                  .mm_by_pubkey(&pubkey_from_addr(&hdr.filler_address))
                  .expect("parlay filler mm");
               let np = if hdr.netting_mode_flags == NETTING_ROUTE_MODE0_NETTED {
                  filler_mm.netting_for_period(
                     &ticket.markets[0].event_id,
                     ticket.markets[0].period,
                  )
               } else {
                  solana_sdk_ids::system_program::ID
               };
               let r = self.env.run_ix(settle_parlay_instruction_for_with_seqs(
                  filler_mm,
                  ticket.pda,
                  hdr.bet_id,
                  np,
                  solana_sdk_ids::system_program::ID,
                  None,
                  &[],
               ));
               assert!(r.program_result.is_ok(), "[{label}] settle_parlay {:?}", r);
            }
            TicketKind::CashoutParlay => {
               let hdr = CashoutParlayAccountData::decode_header(&acct.data)
                  .expect("decode cashout parlay");
               let owner_mm = self
                  .mm_by_pubkey(&pubkey_from_addr(&hdr.mm))
                  .expect("co parlay owner mm");
               let filler_mm = self
                  .mm_by_pubkey(&pubkey_from_addr(&hdr.original_filler_address))
                  .expect("co parlay filler mm");
               let np = if hdr.netting_mode_flags == NETTING_ROUTE_MODE0_NETTED {
                  filler_mm.netting_for_period(
                     &ticket.markets[0].event_id,
                     ticket.markets[0].period,
                  )
               } else {
                  solana_sdk_ids::system_program::ID
               };
               let r = self.env.run_ix(settle_cashout_parlay_instruction_for(
                  owner_mm,
                  filler_mm,
                  ticket.pda,
                  hdr.orig_bet_id,
                  np,
                  solana_sdk_ids::system_program::ID,
                  None,
               ));
               assert!(r.program_result.is_ok(), "[{label}] settle_cashout_parlay {:?}", r);
            }
         }
         self.tickets[idx].closed = true;
      }

      // 4. Assert zero residual encumbrance, zero open Mode 1 payout, zero open cashouts, and full drain!
      for mm in &self.mms {
         let (m0, m1, open_m1, open_co, _mode, _seq) =
            read_enc_fields(&self.env, &mm.encumbrance());
         assert_eq!(m0, 0, "[{label}] mm slot {} residual encumbrance_mode0={m0}", mm.slot);
         assert_eq!(m1, 0, "[{label}] mm slot {} residual encumbrance_mode1={m1}", mm.slot);
         assert_eq!(
            open_m1, 0,
            "[{label}] mm slot {} residual open_total_payout_mode1={open_m1}",
            mm.slot
         );
         assert_eq!(
            open_co, 0,
            "[{label}] mm slot {} residual open_cashout_tickets={open_co}",
            mm.slot
         );

         let rem = read_token_balance(&self.env, &mm.liability_ata());
         if rem > 0 {
            let r = self.env.run_ix(withdraw_ix(mm, rem));
            assert!(
               r.program_result.is_ok(),
               "[{label}] final full drain withdraw of {rem} failed: {:?}",
               r
            );
            assert_eq!(read_token_balance(&self.env, &mm.liability_ata()), 0);
         }
      }
   }
}

fn withdraw_ix(mm: &MmKeys, amount: u64) -> Instruction {
   Instruction::new_with_bytes(
      agg_program_id(),
      &[
         &[WITHDRAW_FROM_LIABILITY_ACCOUNT_IX_DISCRIMINATOR][..],
         &amount.to_le_bytes()[..],
      ]
      .concat(),
      vec![
         AccountMeta::new(mm.admin, true),
         AccountMeta::new_readonly(mm.program_id, false),
         AccountMeta::new(mm.config, false),
         AccountMeta::new(mm.encumbrance(), false),
         AccountMeta::new(mm.liability_ata(), false),
         AccountMeta::new(mm.collateral_ata(), false),
         AccountMeta::new_readonly(config_pda(), false),
         AccountMeta::new_readonly(mint_pubkey(), false),
         AccountMeta::new_readonly(token::ID, false),
      ],
   )
}

fn crank_live_netting_ix(
   ticket: Pubkey,
   fillers: &[(Pubkey, Pubkey, Pubkey)],
) -> Instruction {
   let mut accounts = vec![
      AccountMeta::new(ticket, false),
      AccountMeta::new_readonly(clock_sysvar_pubkey(), false),
   ];
   for &(mm_prog, mm_enc, mm_net) in fillers {
      accounts.push(AccountMeta::new_readonly(mm_prog, false));
      accounts.push(AccountMeta::new(mm_enc, false));
      accounts.push(AccountMeta::new(mm_net, false));
   }
   Instruction {
      program_id: agg_program_id(),
      accounts,
      data: vec![CRANK_LIVE_NETTING_IX_DISCRIMINATOR],
   }
}

fn migrate_ticket_ix(
   disc: u8,
   authority: Pubkey,
   mm: &MmKeys,
   ticket: Pubkey,
   escrow: Pubkey,
   netting_pda: Pubkey,
   filler_idx: Option<u8>,
   include_rent: bool,
) -> Instruction {
   let mut data = vec![disc];
   if let Some(fi) = filler_idx {
      data.push(fi);
   }
   let mut accounts = vec![
      AccountMeta::new(authority, true),
      AccountMeta::new_readonly(config_pda(), false),
      AccountMeta::new_readonly(agg_program_id(), false),
      AccountMeta::new(ticket, false),
      AccountMeta::new_readonly(escrow, false),
      AccountMeta::new_readonly(mm.program_id, false),
      AccountMeta::new_readonly(mm.mm_info(), false),
      AccountMeta::new(mm.config, false),
      AccountMeta::new(mm.encumbrance(), false),
      AccountMeta::new(mm.collateral_ata(), false),
      AccountMeta::new(mm.liability_ata(), false),
      AccountMeta::new(netting_pda, false),
      AccountMeta::new_readonly(mint_pubkey(), false),
      AccountMeta::new_readonly(token::ID, false),
      AccountMeta::new_readonly(solana_sdk_ids::system_program::id(), false),
   ];
   if include_rent {
      accounts.push(AccountMeta::new_readonly(rent_sysvar_pubkey(), false));
   }
   Instruction {
      program_id: agg_program_id(),
      accounts,
      data,
   }
}

fn mkt(
   eid: EventId,
   period: u8,
   mkt: u16,
   is_pregame: bool,
) -> MarketId {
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

fn fill_cashout_ix_for_mm(
   filler_mm: &MmKeys,
   bet_owner: Pubkey,
   bet_owner_ata: Pubkey,
   data: &FillCashoutIxData,
   bet_pda: Pubkey,
   cashout_pda: Pubkey,
   escrow_pda: Pubkey,
   escrow_ata: Pubkey,
   market: &MarketId,
   mm_netting: Pubkey,
) -> Instruction {
   let sys = solana_sdk_ids::system_program::ID;
   let eid = market.event_id;
   let escrow_pda_meta = if escrow_pda == sys {
      AccountMeta::new_readonly(cashout_escrow_pda_for(&bet_owner, data.orig_bet_id, false), false)
   } else {
      AccountMeta::new(escrow_pda, false)
   };
   let escrow_ata_meta = if escrow_ata == sys {
      AccountMeta::new_readonly(sys, false)
   } else {
      AccountMeta::new(escrow_ata, false)
   };
   let netting_meta = if mm_netting == sys {
      AccountMeta::new(sys, false)
   } else {
      AccountMeta::new(mm_netting, false)
   };
   let metas = vec![
      AccountMeta::new(bet_feepayer(), true),
      AccountMeta::new_readonly(sys, false),
      AccountMeta::new(bet_feepayer(), false),
      AccountMeta::new_readonly(bet_owner, true),
      AccountMeta::new(bet_owner_ata, false),
      AccountMeta::new(bet_pda, false),
      AccountMeta::new(cashout_pda, false),
      escrow_pda_meta,
      escrow_ata_meta,
      AccountMeta::new_readonly(config_pda(), false),
      AccountMeta::new_readonly(agg_program_id(), false),
      AccountMeta::new_readonly(mint_pubkey(), false),
      AccountMeta::new_readonly(token::ID, false),
      AccountMeta::new_readonly(mollusk_svm_programs_token::associated_token::ID, false),
      AccountMeta::new_readonly(rent_sysvar_pubkey(), false),
      AccountMeta::new_readonly(sys, false),
      AccountMeta::new_readonly(clock_sysvar_pubkey(), false),
      AccountMeta::new_readonly(filler_mm.program_id, false),
      AccountMeta::new(filler_mm.config, false),
      AccountMeta::new(filler_mm.event_state(&eid), false),
      AccountMeta::new(filler_mm.market_data(market), false),
      AccountMeta::new(filler_mm.encumbrance(), false),
      AccountMeta::new(filler_mm.liability_ata(), false),
      AccountMeta::new(filler_mm.collateral_ata(), false),
      AccountMeta::new(filler_mm.mm_info(), false),
      netting_meta,
   ];
   let mut buf = vec![FILL_CASHOUT_IX_DISCRIMINATOR];
   let mut payload = [0u8; FILL_CASHOUT_IX_DATA_LEN];
   data.write_wire(&mut payload).expect("fill cashout wire");
   buf.extend_from_slice(&payload);
   Instruction::new_with_bytes(agg_program_id(), &buf, metas)
}

fn setup_mode_env(mode: u8) -> FuzzState {
   let ev_a = event_id_soccer();
   let ev_b = event_id_soccer_b();
   let mid_1x2_pre = mkt(ev_a, 1, 1, true);
   let mid_ou025_live = mkt(ev_a, 1, 51, false);
   let mid_ah_pre = mkt(ev_a, 1, 400, true);
   let mid_tot_pre = mkt(ev_a, 1, 1005, true);
   let mid_btts_pre = mkt(ev_a, 1, 4, true);
   let mut mid_prop_pre = mkt(ev_a, 1, 1002, true);
   mid_prop_pre.player = 7;
   let mid_b_1x2_pre = mkt(ev_b, 1, 1, true);

   let body_3 = oracle_body_three_outcome(21_000, 34_000, 32_000);
   let body_2 = oracle_body_two_outcome(19_500, 19_500);
   let body_2_alt = oracle_body_two_outcome(20_500, 18_500);

   let markets: Vec<(MarketId, &[u8])> = vec![
      (mid_1x2_pre, body_3.as_slice()),
      (mid_ou025_live, body_2.as_slice()),
      (mid_ah_pre, body_2_alt.as_slice()),
      (mid_tot_pre, body_2.as_slice()),
      (mid_btts_pre, body_2.as_slice()),
      (mid_prop_pre, body_2.as_slice()),
      (mid_b_1x2_pre, body_3.as_slice()),
   ];

   let mut env = Env::new();
   env.bootstrap_mm_with_markets(&markets);
   env.set_clock_unix_timestamp(START_TS as i64);
   env.approve_netting_operator(market_operator(), true);

   let mm0 = MmKeys::default_mm();
   let mm1 = MmKeys::extra(1);
   env.bootstrap_extra_mm(&mm1, &markets);

   // Seed extra free collateral so withdrawals are meaningful.
   for mm in &[mm0, mm1] {
      let r = env.run_ix(set_vault_portfolio_mode_instruction(mm, mode));
      assert!(r.program_result.is_ok(), "set_vault_portfolio_mode {:?}", r);
      if mode == PORTFOLIO_MODE_GRIDS || mode == PORTFOLIO_MODE_HYBRID {
         let np_a = mm.netting_for_period(&ev_a, 1);
         env.upsert(np_a, system_owned_empty());
         let ra = env.run_ix(create_netting_account_instruction(
            mm,
            &ev_a,
            1,
            market_operator(),
            mint_pubkey(),
            NettingKind::FixedScorelineGrid,
         ));
         assert!(ra.program_result.is_ok(), "create_netting ev_a {:?}", ra);
      }
   }

   FuzzState {
      env,
      now_ts: START_TS,
      mms: vec![mm0, mm1],
      events: vec![ev_a, ev_b],
      score_markets: vec![
         mid_1x2_pre,
         mid_ou025_live,
         mid_ah_pre,
         mid_tot_pre,
         mid_btts_pre,
         mid_b_1x2_pre,
      ],
      prop_markets: vec![mid_prop_pre],
      tickets: Vec::new(),
      next_bet_id: 1_000,
      next_cashout_id: 50_000,
      mode1_mirrors: HashMap::new(),
      deferred_m1_shortfall_mms: HashSet::new(),
   }
}

#[test]
fn stateful_fuzz_mode0_cashout_crank_rollback() {
   for seed in 0u64..16 {
      let mut rng = Rng::new(0xA0_u64.wrapping_add(seed * 1337));
      let mut st = setup_mode_env(PORTFOLIO_MODE_GRIDS);
      st.set_live_cashout_delay(CASHOUT_DELAY_SECS);
      let mut pending_m1: HashMap<Pubkey, Vec<DeltaEvent>> = HashMap::new();

      for step in 0..32 {
         let label = format!("mode0 seed={seed} step={step}");
         let action = rng.gen_range(100);

         if action < 40 {
            // Fill single bet (pregame or live, score or prop, user or user_b, mm0 or mm1).
            let mid = if rng.gen_bool(1, 5) {
               st.prop_markets[0]
            } else {
               st.score_markets[rng.gen_range(st.score_markets.len())]
            };
            let side = if mid.mkt == 1 {
               rng.gen_range(3) as u8
            } else {
               rng.gen_range(2) as u8
            };
            let bettor_is_b = rng.gen_bool(1, 3);
            let owner = if bettor_is_b { user_b() } else { user() };
            let owner_ata = if bettor_is_b {
               user_b_collateral_ata()
            } else {
               user_collateral_ata()
            };
            let mm_idx = rng.gen_range(st.mms.len());
            let mm = st.mms[mm_idx];
            let np = if market_uses_event_result(&mid) && mid.event_id.event == st.events[0].event {
               mm.netting_for_period(&mid.event_id, mid.period)
            } else {
               fill_bet_netting_placeholder()
            };
            let bet_id = st.next_bet_id;
            st.next_bet_id += 1;
            let bet_pda = bet_pda_for(&owner, bet_id);
            st.env.upsert(bet_pda, system_owned_empty());
            let stake = (1 + rng.gen_range(10) as u64) * 1_000_000;
            let seq = if crate::common::test_market_is_pregame(&mid) { 1u16 } else { 2u16 };
            st.env.patch_event_state_sequence_at(&mm, &mid.event_id, seq);
            let data = FillBetIxData {
               bet_id,
               market_id: mid,
               side,
               amount: stake,
               min_odds_scaled: 12_000,
               event_state_sequence: seq,
               event_game_state: EventGameState::zeroed(),
            };
            let r = st.env.run_ix(fill_bet_instruction_mms_for(
               owner,
               owner_ata,
               &data,
               bet_pda,
               &[(&mm, np)],
               &mid,
            ));
            assert!(r.program_result.is_ok(), "[{label}] fill_bet {:?}", r);
            st.tickets.push(TrackedTicket {
               pda: bet_pda,
               kind: TicketKind::Single,
               owner,
               orig_bet_id: bet_id,
               markets: vec![mid],
               sides: vec![side],
               is_live: !crate::common::test_market_is_pregame(&mid),
               is_negated: false,
               closed: false,
               escrow_pda: None,
               filler_mms: vec![mm],
            });
            st.assert_oracle_invariants(&label);
         } else if action < 60 {
            // Partial or full cashout (self-fill or cross-MM) on a random open single bet.
            let candidates: Vec<usize> = (0..st.tickets.len())
               .filter(|&i| {
                  !st.tickets[i].closed
                     && st.tickets[i].kind == TicketKind::Single
                     && st.tickets[i].escrow_pda.is_none()
               })
               .collect();
            if candidates.is_empty() {
               continue;
            }
            let ti = candidates[rng.gen_range(candidates.len())];
            let ticket = st.tickets[ti].clone();
            if st.env.get_account(&ticket.pda).map_or(true, |a| a.data.is_empty()) {
               st.tickets[ti].closed = true;
               continue;
            }
            let hdr = decode_bet(&st.env, &ticket.pda);
            if hdr.result != BetResult::Pending || hdr.amount < 2_000_000 {
               continue;
            }
            let co_amt = if rng.gen_bool(1, 2) {
               hdr.amount / 2
            } else {
               hdr.amount
            };
            let co_mm = st.mms[rng.gen_range(st.mms.len())];
            let mid = hdr.market_id;
            let np = if market_uses_event_result(&mid) && mid.event_id.event == st.events[0].event {
               co_mm.netting_for_period(&mid.event_id, mid.period)
            } else {
               solana_sdk_ids::system_program::ID
            };
            let co_id = st.next_cashout_id;
            st.next_cashout_id += 1;
            let co_pda = cashout_pda_for(&co_mm.program_id, co_id);
            let escrow_pda = if !crate::common::test_market_is_pregame(&mid) {
               cashout_escrow_pda_for(&ticket.owner, hdr.bet_id, false)
            } else {
               cashout_escrow_placeholder()
            };
            let escrow_ata = if !crate::common::test_market_is_pregame(&mid) {
               bet_token_ata(&escrow_pda)
            } else {
               solana_sdk_ids::system_program::ID
            };
            upsert_cashout_accounts(&mut st.env, co_pda, escrow_pda);
            let owner_ata = if ticket.owner == user() {
               user_collateral_ata()
            } else {
               user_b_collateral_ata()
            };
            let co_seq = if crate::common::test_market_is_pregame(&mid) { 1u16 } else { 2u16 };
            st.env.patch_event_state_sequence_at(&co_mm, &mid.event_id, co_seq);
            let co_data = FillCashoutIxData {
               orig_bet_id: hdr.bet_id,
               cashout_id: co_id,
               amount: co_amt,
               min_payout: 1,
               event_state_sequence: co_seq,
               event_game_state: EventGameState::zeroed(),
            };
            let r = st.env.run_ix(fill_cashout_ix_for_mm(
               &co_mm,
               ticket.owner,
               owner_ata,
               &co_data,
               ticket.pda,
               co_pda,
               escrow_pda,
               escrow_ata,
               &mid,
               np,
            ));
            if r.program_result.is_ok() {
               if !crate::common::test_market_is_pregame(&mid) {
                  st.tickets[ti].escrow_pda = Some(escrow_pda);
               }
               st.tickets.push(TrackedTicket {
                  pda: co_pda,
                  kind: TicketKind::Cashout,
                  owner: co_mm.program_id,
                  orig_bet_id: hdr.bet_id,
                  markets: vec![mid],
                  sides: vec![hdr.side],
                  is_live: !crate::common::test_market_is_pregame(&mid),
                  is_negated: false,
                  closed: false,
                  escrow_pda: None,
                  filler_mms: vec![co_mm],
               });
               st.assert_oracle_invariants(&label);
            }
         } else if action < 75 {
            // Advance clock and crank live netting on live tickets.
            st.now_ts = st.now_ts.saturating_add((DEFAULT_LIVE_ROLLBACK_BUCKET_SECS + 10) as u64);
            st.env.set_clock_unix_timestamp(st.now_ts as i64);
            for i in 0..st.tickets.len() {
               if st.tickets[i].closed || !st.tickets[i].is_live {
                  continue;
               }
               if st.tickets[i].kind != TicketKind::Single {
                  continue;
               }
               let t = st.tickets[i].clone();
               let mm = t.filler_mms[0];
               let mid = t.markets[0];
               let np = mm.netting_for_period(&mid.event_id, mid.period);
               let _ = st.env.run_ix(crank_live_netting_ix(
                  t.pda,
                  &[(mm.program_id, mm.encumbrance(), np)],
               ));
            }
            st.assert_oracle_invariants(&label);
         } else if action < 85 {
            // Rollback a live single bet (both inside window and late!).
            let candidates: Vec<usize> = (0..st.tickets.len())
               .filter(|&i| {
                  !st.tickets[i].closed
                     && st.tickets[i].is_live
                     && st.tickets[i].kind == TicketKind::Single
                     && st.tickets[i].escrow_pda.is_none()
               })
               .collect();
            if candidates.is_empty() {
               continue;
            }
            let ti = candidates[rng.gen_range(candidates.len())];
            let t = st.tickets[ti].clone();
            let mm = t.filler_mms[0];
            let mid = t.markets[0];
            let np = mm.netting_for_period(&mid.event_id, mid.period);
            let ix = Instruction {
               program_id: agg_program_id(),
               accounts: vec![
                  AccountMeta::new_readonly(admin(), true),
                  AccountMeta::new_readonly(config_pda(), false),
                  AccountMeta::new_readonly(agg_program_id(), false),
                  AccountMeta::new(t.pda, false),
                  AccountMeta::new_readonly(clock_sysvar_pubkey(), false),
                  AccountMeta::new_readonly(solana_sdk_ids::system_program::ID, false),
                  AccountMeta::new_readonly(mm.program_id, false),
                  AccountMeta::new(mm.encumbrance(), false),
                  AccountMeta::new_readonly(mm.liability_ata(), false),
                  AccountMeta::new(np, false),
               ],
               data: vec![ROLLBACK_BET_IX_DISCRIMINATOR],
            };
            let r_rb = st.env.run_ix(ix);
            if r_rb.program_result.is_ok() {
               // [C-04]: a late Mode 0 rollback after greedy withdraw records a temporary
               // deficit until MM covers the shortfall; top up the exact shortfall so the
               // remaining drain/settlement steps continue checking full vault solvency.
               let (m0, m1, _, _, _, _) = read_enc_fields(&st.env, &mm.encumbrance());
               let enc_total = m0.saturating_add(m1);
               let liab_bal = read_token_balance(&st.env, &mm.liability_ata());
               if enc_total > liab_bal {
                  st.env.patch_spl_token_balance(mm.liability_ata(), enc_total);
               }
            }
            st.assert_oracle_invariants(&label);
         } else {
            // Greedy withdraw + over-withdraw rejection check.
            let mm = st.mms[rng.gen_range(st.mms.len())];
            st.try_greedy_withdraw_check(&mm, &label);
         }
      }

      st.resolve_and_drain_all(&mut rng, &mut pending_m1, &format!("mode0 drain seed={seed}"));
   }
}

#[test]
fn stateful_fuzz_mode1_async_proof_interleaving() {
   for seed in 0u64..12 {
      let mut rng = Rng::new(0xA1_u64.wrapping_add(seed * 919));
      let mut st = setup_mode_env(PORTFOLIO_MODE_STREAMING);
      let mm0 = st.mms[0];
      let mut pending_m1: HashMap<Pubkey, Vec<DeltaEvent>> = HashMap::new();

      for step in 0..24 {
         let label = format!("mode1 seed={seed} step={step}");
         let action = rng.gen_range(100);

         if action < 45 {
            // Fill single bet on mm0 in Mode 1.
            let mid = st.score_markets[rng.gen_range(st.score_markets.len())];
            let side = if mid.mkt == 1 {
               rng.gen_range(3) as u8
            } else {
               rng.gen_range(2) as u8
            };
            let bet_id = st.next_bet_id;
            st.next_bet_id += 1;
            let bet_pda = bet_pda_for(&user(), bet_id);
            st.env.upsert(bet_pda, system_owned_empty());
            let stake = (1 + rng.gen_range(8) as u64) * 1_000_000;
            let seq = if crate::common::test_market_is_pregame(&mid) { 1u16 } else { 2u16 };
            st.env.patch_event_state_sequence_at(&mm0, &mid.event_id, seq);
            let data = FillBetIxData {
               bet_id,
               market_id: mid,
               side,
               amount: stake,
               min_odds_scaled: 12_000,
               event_state_sequence: seq,
               event_game_state: EventGameState::zeroed(),
            };
            let r = st.env.run_ix(fill_bet_instruction_mms_for(
               user(),
               user_collateral_ata(),
               &data,
               bet_pda,
               &[(&mm0, fill_bet_netting_placeholder())],
               &mid,
            ));
            assert!(r.program_result.is_ok(), "[{label}] mode1 fill_bet {:?}", r);
            let dec = decode_bet(&st.env, &bet_pda);
            let f = dec.fillers[0];
            pending_m1.entry(mm0.program_id).or_default().push(DeltaEvent::Add {
               kind: TICKET_KIND_SINGLE,
               stake: f.amount,
               reserved_profit: f.reserved_profit,
               legs: vec![leg_input_from_market_at(&mid, side, 0, dec.timestamp)],
            });
            st.tickets.push(TrackedTicket {
               pda: bet_pda,
               kind: TicketKind::Single,
               owner: user(),
               orig_bet_id: bet_id,
               markets: vec![mid],
               sides: vec![side],
               is_live: !crate::common::test_market_is_pregame(&mid),
               is_negated: false,
               closed: false,
               escrow_pda: None,
               filler_mms: vec![mm0],
            });
            st.assert_oracle_invariants(&label);
         } else if action < 80 {
            // Run full async Mode 1 proof cycle + compact_active_book.
            let evs = pending_m1.entry(mm0.program_id).or_default();
            if !evs.is_empty() {
               st.run_full_mode1_proof(&mm0, evs, &label);
               let _ = st
                  .env
                  .run_ix(compact_active_book_instruction(mm0.admin, &mm0));
               st.assert_oracle_invariants(&label);
            }
         } else {
            // Greedy withdraw + over-withdraw rejection.
            st.try_greedy_withdraw_check(&mm0, &label);
         }
      }

      // Ensure pending deltas are proven before final drain.
      let evs = pending_m1.entry(mm0.program_id).or_default();
      if !evs.is_empty() {
         st.run_full_mode1_proof(&mm0, evs, "mode1 pre-drain proof");
      }
      st.resolve_and_drain_all(&mut rng, &mut pending_m1, &format!("mode1 drain seed={seed}"));
   }
}

#[test]
fn stateful_fuzz_mode2_hybrid_migrations_and_negated() {
   for seed in 0u64..12 {
      let mut rng = Rng::new(0xA2_u64.wrapping_add(seed * 2029));
      let mut st = setup_mode_env(PORTFOLIO_MODE_HYBRID);
      let mm0 = st.mms[0];
      let ev_a = st.events[0];
      let np_a = mm0.netting_for_period(&ev_a, 1);
      let mut pending_m1: HashMap<Pubkey, Vec<DeltaEvent>> = HashMap::new();

      for step in 0..24 {
         let label = format!("mode2 seed={seed} step={step}");
         let action = rng.gen_range(100);

         if action < 30 {
            // Fill single bet (may hit Mode 0 or Mode 1 depending on freeze state).
            let mid = st.score_markets[0]; // 1X2 pregame on ev_a
            let side = rng.gen_range(3) as u8;
            let bet_id = st.next_bet_id;
            st.next_bet_id += 1;
            let bet_pda = bet_pda_for(&user(), bet_id);
            st.env.upsert(bet_pda, system_owned_empty());
            let stake = (1 + rng.gen_range(6) as u64) * 1_000_000;
            let seq = if crate::common::test_market_is_pregame(&mid) { 1u16 } else { 2u16 };
            st.env.patch_event_state_sequence_at(&mm0, &mid.event_id, seq);
            let data = FillBetIxData {
               bet_id,
               market_id: mid,
               side,
               amount: stake,
               min_odds_scaled: 12_000,
               event_state_sequence: seq,
               event_game_state: EventGameState::zeroed(),
            };
            let r = st.env.run_ix(fill_bet_instruction_mms_for(
               user(),
               user_collateral_ata(),
               &data,
               bet_pda,
               &[(&mm0, np_a)],
               &mid,
            ));
            assert!(r.program_result.is_ok(), "[{label}] mode2 fill_bet {:?}", r);
            st.tickets.push(TrackedTicket {
               pda: bet_pda,
               kind: TicketKind::Single,
               owner: user(),
               orig_bet_id: bet_id,
               markets: vec![mid],
               sides: vec![side],
               is_live: false,
               is_negated: false,
               closed: false,
               escrow_pda: None,
               filler_mms: vec![mm0],
            });
            st.assert_oracle_invariants(&label);
         } else if action < 50 {
            // Negated 2-leg SGP RFQ parlay -> must route straight to Mode 1 and reject migration to Mode 0.
            let mid_sp = st.score_markets[0]; // 1X2 pregame on ev_a
            let mid_ou = st.score_markets[3]; // total pregame on ev_a
            let bet_id = st.next_bet_id;
            st.next_bet_id += 1;
            let stake = (1 + rng.gen_range(4) as u64) * 1_000_000;
            let odds = 13_333u32;
            let legs = [
               ParlayLegQuoted {
                  market_id: mid_sp,
                  side: rng.gen_range(2) as u8,
                  event_state_sequence: 1,
                  event_game_state: EventGameState::zeroed(),
                  odds_scaled: 0,
               },
               ParlayLegQuoted {
                  market_id: mid_ou,
                  side: rng.gen_range(2) as u8,
                  event_state_sequence: 1,
                  event_game_state: EventGameState::zeroed(),
                  odds_scaled: 0,
               },
            ];
            let table = parlay_legs_rfq(&legs);
            let mut msg = vec![0u8; rfq_parlay_message_len(2)];
            let user_addr = Address::new_from_array(user().to_bytes());
            let mm_addr = Address::new_from_array(mm0.program_id.to_bytes());
            build_rfq_parlay_message(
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
            let sig = sign_rfq_message(&msg);
            let bet_pda = parlay_bet_pda_for(&user(), bet_id);
            st.env.upsert(bet_pda, system_owned_empty());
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
            let r = st.env.run_ix(fill_rfq_parlay_instruction_for(
               &mm0,
               &data,
               &sig,
               bet_pda,
               solana_sdk_ids::system_program::id(),
            ));
            assert!(r.program_result.is_ok(), "[{label}] negated parlay fill {:?}", r);
            let p_dec = decode_parlay_bet(&st.env, &bet_pda);
            assert_eq!(p_dec.netting_mode_flags, NETTING_ROUTE_MODE1_STREAMING);
            st.tickets.push(TrackedTicket {
               pda: bet_pda,
               kind: TicketKind::Parlay,
               owner: user(),
               orig_bet_id: bet_id,
               markets: vec![mid_sp, mid_ou],
               sides: vec![legs[0].side, legs[1].side],
               is_live: false,
               is_negated: true,
               closed: false,
               escrow_pda: None,
               filler_mms: vec![mm0],
            });
            st.assert_oracle_invariants(&label);
         } else if action < 65 {
            // Toggle netting route freeze on ev_a.
            let frozen = u8::from(rng.gen_bool(1, 2));
            st.set_netting_route_freeze(&mm0, &ev_a, 1, frozen);
            st.assert_oracle_invariants(&label);
         } else if action < 85 {
            // Bidirectional migration on a random open single bet on ev_a.
            let candidates: Vec<usize> = (0..st.tickets.len())
               .filter(|&i| {
                  !st.tickets[i].closed
                     && st.tickets[i].kind == TicketKind::Single
                     && st.tickets[i].markets[0].event_id.event == ev_a.event
               })
               .collect();
            if candidates.is_empty() {
               continue;
            }
            let ti = candidates[rng.gen_range(candidates.len())];
            let t = st.tickets[ti].clone();
            let dec = decode_bet(&st.env, &t.pda);
            let escrow = cashout_escrow_pda_for(&t.owner, t.orig_bet_id, false);
            st.env.upsert(escrow, system_owned_empty());
            if dec.fillers[0].netting_route == NETTING_ROUTE_MODE0_NETTED {
               let r = st.env.run_ix(migrate_ticket_ix(
                  MIGRATE_BET_MODE0_TO_MODE1_IX_DISCRIMINATOR,
                  mm0.admin,
                  &mm0,
                  t.pda,
                  escrow,
                  np_a,
                  Some(0),
                  false,
               ));
               assert!(r.program_result.is_ok(), "[{label}] migrate 0->1 {:?}", r);
            } else if dec.fillers[0].netting_route == NETTING_ROUTE_MODE1_STREAMING {
               let r = st.env.run_ix(migrate_ticket_ix(
                  MIGRATE_BET_MODE1_TO_MODE0_IX_DISCRIMINATOR,
                  mm0.admin,
                  &mm0,
                  t.pda,
                  escrow,
                  np_a,
                  Some(0),
                  true,
               ));
               assert!(r.program_result.is_ok(), "[{label}] migrate 1->0 {:?}", r);
            }
            st.assert_oracle_invariants(&label);
         } else {
            st.try_greedy_withdraw_check(&mm0, &label);
         }
      }

      st.resolve_and_drain_all(&mut rng, &mut pending_m1, &format!("mode2 drain seed={seed}"));
   }
}
