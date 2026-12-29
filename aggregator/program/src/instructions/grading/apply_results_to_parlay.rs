//! Permissionlessly stamp immutable Result PDA outcomes onto a `Parlay` or `CashoutParlay` ticket
//! and fold the ticket-level `result`. Skips any leg already marked `RolledBack`.
//!
//! Accounts: **2** fixed + **K** readonly `result_pda`s (`K >= 1`)
//! 0. `config_pda` (readonly)
//! 1. `parlay_account` (writable) — `ParlayBetAccountData` or `CashoutParlayAccountData`
//! 2..2+K. `result_pda_i` (readonly) — `EventResultPda` or `MarketResultPda` for `data[i]`
//!
//! Data (K bytes): `[leg_idx_0, leg_idx_1, ..., leg_idx_{K-1}]`.

use pinocchio::{AccountView, ProgramResult, error::ProgramError, hint::unlikely};
use pinocchio_log::log;
use zeropod::{Layout, ZeroPod};

use crate::{
   ID,
   errors::SpammError,
   helpers::{
      parlay_helpers::{
         fold_cashout_parlay_ticket_result_from_account, fold_parlay_ticket_result_from_account,
      },
      verify_cashout_parlay_pda_address, verify_config_pda, verify_parlay_pda_address,
   },
   state::{
      CASHOUT_PARLAY_ACCOUNT_DISCRIMINATOR, CASHOUT_PARLAY_HEADER_LEN, CashoutParlayAccountData,
      CashoutParlayHeader, MarketId, PARLAY_BET_ACCOUNT_DISCRIMINATOR, PARLAY_BET_HEADER_LEN,
      ParlayBetAccountData, ParlayBetAccountHeader, account_bet::BetResult,
      evaluate_result_account,
   },
};

pub const APPLY_RESULTS_TO_PARLAY_IX_DISCRIMINATOR: u8 = 105;

pub fn process(accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
   let [config_pda, parlay_account, result_pdas @ ..] = accounts else {
      log!("apply_results_to_parlay: accounts mismatch");
      return Err(ProgramError::NotEnoughAccountKeys);
   };

   if unlikely(data.is_empty() || data.len() != result_pdas.len()) {
      log!("apply_results_to_parlay: leg index / result pda count mismatch");
      return Err(ProgramError::InvalidInstructionData);
   }

   verify_config_pda(config_pda, true)?;

   if unlikely(!parlay_account.owned_by(&ID)) {
      return Err(ProgramError::InvalidAccountOwner);
   }

   let parlay_addr = *parlay_account.address();
   let mut raw = parlay_account.try_borrow_mut()?;
   let acc_data = raw.as_mut();
   if unlikely(acc_data.is_empty()) {
      return Err(ProgramError::InvalidAccountData);
   }

   let disc = acc_data[0];
   let is_cashout = disc == CASHOUT_PARLAY_ACCOUNT_DISCRIMINATOR;
   let (num_legs, is_negated) = if is_cashout {
      let header = CashoutParlayAccountData::header_view(acc_data)?;
      verify_cashout_parlay_pda_address(
         &parlay_addr,
         header.mm(),
         header.cashout_id(),
         header.bump(),
      )?;
      (header.num_legs() as usize, header.is_negated())
   } else {
      if unlikely(disc != PARLAY_BET_ACCOUNT_DISCRIMINATOR) {
         return Err(ProgramError::InvalidAccountData);
      }
      let header = ParlayBetAccountData::header_view(acc_data)?;
      verify_parlay_pda_address(&parlay_addr, header.owner(), header.bet_id(), header.bump())?;
      if unlikely(BetResult::own(header.result()) == BetResult::CashedOut) {
         log!("apply_results_to_parlay: CashedOut ticket awaits claim or revert");
         return Err(SpammError::InvalidCashout.into());
      }
      (header.num_legs() as usize, header.is_negated())
   };

   for (i, &leg_byte) in data.iter().enumerate() {
      let leg_i = leg_byte as usize;
      if unlikely(leg_i >= num_legs) {
         return Err(ProgramError::InvalidInstructionData);
      }

      if is_cashout {
         // SAFETY: `header_view` validated `acc_data.len()` and `leg_i < num_legs`.
         let leg = unsafe { CashoutParlayAccountData::leg_view_mut_unchecked(acc_data, leg_i) };
         if BetResult::own(leg.result()) == BetResult::RolledBack {
            continue;
         }
         let market_id = MarketId::own(leg.market_id());
         let side = leg.side();
         let computed = evaluate_result_account(&result_pdas[i], &market_id, side)?;
         leg.set_result(&computed)?;
      } else {
         // SAFETY: `header_view` validated `acc_data.len()` and `leg_i < num_legs`.
         let leg = unsafe { ParlayBetAccountData::leg_view_mut_unchecked(acc_data, leg_i) };
         if BetResult::own(leg.result()) == BetResult::RolledBack {
            continue;
         }
         let market_id = MarketId::own(leg.market_id());
         let side = leg.side();
         let computed = evaluate_result_account(&result_pdas[i], &market_id, side)?;
         leg.set_result(&computed)?;
      }
   }

   if is_cashout {
      let folded = fold_cashout_parlay_ticket_result_from_account(acc_data, num_legs, is_negated)?;
      // SAFETY: header len validated above.
      let hdr = unsafe {
         CashoutParlayHeader::view_unchecked_mut(&mut acc_data[..CASHOUT_PARLAY_HEADER_LEN])
      };
      hdr.set_result(&folded)?;
   } else {
      let folded = fold_parlay_ticket_result_from_account(acc_data, num_legs, is_negated)?;
      // SAFETY: header len validated above.
      let hdr = unsafe {
         ParlayBetAccountHeader::view_unchecked_mut(&mut acc_data[..PARLAY_BET_HEADER_LEN])
      };
      hdr.set_result(&folded)?;
   }

   Ok(())
}
