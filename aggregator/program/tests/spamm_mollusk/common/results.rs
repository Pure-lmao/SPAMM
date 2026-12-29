//! Instruction builders and test helpers for Result PDAs, Mode 0 netting, control ixs, and migrations.

use solana_instruction::{AccountMeta, Instruction};
use solana_pubkey::Pubkey;

use spamm_aggregator::instructions::{
   APPLY_RESULTS_TO_PARLAY_IX_DISCRIMINATOR, CLOSE_NETTING_ACCOUNT_IX_DISCRIMINATOR,
   CLOSE_OLD_RESULT_IX_DISCRIMINATOR, CREATE_NETTING_ACCOUNT_IX_DISCRIMINATOR,
   POST_EVENT_RESULT_IX_DISCRIMINATOR, POST_EVENT_SEQ_IX_DISCRIMINATOR,
   POST_MARKET_RESULT_IX_DISCRIMINATOR, ROLLBACK_BET_IX_DISCRIMINATOR,
   SET_NETTING_OPERATOR_APPROVED_IX_DISCRIMINATOR, SET_VAULT_PORTFOLIO_MODE_IX_DISCRIMINATOR,
};
use spamm_aggregator::state::account_bet::BetResult;
use spamm_aggregator::state::{
   EventId, EventResultStatus, MarketId, MarketResultStatus, NettingKind,
   market_uses_event_result,
};

use super::env::{Env, system_owned_empty};
use super::fixtures::*;
use super::mm_keys::MmKeys;

fn system_program_id() -> Pubkey {
   solana_sdk_ids::system_program::ID
}

pub fn set_netting_operator_approved_instruction(
   authority: Pubkey,
   operator: pinocchio::Address,
   approved: bool,
) -> Instruction {
   let mut data = Vec::with_capacity(34);
   data.push(SET_NETTING_OPERATOR_APPROVED_IX_DISCRIMINATOR);
   data.extend_from_slice(operator.as_ref());
   data.push(u8::from(approved));
   Instruction::new_with_bytes(
      agg_program_id(),
      &data,
      vec![
         AccountMeta::new_readonly(authority, true),
         AccountMeta::new(config_pda(), false),
      ],
   )
}

pub fn set_vault_portfolio_mode_instruction(
   keys: &MmKeys,
   portfolio_mode: u8,
) -> Instruction {
   Instruction::new_with_bytes(
      agg_program_id(),
      &[SET_VAULT_PORTFOLIO_MODE_IX_DISCRIMINATOR, portfolio_mode],
      vec![
         AccountMeta::new_readonly(keys.admin, true),
         AccountMeta::new_readonly(keys.program_id, false),
         AccountMeta::new_readonly(keys.config, false),
         AccountMeta::new_readonly(config_pda(), false),
         AccountMeta::new(keys.encumbrance(), false),
         AccountMeta::new_readonly(mint_pubkey(), false),
         AccountMeta::new_readonly(keys.active_book_rows(), false),
      ],
   )
}

pub fn create_netting_account_instruction(
   keys: &MmKeys,
   eid: &EventId,
   period: u8,
   operator: pinocchio::Address,
   mint: Pubkey,
   kind: NettingKind,
) -> Instruction {
   let np = netting_pda_for_scope(&keys.program_id, eid, period, &operator, &mint);
   let mut data = Vec::with_capacity(1 + EventId::WIRE_SIZE + 1 + 32 + 32 + 1);
   data.push(CREATE_NETTING_ACCOUNT_IX_DISCRIMINATOR);
   data.extend_from_slice(&eid.as_wire_bytes());
   data.push(period);
   data.extend_from_slice(operator.as_ref());
   data.extend_from_slice(mint.as_ref());
   data.push(kind as u8);
   Instruction::new_with_bytes(
      agg_program_id(),
      &data,
      vec![
         AccountMeta::new(keys.admin, true),
         AccountMeta::new_readonly(keys.program_id, false),
         AccountMeta::new_readonly(keys.config, false),
         AccountMeta::new_readonly(config_pda(), false),
         AccountMeta::new_readonly(keys.encumbrance(), false),
         AccountMeta::new(np, false),
         AccountMeta::new_readonly(rent_sysvar_pubkey(), false),
         AccountMeta::new_readonly(system_program_id(), false),
      ],
   )
}

pub fn close_netting_account_instruction(
   keys: &MmKeys,
   eid: &EventId,
   period: u8,
   operator: pinocchio::Address,
   mint: Pubkey,
) -> Instruction {
   let np = netting_pda_for_scope(&keys.program_id, eid, period, &operator, &mint);
   let mut data = Vec::with_capacity(1 + EventId::WIRE_SIZE + 1 + 32 + 32);
   data.push(CLOSE_NETTING_ACCOUNT_IX_DISCRIMINATOR);
   data.extend_from_slice(&eid.as_wire_bytes());
   data.push(period);
   data.extend_from_slice(operator.as_ref());
   data.extend_from_slice(mint.as_ref());
   Instruction::new_with_bytes(
      agg_program_id(),
      &data,
      vec![
         AccountMeta::new(keys.admin, true),
         AccountMeta::new_readonly(keys.program_id, false),
         AccountMeta::new_readonly(keys.config, false),
         AccountMeta::new(np, false),
         AccountMeta::new_readonly(system_program_id(), false),
      ],
   )
}

pub fn post_event_result_instruction(
   authority: Pubkey,
   eid: &EventId,
   operator: pinocchio::Address,
   period: u8,
   status: EventResultStatus,
   home_score: u16,
   away_score: u16,
) -> Instruction {
   let pda = event_result_pda(eid, &operator, period);
   let mut data = Vec::with_capacity(50);
   data.push(POST_EVENT_RESULT_IX_DISCRIMINATOR);
   data.extend_from_slice(&eid.as_wire_bytes());
   data.extend_from_slice(operator.as_ref());
   data.push(period);
   data.push(status as u8);
   data.extend_from_slice(&home_score.to_le_bytes());
   data.extend_from_slice(&away_score.to_le_bytes());
   Instruction::new_with_bytes(
      agg_program_id(),
      &data,
      vec![
         AccountMeta::new(authority, true),
         AccountMeta::new_readonly(config_pda(), false),
         AccountMeta::new(pda, false),
         AccountMeta::new_readonly(rent_sysvar_pubkey(), false),
         AccountMeta::new_readonly(system_program_id(), false),
         AccountMeta::new_readonly(clock_sysvar_pubkey(), false),
      ],
   )
}

pub fn post_market_result_instruction(
   authority: Pubkey,
   mid: &MarketId,
   status: MarketResultStatus,
   winning_side: u8,
) -> Instruction {
   let pda = market_result_pda(mid);
   let mut data = Vec::with_capacity(57);
   data.push(POST_MARKET_RESULT_IX_DISCRIMINATOR);
   data.extend_from_slice(&mid.event_id.as_wire_bytes());
   data.extend_from_slice(mid.operator.as_ref());
   data.extend_from_slice(&mid.player.to_le_bytes());
   data.extend_from_slice(&mid.mkt.to_le_bytes());
   data.push(mid.period);
   data.push(status as u8);
   data.push(winning_side);
   Instruction::new_with_bytes(
      agg_program_id(),
      &data,
      vec![
         AccountMeta::new(authority, true),
         AccountMeta::new_readonly(config_pda(), false),
         AccountMeta::new(pda, false),
         AccountMeta::new_readonly(rent_sysvar_pubkey(), false),
         AccountMeta::new_readonly(system_program_id(), false),
         AccountMeta::new_readonly(clock_sysvar_pubkey(), false),
      ],
   )
}

pub fn post_event_seq_instruction(
   authority: Pubkey,
   eid: &EventId,
   operator: pinocchio::Address,
   entries: &[(u16, u64)],
) -> Instruction {
   let pda = event_seq_pda(eid, &operator);
   let mut data = Vec::with_capacity(1 + EventId::WIRE_SIZE + 32 + entries.len() * 10);
   data.push(POST_EVENT_SEQ_IX_DISCRIMINATOR);
   data.extend_from_slice(&eid.as_wire_bytes());
   data.extend_from_slice(operator.as_ref());
   for &(seq, max_valid_ts) in entries {
      data.extend_from_slice(&seq.to_le_bytes());
      data.extend_from_slice(&max_valid_ts.to_le_bytes());
   }
   Instruction::new_with_bytes(
      agg_program_id(),
      &data,
      vec![
         AccountMeta::new(authority, true),
         AccountMeta::new_readonly(config_pda(), false),
         AccountMeta::new(pda, false),
         AccountMeta::new_readonly(rent_sysvar_pubkey(), false),
         AccountMeta::new_readonly(system_program_id(), false),
         AccountMeta::new_readonly(clock_sysvar_pubkey(), false),
      ],
   )
}

/// `rollback_bet` with one trailing filler triple for the default MM (the common single-filler case).
pub fn rollback_bet_instruction(
   authority: Pubkey,
   ticket_pda: Pubkey,
   parlay_leg_indices: &[u8],
) -> Instruction {
   rollback_bet_instruction_with_fillers(
      authority,
      ticket_pda,
      parlay_leg_indices,
      &[super::mm_keys::MmKeys::default_mm()],
   )
}

/// `rollback_bet` with no trailing filler accounts (only valid when the ticket deadline is already
/// infinite or it has no active fillers).
pub fn rollback_bet_instruction_no_fillers(
   authority: Pubkey,
   ticket_pda: Pubkey,
   parlay_leg_indices: &[u8],
) -> Instruction {
   rollback_bet_instruction_with_fillers(authority, ticket_pda, parlay_leg_indices, &[])
}

/// `rollback_bet`: 6 fixed accounts (`authority, config, aggregator_program, ticket, clock, cashout_escrow [SYSTEM_ID]`)
/// + one 4-account `(mm_program, mm_encumbrance, mm_liability_ata, mm_netting [SYSTEM_ID])` group
/// per active filler, in ticket filler order.
pub fn rollback_bet_instruction_with_fillers(
   authority: Pubkey,
   ticket_pda: Pubkey,
   parlay_leg_indices: &[u8],
   fillers: &[super::mm_keys::MmKeys],
) -> Instruction {
   let mut data = Vec::with_capacity(1 + parlay_leg_indices.len());
   data.push(ROLLBACK_BET_IX_DISCRIMINATOR);
   data.extend_from_slice(parlay_leg_indices);
   let sys = solana_sdk_ids::system_program::ID;
   let mut metas = vec![
      AccountMeta::new_readonly(authority, true),
      AccountMeta::new_readonly(config_pda(), false),
      AccountMeta::new_readonly(agg_program_id(), false),
      AccountMeta::new(ticket_pda, false),
      AccountMeta::new_readonly(clock_sysvar_pubkey(), false),
      AccountMeta::new_readonly(sys, false),
   ];
   for k in fillers {
      metas.push(AccountMeta::new_readonly(k.program_id, false));
      metas.push(AccountMeta::new(k.encumbrance(), false));
      metas.push(AccountMeta::new_readonly(k.liability_ata(), false));
      metas.push(AccountMeta::new_readonly(sys, false));
   }
   Instruction::new_with_bytes(agg_program_id(), &data, metas)
}

pub fn apply_results_to_parlay_instruction(
   parlay_pda: Pubkey,
   leg_indices: &[u8],
   result_pdas: &[Pubkey],
) -> Instruction {
   assert_eq!(leg_indices.len(), result_pdas.len());
   let mut data = Vec::with_capacity(1 + leg_indices.len());
   data.push(APPLY_RESULTS_TO_PARLAY_IX_DISCRIMINATOR);
   data.extend_from_slice(leg_indices);
   let mut metas = Vec::with_capacity(2 + result_pdas.len());
   metas.push(AccountMeta::new_readonly(config_pda(), false));
   metas.push(AccountMeta::new(parlay_pda, false));
   for rp in result_pdas {
      metas.push(AccountMeta::new_readonly(*rp, false));
   }
   Instruction::new_with_bytes(agg_program_id(), &data, metas)
}

pub fn close_old_event_result_instruction(
   operator: Pubkey,
   result_pda: Pubkey,
   event_id: &EventId,
   period: u8,
) -> Instruction {
   let mut data = Vec::with_capacity(1 + EventId::WIRE_SIZE + 1);
   data.push(CLOSE_OLD_RESULT_IX_DISCRIMINATOR);
   data.extend_from_slice(&event_id.as_wire_bytes());
   data.push(period);
   Instruction::new_with_bytes(
      agg_program_id(),
      &data,
      vec![
         AccountMeta::new(operator, true),
         AccountMeta::new_readonly(config_pda(), false),
         AccountMeta::new(result_pda, false),
         AccountMeta::new_readonly(clock_sysvar_pubkey(), false),
         AccountMeta::new_readonly(system_program_id(), false),
      ],
   )
}

pub fn close_old_event_seq_instruction(
   operator: Pubkey,
   event_seq_pda: Pubkey,
   event_id: &EventId,
) -> Instruction {
   let mut data = Vec::with_capacity(1 + EventId::WIRE_SIZE);
   data.push(CLOSE_OLD_RESULT_IX_DISCRIMINATOR);
   data.extend_from_slice(&event_id.as_wire_bytes());
   Instruction::new_with_bytes(
      agg_program_id(),
      &data,
      vec![
         AccountMeta::new(operator, true),
         AccountMeta::new_readonly(config_pda(), false),
         AccountMeta::new(event_seq_pda, false),
         AccountMeta::new_readonly(clock_sysvar_pubkey(), false),
         AccountMeta::new_readonly(system_program_id(), false),
      ],
   )
}

/// Choose a scoreline `(home, away)` that produces `desired` for `(mid, side)` on standard test markets.
fn scoreline_for_desired_outcome(
   mid: &MarketId,
   side: u8,
   desired: BetResult,
) -> (EventResultStatus, u16, u16) {
   match desired {
      BetResult::Cancelled => return (EventResultStatus::Cancelled, 0, 0),
      _ => {}
   }
   let mkt = mid.mkt;
   // Full-time / Moneyline (0, 1)
   if mkt == 0 || mkt == 1 {
      return match (side, desired) {
         (0, BetResult::Won) => (EventResultStatus::Final, 2, 0),
         (0, BetResult::Lost) => (EventResultStatus::Final, 0, 2),
         (0, BetResult::Push) => (EventResultStatus::Final, 1, 1),
         (1, BetResult::Won) => (EventResultStatus::Final, 0, 2),
         (1, BetResult::Lost) => (EventResultStatus::Final, 2, 0),
         (1, BetResult::Push) => (EventResultStatus::Final, 1, 1),
         (2, BetResult::Won) => (EventResultStatus::Final, 1, 1),
         (2, BetResult::Lost) => (EventResultStatus::Final, 2, 0),
         _ => panic!("unsupported scoreline outcome for mkt={mkt} side={side} desired={}", desired as u8),
      };
   }
   // BTTS (mkt == 4): side 0 = Yes (1-1), side 1 = No (0-0)
   if mkt == 4 {
      return match (side, desired) {
         (0, BetResult::Won) | (1, BetResult::Lost) => (EventResultStatus::Final, 1, 1),
         (0, BetResult::Lost) | (1, BetResult::Won) => (EventResultStatus::Final, 0, 0),
         _ => panic!("unsupported BTTS outcome for side={side} desired={}", desired as u8),
      };
   }
   // Half-point AH (100..=299): 2*(h-a) + (mkt - 200)
   if (100..=299).contains(&mkt) {
      let off = mkt as i32 - 200;
      for h in 0u16..=8 {
         for a in 0u16..=8 {
            let val = 2 * (h as i32 - a as i32) + off;
            let got = match (side, val.cmp(&0)) {
               (0, std::cmp::Ordering::Greater) | (1, std::cmp::Ordering::Less) => BetResult::Won,
               (0, std::cmp::Ordering::Less) | (1, std::cmp::Ordering::Greater) => BetResult::Lost,
               _ => BetResult::Push,
            };
            if got == desired {
               return (EventResultStatus::Final, h, a);
            }
         }
      }
      panic!("no scoreline for AH mkt={mkt} side={side} desired={}", desired as u8);
   }
   // Quarter-ball AH (300..=499): 4*(h-a) + (mkt - 400)
   if (300..=499).contains(&mkt) {
      let off = mkt as i32 - 400;
      for h in 0u16..=8 {
         for a in 0u16..=8 {
            let val = 4 * (h as i32 - a as i32) + off;
            let s_val = if side == 0 { val } else { -val };
            let got = if s_val >= 2 {
               BetResult::Won
            } else if s_val == 1 {
               BetResult::HalfWon
            } else if s_val == 0 {
               BetResult::Push
            } else if s_val == -1 {
               BetResult::HalfLost
            } else {
               BetResult::Lost
            };
            if got == desired {
               return (EventResultStatus::Final, h, a);
            }
         }
      }
      panic!("no scoreline for quarter AH mkt={mkt} side={side} desired={}", desired as u8);
   }
   // Half-point Totals (1000..=1999): 2*(h+a) - (mkt - 1000)
   if (1000..=1999).contains(&mkt) {
      let line2 = (mkt - 1000) as i32;
      for h in 0u16..=10 {
         for a in 0u16..=10 {
            let val = 2 * (h as i32 + a as i32) - line2;
            let got = match (side, val.cmp(&0)) {
               (0, std::cmp::Ordering::Greater) | (1, std::cmp::Ordering::Less) => BetResult::Won,
               (0, std::cmp::Ordering::Less) | (1, std::cmp::Ordering::Greater) => BetResult::Lost,
               _ => BetResult::Push,
            };
            if got == desired {
               return (EventResultStatus::Final, h, a);
            }
         }
      }
      panic!("no scoreline for total mkt={mkt} side={side} desired={}", desired as u8);
   }
   panic!("unsupported mkt={mkt} in scoreline_for_desired_outcome");
}

/// Post an `EventResultPda` or `MarketResultPda` yielding `desired` for `(mid, side)` and return its PDA.
/// If the PDA already exists in `env`, reuses it without re-posting.
pub fn post_result_for_market(
   env: &mut Env,
   mid: &MarketId,
   side: u8,
   desired: BetResult,
) -> Pubkey {
   let pda = result_pda_for_market(mid);
   if env.get_account(&pda).map(|a| !a.data.is_empty()).unwrap_or(false) {
      return pda;
   }
   env.upsert(pda, system_owned_empty());
   if market_uses_event_result(mid) {
      let (status, h, a) = scoreline_for_desired_outcome(mid, side, desired);
      let ix = post_event_result_instruction(
         admin(),
         &mid.event_id,
         mid.operator,
         mid.period,
         status,
         h,
         a,
      );
      let r = env.run_ix(ix);
      assert!(r.program_result.is_ok(), "post_event_result {:?}", r);
   } else {
      let (status, win_side) = match desired {
         BetResult::Won => (MarketResultStatus::Resolved, side),
         BetResult::Lost => (MarketResultStatus::Resolved, if side == 0 { 1 } else { 0 }),
         BetResult::Push => (MarketResultStatus::Push, 0),
         BetResult::Cancelled => (MarketResultStatus::Cancelled, 0),
         BetResult::HalfWon => (MarketResultStatus::HalfWin, side),
         BetResult::HalfLost => (MarketResultStatus::HalfWin, if side == 0 { 1 } else { 0 }),
         _ => panic!("cannot post MarketResult for {}", desired as u8),
      };
      let ix = post_market_result_instruction(admin(), mid, status, win_side);
      let r = env.run_ix(ix);
      assert!(r.program_result.is_ok(), "post_market_result {:?}", r);
   }
   pda
}

/// Post Result PDAs for each `(market, side, desired_result)` leg of a parlay, then call `apply_results_to_parlay`.
pub fn grade_parlay_via_results(
   env: &mut Env,
   parlay_pda: Pubkey,
   legs: &[(MarketId, u8, BetResult)],
) {
   let mut indices = Vec::with_capacity(legs.len());
   let mut rpdas = Vec::with_capacity(legs.len());
   for (i, (mid, side, res)) in legs.iter().enumerate() {
      if matches!(res, BetResult::Pending) {
         continue;
      }
      if matches!(res, BetResult::RolledBack) {
         let r = env.run_ix(rollback_bet_instruction(admin(), parlay_pda, &[i as u8]));
         assert!(r.program_result.is_ok(), "rollback parlay leg {i} {:?}", r);
         continue;
      }
      let rpda = post_result_for_market(env, mid, *side, *res);
      indices.push(i as u8);
      rpdas.push(rpda);
   }
   if !indices.is_empty() {
      let ix = apply_results_to_parlay_instruction(parlay_pda, &indices, &rpdas);
      let r = env.run_ix(ix);
      assert!(r.program_result.is_ok(), "apply_results_to_parlay {:?}", r);
   }
}
