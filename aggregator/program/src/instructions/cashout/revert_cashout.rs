//! Permissionless revert of a live cashout when original or cashout is RolledBack
//! (header), or — for parlays — when any leg is RolledBack while the fold is still
//! Pending / CashedOut.
//!
//! Restores A'/P'/fillers onto the original ticket, returns C to the filling MM
//! liability ATA, and closes cashout PDA + escrow PDA/ATA.
//!
//! Accounts: **19** fixed + optional `4 × F` `filler_accounts` groups
//! 0. `feepayer` (writable signer) — tx fee payer; not the rent destination
//! 1. `rent_recipient` (writable) — `escrow.feepayer`
//! 2. `user` (readonly) — original ticket owner / escrow owner
//! 3. `user_ata` (writable) — dust destination for escrow ATA close
//! 4. `original_bet_pda` (writable)
//! 5. `cashout_pda` (writable)
//! 6. `escrow_pda` (writable)
//! 7. `escrow_ata` (writable)
//! 8. `mm_program` (readonly) — filling MM
//! 9. `mm_config_pda` (readonly)
//! 10. `mm_encumbrance_pda` (writable) — filling MM vault; open-cashout count decrements on close
//! 11. `mm_liability_token_account` (writable) — receives C
//! 12. `config_pda` (readonly)
//! 13. `aggregator_program` (readonly) — self-CPI target for Mode 1 `emit_mode1_log`
//! 14. `mint` (readonly)
//! 15. `token_program` (readonly)
//! 16. `system_program` (readonly)
//! 17. `clock_sysvar` (readonly)
//! 18. `event_seq_pda` (readonly) — `EventSeqPDA` proving live event invalidation when neither
//!     ticket is `RolledBack`, else `SYSTEM_ID`
//!
//! `filler_accounts` (`4 × F` accounts, required only when reconciling a partial live cashout
//! whose slices have mismatched rollback/crank state; empty otherwise):
//! 0. `mm_program` (readonly)
//! 1. `mm_encumbrance_pda` (writable)
//! 2. `mm_liability_token_account` (readonly)
//! 3. `mm_netting_pda` (writable if restoring a cranked Mode 0 netted filler, else `SYSTEM_ID`)

use core::mem::MaybeUninit;

use pinocchio::{
   AccountView, Address, ProgramResult, address::address_eq, cpi::{Seed, Signer},
   error::ProgramError, hint::unlikely,
};
use pinocchio_log::log;
use pinocchio_token::instructions::Transfer;
use zeropod::{Layout, ZeroPod};

use crate::{
   ID,
   constants::MAX_NUMBER_OF_MMS,
   errors::SpammError,
   helpers::{
      any_cashout_parlay_leg_rolled_back, any_parlay_leg_rolled_back, bump_open_cashout_tickets,
      clock_unix_timestamp_u64, close_pda_return_rent, derive_cashout_escrow_pda,
      derive_event_seq_pda, fold_parlay_ticket_result_from_account, get_token_account_balance,
      safe_close_ata,
      verify_bet_pda_address, verify_cashout_parlay_pda, verify_cashout_pda, verify_clock_sysvar,
      verify_config_pda, verify_mint, verify_mm_config_pda, verify_mm_encumbrance_pda,
      verify_parlay_pda_address, verify_self_program, verify_signer, verify_system_program,
      verify_token_account, verify_token_account_expected_ata, verify_token_program,
      verify_vault_liability_ata,
   },
   instructions::grading::rollback_bet::{
      FILLER_GROUP_LEN, apply_mode1_parlay_rollback_transition, apply_single_slice_rollback,
   },
   state::{
      NETTING_ROUTE_MODE0_NETTED, NETTING_ROUTE_MODE1_STREAMING,
      BetAccountData, CASHOUT_ESCROW_SEED, CashoutAccountData, CashoutEscrow,
      CashoutParlayAccountData, EventId, EventSeqPdaHeader, MarketId,
      account_bet::{BetFiller, BetResult},
      account_parlay_bet::{PARLAY_BET_HEADER_LEN, ParlayBetAccountData, ParlayBetAccountHeader},
      check_seq_timestamp_in_bytes, verify_bet_valid_in_event_seq,
   },
};

pub const REVERT_CASHOUT_IX_DISCRIMINATOR: u8 = 95;

#[inline(never)]
pub fn process(accounts: &mut [AccountView]) -> ProgramResult {
   let [
      feepayer,
      rent_recipient,
      user,
      user_ata,
      original_bet_pda,
      cashout_pda,
      escrow_pda,
      escrow_ata,
      mm_program,
      mm_config_pda,
      mm_encumbrance_pda,
      mm_liability_token_account,
      config_pda,
      aggregator_program,
      mint,
      token_program,
      system_program,
      clock_sysvar,
      event_seq_pda,
      filler_accounts @ ..,
   ] = accounts else {
      log!("revert_cashout: accounts mismatch");
      return Err(ProgramError::NotEnoughAccountKeys);
   };

   verify_signer(feepayer)?;
   verify_token_program(token_program)?;
   verify_system_program(system_program)?;
   verify_clock_sysvar(clock_sysvar)?;
   verify_config_pda(config_pda, true)?;
   verify_self_program(aggregator_program)?;

   if unlikely(!escrow_pda.owned_by(&ID)) {
      return Err(ProgramError::InvalidAccountData);
   }
   let escrow = {
      let raw = escrow_pda.try_borrow()?;
      CashoutEscrow::decode(raw.as_ref())?
   };
   verify_mint(mint, &escrow.mint)?;
   if unlikely(!address_eq(&escrow.owner, user.address())) {
      return Err(ProgramError::InvalidInstructionData);
   }
   if unlikely(!address_eq(rent_recipient.address(), &escrow.feepayer)) {
      log!("revert_cashout: rent_recipient must equal escrow.feepayer");
      return Err(ProgramError::InvalidInstructionData);
   }
   if unlikely(!address_eq(&escrow.market_maker, mm_program.address())) {
      return Err(SpammError::InvalidCashout.into());
   }
   let expected_escrow = derive_cashout_escrow_pda(
      user.address(),
      escrow.orig_bet_id,
      escrow.is_parlay,
      escrow.bump,
   );
   if unlikely(!address_eq(escrow_pda.address(), &expected_escrow)) {
      return Err(ProgramError::InvalidSeeds);
   }
   verify_token_account_expected_ata(
      true,
      escrow_ata,
      escrow_pda,
      mint,
      token_program,
      &escrow.escrow_ata,
   )?;

   if !verify_mm_config_pda(mm_config_pda, mm_program) {
      return Err(SpammError::MmNotRegistered.into());
   }
   if verify_mm_encumbrance_pda(mm_encumbrance_pda, mm_program, mint.address()).is_none() {
      log!("revert_cashout: invalid mm encumbrance pda");
      return Err(ProgramError::InvalidAccountOwner);
   }
   verify_vault_liability_ata(
      true,
      mm_liability_token_account,
      mm_encumbrance_pda,
      mint,
      token_program,
   )?;

   if escrow.is_parlay {
      restore_parlay(
         config_pda,
         user,
         original_bet_pda,
         cashout_pda,
         &escrow,
         clock_sysvar,
         event_seq_pda,
         filler_accounts,
      )?;
   } else {
      restore_single(
         config_pda,
         user,
         original_bet_pda,
         cashout_pda,
         &escrow,
         clock_sysvar,
         event_seq_pda,
         filler_accounts,
      )?;
   }

   // C escrow → filling MM liability ATA, then close escrow ATA before any direct lamport moves.
   let orig_id_bytes = escrow.orig_bet_id.to_le_bytes();
   let is_parlay_seed = [u8::from(escrow.is_parlay)];
   let escrow_bump_bytes = [escrow.bump];
   let escrow_signer = [
      Seed::from(CASHOUT_ESCROW_SEED),
      Seed::from(user.address().as_ref()),
      Seed::from(&orig_id_bytes),
      Seed::from(is_parlay_seed.as_slice()),
      Seed::from(&escrow_bump_bytes),
   ];
   let escrow_signers = [Signer::from(&escrow_signer)];
   if escrow.payment > 0 {
      Transfer::new(escrow_ata, mm_liability_token_account, escrow_pda, escrow.payment)
         .invoke_signed(&escrow_signers)?;
   }

   if get_token_account_balance(escrow_ata)? > 0 {
      verify_token_account(true, user_ata, user, mint, token_program, false)?;
   }
   safe_close_ata(escrow_ata, rent_recipient, user_ata, escrow_pda, &escrow_signers)?;
   bump_open_cashout_tickets(mm_encumbrance_pda, -1)?;
   close_pda_return_rent(escrow_pda, rent_recipient)?;
   close_pda_return_rent(cashout_pda, rent_recipient)?;

   Ok(())
}

fn is_invalid_in_event_seq(
   event_seq_pda: &AccountView,
   operator: &Address,
   event_id: &EventId,
   seq: u16,
   ts: u64,
) -> Result<bool, ProgramError> {
   match verify_bet_valid_in_event_seq(event_seq_pda, operator, event_id, seq, ts, false) {
      Ok(()) => Ok(false),
      Err(e) if e == ProgramError::Custom(SpammError::BetOutsideValidSeqRange as u32) => Ok(true),
      Err(e) => Err(e),
   }
}

fn check_single_event_seq_invalidated(
   event_seq_pda: &AccountView,
   market_id: &MarketId,
   orig_seq: u16,
   orig_ts: u64,
   co_seq: u16,
   co_ts: u64,
) -> Result<bool, ProgramError> {
   if orig_seq >= 2
      && is_invalid_in_event_seq(
         event_seq_pda,
         &market_id.operator,
         &market_id.event_id,
         orig_seq,
         orig_ts,
      )?
   {
      return Ok(true);
   }
   if co_seq >= 2
      && is_invalid_in_event_seq(
         event_seq_pda,
         &market_id.operator,
         &market_id.event_id,
         co_seq,
         co_ts,
      )?
   {
      return Ok(true);
   }
   Ok(false)
}

#[inline(never)]
fn check_parlay_event_seq_invalidated(
   event_seq_pda: &AccountView,
   co_data: &[u8],
   num_legs: usize,
   orig_ts: u64,
   co_ts: u64,
) -> Result<bool, ProgramError> {
   if unlikely(!event_seq_pda.owned_by(&ID)) {
      return Err(ProgramError::InvalidAccountOwner);
   }
   let raw = event_seq_pda.try_borrow()?;
   let es_data = raw.as_ref();
   let hdr = EventSeqPdaHeader::decode(es_data)?;
   let count = hdr.count as usize;
   let mut matched_any_leg = false;
   for i in 0..num_legs {
      // SAFETY: caller validated `co_data` layout and `i < num_legs`.
      let leg = unsafe { CashoutParlayAccountData::leg_view_unchecked(co_data, i) };
      let mid = MarketId::own(leg.market_id());
      let orig_seq = leg.orig_event_state_sequence();
      let co_seq = leg.cashout_event_state_sequence();
      if orig_seq < 2 && co_seq < 2 {
         continue;
      }
      let eid_wire = mid.event_id.as_wire_bytes();
      let expected = derive_event_seq_pda(&mid.operator, &eid_wire, hdr.bump);
      if !address_eq(event_seq_pda.address(), &expected) {
         continue;
      }
      matched_any_leg = true;
      if orig_seq >= 2 {
         match check_seq_timestamp_in_bytes(es_data, count, orig_seq, orig_ts, false)
         {
            Err(e) if e == ProgramError::Custom(SpammError::BetOutsideValidSeqRange as u32) => {
               return Ok(true);
            }
            Err(e) => return Err(e),
            Ok(()) => {}
         }
      }
      if co_seq >= 2 {
         match check_seq_timestamp_in_bytes(es_data, count, co_seq, co_ts, false) {
            Err(e) if e == ProgramError::Custom(SpammError::BetOutsideValidSeqRange as u32) => {
               return Ok(true);
            }
            Err(e) => return Err(e),
            Ok(()) => {}
         }
      }
   }
   if unlikely(!matched_any_leg) {
      return Err(ProgramError::InvalidSeeds);
   }
   Ok(false)
}

fn has_active_mode0_netted_filler(fillers: &[BetFiller]) -> bool {
   for f in fillers {
      if f.netting_route == NETTING_ROUTE_MODE0_NETTED && f.amount > 0 {
         return true;
      }
   }
   false
}

fn restore_single(
   config_pda: &AccountView,
   user: &AccountView,
   original_bet_pda: &mut AccountView,
   cashout_pda: &AccountView,
   escrow: &CashoutEscrow,
   clock_sysvar: &AccountView,
   event_seq_pda: &AccountView,
   filler_accounts: &mut [AccountView],
) -> ProgramResult {
   if unlikely(!cashout_pda.owned_by(&ID) || !original_bet_pda.owned_by(&ID)) {
      return Err(ProgramError::InvalidAccountData);
   }
   let mut co_fillers_buf = [const { MaybeUninit::<BetFiller>::uninit() }; MAX_NUMBER_OF_MMS];
   let cashout = {
      let raw = cashout_pda.try_borrow()?;
      let h = CashoutAccountData::decode_header(raw.as_ref())?;
      let n = h.num_fillers as usize;
      CashoutAccountData::decode_fillers_into(raw.as_ref(), n, &mut co_fillers_buf)?;
      h
   };
   if cashout.cashout_id != escrow.cashout_id
      || !address_eq(&cashout.mm, &escrow.market_maker)
   {
      return Err(SpammError::InvalidCashout.into());
   }
   verify_cashout_pda(cashout_pda, &cashout.mm, cashout.cashout_id, cashout.bump)?;

   let orig_addr = *original_bet_pda.address();
   let mut orig_raw = original_bet_pda.try_borrow_mut()?;
   let mut orig_fillers_buf = [const { MaybeUninit::<BetFiller>::uninit() }; MAX_NUMBER_OF_MMS];
   let mut orig = {
      let data = orig_raw.as_ref();
      let h = BetAccountData::decode_header(data)?;
      let n = h.num_fillers as usize;
      BetAccountData::decode_fillers_into(data, n, &mut orig_fillers_buf)?;
      h
   };
   if !address_eq(&orig.owner, user.address())
      || orig.bet_id != escrow.orig_bet_id
      || !orig.market_id.eq(&cashout.market_id)
      || orig.side != cashout.side
   {
      return Err(SpammError::InvalidCashout.into());
   }
   verify_bet_pda_address(
      &orig_addr,
      user.address(),
      escrow.orig_bet_id,
      orig.bump,
   )?;
   let orig_result = orig.result;
   let cashout_result = cashout.result;
   let any_rb = orig_result == BetResult::RolledBack || cashout_result == BetResult::RolledBack;
   if !any_rb {
      if unlikely(!check_single_event_seq_invalidated(
         event_seq_pda,
         &orig.market_id,
         cashout.orig_event_state_sequence,
         cashout.orig_timestamp,
         cashout.cashout_event_state_sequence,
         cashout.timestamp,
      )?) {
         return Err(SpammError::InvalidCashout.into());
      }
   }

   let n = orig.num_fillers as usize;
   let cn = cashout.num_fillers as usize;
   if n != cn || n > MAX_NUMBER_OF_MMS {
      return Err(SpammError::InvalidCashout.into());
   }
   let orig_fillers = unsafe {
      core::slice::from_raw_parts(orig_fillers_buf.as_ptr().cast::<BetFiller>(), n)
   };
   let co_fillers = unsafe {
      core::slice::from_raw_parts(co_fillers_buf.as_ptr().cast::<BetFiller>(), n)
   };
   let mut merged = [const { MaybeUninit::<BetFiller>::uninit() }; MAX_NUMBER_OF_MMS];
   for i in 0..n {
      if !address_eq(&orig_fillers[i].mm_address, &co_fillers[i].mm_address)
         || orig_fillers[i].odds_scaled != co_fillers[i].odds_scaled
         || orig_fillers[i].netting_route != co_fillers[i].netting_route
      {
         return Err(SpammError::InvalidCashout.into());
      }
      let merged_fill_seq = if orig_fillers[i].mode1_fill_seq == co_fillers[i].mode1_fill_seq {
         orig_fillers[i].mode1_fill_seq
      } else {
         0
      };
      merged[i].write(BetFiller {
         mm_address: orig_fillers[i].mm_address,
         amount: orig_fillers[i]
            .amount
            .checked_add(co_fillers[i].amount)
            .ok_or(ProgramError::ArithmeticOverflow)?,
         reserved_profit: orig_fillers[i]
            .reserved_profit
            .checked_add(co_fillers[i].reserved_profit)
            .ok_or(ProgramError::ArithmeticOverflow)?,
         odds_scaled: orig_fillers[i].odds_scaled,
         netting_route: orig_fillers[i].netting_route,
         mode1_fill_seq: merged_fill_seq,
      });
   }
   orig.amount = orig
      .amount
      .checked_add(escrow.amount)
      .ok_or(ProgramError::ArithmeticOverflow)?;
   orig.payout = orig
      .payout
      .checked_add(escrow.payout_removed)
      .ok_or(ProgramError::ArithmeticOverflow)?;
   if orig_result == BetResult::CashedOut {
      if unlikely(!filler_accounts.is_empty()) {
         return Err(ProgramError::InvalidInstructionData);
      }
      orig.rollback_deadline = cashout.rollback_deadline;
      orig.mode0_live_cranked = cashout.mode0_live_cranked;
      orig.result = if cashout_result == BetResult::RolledBack && orig.event_state_sequence >= 2 {
         BetResult::RolledBack
      } else {
         BetResult::Pending
      };
   } else {
      let orig_has_netted = has_active_mode0_netted_filler(orig_fillers);
      let co_has_netted = has_active_mode0_netted_filler(co_fillers);
      let crank_mismatched = orig_has_netted
         && co_has_netted
         && orig.mode0_live_cranked != cashout.mode0_live_cranked;
      let mismatched = orig.rollback_deadline != cashout.rollback_deadline || crank_mismatched;
      if mismatched {
         if unlikely(!any_rb || orig.event_state_sequence < 2 || filler_accounts.is_empty()) {
            log!("revert_cashout: partial cashout rollback state mismatch");
            return Err(SpammError::InvalidCashout.into());
         }
         let now = clock_unix_timestamp_u64(clock_sysvar)?;
         if orig.rollback_deadline == u64::MAX
            && !orig.mode0_live_cranked
            && cashout.rollback_deadline != u64::MAX
         {
            apply_single_slice_rollback(
               config_pda,
               &orig.market_id,
               orig.side,
               co_fillers,
               cashout.rollback_deadline,
               cashout.mode0_live_cranked,
               now,
               filler_accounts,
            )?;
         } else if cashout.rollback_deadline == u64::MAX
            && !cashout.mode0_live_cranked
            && orig.rollback_deadline != u64::MAX
         {
            apply_single_slice_rollback(
               config_pda,
               &orig.market_id,
               orig.side,
               orig_fillers,
               orig.rollback_deadline,
               orig.mode0_live_cranked,
               now,
               filler_accounts,
            )?;
            orig.rollback_deadline = u64::MAX;
            orig.mode0_live_cranked = false;
         } else {
            log!("revert_cashout: cannot reconcile partial single cashout state");
            return Err(SpammError::InvalidCashout.into());
         }
      } else {
         if unlikely(!filler_accounts.is_empty()) {
            return Err(ProgramError::InvalidInstructionData);
         }
         if !orig_has_netted && co_has_netted {
            orig.mode0_live_cranked = cashout.mode0_live_cranked;
         }
      }
      if any_rb && orig.event_state_sequence >= 2 {
         orig.result = BetResult::RolledBack;
      }
   }
   orig.has_live_escrow = false;
   let merged_live = unsafe {
      core::slice::from_raw_parts(merged.as_ptr().cast::<BetFiller>(), n)
   };
   BetAccountData::write_header_and_fillers(orig_raw.as_mut(), &orig, merged_live)?;
   Ok(())
}

#[inline(never)]
fn restore_parlay(
   config_pda: &AccountView,
   user: &AccountView,
   original_bet_pda: &mut AccountView,
   cashout_pda: &AccountView,
   escrow: &CashoutEscrow,
   clock_sysvar: &AccountView,
   event_seq_pda: &AccountView,
   filler_accounts: &mut [AccountView],
) -> ProgramResult {
   if unlikely(!cashout_pda.owned_by(&ID) || !original_bet_pda.owned_by(&ID)) {
      return Err(ProgramError::InvalidAccountData);
   }
   let (
      co_result,
      co_leg_rb,
      co_filler,
      co_num_legs,
      co_is_negated,
      co_amount,
      co_payout,
      co_orig_ts,
      co_ts,
      co_grid_profit,
      co_rollback_deadline,
      co_late_mask,
      co_netting_flags,
      co_mode1_fill_seq,
      co_mint,
   ) = {
      let raw = cashout_pda.try_borrow()?;
      let data = raw.as_ref();
      let h = CashoutParlayAccountData::header_view(data)?;
      if h.cashout_id() != escrow.cashout_id
         || !address_eq(h.mm(), &escrow.market_maker)
      {
         return Err(SpammError::InvalidCashout.into());
      }
      verify_cashout_parlay_pda(
         cashout_pda,
         h.mm(),
         h.cashout_id(),
         h.bump(),
      )?;
      let leg_rb = any_cashout_parlay_leg_rolled_back(data, h.num_legs() as usize)?;
      let mint = *CashoutParlayAccountData::read_leg_mint(data, 0)?;
      (
         BetResult::own(h.result()),
         leg_rb,
         *h.original_filler_address(),
         h.num_legs(),
         h.is_negated(),
         h.amount(),
         h.payout(),
         h.orig_timestamp(),
         h.timestamp(),
         h.netted_grid_profit(),
         h.rollback_deadline(),
         h.late_rolled_back_mask(),
         h.netting_mode_flags(),
         h.mode1_fill_seq(),
         mint,
      )
   };

   let orig_addr = *original_bet_pda.address();
   let mut orig_raw = original_bet_pda.try_borrow_mut()?;
   let orig_data = orig_raw.as_mut();
   let (
      orig_result,
      orig_num_legs,
      orig_amount,
      orig_payout,
      orig_deadline,
      orig_mask,
      orig_netting_flags,
      orig_mode1_fill_seq,
      any_rb,
   ) = {
      let h = ParlayBetAccountData::header_view(orig_data)?;
      if !address_eq(h.owner(), user.address())
         || h.bet_id() != escrow.orig_bet_id
         || !address_eq(h.filler_address(), &co_filler)
         || h.num_legs() != co_num_legs
         || h.is_negated() != co_is_negated
         || h.netting_mode_flags() != co_netting_flags
      {
         return Err(SpammError::InvalidCashout.into());
      }
      verify_parlay_pda_address(
         &orig_addr,
         user.address(),
         escrow.orig_bet_id,
         h.bump(),
      )?;
      let num_legs = h.num_legs() as usize;
      let co_raw = cashout_pda.try_borrow()?;
      let co_data = co_raw.as_ref();
      for i in 0..num_legs {
         let orig_leg = ParlayBetAccountData::decode_leg(orig_data, i)?;
         let co_leg = CashoutParlayAccountData::decode_leg(co_data, i)?;
         if !orig_leg.market_id.eq(&co_leg.market_id)
            || orig_leg.side != co_leg.side
            || orig_leg.odds_scaled != co_leg.odds_scaled
         {
            return Err(SpammError::InvalidCashout.into());
         }
      }
      let res = BetResult::own(h.result());
      let orig_leg_rb = any_parlay_leg_rolled_back(orig_data, num_legs)?;
      let any_rb = res == BetResult::RolledBack
         || co_result == BetResult::RolledBack
         || orig_leg_rb
         || co_leg_rb;
      if !any_rb {
         if unlikely(!check_parlay_event_seq_invalidated(
            event_seq_pda,
            co_data,
            num_legs,
            co_orig_ts,
            co_ts,
         )?) {
            return Err(SpammError::InvalidCashout.into());
         }
      }
      (
         res,
         num_legs,
         h.amount(),
         h.payout(),
         h.rollback_deadline(),
         h.late_rolled_back_mask(),
         h.netting_mode_flags(),
         h.mode1_fill_seq(),
         any_rb,
      )
   };

   if co_leg_rb {
      let co_raw = cashout_pda.try_borrow()?;
      let co_data = co_raw.as_ref();
      for i in 0..orig_num_legs {
         let co_leg = CashoutParlayAccountData::decode_leg(co_data, i)?;
         if co_leg.result == BetResult::RolledBack && co_leg.orig_event_state_sequence >= 2 {
            // SAFETY: `header_view` validated `orig_data.len()` and `i < orig_num_legs`.
            let orig_leg = unsafe { ParlayBetAccountData::leg_view_mut_unchecked(orig_data, i) };
            orig_leg.set_result(&BetResult::RolledBack)?;
         }
      }
   }

   let result = fold_parlay_ticket_result_from_account(orig_data, orig_num_legs, co_is_negated)?;

   let (final_deadline, final_mask, final_mode1_fill_seq) = if orig_result == BetResult::CashedOut {
      if unlikely(!filler_accounts.is_empty()) {
         return Err(ProgramError::InvalidInstructionData);
      }
      (co_rollback_deadline, co_late_mask, co_mode1_fill_seq)
   } else if unlikely(orig_deadline != co_rollback_deadline) {
      log!("revert_cashout: partial parlay cashout rollback_deadline mismatch");
      return Err(SpammError::InvalidCashout.into());
   } else if orig_mask != co_late_mask {
      if unlikely(!any_rb || filler_accounts.len() != FILLER_GROUP_LEN) {
         log!("revert_cashout: partial parlay cashout mask mismatch requires filler group");
         return Err(SpammError::InvalidCashout.into());
      }
      let now = clock_unix_timestamp_u64(clock_sysvar)?;
      let any_expired = orig_deadline != 0 && orig_deadline != u64::MAX && now > orig_deadline;
      let target_mask = orig_mask | co_late_mask;
      if orig_netting_flags == NETTING_ROUTE_MODE1_STREAMING
         && orig_mask != target_mask
         && orig_amount > 0
      {
         apply_mode1_parlay_rollback_transition(
            config_pda,
            orig_data,
            false,
            orig_num_legs,
            co_is_negated,
            orig_amount,
            orig_payout,
            &co_filler,
            &co_mint,
            orig_deadline,
            orig_mask,
            target_mask,
            any_expired,
            result,
            filler_accounts,
         )?;
      }
      if co_netting_flags == NETTING_ROUTE_MODE1_STREAMING
         && co_late_mask != target_mask
         && co_amount > 0
      {
         let co_raw = cashout_pda.try_borrow()?;
         apply_mode1_parlay_rollback_transition(
            config_pda,
            co_raw.as_ref(),
            true,
            orig_num_legs,
            co_is_negated,
            co_amount,
            co_payout,
            &co_filler,
            &co_mint,
            orig_deadline,
            co_late_mask,
            target_mask,
            any_expired,
            result,
            filler_accounts,
         )?;
      }
      (orig_deadline, target_mask, 0)
   } else {
      if unlikely(!filler_accounts.is_empty()) {
         return Err(ProgramError::InvalidInstructionData);
      }
      let merged_seq = if orig_mode1_fill_seq == co_mode1_fill_seq {
         orig_mode1_fill_seq
      } else {
         0
      };
      (orig_deadline, orig_mask, merged_seq)
   };

   // SAFETY: `header_view` above validated `orig_data.len() >= PARLAY_BET_HEADER_LEN`.
   let hdr =
      unsafe { ParlayBetAccountHeader::view_unchecked_mut(&mut orig_data[..PARLAY_BET_HEADER_LEN]) };
   hdr.set_rollback_deadline(final_deadline)?;
   hdr.set_late_rolled_back_mask(final_mask)?;
   hdr.set_mode1_fill_seq(final_mode1_fill_seq)?;
   let next_amount = hdr
      .amount()
      .checked_add(escrow.amount)
      .ok_or(ProgramError::ArithmeticOverflow)?;
   let next_payout = hdr
      .payout()
      .checked_add(escrow.payout_removed)
      .ok_or(ProgramError::ArithmeticOverflow)?;
   let next_grid_profit = hdr
      .netted_grid_profit()
      .checked_add(co_grid_profit)
      .ok_or(ProgramError::ArithmeticOverflow)?;
   hdr.set_amount(next_amount)?;
   hdr.set_payout(next_payout)?;
   hdr.set_netted_grid_profit(next_grid_profit)?;
   hdr.set_result(&result)?;
   hdr.set_has_live_escrow(false)?;
   Ok(())
}
