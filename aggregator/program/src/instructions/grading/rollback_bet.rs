//! Ticket-specific live rollback for a single bet, cashout, parlay leg(s), or cashout-parlay leg(s).
//! Enforces `event_state_sequence >= 2` (or live cashout) and can only write `BetResult::RolledBack`.
//!
//! For Mode 1 vaults with finite `rollback_deadline`:
//! - On-time (`now <= rollback_deadline`): updates `tth` to `rollback_deadline = u64::MAX` with
//!   zero encumbrance bump so future proofs after `rollback_deadline` keep treating the ticket as
//!   rollbackable until settle.
//! - Late (`now > rollback_deadline`): bumps `encumbrance` & `cum_payout_added`, updates `tth` to
//!   `rollback_deadline = u64::MAX` via `LOG_OP_ROLLBACK`, and lets `finalize_proof_session`
//!   (or concurrent fills) pull any resulting collateral shortfall from the MM collateral ATA.
//!
//! Accounts (6 fixed + optional `4 × F` `filler_accounts` groups):
//! 0. `authority` (signer) — `market_id.operator` or `config.authority`
//! 1. `config_pda` (readonly)
//! 2. `aggregator_program` (readonly) — self-CPI target for Mode 1 `emit_mode1_log`
//! 3. `ticket_account` (writable) — `Bet`, `Cashout`, `Parlay`, or `CashoutParlay`
//! 4. `clock_sysvar` (readonly)
//! 5. `cashout_escrow_pda` (readonly) — live `CashoutEscrow` PDA when rolling back a pregame-origin
//!    live cashout (`orig_event_state_sequence < 2 && cashout_event_state_sequence >= 2`), else `SYSTEM_ID`
//!
//! `filler_accounts` (`4` accounts per active filler, required whenever a finite-deadline filler
//! update is needed, empty otherwise):
//! 0. `mm_program` (readonly)
//! 1. `mm_encumbrance_pda` (writable)
//! 2. `mm_liability_token_account` (readonly)
//! 3. `mm_netting_pda` (writable when restoring a `mode0_live_cranked` Mode 0 netted filler, else `SYSTEM_ID`)
//!
//! Data:
//! - For `Bet` or `Cashout`: empty (`0` bytes).
//! - For `Parlay` or `CashoutParlay`: 1..=N leg indices `[leg_idx_0, ...]` to mark `RolledBack`.

use core::mem::MaybeUninit;

use pinocchio::{
   AccountView, Address, ProgramResult, address::address_eq, error::ProgramError, hint::unlikely,
};
use pinocchio_log::log;
use pinocchio_system::ID as SYSTEM_ID;
use zeropod::{Layout, ZeroPod};

use crate::{
   ID,
   constants::{MAX_NUMBER_OF_MMS, MAX_RFQ_PARLAY_LEGS},
   errors::SpammError,
   helpers::{
      clock_unix_timestamp_u64, derive_cashout_escrow_pda,
      parlay_helpers::{
         compute_parlay_tth_from_account, fold_cashout_parlay_ticket_result_from_account,
         fold_parlay_ticket_result_from_account, read_parlay_leg_settle_meta,
         read_parlay_leg_tuple,
      },
      verify_authority, verify_bet_pda_address, verify_canonical_ata_by_mint,
      verify_cashout_parlay_pda_address, verify_cashout_pda_address, verify_clock_sysvar,
      verify_config_pda, verify_mm_encumbrance_pda, verify_netting_pda, verify_parlay_pda_address,
      verify_self_program, verify_signer,
   },
   state::{
      BET_ACCOUNT_DISCRIMINATOR, BET_ACCOUNT_HEADER_LEN, BET_FILLER_LEN, BetAccountData, BetFiller,
      BookLeg, CASHOUT_ACCOUNT_DISCRIMINATOR, CASHOUT_ACCOUNT_HEADER_LEN,
      CASHOUT_PARLAY_ACCOUNT_DISCRIMINATOR, CASHOUT_PARLAY_HEADER_LEN, CashoutAccountData,
      CashoutEscrow, CashoutParlayAccountData, CashoutParlayHeader, MarketId, MmEncumbrancePdaData,
      PARLAY_BET_ACCOUNT_DISCRIMINATOR, PARLAY_BET_HEADER_LEN, ParlayBetAccountData,
      ParlayBetAccountHeader,
      account_bet::{BetResult, NETTING_ROUTE_MODE0_NETTED, NETTING_ROUTE_MODE1_STREAMING},
      account_netting::apply_restore_live_single_netting,
      account_portfolio::{
         record_mode1_late_rollback_parlay_with, record_mode1_late_rollback_single,
      },
      compute_book_row_mod_max_profit, parlay_leg_rollback_deadline,
   },
};

pub const ROLLBACK_BET_IX_DISCRIMINATOR: u8 = 104;

pub(crate) const FILLER_GROUP_LEN: usize = 4;

fn verify_live_cashout_escrow_for_rollback(
   escrow_pda: &AccountView,
   orig_owner: &Address,
   orig_bet_id: u64,
   cashout_id: u64,
   mm: &Address,
   is_parlay: bool,
) -> ProgramResult {
   if unlikely(!escrow_pda.owned_by(&ID) || escrow_pda.data_len() == 0) {
      log!("rollback_bet: pregame cashout rollback requires live escrow PDA");
      return Err(SpammError::InvalidCashout.into());
   }
   let raw = escrow_pda.try_borrow()?;
   let escrow = CashoutEscrow::decode(raw.as_ref())?;
   let expected = derive_cashout_escrow_pda(orig_owner, orig_bet_id, is_parlay, escrow.bump);
   if unlikely(
      !address_eq(escrow_pda.address(), &expected)
         || !address_eq(&escrow.owner, orig_owner)
         || escrow.orig_bet_id != orig_bet_id
         || escrow.cashout_id != cashout_id
         || !address_eq(&escrow.market_maker, mm)
         || escrow.is_parlay != is_parlay,
   ) {
      log!("rollback_bet: escrow PDA does not match cashout ticket");
      return Err(SpammError::InvalidCashout.into());
   }
   Ok(())
}

/// Apply Mode 1 `LOG_OP_ROLLBACK` and/or Mode 0 live-reserve restore across a single ticket's
/// active fillers when `old_deadline != u64::MAX`. Returns `true` when `rollback_deadline` should
/// be pinned to `u64::MAX`.
#[inline(never)]
pub(crate) fn apply_single_slice_rollback(
   config_pda: &AccountView,
   market_id: &MarketId,
   side: u8,
   fillers: &[BetFiller],
   old_deadline: u64,
   is_cranked_live: bool,
   now: u64,
   filler_accounts: &mut [AccountView],
) -> Result<bool, ProgramError> {
   let mut active_count = 0usize;
   for f in fillers {
      if f.amount > 0 {
         active_count += 1;
      }
   }
   if old_deadline == u64::MAX || active_count == 0 {
      return Ok(false);
   }

   let is_late = now > old_deadline;
   if unlikely(filler_accounts.len() != active_count * FILLER_GROUP_LEN) {
      log!("rollback_bet: filler accounts required for finite-deadline rollback");
      return Err(ProgramError::NotEnoughAccountKeys);
   }
   let event_id_wire = market_id.event_id.as_wire_bytes();
   let mut t_idx = 0usize;
   for f in fillers {
      if f.amount == 0 {
         continue;
      }
      let base = t_idx * FILLER_GROUP_LEN;
      t_idx += 1;
      let [mm_prog, mm_enc, mm_liab, mm_netting] =
         &mut filler_accounts[base..base + FILLER_GROUP_LEN]
      else {
         return Err(ProgramError::NotEnoughAccountKeys);
      };
      if unlikely(!address_eq(mm_prog.address(), &f.mm_address)) {
         return Err(ProgramError::InvalidAccountData);
      }
      if verify_mm_encumbrance_pda(mm_enc, mm_prog, &market_id.mint).is_none() {
         return Err(ProgramError::InvalidAccountOwner);
      }
      verify_canonical_ata_by_mint(mm_liab, mm_enc, &market_id.mint)?;

      if f.netting_route == NETTING_ROUTE_MODE1_STREAMING {
         let bump = if is_late { f.amount } else { 0 };
         record_mode1_late_rollback_single(
            config_pda,
            mm_enc,
            market_id,
            side,
            old_deadline,
            f.amount,
            f.reserved_profit,
            bump,
         )?;
      } else if f.netting_route == NETTING_ROUTE_MODE0_NETTED && is_cranked_live {
         if unlikely(address_eq(mm_netting.address(), &SYSTEM_ID)) {
            log!("rollback_bet: netting_pda required to restore cranked Mode 0 ticket");
            return Err(ProgramError::InvalidAccountData);
         }
         if !verify_netting_pda(
            mm_netting,
            mm_prog,
            &event_id_wire,
            market_id.period,
            &market_id.operator,
            &market_id.mint,
         ) {
            log!("rollback_bet: invalid netting pda");
            return Err(ProgramError::InvalidAccountData);
         }
         let bump = apply_restore_live_single_netting(mm_netting, market_id, side, f.amount)?;
         if bump != 0 {
            let mut enc_data = mm_enc.try_borrow_mut()?;
            let view = MmEncumbrancePdaData::view_checked_mut(enc_data.as_mut())?;
            let next_m0 = view
               .encumbrance_mode0()
               .checked_add(bump)
               .ok_or(ProgramError::ArithmeticOverflow)?;
            view.set_encumbrance_mode0(next_m0)?;
         }
      }
   }
   Ok(true)
}

/// Apply Mode 1 `LOG_OP_ROLLBACK` for a parlay slice transitioning `from_mask -> to_mask`.
/// Returns `Ok(true)` if the filler is a Mode 1 vault and its log was updated.
#[inline(never)]
pub(crate) fn apply_mode1_parlay_rollback_transition(
   config_pda: &AccountView,
   acc_data: &[u8],
   is_cashout: bool,
   num_legs: usize,
   is_negated: bool,
   amount: u64,
   payout: u64,
   filler_address: &Address,
   mint: &Address,
   old_deadline: u64,
   from_mask: u64,
   to_mask: u64,
   any_expired: bool,
   folded: BetResult,
   filler_accounts: &mut [AccountView],
) -> Result<bool, ProgramError> {
   let [mm_prog, mm_enc, mm_liab, _mm_netting] = filler_accounts else {
      log!("rollback_bet: filler group required for finite-deadline parlay rollback");
      return Err(ProgramError::NotEnoughAccountKeys);
   };
   if unlikely(!address_eq(mm_prog.address(), filler_address)) {
      return Err(ProgramError::InvalidAccountData);
   }
   if verify_mm_encumbrance_pda(mm_enc, mm_prog, mint).is_none() {
      return Err(ProgramError::InvalidAccountOwner);
   }
   verify_canonical_ata_by_mint(mm_liab, mm_enc, mint)?;

   // SAFETY: caller validated `acc_data` layout and `num_legs`.
   let from_tth = unsafe {
      compute_parlay_tth_from_account(
         acc_data,
         is_cashout,
         num_legs,
         is_negated,
         old_deadline,
         from_mask,
      )?
   };
   let reserved_profit = payout
      .checked_sub(amount)
      .ok_or(ProgramError::ArithmeticOverflow)?;
   let bump = if !any_expired {
      0u64
   } else if folded == BetResult::RolledBack {
      amount
   } else {
      let mut legs = [BookLeg::ZERO; MAX_RFQ_PARLAY_LEGS];
      for i in 0..num_legs {
         // SAFETY: layout validated by caller.
         let (mid, side, odds, seq) = unsafe { read_parlay_leg_tuple(acc_data, is_cashout, i) };
         let leg_deadline = parlay_leg_rollback_deadline(seq, old_deadline, to_mask, i);
         legs[i] = BookLeg {
            event_id: mid.event_id,
            player: mid.player,
            mkt: mid.mkt,
            period: mid.period,
            operator_idx: 0,
            side,
            rollback_deadline: leg_deadline,
            odds_scaled: odds,
         };
      }
      let (mod_max, _) =
         compute_book_row_mod_max_profit(amount, reserved_profit, is_negated, &legs[..num_legs])?;
      if mod_max > 0 {
         amount
            .checked_add(mod_max)
            .ok_or(ProgramError::ArithmeticOverflow)?
      } else {
         payout
      }
   };

   Ok(record_mode1_late_rollback_parlay_with(
      config_pda,
      mm_enc,
      &from_tth,
      amount,
      reserved_profit,
      bump,
      is_negated,
      num_legs,
      |i| {
         // SAFETY: layout validated by caller.
         let (mid, side, odds, seq) = unsafe { read_parlay_leg_tuple(acc_data, is_cashout, i) };
         let leg_deadline = parlay_leg_rollback_deadline(seq, old_deadline, to_mask, i);
         Ok((mid, side, leg_deadline, odds))
      },
   )?
   .is_some())
}

pub fn process(accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
   let [
      authority,
      config_pda,
      aggregator_program,
      ticket_account,
      clock_sysvar,
      cashout_escrow_pda,
      filler_accounts @ ..,
   ] = accounts else {
      log!("rollback_bet: accounts mismatch");
      return Err(ProgramError::NotEnoughAccountKeys);
   };
   verify_self_program(aggregator_program)?;

   verify_signer(authority)?;
   verify_config_pda(config_pda, true)?;
   verify_clock_sysvar(clock_sysvar)?;

   if unlikely(!ticket_account.owned_by(&ID)) {
      log!("rollback_bet: account must be owned by this program");
      return Err(ProgramError::InvalidAccountOwner);
   }

   let now = clock_unix_timestamp_u64(clock_sysvar)?;
   let is_config_authority = verify_authority(authority, config_pda).is_ok();
   let ticket_addr = *ticket_account.address();
   let mut raw = ticket_account.try_borrow_mut()?;
   let acc_data = raw.as_mut();
   if unlikely(acc_data.is_empty()) {
      return Err(ProgramError::InvalidAccountData);
   }

   match acc_data[0] {
      BET_ACCOUNT_DISCRIMINATOR => process_single_rollback(
         config_pda,
         acc_data,
         &ticket_addr,
         authority.address(),
         is_config_authority,
         now,
         false,
         data,
         cashout_escrow_pda,
         filler_accounts,
      ),
      CASHOUT_ACCOUNT_DISCRIMINATOR => process_single_rollback(
         config_pda,
         acc_data,
         &ticket_addr,
         authority.address(),
         is_config_authority,
         now,
         true,
         data,
         cashout_escrow_pda,
         filler_accounts,
      ),
      PARLAY_BET_ACCOUNT_DISCRIMINATOR => process_parlay_rollback(
         config_pda,
         acc_data,
         &ticket_addr,
         authority.address(),
         is_config_authority,
         now,
         false,
         data,
         cashout_escrow_pda,
         filler_accounts,
      ),
      CASHOUT_PARLAY_ACCOUNT_DISCRIMINATOR => process_parlay_rollback(
         config_pda,
         acc_data,
         &ticket_addr,
         authority.address(),
         is_config_authority,
         now,
         true,
         data,
         cashout_escrow_pda,
         filler_accounts,
      ),
      _ => Err(ProgramError::InvalidAccountData),
   }
}

#[inline(never)]
fn process_single_rollback(
   config_pda: &AccountView,
   acc_data: &mut [u8],
   ticket_addr: &Address,
   auth_addr: &Address,
   is_config_authority: bool,
   now: u64,
   is_cashout: bool,
   data: &[u8],
   cashout_escrow_pda: &AccountView,
   filler_accounts: &mut [AccountView],
) -> ProgramResult {
   if unlikely(!data.is_empty()) {
      return Err(ProgramError::InvalidInstructionData);
   }

   let mut fillers_buf = [const { MaybeUninit::<BetFiller>::uninit() }; MAX_NUMBER_OF_MMS];
   let (
      market_id,
      side,
      num_fillers,
      old_deadline,
      is_cranked_live,
      prev_result,
      orig_seq,
      cashout_meta,
   ) = if is_cashout {
      let h = CashoutAccountData::decode_header(acc_data)?;
      verify_cashout_pda_address(ticket_addr, &h.mm, h.cashout_id, h.bump)?;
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
         Some((h.orig_owner, h.orig_bet_id, h.cashout_id, h.mm, h.cashout_event_state_sequence)),
      )
   } else {
      let h = BetAccountData::decode_header(acc_data)?;
      verify_bet_pda_address(ticket_addr, &h.owner, h.bet_id, h.bump)?;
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
         None,
      )
   };

   let is_pregame = orig_seq < 2;
   if !is_config_authority && !address_eq(auth_addr, &market_id.operator) {
      return Err(ProgramError::IncorrectAuthority);
   }
   if is_pregame {
      let Some((orig_owner, orig_bet_id, cashout_id, mm, co_seq)) = cashout_meta else {
         log!("rollback_bet: cannot roll back pregame bet");
         return Err(ProgramError::InvalidInstructionData);
      };
      if unlikely(co_seq < 2) {
         log!("rollback_bet: cannot roll back pregame cashout");
         return Err(ProgramError::InvalidInstructionData);
      }
      verify_live_cashout_escrow_for_rollback(
         cashout_escrow_pda,
         &orig_owner,
         orig_bet_id,
         cashout_id,
         &mm,
         false,
      )?;
   }
   if prev_result == BetResult::CashedOut {
      return Err(SpammError::InvalidCashout.into());
   }
   if prev_result == BetResult::RolledBack {
      return Ok(());
   }

   let fillers = unsafe {
      core::slice::from_raw_parts(fillers_buf.as_ptr().cast::<BetFiller>(), num_fillers)
   };

   let any_deadline_pinned = if !is_pregame {
      apply_single_slice_rollback(
         config_pda,
         &market_id,
         side,
         fillers,
         old_deadline,
         is_cranked_live,
         now,
         filler_accounts,
      )?
   } else {
      false
   };

   if is_cashout {
      let header = CashoutAccountData::header_view_mut(acc_data)?;
      header.set_result(&BetResult::RolledBack)?;
      if !is_pregame && is_cranked_live {
         header.set_mode0_live_cranked(false)?;
      }
      if any_deadline_pinned {
         header.set_rollback_deadline(u64::MAX)?;
      }
   } else {
      let header = BetAccountData::header_view_mut(acc_data)?;
      header.set_result(&BetResult::RolledBack)?;
      if is_cranked_live {
         header.set_mode0_live_cranked(false)?;
      }
      if any_deadline_pinned {
         header.set_rollback_deadline(u64::MAX)?;
      }
   }
   if any_deadline_pinned {
      let base = if is_cashout {
         CASHOUT_ACCOUNT_HEADER_LEN
      } else {
         BET_ACCOUNT_HEADER_LEN
      };
      for i in 0..(num_fillers as usize) {
         let off = base + i * BET_FILLER_LEN;
         let end = off + BET_FILLER_LEN;
         let fv = unsafe { BetFiller::view_unchecked_mut(&mut acc_data[off..end]) };
         if fv.netting_route() == NETTING_ROUTE_MODE1_STREAMING {
            fv.set_mode1_fill_seq(0)?;
         }
      }
   }
   Ok(())
}

#[inline(never)]
fn process_parlay_rollback(
   config_pda: &AccountView,
   acc_data: &mut [u8],
   ticket_addr: &Address,
   auth_addr: &Address,
   is_config_authority: bool,
   now: u64,
   is_cashout: bool,
   data: &[u8],
   cashout_escrow_pda: &AccountView,
   filler_accounts: &mut [AccountView],
) -> ProgramResult {
   if unlikely(data.is_empty()) {
      return Err(ProgramError::InvalidInstructionData);
   }

   let (
      ticket_result,
      num_legs,
      is_negated,
      amount,
      payout,
      filler_address,
      old_deadline,
      old_mask,
      netting_mode_flags,
      mint,
      cashout_escrow_meta,
   ) = if is_cashout {
      let header = CashoutParlayAccountData::header_view(acc_data)?;
      verify_cashout_parlay_pda_address(
         ticket_addr,
         header.mm(),
         header.cashout_id(),
         header.bump(),
      )?;
      let mint = *CashoutParlayAccountData::read_leg_mint(acc_data, 0)?;
      (
         BetResult::own(header.result()),
         header.num_legs() as usize,
         header.is_negated(),
         header.amount(),
         header.payout(),
         *header.original_filler_address(),
         header.rollback_deadline(),
         header.late_rolled_back_mask(),
         header.netting_mode_flags(),
         mint,
         Some((*header.orig_owner(), header.orig_bet_id(), header.cashout_id(), *header.mm())),
      )
   } else {
      let header = ParlayBetAccountData::header_view(acc_data)?;
      verify_parlay_pda_address(ticket_addr, header.owner(), header.bet_id(), header.bump())?;
      let mint = *ParlayBetAccountData::read_leg_mint(acc_data, 0)?;
      (
         BetResult::own(header.result()),
         header.num_legs() as usize,
         header.is_negated(),
         header.amount(),
         header.payout(),
         *header.filler_address(),
         header.rollback_deadline(),
         header.late_rolled_back_mask(),
         header.netting_mode_flags(),
         mint,
         None,
      )
   };

   if unlikely(ticket_result == BetResult::CashedOut) {
      return Err(SpammError::InvalidCashout.into());
   }

   let mut new_mask = old_mask;
   let mut any_expired = false;
   let mut any_leg_newly_rolled = false;
   let mut any_pregame_cashout_leg = false;

   for &leg_byte in data {
      let leg_i = leg_byte as usize;
      if unlikely(leg_i >= num_legs) {
         return Err(ProgramError::InvalidInstructionData);
      }
      // SAFETY: `header_view` validated `acc_data.len()` and `leg_i < num_legs`.
      let (mid, _side, orig_seq, prev_leg_res) =
         unsafe { read_parlay_leg_settle_meta(acc_data, is_cashout, leg_i) };
      let (is_pregame, leg_op) = (orig_seq < 2, mid.operator);

      if !is_config_authority && !address_eq(auth_addr, &leg_op) {
         return Err(ProgramError::IncorrectAuthority);
      }
      if is_pregame {
         if !is_cashout {
            log!("rollback_bet: cannot roll back pregame parlay leg");
            return Err(ProgramError::InvalidInstructionData);
         }
         // SAFETY: `header_view` validated `acc_data.len()` and `leg_i < num_legs`.
         let co_seq = unsafe {
            CashoutParlayAccountData::leg_view_unchecked(acc_data, leg_i)
               .cashout_event_state_sequence()
         };
         if unlikely(co_seq < 2) {
            log!("rollback_bet: cannot roll back pregame parlay cashout leg");
            return Err(ProgramError::InvalidInstructionData);
         }
         any_pregame_cashout_leg = true;
         continue;
      }
      if prev_leg_res != BetResult::RolledBack {
         any_leg_newly_rolled = true;
         let old_leg_deadline =
            parlay_leg_rollback_deadline(orig_seq, old_deadline, old_mask, leg_i);
         if old_leg_deadline != 0 && old_leg_deadline != u64::MAX {
            if now > old_leg_deadline {
               any_expired = true;
            }
            if leg_i < 64 {
               new_mask |= 1u64 << leg_i;
            }
         }
      }
   }

   let need_mode1_transition = netting_mode_flags == NETTING_ROUTE_MODE1_STREAMING
      && any_leg_newly_rolled
      && new_mask != old_mask
      && amount > 0;
   if any_pregame_cashout_leg {
      let (orig_owner, orig_bet_id, cashout_id, mm) =
         cashout_escrow_meta.ok_or(ProgramError::InvalidInstructionData)?;
      verify_live_cashout_escrow_for_rollback(
         cashout_escrow_pda,
         &orig_owner,
         orig_bet_id,
         cashout_id,
         &mm,
         true,
      )?;
   }

   for &leg_byte in data {
      let leg_i = leg_byte as usize;
      if is_cashout {
         let leg = unsafe { CashoutParlayAccountData::leg_view_mut_unchecked(acc_data, leg_i) };
         leg.set_result(&BetResult::RolledBack)?;
      } else {
         let leg = unsafe { ParlayBetAccountData::leg_view_mut_unchecked(acc_data, leg_i) };
         leg.set_result(&BetResult::RolledBack)?;
      }
   }

   let folded = if is_cashout {
      fold_cashout_parlay_ticket_result_from_account(acc_data, num_legs, is_negated)?
   } else {
      fold_parlay_ticket_result_from_account(acc_data, num_legs, is_negated)?
   };

   let any_mode1_updated = if need_mode1_transition {
      apply_mode1_parlay_rollback_transition(
         config_pda,
         acc_data,
         is_cashout,
         num_legs,
         is_negated,
         amount,
         payout,
         &filler_address,
         &mint,
         old_deadline,
         old_mask,
         new_mask,
         any_expired,
         folded,
         filler_accounts,
      )?
   } else {
      false
   };

   if is_cashout {
      // SAFETY: header len validated above.
      let hdr = unsafe {
         CashoutParlayHeader::view_unchecked_mut(&mut acc_data[..CASHOUT_PARLAY_HEADER_LEN])
      };
      hdr.set_result(&folded)?;
      if any_mode1_updated {
         hdr.set_late_rolled_back_mask(new_mask)?;
         hdr.set_mode1_fill_seq(0)?;
      }
   } else {
      // SAFETY: header len validated above.
      let hdr = unsafe {
         ParlayBetAccountHeader::view_unchecked_mut(&mut acc_data[..PARLAY_BET_HEADER_LEN])
      };
      hdr.set_result(&folded)?;
      if any_mode1_updated {
         hdr.set_late_rolled_back_mask(new_mask)?;
         hdr.set_mode1_fill_seq(0)?;
      }
   }
   Ok(())
}
