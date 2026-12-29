use pinocchio::{error::ProgramError, AccountView, Address, ProgramResult};
use pinocchio_log::log;

use crate::instructions::{
   close_event::CLOSE_EVENT_IX_DISCRIMINATOR,
   close_market::CLOSE_MARKET_IX_DISCRIMINATOR,
   init_event::INIT_EVENT_IX_DISCRIMINATOR,
   init_market::INIT_MARKET_IX_DISCRIMINATOR,
   create_token_account::CREATE_TOKEN_ACCOUNT_IX_DISCRIMINATOR,
   init_program::INIT_PROGRAM_IX_DISCRIMINATOR,
   set_allow_rfq_without_pdas::SET_ALLOW_RFQ_WITHOUT_PDAS_IX_DISCRIMINATOR,
   set_rfq_signer::SET_RFQ_SIGNER_IX_DISCRIMINATOR,
   update_event_state::UPDATE_EVENT_STATE_IX_DISCRIMINATOR,
   withdraw_from_token_account::WITHDRAW_FROM_TOKEN_ACCOUNT_IX_DISCRIMINATOR,
};
#[cfg(all(feature = "devnet", not(feature = "mainnet")))]
use crate::instructions::write_arbitrary_data::WRITE_ARBITRARY_DATA_IX_DISCRIMINATOR;

mod close_event;
mod close_market;
mod fill_bet_quote;
mod fill_bet_rfq;
mod fill_parlay_rfq;
mod pull_liability_shortfall;
mod token_transfer;
mod rfq_helpers;
mod set_allow_rfq_without_pdas;
mod set_rfq_signer;
#[cfg(all(feature = "devnet", not(feature = "mainnet")))]
mod write_arbitrary_data;
mod fill_parlay_quote;
mod get_quote;
mod get_quote_parlay;
mod get_cashout_quote;
mod fill_cashout_quote;
mod get_cashout_quote_parlay;
mod fill_cashout_parlay_quote;
mod fill_cashout_rfq;
mod fill_cashout_parlay_rfq;
mod init_event;
mod init_market;
mod init_program;
mod create_token_account;
#[cfg(all(feature = "devnet", not(feature = "mainnet")))]
mod force_close_pda;
mod update_event_state;
mod quote_helpers;
mod withdraw_from_token_account;

use spamm_aggregator::{
   quote_ok,
   state::{
      FILL_BET_RFQ_IX_DISCRIMINATOR,
      FILL_CASHOUT_QUOTE_IX_DISCRIMINATOR,
      FILL_CASHOUT_PARLAY_QUOTE_IX_DISCRIMINATOR,
      FILL_CASHOUT_RFQ_IX_DISCRIMINATOR,
      FILL_CASHOUT_PARLAY_RFQ_IX_DISCRIMINATOR,
      FILL_PARLAY_RFQ_IX_DISCRIMINATOR,
      PULL_LIABILITY_SHORTFALL_IX_DISCRIMINATOR,
      FILL_BET_QUOTE_IX_DISCRIMINATOR,
      FILL_QUOTE_PARLAY_IX_DISCRIMINATOR,
      GET_CASHOUT_QUOTE_IX_DISCRIMINATOR,
      GET_CASHOUT_QUOTE_PARLAY_IX_DISCRIMINATOR,
      GET_QUOTE_IX_DISCRIMINATOR,
      GET_QUOTE_PARLAY_IX_DISCRIMINATOR,
   },
};

#[inline(never)]
pub fn dispatch(program_id: &Address, d: u8, data: &[u8], accounts: &mut [AccountView]) -> ProgramResult {
   match d {
      // admin — 100–103
      INIT_PROGRAM_IX_DISCRIMINATOR => init_program::process(program_id, accounts, data),
      CREATE_TOKEN_ACCOUNT_IX_DISCRIMINATOR => create_token_account::process(program_id, accounts, data),
      SET_RFQ_SIGNER_IX_DISCRIMINATOR => set_rfq_signer::process(program_id, accounts),
      SET_ALLOW_RFQ_WITHOUT_PDAS_IX_DISCRIMINATOR => {
         set_allow_rfq_without_pdas::process(program_id, accounts, data)
      }

      // event / market — 110–114
      INIT_EVENT_IX_DISCRIMINATOR => init_event::process(program_id, accounts, data),
      INIT_MARKET_IX_DISCRIMINATOR => init_market::process(program_id, accounts, data),
      CLOSE_EVENT_IX_DISCRIMINATOR => close_event::process(program_id, accounts, data),
      CLOSE_MARKET_IX_DISCRIMINATOR => close_market::process(program_id, accounts, data),
      UPDATE_EVENT_STATE_IX_DISCRIMINATOR => update_event_state::process(program_id, accounts, data),

      // auction CPI — 120–123
      GET_QUOTE_IX_DISCRIMINATOR => quote_ok(get_quote::process(program_id, accounts, data)),
      FILL_BET_QUOTE_IX_DISCRIMINATOR => fill_bet_quote::process(program_id, accounts, data),
      GET_QUOTE_PARLAY_IX_DISCRIMINATOR => quote_ok(get_quote_parlay::process(program_id, accounts, data)),
      FILL_QUOTE_PARLAY_IX_DISCRIMINATOR => fill_parlay_quote::process(program_id, accounts, data),

      // RFQ & shortfall CPI — 130–132
      FILL_BET_RFQ_IX_DISCRIMINATOR => fill_bet_rfq::process(program_id, accounts, data),
      FILL_PARLAY_RFQ_IX_DISCRIMINATOR => fill_parlay_rfq::process(program_id, accounts, data),
      PULL_LIABILITY_SHORTFALL_IX_DISCRIMINATOR => {
         pull_liability_shortfall::process(program_id, accounts, data)
      }

      // cashout CPI — 140–145
      GET_CASHOUT_QUOTE_IX_DISCRIMINATOR => {
         quote_ok(get_cashout_quote::process(program_id, accounts, data))
      }
      FILL_CASHOUT_QUOTE_IX_DISCRIMINATOR => fill_cashout_quote::process(program_id, accounts, data),
      GET_CASHOUT_QUOTE_PARLAY_IX_DISCRIMINATOR => {
         quote_ok(get_cashout_quote_parlay::process(program_id, accounts, data))
      }
      FILL_CASHOUT_PARLAY_QUOTE_IX_DISCRIMINATOR => {
         fill_cashout_parlay_quote::process(program_id, accounts, data)
      }
      FILL_CASHOUT_RFQ_IX_DISCRIMINATOR => fill_cashout_rfq::process(program_id, accounts, data),
      FILL_CASHOUT_PARLAY_RFQ_IX_DISCRIMINATOR => {
         fill_cashout_parlay_rfq::process(program_id, accounts, data)
      }

      // funds — 150
      WITHDRAW_FROM_TOKEN_ACCOUNT_IX_DISCRIMINATOR => {
         withdraw_from_token_account::process(program_id, accounts, data)
      }

      // dev tooling
      #[cfg(all(feature = "devnet", not(feature = "mainnet")))]
      WRITE_ARBITRARY_DATA_IX_DISCRIMINATOR => write_arbitrary_data::process(program_id, accounts, data),
      #[cfg(all(feature = "devnet", not(feature = "mainnet")))]
      255 => force_close_pda::process(program_id, accounts),

      _ => {
         log!("unknown instruction discriminator");
         Err(ProgramError::InvalidInstructionData)
      }
   }
}
