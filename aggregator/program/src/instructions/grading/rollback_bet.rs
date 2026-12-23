//! Ticket-specific live rollback for a single bet, cashout, parlay leg(s), or cashout-parlay leg(s).
//! Enforces `!market_id.is_pregame` and can only write `BetResult::RolledBack`.
//!
//! For Mode 1 vaults with finite `rollback_deadline`:
//! - On-time (`now <= rollback_deadline`): updates `tth` to `rollback_deadline = u64::MAX` with
//!   zero encumbrance bump so future proofs after `rollback_deadline` keep treating the ticket as
//!   rollbackable until settle.
//! - Late (`now > rollback_deadline`): bumps `encumbrance` & `cum_payout_added`, updates `tth` to
//!   `rollback_deadline = u64::MAX` via `LOG_OP_ROLLBACK`, and lets `finalize_proof_session`
//!   (or concurrent fills) pull any resulting collateral shortfall from the MM collateral ATA.
//!
//! Accounts (4 fixed + optional `3 × F` or `4 × F` trailing filler groups):
//! 0. `authority` (signer) — `market_id.operator` or `config.authority`
//! 1. `config_pda` (readonly)
//! 2. `ticket_account` (writable) — `Bet`, `Cashout`, `Parlay`, or `CashoutParlay`
//! 3. `clock_sysvar` (readonly)
//!
//! Trailing per active filler (`3` accounts each — required whenever `rollback_deadline` is finite,
//! omitted when already `u64::MAX`; `4` accounts each when restoring a `mode0_live_cranked` ticket):
//! 0. `mm_program` (readonly)
//! 1. `mm_encumbrance_pda` (writable)
//! 2. `mm_liability_token_account` (readonly)
//! 3. `mm_netting_pda` (writable; optional 4th account required for cranked Mode 0 fillers, `SYSTEM_ID` for others)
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
      clock_unix_timestamp_u64, get_portfolio_mode, get_token_account_balance,
      parlay_helpers::{
         compute_parlay_tth_from_account, fold_cashout_parlay_ticket_result_from_account,
         fold_parlay_ticket_result_from_account, read_parlay_leg_settle_meta,
         read_parlay_leg_tuple,
      },
      verify_authority, verify_bet_pda_address, verify_canonical_ata_by_mint,
      verify_cashout_parlay_pda_address, verify_cashout_pda_address, verify_clock_sysvar,
      verify_config_pda, verify_mm_encumbrance_pda, verify_netting_pda, verify_parlay_pda_address,
      verify_signer,
   },
   state::{
      BET_ACCOUNT_DISCRIMINATOR, BetAccountData, BetFiller, BookLeg,
      CASHOUT_ACCOUNT_DISCRIMINATOR, CASHOUT_PARLAY_ACCOUNT_DISCRIMINATOR,
      CASHOUT_PARLAY_HEADER_LEN, CashoutAccountData, CashoutParlayAccountData, CashoutParlayHeader,
      MmEncumbrancePdaData, PARLAY_BET_ACCOUNT_DISCRIMINATOR, PARLAY_BET_HEADER_LEN,
      PORTFOLIO_MODE_STREAMING, ParlayBetAccountData, ParlayBetAccountHeader,
      account_bet::BetResult,
      account_netting::apply_restore_live_single_netting,
      account_portfolio::{
         record_mode1_late_rollback_parlay_with, record_mode1_late_rollback_single,
      },
      compute_book_row_mod_max_profit, parlay_leg_rollback_deadline,
   },
};

pub const ROLLBACK_BET_IX_DISCRIMINATOR: u8 = 104;

const FILLER_TRIPLE_LEN: usize = 3;

pub fn process(accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
   let [authority, config_pda, ticket_account, clock_sysvar, trailing @ ..] = accounts else {
      log!("rollback_bet: accounts mismatch");
      return Err(ProgramError::NotEnoughAccountKeys);
   };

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
         acc_data,
         &ticket_addr,
         authority.address(),
         is_config_authority,
         now,
         false,
         data,
         trailing,
      ),
      CASHOUT_ACCOUNT_DISCRIMINATOR => process_single_rollback(
         acc_data,
         &ticket_addr,
         authority.address(),
         is_config_authority,
         now,
         true,
         data,
         trailing,
      ),
      PARLAY_BET_ACCOUNT_DISCRIMINATOR => process_parlay_rollback(
         acc_data,
         &ticket_addr,
         authority.address(),
         is_config_authority,
         now,
         false,
         data,
         trailing,
      ),
      CASHOUT_PARLAY_ACCOUNT_DISCRIMINATOR => process_parlay_rollback(
         acc_data,
         &ticket_addr,
         authority.address(),
         is_config_authority,
         now,
         true,
         data,
         trailing,
      ),
      _ => Err(ProgramError::InvalidAccountData),
   }
}

#[inline(never)]
fn process_single_rollback(
   acc_data: &mut [u8],
   ticket_addr: &Address,
   auth_addr: &Address,
   is_config_authority: bool,
   now: u64,
   is_cashout: bool,
   data: &[u8],
   trailing: &mut [AccountView],
) -> ProgramResult {
   if unlikely(!data.is_empty()) {
      return Err(ProgramError::InvalidInstructionData);
   }

   let mut fillers_buf = [const { MaybeUninit::<BetFiller>::uninit() }; MAX_NUMBER_OF_MMS];
   let (market_id, side, num_fillers, old_deadline, is_cranked_live, prev_result) = if is_cashout {
      let h = CashoutAccountData::decode_header(acc_data)?;
      verify_cashout_pda_address(ticket_addr, &h.mm, h.cashout_id, h.bump)?;
      let n = h.num_fillers as usize;
      CashoutAccountData::decode_fillers_into(acc_data, n, &mut fillers_buf)?;
      (h.market_id, h.side, n, h.rollback_deadline, h.mode0_live_cranked, h.result)
   } else {
      let h = BetAccountData::decode_header(acc_data)?;
      verify_bet_pda_address(ticket_addr, &h.owner, h.bet_id, h.bump)?;
      let n = h.num_fillers as usize;
      BetAccountData::decode_fillers_into(acc_data, n, &mut fillers_buf)?;
      (h.market_id, h.side, n, h.rollback_deadline, h.mode0_live_cranked, h.result)
   };

   if unlikely(market_id.is_pregame) {
      log!("rollback_bet: cannot roll back pregame bet");
      return Err(ProgramError::InvalidInstructionData);
   }
   if !is_config_authority && !address_eq(auth_addr, &market_id.operator) {
      return Err(ProgramError::IncorrectAuthority);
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
   let mut active_count = 0usize;
   for f in fillers {
      if f.amount > 0 {
         active_count += 1;
      }
   }

   let is_late = old_deadline != u64::MAX && now > old_deadline;
   let mut any_deadline_pinned = false;
   if old_deadline != u64::MAX && active_count > 0 {
      let stride = if trailing.len() == active_count * 4 {
         4
      } else if trailing.len() == active_count * FILLER_TRIPLE_LEN {
         FILLER_TRIPLE_LEN
      } else {
         log!("rollback_bet: trailing filler accounts required for finite-deadline rollback");
         return Err(ProgramError::NotEnoughAccountKeys);
      };
      let event_id_wire = market_id.event_id.as_wire_bytes();
      let mut t_idx = 0usize;
      for f in fillers {
         if f.amount == 0 {
            continue;
         }
         let base = t_idx * stride;
         t_idx += 1;
         let (mm_prog, rest) = trailing[base..base + stride]
            .split_first_mut()
            .ok_or(ProgramError::NotEnoughAccountKeys)?;
         let (mm_enc, rest) = rest
            .split_first_mut()
            .ok_or(ProgramError::NotEnoughAccountKeys)?;
         let (mm_liab, net_rest) = rest
            .split_first_mut()
            .ok_or(ProgramError::NotEnoughAccountKeys)?;
         if unlikely(!address_eq(mm_prog.address(), &f.mm_address)) {
            return Err(ProgramError::InvalidAccountData);
         }
         if verify_mm_encumbrance_pda(mm_enc, mm_prog, &market_id.mint).is_none() {
            return Err(ProgramError::InvalidAccountOwner);
         }
         verify_canonical_ata_by_mint(mm_liab, mm_enc, &market_id.mint)?;

         if get_portfolio_mode(mm_enc)? == PORTFOLIO_MODE_STREAMING {
            let bump = if is_late { f.amount } else { 0 };
            if record_mode1_late_rollback_single(
               mm_enc,
               &market_id,
               side,
               old_deadline,
               f.amount,
               f.reserved_profit,
               bump,
            )?
            .is_some()
            {
               any_deadline_pinned = true;
            }
         } else if f.is_potentially_netted {
            if is_cranked_live {
               if unlikely(net_rest.is_empty()) {
                  log!("rollback_bet: netting_pda required to restore cranked Mode 0 ticket");
                  return Err(ProgramError::NotEnoughAccountKeys);
               }
               let mm_netting = &mut net_rest[0];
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
               let bump =
                  apply_restore_live_single_netting(mm_netting, &market_id, side, f.amount)?;
               let new_enc = if bump != 0 {
                  let mut enc_data = mm_enc.try_borrow_mut()?;
                  let view = MmEncumbrancePdaData::view_checked_mut(enc_data.as_mut())?;
                  let next = view
                     .encumbrance()
                     .checked_add(bump)
                     .ok_or(ProgramError::ArithmeticOverflow)?;
                  view.set_encumbrance(next)?;
                  next
               } else {
                  let enc_data = mm_enc.try_borrow()?;
                  MmEncumbrancePdaData::view_checked(enc_data.as_ref())?.encumbrance()
               };
               let liab_bal = get_token_account_balance(mm_liab)?;
               if unlikely(liab_bal < new_enc) {
                  log!("rollback_bet: late rollback insufficient MM buffer");
                  return Err(SpammError::LateRollbackInsufficientBuffer.into());
               }
            }
            // Pin rollback_deadline to u64::MAX so the rolled-back ticket cannot be cranked later.
            any_deadline_pinned = true;
         }
      }
   }

   if is_cashout {
      let header = CashoutAccountData::header_view_mut(acc_data)?;
      header.set_result(&BetResult::RolledBack)?;
      if is_cranked_live {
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
   Ok(())
}

#[inline(never)]
fn process_parlay_rollback(
   acc_data: &mut [u8],
   ticket_addr: &Address,
   auth_addr: &Address,
   is_config_authority: bool,
   now: u64,
   is_cashout: bool,
   data: &[u8],
   trailing: &mut [AccountView],
) -> ProgramResult {
   if unlikely(data.is_empty()) {
      return Err(ProgramError::InvalidInstructionData);
   }

   let (ticket_result, num_legs, amount, payout, filler_address, old_deadline, old_mask, mint) =
      if is_cashout {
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
            header.amount(),
            header.payout(),
            *header.original_filler_address(),
            header.rollback_deadline(),
            header.late_rolled_back_mask(),
            mint,
         )
      } else {
         let header = ParlayBetAccountData::header_view(acc_data)?;
         verify_parlay_pda_address(ticket_addr, header.owner(), header.bet_id(), header.bump())?;
         let mint = *ParlayBetAccountData::read_leg_mint(acc_data, 0)?;
         (
            BetResult::own(header.result()),
            header.num_legs() as usize,
            header.amount(),
            header.payout(),
            *header.filler_address(),
            header.rollback_deadline(),
            header.late_rolled_back_mask(),
            mint,
         )
      };

   if unlikely(ticket_result == BetResult::CashedOut) {
      return Err(SpammError::InvalidCashout.into());
   }

   let mut new_mask = old_mask;
   let mut any_expired = false;
   let mut any_leg_newly_rolled = false;

   for &leg_byte in data {
      let leg_i = leg_byte as usize;
      if unlikely(leg_i >= num_legs) {
         return Err(ProgramError::InvalidInstructionData);
      }
      // SAFETY: `header_view` validated `acc_data.len()` and `leg_i < num_legs`.
      let (mid, _side, _seq, prev_leg_res) =
         unsafe { read_parlay_leg_settle_meta(acc_data, is_cashout, leg_i) };
      let (is_pregame, leg_op) = (mid.is_pregame, mid.operator);

      if unlikely(is_pregame) {
         log!("rollback_bet: cannot roll back pregame parlay leg");
         return Err(ProgramError::InvalidInstructionData);
      }
      if !is_config_authority && !address_eq(auth_addr, &leg_op) {
         return Err(ProgramError::IncorrectAuthority);
      }
      if prev_leg_res != BetResult::RolledBack {
         any_leg_newly_rolled = true;
         let old_leg_deadline =
            parlay_leg_rollback_deadline(false, old_deadline, old_mask, leg_i);
         if old_leg_deadline != u64::MAX {
            if now > old_leg_deadline {
               any_expired = true;
            }
            if leg_i < 64 {
               new_mask |= 1u64 << leg_i;
            }
         }
      }
   }

   let old_tth = if any_leg_newly_rolled && new_mask != old_mask && amount > 0 {
      // SAFETY: layout validated above.
      Some(unsafe {
         compute_parlay_tth_from_account(acc_data, is_cashout, num_legs, old_deadline, old_mask)?
      })
   } else {
      None
   };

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
      fold_cashout_parlay_ticket_result_from_account(acc_data, num_legs)?
   } else {
      fold_parlay_ticket_result_from_account(acc_data, num_legs)?
   };

   let mut any_mode1_updated = false;
   if let Some(old_tth) = old_tth {
      if trailing.len() == FILLER_TRIPLE_LEN {
         let (mm_prog, rest) = trailing
            .split_first_mut()
            .ok_or(ProgramError::NotEnoughAccountKeys)?;
         let (mm_enc, rest) = rest
            .split_first_mut()
            .ok_or(ProgramError::NotEnoughAccountKeys)?;
         let mm_liab = &rest[0];
         if unlikely(!address_eq(mm_prog.address(), &filler_address)) {
            return Err(ProgramError::InvalidAccountData);
         }
         if verify_mm_encumbrance_pda(mm_enc, mm_prog, &mint).is_none() {
            return Err(ProgramError::InvalidAccountOwner);
         }
         verify_canonical_ata_by_mint(mm_liab, mm_enc, &mint)?;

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
               // SAFETY: layout validated above.
               let (mid, side, odds) = unsafe { read_parlay_leg_tuple(acc_data, is_cashout, i) };
               let leg_deadline =
                  parlay_leg_rollback_deadline(mid.is_pregame, old_deadline, new_mask, i);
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
               compute_book_row_mod_max_profit(amount, reserved_profit, &legs[..num_legs])?;
            if mod_max > 0 {
               amount
                  .checked_add(mod_max)
                  .ok_or(ProgramError::ArithmeticOverflow)?
            } else {
               payout
            }
         };

         if record_mode1_late_rollback_parlay_with(
            mm_enc,
            &old_tth,
            amount,
            reserved_profit,
            bump,
            num_legs,
            |i| {
               // SAFETY: layout validated above.
               let (mid, side, odds) = unsafe { read_parlay_leg_tuple(acc_data, is_cashout, i) };
               let leg_deadline =
                  parlay_leg_rollback_deadline(mid.is_pregame, old_deadline, new_mask, i);
               Ok((mid, side, leg_deadline, odds))
            },
         )?
         .is_some()
         {
            any_mode1_updated = true;
         }
      } else {
         log!("rollback_bet: trailing filler accounts required for finite-deadline parlay rollback");
         return Err(ProgramError::NotEnoughAccountKeys);
      }
   }

   if is_cashout {
      // SAFETY: header len validated above.
      let hdr = unsafe {
         CashoutParlayHeader::view_unchecked_mut(&mut acc_data[..CASHOUT_PARLAY_HEADER_LEN])
      };
      hdr.set_result(&folded)?;
      if any_mode1_updated {
         hdr.set_late_rolled_back_mask(new_mask)?;
      }
   } else {
      // SAFETY: header len validated above.
      let hdr = unsafe {
         ParlayBetAccountHeader::view_unchecked_mut(&mut acc_data[..PARLAY_BET_HEADER_LEN])
      };
      hdr.set_result(&folded)?;
      if any_mode1_updated {
         hdr.set_late_rolled_back_mask(new_mask)?;
      }
   }
   Ok(())
}
