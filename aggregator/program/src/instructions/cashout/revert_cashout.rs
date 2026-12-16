//! Permissionless revert of a live cashout when original or cashout is RolledBack
//! (header), or — for parlays — when any leg is RolledBack while the fold is still
//! Pending / CashedOut.
//!
//! Restores A'/P'/fillers onto the original ticket, returns C to the filling MM
//! liability ATA, and closes cashout PDA + escrow PDA/ATA.
//!
//! Accounts: **16**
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
//! 13. `mint` (readonly)
//! 14. `token_program` (readonly)
//! 15. `system_program` (readonly)

use core::mem::MaybeUninit;

use pinocchio::{
   AccountView, ProgramResult, address::address_eq, cpi::{Seed, Signer},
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
      close_pda_return_rent, derive_cashout_escrow_pda, fold_parlay_ticket_result_from_account,
      safe_close_ata, verify_bet_pda_address, verify_cashout_parlay_pda, verify_cashout_pda,
      verify_config_pda, verify_mint, verify_mm_config_pda, verify_mm_encumbrance_pda,
      verify_parlay_pda_address, verify_signer, verify_system_program, verify_token_account,
      verify_token_program,
   },
   state::{
      BetAccountData, CASHOUT_ESCROW_SEED, CashoutAccountData, CashoutEscrow,
      CashoutParlayAccountData,
      account_bet::{BetFiller, BetResult},
      account_parlay_bet::{PARLAY_BET_HEADER_LEN, ParlayBetAccountData, ParlayBetAccountHeader},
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
      mint,
      token_program,
      system_program,
   ] = accounts else {
      log!("revert_cashout: accounts mismatch");
      return Err(ProgramError::NotEnoughAccountKeys);
   };

   verify_signer(feepayer)?;
   verify_token_program(token_program)?;
   verify_system_program(system_program)?;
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
   verify_token_account(true, escrow_ata, escrow_pda, mint, token_program, true)?;

   if !verify_mm_config_pda(mm_config_pda, mm_program) {
      return Err(SpammError::MmNotRegistered.into());
   }
   if verify_mm_encumbrance_pda(mm_encumbrance_pda, mm_program, mint.address()).is_none() {
      log!("revert_cashout: invalid mm encumbrance pda");
      return Err(ProgramError::InvalidAccountOwner);
   }
   verify_token_account(true, mm_liability_token_account, mm_encumbrance_pda, mint, token_program, true)?;

   if escrow.is_parlay {
      restore_parlay(user, original_bet_pda, cashout_pda, &escrow)?;
   } else {
      restore_single(user, original_bet_pda, cashout_pda, &escrow)?;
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

   safe_close_ata(escrow_ata, rent_recipient, user_ata, escrow_pda, &escrow_signers)?;
   bump_open_cashout_tickets(mm_encumbrance_pda, -1)?;
   close_pda_return_rent(escrow_pda, rent_recipient)?;
   close_pda_return_rent(cashout_pda, rent_recipient)?;

   Ok(())
}

fn restore_single(
   user: &AccountView,
   original_bet_pda: &mut AccountView,
   cashout_pda: &AccountView,
   escrow: &CashoutEscrow,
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
   if orig_result != BetResult::RolledBack && cashout_result != BetResult::RolledBack {
      return Err(SpammError::InvalidCashout.into());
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
         || orig_fillers[i].is_potentially_netted != co_fillers[i].is_potentially_netted
      {
         return Err(SpammError::InvalidCashout.into());
      }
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
         is_potentially_netted: orig_fillers[i].is_potentially_netted,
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
      orig.rollback_deadline = cashout.rollback_deadline;
      orig.result = if cashout_result == BetResult::RolledBack {
         BetResult::RolledBack
      } else {
         BetResult::Pending
      };
   } else if unlikely(orig.rollback_deadline != cashout.rollback_deadline) {
      log!("revert_cashout: partial cashout rollback_deadline mismatch");
      return Err(SpammError::InvalidCashout.into());
   }
   let merged_live = unsafe {
      core::slice::from_raw_parts(merged.as_ptr().cast::<BetFiller>(), n)
   };
   BetAccountData::write_header_and_fillers(orig_raw.as_mut(), &orig, merged_live)?;
   Ok(())
}

#[inline(never)]
fn restore_parlay(
   user: &AccountView,
   original_bet_pda: &mut AccountView,
   cashout_pda: &AccountView,
   escrow: &CashoutEscrow,
) -> ProgramResult {
   if unlikely(!cashout_pda.owned_by(&ID) || !original_bet_pda.owned_by(&ID)) {
      return Err(ProgramError::InvalidAccountData);
   }
   let (
      co_result,
      co_leg_rb,
      co_filler,
      co_num_legs,
      co_grid_profit,
      co_rollback_deadline,
      co_late_mask,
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
      (
         BetResult::own(h.result()),
         leg_rb,
         *h.original_filler_address(),
         h.num_legs(),
         h.netted_grid_profit(),
         h.rollback_deadline(),
         h.late_rolled_back_mask(),
      )
   };

   let orig_addr = *original_bet_pda.address();
   let mut orig_raw = original_bet_pda.try_borrow_mut()?;
   let orig_data = orig_raw.as_mut();
   let (orig_result, orig_num_legs) = {
      let h = ParlayBetAccountData::header_view(orig_data)?;
      if !address_eq(h.owner(), user.address())
         || h.bet_id() != escrow.orig_bet_id
         || !address_eq(h.filler_address(), &co_filler)
         || h.num_legs() != co_num_legs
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
      let must = res == BetResult::RolledBack
         || co_result == BetResult::RolledBack
         || orig_leg_rb
         || co_leg_rb;
      if !must {
         return Err(SpammError::InvalidCashout.into());
      }
      (res, num_legs)
   };

   if orig_result == BetResult::CashedOut {
      let co_raw = cashout_pda.try_borrow()?;
      let co_data = co_raw.as_ref();
      for i in 0..orig_num_legs {
         let co_leg = CashoutParlayAccountData::decode_leg(co_data, i)?;
         if co_leg.result == BetResult::RolledBack {
            // SAFETY: `header_view` validated `orig_data.len()` and `i < orig_num_legs`.
            let orig_leg = unsafe { ParlayBetAccountData::leg_view_mut_unchecked(orig_data, i) };
            orig_leg.set_result(&BetResult::RolledBack)?;
         }
      }
   }

   let result = if orig_result == BetResult::RolledBack {
      BetResult::RolledBack
   } else if orig_result == BetResult::CashedOut {
      fold_parlay_ticket_result_from_account(orig_data, orig_num_legs)?
   } else {
      orig_result
   };
   // SAFETY: `header_view` above validated `orig_data.len() >= PARLAY_BET_HEADER_LEN`.
   let hdr =
      unsafe { ParlayBetAccountHeader::view_unchecked_mut(&mut orig_data[..PARLAY_BET_HEADER_LEN]) };
   if orig_result == BetResult::CashedOut {
      hdr.set_rollback_deadline(co_rollback_deadline)?;
      hdr.set_late_rolled_back_mask(co_late_mask)?;
   } else if unlikely(
      hdr.rollback_deadline() != co_rollback_deadline || hdr.late_rolled_back_mask() != co_late_mask,
   ) {
      log!("revert_cashout: partial parlay cashout rollback_deadline mismatch");
      return Err(SpammError::InvalidCashout.into());
   }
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
   Ok(())
}
