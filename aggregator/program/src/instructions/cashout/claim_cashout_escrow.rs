//! Permissionless claim of a live cashout escrow after `LIVE_CASHOUT_DELAY`.
//!
//! Accounts: **16**
//! 0. `feepayer` (writable signer) — tx fee payer; not the rent destination
//! 1. `rent_recipient` (writable) — `escrow.feepayer`; receives rent / ATA close lamports
//! 2. `ticket_feepayer` (writable) — original ticket `feepayer`; receives orig PDA rent on full cashout
//! 3. `user` (readonly) — escrow owner
//! 4. `user_ata` (writable)
//! 5. `escrow_pda` (writable)
//! 6. `escrow_ata` (writable)
//! 7. `original_bet_pda` (writable) — closed if result is CashedOut
//! 8. `cashout_pda` (writable) — RolledBack blocks claim; closed on full self-fill, zeroed in place on partial
//! 9. `config_pda` (readonly)
//! 10. `mint` (readonly)
//! 11. `token_program` (readonly)
//! 12. `system_program` (readonly)
//! 13. `clock_sysvar` (readonly)
//! 14. `mm_encumbrance_pda` (writable) — `escrow.market_maker` encumbrance PDA for `escrow.mint`
//! 15. `mm_netting_pda` (writable) — Mode 0 netting PDA if netted self-fill, else system program

use core::mem::MaybeUninit;

use pinocchio::{
   AccountView, ProgramResult, address::address_eq, cpi::{Seed, Signer}, error::ProgramError,
   hint::unlikely,
};
use pinocchio_log::log;
use zeropod::ZeroPod;

use crate::{
   ID,
   constants::MAX_NUMBER_OF_MMS,
   errors::SpammError,
   helpers::{
      any_cashout_parlay_leg_rolled_back, any_parlay_leg_rolled_back,
      bump_open_cashout_tickets, calc_potential_payout,
      cashout_helpers::{
         all_other_fillers_zero, find_self_fill_filler, unwind_parlay_self_fill,
         unwind_single_self_fill, verify_ticket_feepayer,
      },
      clock_unix_timestamp_u64, close_pda_return_rent, derive_cashout_escrow_pda, safe_close_ata,
      verify_bet_pda, verify_cashout_parlay_pda, verify_cashout_pda, verify_clock_sysvar,
      verify_config_pda, verify_mint, verify_mm_encumbrance_pda_for_address, verify_parlay_pda,
      verify_signer, verify_system_program, verify_token_account, verify_token_program,
   },
   state::{
      BetAccountData, CASHOUT_ESCROW_SEED, CashoutAccountData, CashoutEscrow,
      CashoutParlayAccountData, ConfigPdaData,
      account_bet::{BetFiller, BetResult},
      account_parlay_bet::ParlayBetAccountData,
   },
};

pub const CLAIM_CASHOUT_ESCROW_IX_DISCRIMINATOR: u8 = 94;

#[inline(never)]
pub fn process(accounts: &mut [AccountView]) -> ProgramResult {
   let [
      feepayer,
      rent_recipient,
      ticket_feepayer,
      user,
      user_ata,
      escrow_pda,
      escrow_ata,
      original_bet_pda,
      cashout_pda,
      config_pda,
      mint,
      token_program,
      system_program,
      clock_sysvar,
      mm_encumbrance_pda,
      mm_netting_pda,
   ] = accounts else {
      log!("claim_cashout_escrow: accounts mismatch");
      return Err(ProgramError::NotEnoughAccountKeys);
   };

   verify_signer(feepayer)?;
   verify_token_program(token_program)?;
   verify_system_program(system_program)?;
   verify_clock_sysvar(clock_sysvar)?;
   verify_config_pda(config_pda, true)?;

   if unlikely(!escrow_pda.owned_by(&ID)) {
      return Err(ProgramError::InvalidAccountData);
   }
   let escrow = {
      let raw = escrow_pda.try_borrow()?;
      CashoutEscrow::decode(raw.as_ref())?
   };
   verify_mint(mint, &escrow.mint)?;
   verify_token_account(true, user_ata, user, mint, token_program, false)?;
   if unlikely(!address_eq(&escrow.owner, user.address())) {
      return Err(ProgramError::InvalidInstructionData);
   }
   if unlikely(!address_eq(rent_recipient.address(), &escrow.feepayer)) {
      log!("claim_cashout_escrow: rent_recipient must equal escrow.feepayer");
      return Err(ProgramError::InvalidInstructionData);
   }
   if verify_mm_encumbrance_pda_for_address(
      mm_encumbrance_pda,
      &escrow.market_maker,
      &escrow.mint,
   )
   .is_none()
   {
      log!("claim_cashout_escrow: invalid mm_encumbrance_pda");
      return Err(ProgramError::InvalidAccountData);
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
   verify_token_account(true, escrow_ata, escrow_pda, mint, token_program, true)?;

   let live_cashout_delay = {
      let raw = config_pda.try_borrow()?;
      ConfigPdaData::read_live_cashout_delay(raw.as_ref())?
   };
   let now = clock_unix_timestamp_u64(clock_sysvar)?;
   let ready_at = escrow.timestamp
      .checked_add(live_cashout_delay as u64).ok_or(ProgramError::ArithmeticOverflow)?;
   if unlikely(now < ready_at) {
      return Err(SpammError::CashoutDelayNotElapsed.into());
   }

   let (orig_result, _orig_bump, orig_feepayer, orig_rolled_back) =
      read_original_result(original_bet_pda, user.address(), &escrow)?;
   verify_ticket_feepayer(ticket_feepayer, &orig_feepayer)?;
   let (cashout_result, cashout_rolled_back) = read_cashout_result(cashout_pda, &escrow)?;
   if orig_result == BetResult::RolledBack
      || cashout_result == BetResult::RolledBack
      || orig_rolled_back
      || cashout_rolled_back
   {
      return Err(SpammError::CashoutMustRevert.into());
   }

   let orig_id_bytes = escrow.orig_bet_id.to_le_bytes();
   let is_parlay_seed = [u8::from(escrow.is_parlay)];
   let bump_bytes = [escrow.bump];
   let signer_seed = [
      Seed::from(CASHOUT_ESCROW_SEED),
      Seed::from(user.address().as_ref()),
      Seed::from(&orig_id_bytes),
      Seed::from(is_parlay_seed.as_slice()),
      Seed::from(&bump_bytes),
   ];
   let signers = [Signer::from(&signer_seed)];
   // Token CloseAccount CPI must finish before any close_pda_return_rent (direct lamports).
   safe_close_ata(escrow_ata, rent_recipient, user_ata, escrow_pda, &signers)?;

   let close_cashout = if escrow.is_parlay {
      unwind_claimed_parlay_self_fill(
         cashout_pda,
         mm_encumbrance_pda,
         mm_netting_pda,
         &escrow,
      )?
   } else {
      unwind_claimed_single_self_fill(
         cashout_pda,
         mm_encumbrance_pda,
         mm_netting_pda,
         &escrow,
      )?
   };

   close_pda_return_rent(escrow_pda, rent_recipient)?;
   if orig_result == BetResult::CashedOut {
      close_pda_return_rent(original_bet_pda, ticket_feepayer)?;
   }
   if close_cashout {
      bump_open_cashout_tickets(mm_encumbrance_pda, -1)?;
      close_pda_return_rent(cashout_pda, rent_recipient)?;
   }

   Ok(())
}

/// Unwind a live parlay self-fill on escrow claim. Returns `true` if `cashout_pda` should be closed.
#[inline(never)]
fn unwind_claimed_parlay_self_fill(
   cashout_pda: &AccountView,
   mm_encumbrance_pda: &mut AccountView,
   mm_netting_pda: &mut AccountView,
   escrow: &CashoutEscrow,
) -> Result<bool, ProgramError> {
   let (
      orig_filler,
      num_legs,
      amount,
      payout,
      netting_mode_flags,
      netted_grid_profit,
      rollback_deadline,
      late_rolled_back_mask,
   ) = {
      let raw = cashout_pda.try_borrow()?;
      let h = CashoutParlayAccountData::header_view(raw.as_ref())?;
      (
         *h.original_filler_address(),
         h.num_legs() as usize,
         h.amount(),
         h.payout(),
         h.netting_mode_flags(),
         h.netted_grid_profit(),
         h.rollback_deadline(),
         h.late_rolled_back_mask(),
      )
   };
   if !address_eq(&orig_filler, &escrow.market_maker) {
      return Ok(false);
   }
   unwind_parlay_self_fill(
      mm_encumbrance_pda,
      mm_netting_pda,
      &escrow.market_maker,
      cashout_pda,
      true,
      num_legs,
      amount,
      payout,
      netting_mode_flags,
      netted_grid_profit,
      rollback_deadline,
      late_rolled_back_mask,
   )?;
   Ok(true)
}

/// Unwind a live single-bet self-fill on escrow claim. Returns `true` if `cashout_pda` should be closed.
#[inline(never)]
fn unwind_claimed_single_self_fill(
   cashout_pda: &mut AccountView,
   mm_encumbrance_pda: &mut AccountView,
   mm_netting_pda: &mut AccountView,
   escrow: &CashoutEscrow,
) -> Result<bool, ProgramError> {
   let mut fillers_buf = [const { MaybeUninit::<BetFiller>::uninit() }; MAX_NUMBER_OF_MMS];
   let header = {
      let raw = cashout_pda.try_borrow()?;
      let h = CashoutAccountData::decode_header(raw.as_ref())?;
      CashoutAccountData::decode_fillers_into(raw.as_ref(), h.num_fillers as usize, &mut fillers_buf)?;
      h
   };
   let num = header.num_fillers as usize;
   let fillers = unsafe {
      core::slice::from_raw_parts_mut(fillers_buf.as_mut_ptr().cast::<BetFiller>(), num)
   };
   let Some(idx) = find_self_fill_filler(fillers, &escrow.market_maker) else {
      return Ok(false);
   };
   let sf = fillers[idx];
   unwind_single_self_fill(
      mm_encumbrance_pda,
      mm_netting_pda,
      &escrow.market_maker,
      &header.market_id,
      header.side,
      header.rollback_deadline,
      header.mode0_live_cranked,
      &sf,
   )?;
   if all_other_fillers_zero(fillers, idx) {
      return Ok(true);
   }
   let sf_payout = calc_potential_payout(sf.amount, sf.odds_scaled)?;
   let new_amount = header
      .amount
      .checked_sub(sf.amount)
      .ok_or(ProgramError::ArithmeticOverflow)?;
   let new_payout = header
      .payout
      .checked_sub(sf_payout)
      .ok_or(ProgramError::ArithmeticOverflow)?;
   let mut updated_header = header;
   updated_header.amount = new_amount;
   updated_header.payout = new_payout;
   fillers[idx].amount = 0;
   fillers[idx].reserved_profit = 0;
   let mut raw = cashout_pda.try_borrow_mut()?;
   CashoutAccountData::write_header_and_fillers(raw.as_mut(), &updated_header, fillers)?;
   Ok(false)
}

fn read_original_result(
   pda: &AccountView,
   owner: &pinocchio::Address,
   escrow: &CashoutEscrow,
) -> Result<(BetResult, u8, pinocchio::Address, bool), ProgramError> {
   if pda.data_len() == 0 || !pda.owned_by(&ID) {
      return Err(SpammError::InvalidCashout.into());
   }
   let raw = pda.try_borrow()?;
   let data = raw.as_ref();
   if escrow.is_parlay {
      let h = ParlayBetAccountData::header_view(data)?;
      if unlikely(h.bet_id() != escrow.orig_bet_id) {
         return Err(SpammError::InvalidCashout.into());
      }
      verify_parlay_pda(pda, owner, escrow.orig_bet_id, h.bump())?;
      let leg_rb = any_parlay_leg_rolled_back(data, h.num_legs() as usize)?;
      Ok((BetResult::own(h.result()), h.bump(), *h.feepayer(), leg_rb))
   } else {
      let h = BetAccountData::header_view(data)?;
      if unlikely(h.bet_id() != escrow.orig_bet_id) {
         return Err(SpammError::InvalidCashout.into());
      }
      verify_bet_pda(pda, owner, escrow.orig_bet_id, h.bump())?;
      Ok((BetResult::own(h.result()), h.bump(), *h.feepayer(), false))
   }
}

fn read_cashout_result(
   pda: &AccountView,
   escrow: &CashoutEscrow,
) -> Result<(BetResult, bool), ProgramError> {
   if unlikely(!pda.owned_by(&ID)) {
      return Err(SpammError::InvalidCashout.into());
   }
   let raw = pda.try_borrow()?;
   let data = raw.as_ref();
   if escrow.is_parlay {
      let header = CashoutParlayAccountData::header_view(data)?;
      verify_cashout_parlay_pda(pda, &escrow.market_maker, escrow.cashout_id, header.bump())?;
      let leg_rb = any_cashout_parlay_leg_rolled_back(data, header.num_legs() as usize)?;
      Ok((BetResult::own(header.result()), leg_rb))
   } else {
      let header = CashoutAccountData::header_view(data)?;
      verify_cashout_pda(pda, &escrow.market_maker, escrow.cashout_id, header.bump())?;
      Ok((BetResult::own(header.result()), false))
   }
}
