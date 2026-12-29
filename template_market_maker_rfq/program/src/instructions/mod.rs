use pinocchio::{error::ProgramError, AccountView, Address, ProgramResult};
use pinocchio_log::log;

use crate::instructions::{
   create_token_account::CREATE_TOKEN_ACCOUNT_IX_DISCRIMINATOR,
   fill_bet_rfq::process as fill_bet_rfq,
   fill_cashout_parlay_rfq::process as fill_cashout_parlay_rfq,
   fill_cashout_rfq::process as fill_cashout_rfq,
   fill_parlay_rfq::process as fill_parlay_rfq,
   init_program::INIT_PROGRAM_IX_DISCRIMINATOR,
   pull_liability_shortfall::process as pull_liability_shortfall,
   returns::{set_cashout_zero, set_parlay_zero, set_single_zero},
   set_allow_rfq_without_pdas::SET_ALLOW_RFQ_WITHOUT_PDAS_IX_DISCRIMINATOR,
   set_rfq_signer::SET_RFQ_SIGNER_IX_DISCRIMINATOR,
   withdraw::WITHDRAW_FROM_TOKEN_ACCOUNT_IX_DISCRIMINATOR,
};
use spamm_aggregator::{
   quote_ok,
   state::{
      FILL_BET_RFQ_IX_DISCRIMINATOR, FILL_CASHOUT_PARLAY_RFQ_IX_DISCRIMINATOR,
      FILL_CASHOUT_RFQ_IX_DISCRIMINATOR, FILL_PARLAY_RFQ_IX_DISCRIMINATOR,
      GET_CASHOUT_QUOTE_IX_DISCRIMINATOR, GET_CASHOUT_QUOTE_PARLAY_IX_DISCRIMINATOR,
      GET_QUOTE_IX_DISCRIMINATOR, GET_QUOTE_PARLAY_IX_DISCRIMINATOR,
      PULL_LIABILITY_SHORTFALL_IX_DISCRIMINATOR,
   },
};

mod create_token_account;
mod fill_bet_rfq;
mod fill_cashout_parlay_rfq;
mod fill_cashout_rfq;
mod fill_parlay_rfq;
mod init_program;
mod pull_liability_shortfall;
mod returns;
mod set_allow_rfq_without_pdas;
mod set_rfq_signer;
mod token;
mod withdraw;

#[inline(never)]
pub fn dispatch(
   program_id: &Address,
   discriminator: u8,
   data: &[u8],
   full_data: &[u8],
   accounts: &mut [AccountView],
) -> ProgramResult {
   match discriminator {
      INIT_PROGRAM_IX_DISCRIMINATOR => init_program::process(program_id, accounts, data),
      SET_RFQ_SIGNER_IX_DISCRIMINATOR => set_rfq_signer::process(program_id, accounts),
      CREATE_TOKEN_ACCOUNT_IX_DISCRIMINATOR => {
         create_token_account::process(program_id, accounts, data)
      }
      SET_ALLOW_RFQ_WITHOUT_PDAS_IX_DISCRIMINATOR => {
         set_allow_rfq_without_pdas::process(program_id, accounts, data)
      }

      // Quote CPIs must never error so multi-MM auction proxies do not abort.
      GET_QUOTE_IX_DISCRIMINATOR => quote_ok(set_single_zero()),
      GET_QUOTE_PARLAY_IX_DISCRIMINATOR => quote_ok(set_parlay_zero()),
      GET_CASHOUT_QUOTE_IX_DISCRIMINATOR => quote_ok(set_cashout_zero()),
      GET_CASHOUT_QUOTE_PARLAY_IX_DISCRIMINATOR => quote_ok(set_cashout_zero()),

      FILL_BET_RFQ_IX_DISCRIMINATOR => fill_bet_rfq(program_id, accounts, full_data),
      FILL_PARLAY_RFQ_IX_DISCRIMINATOR => fill_parlay_rfq(program_id, accounts, full_data),
      PULL_LIABILITY_SHORTFALL_IX_DISCRIMINATOR => {
         pull_liability_shortfall(program_id, accounts, full_data)
      }
      FILL_CASHOUT_RFQ_IX_DISCRIMINATOR => fill_cashout_rfq(program_id, accounts, full_data),
      FILL_CASHOUT_PARLAY_RFQ_IX_DISCRIMINATOR => {
         fill_cashout_parlay_rfq(program_id, accounts, full_data)
      }

      WITHDRAW_FROM_TOKEN_ACCOUNT_IX_DISCRIMINATOR => withdraw::process(program_id, accounts, data),

      _ => {
         log!("unknown instruction");
         Err(ProgramError::InvalidInstructionData)
      }
   }
}
