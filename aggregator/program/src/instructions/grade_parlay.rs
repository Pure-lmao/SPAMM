//! Grade legs on one parlay / cashout-parlay account and fold ticket-level `result`.
//!
//! CashedOut originals keep header `CashedOut` until every leg folds to `RolledBack`
//! (partial `RolledBack`+`Pending` does not demote the header; claim/revert use leg scans).
//!
//! Accounts: **3**
//! 0. `authority` (signer)
//! 1. `config_pda` (readonly)
//! 2. `parlay_or_cashout_parlay` (writable)
//!
//! Data: exactly `num_legs` grade bytes (`255` = skip).

use pinocchio::{AccountView, ProgramResult, error::ProgramError, hint::{likely, unlikely}};
use pinocchio_log::log;
use zeropod::{Layout, ZeroPod};

use crate::{
   ID, helpers::{
      parlay_helpers::{
         fold_cashout_parlay_ticket_result_from_account, fold_parlay_ticket_result_from_account,
      }, verify_authority, verify_cashout_parlay_pda_address, verify_config_pda,
      verify_parlay_pda_address, verify_signer,
   }, state::{
      CASHOUT_PARLAY_ACCOUNT_DISCRIMINATOR, CASHOUT_PARLAY_HEADER_LEN, CashoutParlayAccountData,
      CashoutParlayHeader, PARLAY_BET_ACCOUNT_DISCRIMINATOR, PARLAY_BET_HEADER_LEN,
      ParlayBetAccountData, ParlayBetAccountHeader, account_bet::{BetResult, GRADE_PARLAY_LEG_SKIP},
   },
};

pub const GRADE_PARLAY_IX_DISCRIMINATOR: u8 = 101;

pub fn process(accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
   let [
      authority,
      config_pda,
      bet_account,
   ] = accounts else {
      log!("grade_parlay: accounts mismatch");
      return Err(ProgramError::NotEnoughAccountKeys);
   };

   verify_signer(authority)?;
   verify_config_pda(config_pda, true)?;

   if unlikely(!bet_account.owned_by(&ID)) {
      log!("grade_parlay: account must be owned by this program");
      return Err(ProgramError::InvalidAccountOwner);
   }

   let bet_address = *bet_account.address();

   let mut raw = bet_account.try_borrow_mut()?;
   let acc_data = raw.as_mut();
   if unlikely(acc_data.is_empty()) {
      log!("grade_parlay: account data is empty");
      return Err(ProgramError::InvalidAccountData);
   }
   let disc = acc_data[0];
   let is_cashout = disc == CASHOUT_PARLAY_ACCOUNT_DISCRIMINATOR;

   let (ticket_result, num_legs) = if is_cashout {
      let header = CashoutParlayAccountData::header_view(acc_data)?;
      verify_cashout_parlay_pda_address(&bet_address, header.mm(), header.cashout_id(), header.bump())?;
      (BetResult::own(header.result()), header.num_legs() as usize)
   } else {
      if unlikely(disc != PARLAY_BET_ACCOUNT_DISCRIMINATOR) {
         log!("grade_parlay: account discriminator is not a parlay bet account");
         return Err(ProgramError::InvalidAccountData);
      }
      let header = ParlayBetAccountData::header_view(acc_data)?;
      verify_parlay_pda_address(&bet_address, header.owner(), header.bet_id(), header.bump())?;
      (BetResult::own(header.result()), header.num_legs() as usize)
   };

   if unlikely(data.len() != num_legs) {
      log!("grade_parlay: grade mask len mismatch");
      return Err(ProgramError::InvalidInstructionData);
   }

   let is_config_authority = verify_authority(authority, config_pda).is_ok();
   let cashed_out_orig = !is_cashout && ticket_result == BetResult::CashedOut;
   let mut wrote_any_leg = false;

   for (leg_i, &grade_byte) in data.iter().enumerate() {
      if grade_byte == GRADE_PARLAY_LEG_SKIP {
         continue;
      }
      if unlikely(cashed_out_orig && grade_byte != BetResult::RolledBack as u8) {
         log!("grade_parlay: CashedOut original only accepts RolledBack");
         return Err(ProgramError::InvalidInstructionData);
      }
      let Some(new_result) = BetResult::try_from_grade_byte(grade_byte) else {
         log!("grade_parlay: invalid grade byte {}", grade_byte);
         return Err(ProgramError::InvalidInstructionData);
      };
      if is_cashout {
         // SAFETY: `header_view` validated `acc_data.len() == cashout_parlay_account_len(num_legs)` and `leg_i < num_legs`.
         let leg = unsafe { CashoutParlayAccountData::leg_view_mut_unchecked(acc_data, leg_i) };
         if !is_config_authority
            && !pinocchio::address::address_eq(authority.address(), leg.market_id().operator())
         {
            return Err(ProgramError::IncorrectAuthority);
         }
         leg.set_result(&new_result)?;
      } else {
         // SAFETY: `header_view` validated `acc_data.len() == parlay_bet_account_len(num_legs)` and `leg_i < num_legs`.
         let leg = unsafe { ParlayBetAccountData::leg_view_mut_unchecked(acc_data, leg_i) };
         if !is_config_authority
            && !pinocchio::address::address_eq(authority.address(), leg.market_id().operator())
         {
            return Err(ProgramError::IncorrectAuthority);
         }
         leg.set_result(&new_result)?;
      }
      wrote_any_leg = true;
   }

   if likely(wrote_any_leg) {
      let ticket = if is_cashout {
         fold_cashout_parlay_ticket_result_from_account(acc_data, num_legs)?
      } else {
         fold_parlay_ticket_result_from_account(acc_data, num_legs)?
      };
      // CashedOut originals: keep header CashedOut while any leg is still Pending so
      // claim can close the zero-amount ticket and cashed_out_orig stays in force.
      // Only advance the header when every leg folds to RolledBack. Partial rollback
      // (RolledBack + Pending) still folds to Pending for cashout tickets / normal
      // parlays; claim/revert detect any-leg RolledBack separately.
      if cashed_out_orig {
         if ticket == BetResult::RolledBack {
            // SAFETY: `header_view` validated `acc_data.len() >= PARLAY_BET_HEADER_LEN`.
            let hdr = unsafe { ParlayBetAccountHeader::view_unchecked_mut(&mut acc_data[..PARLAY_BET_HEADER_LEN]) };
            hdr.set_result(&ticket)?;
         }
      } else if is_cashout {
         // SAFETY: `header_view` validated `acc_data.len() >= CASHOUT_PARLAY_HEADER_LEN`.
         let hdr = unsafe { CashoutParlayHeader::view_unchecked_mut(&mut acc_data[..CASHOUT_PARLAY_HEADER_LEN]) };
         hdr.set_result(&ticket)?;
      } else {
         // SAFETY: `header_view` validated `acc_data.len() >= PARLAY_BET_HEADER_LEN`.
         let hdr = unsafe { ParlayBetAccountHeader::view_unchecked_mut(&mut acc_data[..PARLAY_BET_HEADER_LEN]) };
         hdr.set_result(&ticket)?;
      }
   }
   Ok(())
}
