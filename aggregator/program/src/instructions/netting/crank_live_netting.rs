//! Permissionless crank to drop the live-rollback reserve on a Mode 0 `NettingPda`
//! for a single `Bet` or `Cashout` ticket once `now > rollback_deadline`.
//!
//! For each active Mode 0 netted filler (`is_potentially_netted && amount > 0`):
//! - Subtracts `2 * stake` from `Lost` cells and `stake` from `HalfLost` cells
//!   (`2x` half-atoms), leaving `cancel_payout` unchanged.
//! - Recomputes `peak` (skipping impossible 2D boxes on `Dynamic2DStaircase`) and
//!   subtracts `old_peak - new_peak` from `mm_encumbrance_pda.encumbrance`.
//! - Sets `ticket.mode0_live_cranked = true` (leaving `rollback_deadline` intact for any
//!   Mode 1 co-fillers) so the ticket cannot be re-cranked and so subsequent `settle_bet` /
//!   self-fill cashout unwinds Mode 0 with `is_live_rollbackable = false`.
//!   A subsequent late `rollback_bet` detects `mode0_live_cranked == true`, restores the reserve
//!   (enforcing `mm_liability_ata.balance >= new_encumbrance`), and clears `mode0_live_cranked`.
//!
//! Accounts (`2 + 3 × F`, where `F >= 1` is the count of active Mode 0 netted fillers with
//! `is_potentially_netted && amount > 0`):
//! 0. `ticket_account` (writable) — `Bet` or `Cashout` PDA
//! 1. `clock_sysvar` (readonly)
//!
//! Trailing per active netted filler (`3` accounts each, in filler order):
//! 0. `mm_program` (readonly)
//! 1. `mm_encumbrance_pda` (writable)
//! 2. `mm_netting_pda` (writable)
//!
//! Instruction `data`: empty (`0` bytes).

use core::mem::MaybeUninit;

use pinocchio::{
   AccountView, ProgramResult, address::address_eq, error::ProgramError, hint::unlikely,
};
use pinocchio_log::log;

use crate::{
   ID,
   constants::MAX_NUMBER_OF_MMS,
   errors::SpammError,
   helpers::{
      clock_unix_timestamp_u64, get_portfolio_mode, verify_bet_pda_address,
      verify_cashout_pda_address, verify_clock_sysvar, verify_mm_encumbrance_pda,
      verify_netting_pda,
   },
   instructions::settle::settle_bet::unwind_encumbrance,
   state::{
      BET_ACCOUNT_DISCRIMINATOR, BetAccountData, BetFiller, CASHOUT_ACCOUNT_DISCRIMINATOR,
      CashoutAccountData,
      account_bet::{BetResult, NETTING_ROUTE_MODE0_NETTED},
      account_netting::apply_expire_live_single_netting,
      is_mode0_enabled,
   },
};

pub const CRANK_LIVE_NETTING_IX_DISCRIMINATOR: u8 = 131;

const FILLER_TRIPLE_LEN: usize = 3;

pub fn process(accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
   if unlikely(!data.is_empty()) {
      return Err(ProgramError::InvalidInstructionData);
   }
   let [ticket_account, clock_sysvar, trailing @ ..] = accounts else {
      log!("crank_live_netting: accounts mismatch");
      return Err(ProgramError::NotEnoughAccountKeys);
   };

   verify_clock_sysvar(clock_sysvar)?;
   if unlikely(!ticket_account.owned_by(&ID)) {
      log!("crank_live_netting: ticket account must be owned by this program");
      return Err(ProgramError::InvalidAccountOwner);
   }

   let now = clock_unix_timestamp_u64(clock_sysvar)?;
   let ticket_addr = *ticket_account.address();
   let mut raw = ticket_account.try_borrow_mut()?;
   let acc_data = raw.as_mut();
   if unlikely(acc_data.is_empty()) {
      return Err(ProgramError::InvalidAccountData);
   }

   let is_cashout = match acc_data[0] {
      BET_ACCOUNT_DISCRIMINATOR => false,
      CASHOUT_ACCOUNT_DISCRIMINATOR => true,
      _ => return Err(ProgramError::InvalidAccountData),
   };

   let mut fillers_buf = [const { MaybeUninit::<BetFiller>::uninit() }; MAX_NUMBER_OF_MMS];
   let (market_id, side, num_fillers, old_deadline, already_cranked, result, orig_seq, has_live_escrow) =
      if is_cashout {
         let h = CashoutAccountData::decode_header(acc_data)?;
         verify_cashout_pda_address(&ticket_addr, &h.mm, h.cashout_id, h.bump)?;
         let n = h.num_fillers as usize;
         CashoutAccountData::decode_fillers_into(acc_data, n, &mut fillers_buf)?;
         (
            h.market_id,
            h.side,
            n,
            h.rollback_deadline,
            h.mode0_live_cranked,
            h.result,
            h.orig_event_state_sequence,
            h.has_live_escrow,
         )
      } else {
         let h = BetAccountData::decode_header(acc_data)?;
         verify_bet_pda_address(&ticket_addr, &h.owner, h.bet_id, h.bump)?;
         let n = h.num_fillers as usize;
         BetAccountData::decode_fillers_into(acc_data, n, &mut fillers_buf)?;
         (
            h.market_id,
            h.side,
            n,
            h.rollback_deadline,
            h.mode0_live_cranked,
            h.result,
            h.event_state_sequence,
            h.has_live_escrow,
         )
      };

   if unlikely(has_live_escrow) {
      log!("crank_live_netting: live cashout escrow exists");
      return Err(SpammError::InvalidCashout.into());
   }

   if unlikely(orig_seq < 2) {
      log!("crank_live_netting: pregame bet has no live rollback reserve");
      return Err(ProgramError::InvalidInstructionData);
   }
   if unlikely(already_cranked || old_deadline == 0 || old_deadline == u64::MAX) {
      log!("crank_live_netting: ticket already cranked or rolled back");
      return Err(ProgramError::InvalidInstructionData);
   }
   if unlikely(result != BetResult::Pending) {
      log!("crank_live_netting: ticket is not pending");
      return Err(ProgramError::InvalidInstructionData);
   }
   if unlikely(now <= old_deadline) {
      log!("crank_live_netting: rollback deadline has not passed");
      return Err(ProgramError::InvalidInstructionData);
   }

   let fillers = unsafe {
      core::slice::from_raw_parts(fillers_buf.as_ptr().cast::<BetFiller>(), num_fillers)
   };
   let mut eligible_count = 0usize;
   for f in fillers {
      if f.netting_route == NETTING_ROUTE_MODE0_NETTED && f.amount > 0 {
         eligible_count += 1;
      }
   }
   if unlikely(eligible_count == 0) {
      log!("crank_live_netting: no Mode 0 netted fillers to crank");
      return Err(ProgramError::InvalidInstructionData);
   }
   if unlikely(trailing.len() != eligible_count * FILLER_TRIPLE_LEN) {
      log!("crank_live_netting: trailing filler triple count mismatch");
      return Err(ProgramError::NotEnoughAccountKeys);
   }

   let event_id_wire = market_id.event_id.as_wire_bytes();
   let mut t_idx = 0usize;
   for f in fillers {
      if f.netting_route != NETTING_ROUTE_MODE0_NETTED || f.amount == 0 {
         continue;
      }
      let base = t_idx * FILLER_TRIPLE_LEN;
      t_idx += 1;
      let (mm_prog, rest) = trailing[base..base + FILLER_TRIPLE_LEN]
         .split_first_mut()
         .ok_or(ProgramError::NotEnoughAccountKeys)?;
      let (mm_enc, rest) = rest
         .split_first_mut()
         .ok_or(ProgramError::NotEnoughAccountKeys)?;
      let mm_netting = &mut rest[0];

      if unlikely(!address_eq(mm_prog.address(), &f.mm_address)) {
         return Err(ProgramError::InvalidAccountData);
      }
      if verify_mm_encumbrance_pda(mm_enc, mm_prog, &market_id.mint).is_none() {
         return Err(ProgramError::InvalidAccountOwner);
      }
      if unlikely(!is_mode0_enabled(get_portfolio_mode(mm_enc)?)) {
         log!("crank_live_netting: Mode 1 vault cannot be cranked");
         return Err(SpammError::PortfolioModeMismatch.into());
      }
      if !verify_netting_pda(
         mm_netting,
         mm_prog,
         &event_id_wire,
         market_id.period,
         &market_id.operator,
         &market_id.mint,
      ) {
         log!("crank_live_netting: invalid netting pda");
         return Err(ProgramError::InvalidAccountData);
      }
      let drop = apply_expire_live_single_netting(mm_netting, &market_id, side, f.amount)?;
      if drop != 0 {
         unwind_encumbrance(mm_enc, drop)?;
      }
   }

   if is_cashout {
      let header = CashoutAccountData::header_view_mut(acc_data)?;
      header.set_mode0_live_cranked(true)?;
   } else {
      let header = BetAccountData::header_view_mut(acc_data)?;
      header.set_mode0_live_cranked(true)?;
   }
   Ok(())
}
