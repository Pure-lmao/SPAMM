//! Settle the graded parlay and move funds from the filler's liability ATA, then close bet PDA.
//!
//! Accounts: **17** fixed + trailing `event_seq_pdas` (`17..`).
//! 0. `signer` (signer)
//! 1. `bet_account` (writable)
//! 2. `bet_feepayer` (writable)
//! 3. `user` (readonly) — ticket owner; on a cashout ticket this is the filling MM program
//! 4. `user_ata` (writable) — user ATA, or filling-MM **liability** ATA on cashout settle
//! 5. `config_pda` (readonly)
//! 6. `aggregator_program` (readonly) — self-CPI target for Mode 1 `emit_mode1_log`
//! 7. `mint` (readonly)
//! 8. `token_program` (readonly)
//! 9. `mm_address` (readonly) — ticket `filler_address`
//! 10. `mm_config_pda` (readonly)
//! 11. `mm_encumbrance_pda` (writable)
//! 12. `mm_liability_token_account` (writable)
//! 13. `cashout_escrow_pda` (readonly) — unused for this ticket (or system program)
//! 14. `dest_encumbrance` (writable on cashout) — filling MM encumbrance when settling a cashout; ignored otherwise
//! 15. `mm_netting_pda` (writable) — Mode 0 SGP netting PDA if netted, else system program
//! 16. `result_pda` (readonly) — `EventResultPda` / `MarketResultPda` for early-loss fast path, else system program
//! 17.. `event_seq_pdas` (readonly, optional) — unique `EventSeqPDA`s for live non-`RolledBack` legs
//!
//! Data: empty for already-folded ticket settlement, or 1 byte `[losing_leg_idx]` for early-loss fast path.

use pinocchio::{
   AccountView, Address, ProgramResult, address::address_eq,
   cpi::{Seed, Signer},
   error::ProgramError, hint::unlikely,
};
use pinocchio_log::log;
use pinocchio_system::ID as SYSTEM_ID;
use pinocchio_token::instructions::Transfer;
use zeropod::ZeroPod;

use crate::{
   ID,
   constants::MAX_RFQ_PARLAY_LEGS,
   errors::SpammError,
   helpers::{
      bump_open_cashout_tickets, close_pda_return_rent,
      freebet_helpers::{require_is_freebet, require_not_promo},
      parlay_helpers::{
         compute_modified_cashout_parlay_settlement_from_account,
         compute_modified_parlay_settlement_from_account, compute_parlay_tth_from_account,
         read_parlay_leg_settle_meta, unwind_parlay_mode0_sgp,
      },
      verify_cashout_parlay_pda, verify_config_pda, verify_mint, verify_mm_config_pda,
      verify_mm_encumbrance_pda, verify_parlay_pda, verify_self_program, verify_signer,
      verify_token_account, verify_token_program, verify_vault_liability_ata,
   },
   state::{
      CASHOUT_PARLAY_ACCOUNT_DISCRIMINATOR, CASHOUT_PARLAY_ACCOUNT_SEED, CashoutParlayAccountData,
      EventId, MM_ENCUMBRANCE_PDA_SEED, MmEncumbrancePdaData, PARLAY_BET_ACCOUNT_SEED,
      ParlayBetAccountData, PromoType,
      account_bet::{BetResult, NETTING_ROUTE_MODE0_NETTED, NETTING_ROUTE_MODE1_STREAMING},
      account_portfolio::record_mode1_settle,
      evaluate_result_account, verify_bet_valid_in_event_seq,
   },
};

pub const SETTLE_PARLAY_IX_DISCRIMINATOR: u8 = 111;

pub(crate) struct SettleParlayTicket {
   pub(crate) owner: Address,
   pub(crate) feepayer: Address,
   pub(crate) amount: u64,
   pub(crate) payout: u64,
   pub(crate) timestamp: u64,
   pub(crate) promo_type: PromoType,
   pub(crate) promo_account: Address,
   pub(crate) filler_address: Address,
   pub(crate) bet_result: BetResult,
   pub(crate) num_legs: u8,
   pub(crate) is_negated: bool,
   pub(crate) netting_mode_flags: u8,
   pub(crate) netted_grid_profit: u64,
   pub(crate) mode1_fill_seq: u64,
   pub(crate) rollback_deadline: u64,
   pub(crate) late_rolled_back_mask: u64,
   pub(crate) account_seed: &'static [u8],
   pub(crate) escrow_owner: Address,
   pub(crate) escrow_bet_id: u64,
   pub(crate) mint: Address,
   pub(crate) has_live_escrow: bool,
}

/// Single authoritative decode of the parlay/cashout ticket for settle paths.
pub(crate) fn decode_settle_parlay_ticket(
   bet_account: &AccountView,
   expect_freebet: bool,
) -> Result<(SettleParlayTicket, bool), ProgramError> {
   if unlikely(!bet_account.owned_by(&ID)) {
      log!("settle_parlay: bet account must be owned by this program");
      return Err(ProgramError::InvalidAccountOwner);
   }
   if unlikely(bet_account.is_data_empty()) {
      log!("settle_parlay: bet account data is empty");
      return Err(ProgramError::InvalidAccountData);
   }
   let disc = unsafe { *bet_account.data_ptr() };
   let is_cashout = disc == CASHOUT_PARLAY_ACCOUNT_DISCRIMINATOR;
   if expect_freebet && is_cashout {
      log!("settle_parlay: cashout tickets are not freebets");
      return Err(SpammError::InvalidFreebet.into());
   }

   let ticket = if is_cashout {
      let raw = bet_account.try_borrow()?;
      let h = CashoutParlayAccountData::header_view(raw.as_ref())?;
      verify_cashout_parlay_pda(bet_account, h.mm(), h.cashout_id(), h.bump())?;
      let mint = *CashoutParlayAccountData::read_leg_mint(raw.as_ref(), 0)?;
      SettleParlayTicket {
         owner: *h.mm(),
         feepayer: *h.feepayer(),
         amount: h.amount(),
         payout: h.payout(),
         timestamp: h.orig_timestamp(),
         promo_type: PromoType::None,
         promo_account: Address::default(),
         filler_address: *h.original_filler_address(),
         bet_result: BetResult::own(h.result()),
         num_legs: h.num_legs(),
         is_negated: h.is_negated(),
         netting_mode_flags: h.netting_mode_flags(),
         netted_grid_profit: h.netted_grid_profit(),
         mode1_fill_seq: h.mode1_fill_seq(),
         rollback_deadline: h.rollback_deadline(),
         late_rolled_back_mask: h.late_rolled_back_mask(),
         account_seed: CASHOUT_PARLAY_ACCOUNT_SEED,
         escrow_owner: *h.orig_owner(),
         escrow_bet_id: h.orig_bet_id(),
         mint,
         has_live_escrow: h.has_live_escrow(),
      }
   } else {
      let bet_account_data = bet_account.try_borrow()?;
      let header = ParlayBetAccountData::header_view(bet_account_data.as_ref())?;
      verify_parlay_pda(bet_account, header.owner(), header.bet_id(), header.bump())?;
      let mint = *ParlayBetAccountData::read_leg_mint(bet_account_data.as_ref(), 0)?;
      SettleParlayTicket {
         owner: *header.owner(),
         feepayer: *header.feepayer(),
         amount: header.amount(),
         payout: header.payout(),
         timestamp: header.timestamp(),
         promo_type: PromoType::own(header.promo_type()),
         promo_account: *header.promo_account(),
         filler_address: *header.filler_address(),
         bet_result: BetResult::own(header.result()),
         num_legs: header.num_legs(),
         is_negated: header.is_negated(),
         netting_mode_flags: header.netting_mode_flags(),
         netted_grid_profit: header.netted_grid_profit(),
         mode1_fill_seq: header.mode1_fill_seq(),
         rollback_deadline: header.rollback_deadline(),
         late_rolled_back_mask: header.late_rolled_back_mask(),
         account_seed: PARLAY_BET_ACCOUNT_SEED,
         escrow_owner: *header.owner(),
         escrow_bet_id: header.bet_id(),
         mint,
         has_live_escrow: header.has_live_escrow(),
      }
   };
   Ok((ticket, is_cashout))
}

pub fn process<'a>(accounts: &'a mut [AccountView], data: &[u8]) -> ProgramResult {
   let [
      signer,
      bet_account,
      bet_feepayer,
      user,
      user_ata,
      our_config_pda,
      aggregator_program,
      mint,
      token_program,
      mm_address,
      mm_config_pda,
      mm_encumbrance_pda,
      mm_liability_token_account,
      cashout_escrow_pda,
      dest_encumbrance,
      mm_netting_pda,
      result_pda,
      event_seq_pdas @ ..,
   ] = accounts else {
      log!("settle_parlay: accounts mismatch");
      return Err(ProgramError::NotEnoughAccountKeys);
   };
   verify_self_program(aggregator_program)?;
   settle_parlay_core(
      signer,
      bet_account,
      bet_feepayer,
      user,
      user_ata,
      user_ata,
      our_config_pda,
      mint,
      token_program,
      mm_address,
      mm_config_pda,
      mm_encumbrance_pda,
      mm_liability_token_account,
      Some(cashout_escrow_pda),
      Some(dest_encumbrance),
      mm_netting_pda,
      result_pda,
      event_seq_pdas,
      data,
      false,
      None,
   )
   .map(|_| ())
}

#[inline(never)]
fn verify_parlay_live_event_seqs(
   bet_account: &AccountView,
   is_cashout: bool,
   num_legs: usize,
   timestamp: u64,
   event_seq_pdas: &[AccountView],
) -> ProgramResult {
   let raw = bet_account.try_borrow()?;
   let acc_data = raw.as_ref();
   let mut seen_ops = [Address::default(); MAX_RFQ_PARLAY_LEGS];
   let mut seen_eids = [EventId { event: 0, league: 0, sport: 0 }; MAX_RFQ_PARLAY_LEGS];
   let mut seen_count = 0usize;

   for leg_i in 0..num_legs {
      // SAFETY: layout validated by caller.
      let (mid, _side, seq, leg_res) =
         unsafe { read_parlay_leg_settle_meta(acc_data, is_cashout, leg_i) };
      if seq < 2 || leg_res == BetResult::RolledBack {
         continue;
      }
      let op = mid.operator;
      let eid = mid.event_id;
      let mut slot = None;
      for k in 0..seen_count {
         if address_eq(&seen_ops[k], &op) && seen_eids[k].eq(&eid) {
            slot = Some(k);
            break;
         }
      }
      let idx = match slot {
         Some(k) => k,
         None => {
            let k = seen_count;
            if unlikely(k >= event_seq_pdas.len()) {
               log!("settle_parlay: missing EventSeqPDA for live leg");
               return Err(ProgramError::NotEnoughAccountKeys);
            }
            seen_ops[k] = op;
            seen_eids[k] = eid;
            seen_count += 1;
            k
         }
      };
      verify_bet_valid_in_event_seq(&event_seq_pdas[idx], &op, &eid, seq, timestamp, true)?;
   }
   if unlikely(event_seq_pdas.len() != seen_count) {
      log!("settle_parlay: event_seq_pdas count mismatch");
      return Err(ProgramError::NotEnoughAccountKeys);
   }
   Ok(())
}

/// Resolve parlay ticket outcome from either already-folded header (`data.is_empty()`) or
/// the 1-byte `[losing_leg_idx]` early-loss fast path using `result_pda`, enforcing `EventSeqPDA`
/// as the final check on live non-`RolledBack` legs.
fn resolve_parlay_settle_result(
   bet_account: &AccountView,
   is_cashout: bool,
   is_negated: bool,
   stored_result: BetResult,
   num_legs: u8,
   timestamp: u64,
   result_pda: &AccountView,
   event_seq_pdas: &[AccountView],
   data: &[u8],
) -> Result<BetResult, ProgramError> {
   if unlikely(stored_result == BetResult::CashedOut) {
      log!("settle_parlay: CashedOut is not settleable");
      return Err(SpammError::InvalidCashout.into());
   }
   if data.is_empty() {
      if unlikely(stored_result == BetResult::Pending) {
         log!("settle_parlay: bet is pending");
         return Err(SpammError::BetNotGraded.into());
      }
      if stored_result != BetResult::RolledBack {
         verify_parlay_live_event_seqs(
            bet_account,
            is_cashout,
            num_legs as usize,
            timestamp,
            event_seq_pdas,
         )?;
      } else if unlikely(!event_seq_pdas.is_empty()) {
         return Err(ProgramError::NotEnoughAccountKeys);
      }
      return Ok(stored_result);
   }
   if unlikely(is_negated) {
      log!("settle_parlay: negated parlay does not support 1-leg early-loss fast path");
      return Err(ProgramError::InvalidInstructionData);
   }
   if unlikely(data.len() != 1) {
      return Err(ProgramError::InvalidInstructionData);
   }
   let leg_i = data[0] as usize;
   if unlikely(leg_i >= num_legs as usize) {
      return Err(ProgramError::InvalidInstructionData);
   }
   let (market_id, side, leg_seq, leg_result) = {
      let raw = bet_account.try_borrow()?;
      // SAFETY: `decode_settle_parlay_ticket` validated layout and `leg_i < num_legs`.
      unsafe { read_parlay_leg_settle_meta(raw.as_ref(), is_cashout, leg_i) }
   };
   if unlikely(leg_result == BetResult::RolledBack) {
      log!("settle_parlay: rolled back leg cannot trigger early loss");
      return Err(ProgramError::InvalidInstructionData);
   }
   if leg_seq >= 2 {
      if unlikely(event_seq_pdas.len() != 1) {
         log!("settle_parlay: early-loss live leg requires 1 EventSeqPDA");
         return Err(ProgramError::NotEnoughAccountKeys);
      }
      verify_bet_valid_in_event_seq(
         &event_seq_pdas[0],
         &market_id.operator,
         &market_id.event_id,
         leg_seq,
         timestamp,
         true,
      )?;
   } else if unlikely(!event_seq_pdas.is_empty()) {
      return Err(ProgramError::NotEnoughAccountKeys);
   }
   let eval = evaluate_result_account(result_pda, &market_id, side)?;
   if unlikely(eval != BetResult::Lost) {
      log!("settle_parlay: early-loss leg did not evaluate to Lost");
      return Err(SpammError::BetNotGraded.into());
   }
   Ok(BetResult::Lost)
}

pub(crate) fn settle_parlay_core(
   signer: &AccountView,
   bet_account: &mut AccountView,
   bet_feepayer: &mut AccountView,
   user: &AccountView,
   stake_dest_ata: &AccountView,
   profit_dest_ata: &AccountView,
   our_config_pda: &AccountView,
   mint: &AccountView,
   token_program: &AccountView,
   mm_address: &AccountView,
   mm_config_pda: &AccountView,
   mm_encumbrance_pda: &mut AccountView,
   mm_liability_token_account: &AccountView,
   cashout_escrow_pda: Option<&AccountView>,
   dest_encumbrance: Option<&AccountView>,
   mm_netting_pda: &mut AccountView,
   result_pda: &AccountView,
   event_seq_pdas: &[AccountView],
   data: &[u8],
   expect_freebet: bool,
   prechecked_ticket: Option<SettleParlayTicket>,
) -> Result<(BetResult, u64, u64, u8), ProgramError> {
   let freebet_ticket_verified = prechecked_ticket.is_some();
   if !freebet_ticket_verified {
      verify_signer(&signer)?;
      verify_config_pda(&our_config_pda, true)?;
      verify_token_program(token_program)?;
   }

   let (ticket, is_cashout) = match prechecked_ticket {
      Some(ticket) => {
         let is_cashout = ticket.account_seed == CASHOUT_PARLAY_ACCOUNT_SEED;
         (ticket, is_cashout)
      }
      None => decode_settle_parlay_ticket(bet_account, expect_freebet)?,
   };
   let decimals = verify_mint(&mint, &ticket.mint)?;
   let SettleParlayTicket {
      owner,
      feepayer,
      amount,
      payout,
      timestamp,
      promo_type,
      promo_account: _promo_account,
      filler_address,
      bet_result,
      num_legs,
      is_negated,
      netting_mode_flags,
      netted_grid_profit,
      mode1_fill_seq,
      rollback_deadline,
      late_rolled_back_mask,
      account_seed: _account_seed,
      escrow_owner: _escrow_owner,
      escrow_bet_id: _escrow_bet_id,
      mint: _bet_mint,
      has_live_escrow,
   } = ticket;

   let bet_result = resolve_parlay_settle_result(
      bet_account,
      is_cashout,
      is_negated,
      bet_result,
      num_legs,
      timestamp,
      result_pda,
      event_seq_pdas,
      data,
   )?;

   if unlikely(!address_eq(&feepayer, &bet_feepayer.address())) {
      log!("settle_parlay: bet feepayer is invalid");
      return Err(ProgramError::InvalidInstructionData);
   }
   if unlikely(!address_eq(&owner, &user.address())) {
      log!("settle_parlay: bet owner is invalid");
      return Err(ProgramError::InvalidInstructionData);
   }
   if !freebet_ticket_verified {
      if expect_freebet {
         require_is_freebet(promo_type)?;
      } else {
         require_not_promo(promo_type)?;
      }
   }

   if !expect_freebet {
      let Some(_escrow) = cashout_escrow_pda else {
         return Err(ProgramError::NotEnoughAccountKeys);
      };
      if unlikely(has_live_escrow) {
         log!("settle_parlay: live cashout escrow exists");
         return Err(SpammError::InvalidCashout.into());
      }
   }

   if unlikely(!address_eq(&filler_address, mm_address.address())) {
      log!("settle_parlay: filler mm address is invalid");
      return Err(ProgramError::InvalidInstructionData);
   }

   if unlikely(!verify_mm_config_pda(mm_config_pda, mm_address)) {
      log!("settle_parlay: invalid mm config pda");
      return Err(ProgramError::InvalidInstructionData);
   }

   let Some(valid_mm_encumbrance_pda_bump) = verify_mm_encumbrance_pda(
      mm_encumbrance_pda,
      mm_address,
      mint.address(),
   ) else {
      return Err(ProgramError::InvalidInstructionData);
   };

   verify_vault_liability_ata(
      true,
      &mm_liability_token_account,
      mm_encumbrance_pda,
      &mint,
      &token_program,
   )?;

   let potential_profit = payout
      .checked_sub(amount)
      .ok_or(ProgramError::ArithmeticOverflow)?;
   let num_legs = num_legs as usize;

   let user_return: u64 = match bet_result {
      BetResult::Won => payout,
      BetResult::Lost => 0,
      BetResult::Push | BetResult::Cancelled | BetResult::RolledBack => amount,
      BetResult::ModifiedWin => {
         let raw = bet_account.try_borrow()?;
         let (ret, _lost) = if is_cashout {
            compute_modified_cashout_parlay_settlement_from_account(amount, raw.as_ref(), num_legs)?
         } else {
            compute_modified_parlay_settlement_from_account(amount, raw.as_ref(), num_legs)?
         };
         core::cmp::min(ret, payout)
      }
      BetResult::HalfWon | BetResult::HalfLost => {
         log!("settle_parlay: bet result is half won or half lost at ticket level");
         return Err(ProgramError::InvalidInstructionData);
      }
      BetResult::Pending | BetResult::CashedOut => unreachable!(),
   };

   let stake_back = core::cmp::min(user_return, amount);
   let profit_paid = user_return
      .checked_sub(stake_back)
      .ok_or(ProgramError::ArithmeticOverflow)?;

   if is_cashout {
      let Some(dest) = dest_encumbrance else {
         return Err(ProgramError::NotEnoughAccountKeys);
      };
      if verify_mm_encumbrance_pda(dest, user, mint.address()).is_none() {
         log!("settle_parlay: cashout dest encumbrance invalid");
         return Err(ProgramError::InvalidInstructionData);
      }
      verify_vault_liability_ata(true, profit_dest_ata, dest, mint, token_program)?;
   } else {
      let need_profit_dest = if address_eq(stake_dest_ata.address(), profit_dest_ata.address()) {
         user_return > 0
      } else {
         profit_paid > 0
      };
      if need_profit_dest {
         verify_token_account(true, profit_dest_ata, user, mint, token_program, false)?;
      }
   }

   let encumbrance_pda_bump_seed = [valid_mm_encumbrance_pda_bump];
   let encumbrance_pda_signer_seeds = [
      Seed::from(MM_ENCUMBRANCE_PDA_SEED),
      Seed::from(mm_address.address().as_ref()),
      Seed::from(mint.address().as_ref()),
      Seed::from(&encumbrance_pda_bump_seed[..]),
   ];

   let mut actual_paid = 0u64;
   if address_eq(stake_dest_ata.address(), profit_dest_ata.address()) {
      if user_return > 0 && !address_eq(mm_liability_token_account.address(), profit_dest_ata.address()) {
         Transfer::new(
            mm_liability_token_account,
            profit_dest_ata,
            mm_encumbrance_pda,
            user_return,
         )
         .invoke_signed(&[Signer::from(&encumbrance_pda_signer_seeds)])?;
         actual_paid = user_return;
      }
   } else {
      if stake_back > 0 && !address_eq(mm_liability_token_account.address(), stake_dest_ata.address()) {
         Transfer::new(
            mm_liability_token_account,
            stake_dest_ata,
            mm_encumbrance_pda,
            stake_back,
         )
         .invoke_signed(&[Signer::from(&encumbrance_pda_signer_seeds)])?;
         actual_paid = actual_paid
            .checked_add(stake_back)
            .ok_or(ProgramError::ArithmeticOverflow)?;
      }
      if profit_paid > 0 && !address_eq(mm_liability_token_account.address(), profit_dest_ata.address()) {
         Transfer::new(
            mm_liability_token_account,
            profit_dest_ata,
            mm_encumbrance_pda,
            profit_paid,
         )
         .invoke_signed(&[Signer::from(&encumbrance_pda_signer_seeds)])?;
         actual_paid = actual_paid
            .checked_add(profit_paid)
            .ok_or(ProgramError::ArithmeticOverflow)?;
      }
   }

   if netting_mode_flags == NETTING_ROUTE_MODE1_STREAMING {
      if unlikely(!address_eq(mm_netting_pda.address(), &SYSTEM_ID)) {
         log!("settle_parlay: Mode 1 vault must pass system program as netting");
         return Err(SpammError::PortfolioModeMismatch.into());
      }
      let tth = {
         let raw = bet_account.try_borrow()?;
         // SAFETY: layout validated above.
         unsafe {
            compute_parlay_tth_from_account(
               raw.as_ref(),
               is_cashout,
               num_legs,
               is_negated,
               rollback_deadline,
               late_rolled_back_mask,
            )?
         }
      };
      record_mode1_settle(
         our_config_pda,
         mm_encumbrance_pda,
         &tth,
         amount,
         potential_profit,
         actual_paid,
         mode1_fill_seq,
      )?;
   } else {
      let encumbrance_drop = if netting_mode_flags == NETTING_ROUTE_MODE0_NETTED {
         let unnetted_part = payout
            .checked_sub(netted_grid_profit)
            .ok_or(ProgramError::ArithmeticOverflow)?;
         let grid_drop = unwind_parlay_mode0_sgp(
            bet_account,
            is_cashout,
            num_legs,
            amount,
            mm_address.address(),
            mm_netting_pda,
            netted_grid_profit,
         )?;
         unnetted_part
            .checked_add(grid_drop)
            .ok_or(ProgramError::ArithmeticOverflow)?
      } else {
         if unlikely(!address_eq(mm_netting_pda.address(), &SYSTEM_ID)) {
            log!("settle_parlay: unnetted parlay must pass system program as netting");
            return Err(ProgramError::InvalidAccountData);
         }
         payout
      };

      if encumbrance_drop != 0 {
         let mut enc_data = mm_encumbrance_pda.try_borrow_mut()?;
         let view = MmEncumbrancePdaData::view_checked_mut(enc_data.as_mut())?;
         let next = view
            .encumbrance_mode0()
            .checked_sub(encumbrance_drop)
            .ok_or(ProgramError::ArithmeticOverflow)?;
         view.set_encumbrance_mode0(next)?;
      }
   }

   if is_cashout {
      let Some(dest) = dest_encumbrance else {
         return Err(ProgramError::NotEnoughAccountKeys);
      };
      bump_open_cashout_tickets(dest, -1)?;
   }

   close_pda_return_rent(bet_account, bet_feepayer)?;

   Ok((bet_result, amount, profit_paid, decimals))
}
