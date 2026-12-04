//! Set the Result value of single bets (and cashout tickets). Not paying out funds.
//!
//! Accounts: **2** then each bet / cashout account
//! 0. `authority` (signer) — `market_id.operator` or aggregator config authority
//! 1. `config_pda` (readonly)
//! rest. `[bet_or_cashout_account; number_of_bets]`...
//!
//! Data: [BetResult; number_of_bets]

use pinocchio::{error::ProgramError, hint::unlikely, AccountView, ProgramResult};
use pinocchio_log::log;

use crate::{
   helpers::{
      verify_authority, verify_bet_pda_address, verify_cashout_pda_address, verify_config_pda,
      verify_signer,
   },
   state::{
      account_bet::{BetAccountData, BetResult, BET_ACCOUNT_DISCRIMINATOR},
      CashoutAccountData, CASHOUT_ACCOUNT_DISCRIMINATOR, CASHOUT_PARLAY_ACCOUNT_DISCRIMINATOR,
      PARLAY_BET_ACCOUNT_DISCRIMINATOR,
   },
   ID,
};
use zeropod::ZeroPod;

pub const GRADE_BETS_IX_DISCRIMINATOR: u8 = 100;

pub fn process(accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
   let [authority, config_pda, bet_accounts @ ..] = accounts else {
      log!("grade_bets: accounts mismatch");
      return Err(ProgramError::NotEnoughAccountKeys);
   };

   verify_signer(&authority)?;
   verify_config_pda(&config_pda, true)?;
   let is_config_authority = verify_authority(&authority, &config_pda).is_ok();

   let number_of_bets = bet_accounts.len();
   let data_len = data.len();
   if unlikely(data_len != number_of_bets) {
      log!("grade_bets: data length mismatch");
      return Err(ProgramError::InvalidInstructionData);
   }

   for i in 0..data_len {
      let acc = &mut bet_accounts[i];
      if unlikely(!acc.owned_by(&ID)) {
         log!("grade_bets: account must be owned by this program");
         return Err(ProgramError::InvalidAccountOwner);
      }

      let acc_address = *acc.address();
      let mut borrowed = acc.try_borrow_mut()?;
      let acc_data = borrowed.as_mut();
      if unlikely(acc_data.is_empty()) {
         log!("grade_bets: account data is empty");
         return Err(ProgramError::InvalidAccountData);
      }

      let Some(new_result) = BetResult::try_from_grade_byte(data[i]) else {
         log!("grade_bets: invalid grade byte");
         return Err(ProgramError::InvalidInstructionData);
      };

      match acc_data[0] {
         CASHOUT_ACCOUNT_DISCRIMINATOR => {
            let header = CashoutAccountData::header_view_mut(acc_data)?;
            verify_cashout_pda_address(
               &acc_address,
               header.mm(),
               header.cashout_id(),
               header.bump(),
            )?;
            if !is_config_authority
               && !pinocchio::address::address_eq(authority.address(), header.market_id().operator())
            {
               return Err(ProgramError::IncorrectAuthority);
            }
            header.set_result(&new_result)?;
         }
         BET_ACCOUNT_DISCRIMINATOR => {
            let header = BetAccountData::header_view_mut(acc_data)?;
            verify_bet_pda_address(
               &acc_address,
               header.owner(),
               header.bet_id(),
               header.bump(),
            )?;
            if !is_config_authority
               && !pinocchio::address::address_eq(authority.address(), header.market_id().operator())
            {
               return Err(ProgramError::IncorrectAuthority);
            }
            let cur_result = BetResult::own(header.result());
            if unlikely(
               cur_result == BetResult::CashedOut && new_result != BetResult::RolledBack,
            ) {
               log!("grade_bets: CashedOut original only accepts RolledBack");
               return Err(ProgramError::InvalidInstructionData);
            }
            header.set_result(&new_result)?;
         }
         PARLAY_BET_ACCOUNT_DISCRIMINATOR | CASHOUT_PARLAY_ACCOUNT_DISCRIMINATOR => {
            log!("grade_bets: use grade_parlay for parlay accounts");
            return Err(ProgramError::InvalidInstructionData);
         }
         _ => {
            log!("grade_bets: expected bet or cashout discriminator");
            return Err(ProgramError::InvalidAccountData);
         }
      }
   }

   Ok(())
}
