use pinocchio::{error::ProgramError, AccountView, ProgramResult};
use pinocchio_log::log;

pub use boosted_fill_bet::BOOSTED_FILL_BET_IX_DISCRIMINATOR;
pub use boosted_fill_parlay::BOOSTED_FILL_PARLAY_IX_DISCRIMINATOR;
pub use boosted_fill_rfq_bet::BOOSTED_FILL_RFQ_BET_IX_DISCRIMINATOR;
pub use boosted_fill_rfq_parlay::BOOSTED_FILL_RFQ_PARLAY_IX_DISCRIMINATOR;
pub use cashout_bet::FILL_CASHOUT_IX_DISCRIMINATOR;
pub use cashout_parlay::FILL_PARLAY_CASHOUT_IX_DISCRIMINATOR;
pub use cashout_rfq_bet::FILL_RFQ_CASHOUT_IX_DISCRIMINATOR;
pub use cashout_rfq_parlay::FILL_RFQ_PARLAY_CASHOUT_IX_DISCRIMINATOR;
pub use claim_cashout_escrow::CLAIM_CASHOUT_ESCROW_IX_DISCRIMINATOR;
pub use fill_bet::FILL_BET_IX_DISCRIMINATOR;
pub use fill_parlay::FILL_PARLAY_IX_DISCRIMINATOR;
pub use fill_rfq_bet::FILL_RFQ_BET_IX_DISCRIMINATOR;
pub use fill_rfq_parlay::FILL_RFQ_PARLAY_IX_DISCRIMINATOR;
pub use freebet_fill_bet::FREEBET_FILL_BET_IX_DISCRIMINATOR;
pub use freebet_fill_parlay::FREEBET_FILL_PARLAY_IX_DISCRIMINATOR;
pub use freebet_fill_rfq_bet::FREEBET_FILL_RFQ_BET_IX_DISCRIMINATOR;
pub use freebet_fill_rfq_parlay::FREEBET_FILL_RFQ_PARLAY_IX_DISCRIMINATOR;
pub use get_cashout_parlay_quote_proxy::GET_PARLAY_CASHOUT_QUOTE_PROXY_IX_DISCRIMINATOR;
pub use get_cashout_quote_proxy::GET_CASHOUT_QUOTE_PROXY_IX_DISCRIMINATOR;
pub use get_market_quotes_proxy::GET_MARKET_QUOTES_PROXY_IX_DISCRIMINATOR;
pub use get_parlay_quote_proxy::GET_PARLAY_QUOTE_PROXY_IX_DISCRIMINATOR;
pub use get_quote_proxy::GET_QUOTE_PROXY_IX_DISCRIMINATOR;
pub use grade_bets::GRADE_BETS_IX_DISCRIMINATOR;
pub use grade_parlay::GRADE_PARLAY_IX_DISCRIMINATOR;
pub use issue_boost::ISSUE_BOOST_IX_DISCRIMINATOR;
pub use issue_freebet::ISSUE_FREEBET_IX_DISCRIMINATOR;
pub use message::MESSAGE_IX_DISCRIMINATOR;
pub use promo_issuer::{
   CLOSE_PROMO_ISSUER_ATA_IX_DISCRIMINATOR, CREATE_PROMO_ISSUER_ATA_IX_DISCRIMINATOR,
   INIT_PROMO_ISSUER_IX_DISCRIMINATOR, REMOVE_PROMO_ISSUER_IX_DISCRIMINATOR,
   WITHDRAW_FREEBET_FUNDS_IX_DISCRIMINATOR,
};
pub use revert_cashout::REVERT_CASHOUT_IX_DISCRIMINATOR;
pub use revoke_boost::REVOKE_BOOST_IX_DISCRIMINATOR;
pub use revoke_freebet::REVOKE_FREEBET_IX_DISCRIMINATOR;
pub use set_live_cashout_delay::SET_LIVE_CASHOUT_DELAY_IX_DISCRIMINATOR;
pub use settle_bet::SETTLE_BET_IX_DISCRIMINATOR;
pub use settle_boosted_bet::SETTLE_BOOSTED_BET_IX_DISCRIMINATOR;
pub use settle_boosted_parlay::SETTLE_BOOSTED_PARLAY_IX_DISCRIMINATOR;
pub use settle_freebet::SETTLE_FREEBET_IX_DISCRIMINATOR;
pub use settle_freebet_parlay::SETTLE_FREEBET_PARLAY_IX_DISCRIMINATOR;
pub use settle_parlay::SETTLE_PARLAY_IX_DISCRIMINATOR;

use crate::instructions::{
   add_line_to_netting_account::ADD_LINE_TO_NETTING_ACCOUNT_IX_DISCRIMINATOR,
   change_config_status::CHANGE_CONFIG_STATUS_IX_DISCRIMINATOR,
   close_mm_mint_vault::CLOSE_MM_MINT_VAULT_IX_DISCRIMINATOR,
   close_netting_account::CLOSE_NETTING_ACCOUNT_IX_DISCRIMINATOR,
   create_netting_account::CREATE_NETTING_ACCOUNT_IX_DISCRIMINATOR,
   deregister_mm::DEREGISTER_MM_IX_DISCRIMINATOR,
   init_mm_mint_vault::INIT_MM_MINT_VAULT_IX_DISCRIMINATOR,
   init_program::INIT_PROGRAM_IX_DISCRIMINATOR, register_mm::REGISTER_MM_IX_DISCRIMINATOR,
   remove_line_from_netting_account::REMOVE_LINE_FROM_NETTING_ACCOUNT_IX_DISCRIMINATOR,
   set_mm_blacklist::SET_MM_BLACKLIST_IX_DISCRIMINATOR,
   withdraw_from_liability_account::WITHDRAW_FROM_LIABILITY_ACCOUNT_IX_DISCRIMINATOR,
};

mod add_line_to_netting_account;
mod boosted_fill_bet;
mod boosted_fill_parlay;
mod boosted_fill_rfq_bet;
mod boosted_fill_rfq_parlay;
mod cashout_bet;
mod cashout_parlay;
mod cashout_rfq_bet;
mod cashout_rfq_parlay;
mod change_config_status;
mod claim_cashout_escrow;
mod close_mm_mint_vault;
mod close_netting_account;
mod create_netting_account;
mod deregister_mm;
mod fill_bet;
mod fill_parlay;
mod fill_rfq_bet;
mod fill_rfq_parlay;
#[cfg(all(feature = "devnet", not(feature = "mainnet")))]
mod force_close_pda;
mod freebet_fill_bet;
mod freebet_fill_parlay;
mod freebet_fill_rfq_bet;
mod freebet_fill_rfq_parlay;
mod get_cashout_parlay_quote_proxy;
mod get_cashout_quote_proxy;
mod get_market_quotes_proxy;
mod get_parlay_quote_proxy;
mod get_quote_proxy;
mod grade_bets;
mod grade_parlay;
mod init_mm_mint_vault;
mod init_program;
mod issue_boost;
mod issue_freebet;
mod message;
mod promo_issuer;
mod register_mm;
mod remove_line_from_netting_account;
mod revert_cashout;
mod revoke_boost;
mod revoke_freebet;
mod set_live_cashout_delay;
mod set_mm_blacklist;
mod settle_bet;
mod settle_boosted_bet;
mod settle_boosted_parlay;
mod settle_freebet;
mod settle_freebet_parlay;
mod settle_parlay;
mod withdraw_from_liability_account;
#[cfg(all(feature = "devnet", not(feature = "mainnet")))]
mod write_arbitrary_data;

pub use crate::state::{
   AddLineToLiabilityNettingIxData, FillBetIxData, FillCashoutIxData, FillParlayCashoutIxData,
   FillParlayIxData, FillRfqBetIxData, FillRfqCashoutIxData, FillRfqParlayCashoutIxData,
   FillRfqParlayIxData, IssueFreebetIxData, RemoveLineFromLiabilityNettingIxData,
   ADD_LINE_TO_LIABILITY_NETTING_IX_LEN, CASHOUT_SNAPSHOT_LEN, FILL_BET_IX_DATA_LEN,
   FILL_CASHOUT_IX_DATA_LEN, FILL_PARLAY_CASHOUT_IX_HEADER_LEN, FILL_PARLAY_IX_HEADER_LEN,
   FILL_RFQ_BET_IX_DATA_LEN, FILL_RFQ_CASHOUT_IX_DATA_LEN, FILL_RFQ_PARLAY_CASHOUT_IX_HEADER_LEN,
   FILL_RFQ_PARLAY_IX_HEADER_LEN, ISSUE_FREEBET_IX_HEADER_LEN,
   REMOVE_LINE_FROM_LIABILITY_NETTING_IX_LEN,
};

#[inline(never)]
pub fn dispatch(d: u8, data: &[u8], accounts: &mut [AccountView]) -> ProgramResult {
   match d {
      // set up - 0-7
      INIT_PROGRAM_IX_DISCRIMINATOR => init_program::process(accounts, data),
      CHANGE_CONFIG_STATUS_IX_DISCRIMINATOR => change_config_status::process(accounts, data),
      REGISTER_MM_IX_DISCRIMINATOR => register_mm::process(accounts, data),
      DEREGISTER_MM_IX_DISCRIMINATOR => deregister_mm::process(accounts, data),
      INIT_MM_MINT_VAULT_IX_DISCRIMINATOR => init_mm_mint_vault::process(accounts, data),
      CLOSE_MM_MINT_VAULT_IX_DISCRIMINATOR => close_mm_mint_vault::process(accounts, data),
      SET_MM_BLACKLIST_IX_DISCRIMINATOR => set_mm_blacklist::process(accounts, data),
      SET_LIVE_CASHOUT_DELAY_IX_DISCRIMINATOR => set_live_cashout_delay::process(accounts, data),

      // bets - 10-13
      FILL_BET_IX_DISCRIMINATOR => fill_bet::process(accounts, data),
      FILL_PARLAY_IX_DISCRIMINATOR => fill_parlay::process(accounts, data),
      FILL_RFQ_BET_IX_DISCRIMINATOR => fill_rfq_bet::process(accounts, data),
      FILL_RFQ_PARLAY_IX_DISCRIMINATOR => fill_rfq_parlay::process(accounts, data),

      // freebet fill - 20-23
      FREEBET_FILL_BET_IX_DISCRIMINATOR => freebet_fill_bet::process(accounts, data),
      FREEBET_FILL_PARLAY_IX_DISCRIMINATOR => freebet_fill_parlay::process(accounts, data),
      FREEBET_FILL_RFQ_BET_IX_DISCRIMINATOR => freebet_fill_rfq_bet::process(accounts, data),
      FREEBET_FILL_RFQ_PARLAY_IX_DISCRIMINATOR => freebet_fill_rfq_parlay::process(accounts, data),

      // boosted fill - 30-33
      BOOSTED_FILL_BET_IX_DISCRIMINATOR => boosted_fill_bet::process(accounts, data),
      BOOSTED_FILL_PARLAY_IX_DISCRIMINATOR => boosted_fill_parlay::process(accounts, data),
      BOOSTED_FILL_RFQ_BET_IX_DISCRIMINATOR => boosted_fill_rfq_bet::process(accounts, data),
      BOOSTED_FILL_RFQ_PARLAY_IX_DISCRIMINATOR => boosted_fill_rfq_parlay::process(accounts, data),

      // cashout - 90-95
      FILL_CASHOUT_IX_DISCRIMINATOR => cashout_bet::process(accounts, data),
      FILL_PARLAY_CASHOUT_IX_DISCRIMINATOR => cashout_parlay::process(accounts, data),
      FILL_RFQ_CASHOUT_IX_DISCRIMINATOR => cashout_rfq_bet::process(accounts, data),
      FILL_RFQ_PARLAY_CASHOUT_IX_DISCRIMINATOR => cashout_rfq_parlay::process(accounts, data),
      CLAIM_CASHOUT_ESCROW_IX_DISCRIMINATOR => claim_cashout_escrow::process(accounts),
      REVERT_CASHOUT_IX_DISCRIMINATOR => revert_cashout::process(accounts),

      // grading - 100-101
      GRADE_BETS_IX_DISCRIMINATOR => grade_bets::process(accounts, data),
      GRADE_PARLAY_IX_DISCRIMINATOR => grade_parlay::process(accounts, data),

      // settle - 110-115
      SETTLE_BET_IX_DISCRIMINATOR => settle_bet::process(accounts),
      SETTLE_PARLAY_IX_DISCRIMINATOR => settle_parlay::process(accounts),
      SETTLE_FREEBET_IX_DISCRIMINATOR => settle_freebet::process(accounts),
      SETTLE_FREEBET_PARLAY_IX_DISCRIMINATOR => settle_freebet_parlay::process(accounts),
      SETTLE_BOOSTED_BET_IX_DISCRIMINATOR => settle_boosted_bet::process(accounts),
      SETTLE_BOOSTED_PARLAY_IX_DISCRIMINATOR => settle_boosted_parlay::process(accounts),

      // netting PDA - 130-133
      CREATE_NETTING_ACCOUNT_IX_DISCRIMINATOR => create_netting_account::process(accounts, data),
      ADD_LINE_TO_NETTING_ACCOUNT_IX_DISCRIMINATOR => {
         add_line_to_netting_account::process(accounts, data)
      }
      REMOVE_LINE_FROM_NETTING_ACCOUNT_IX_DISCRIMINATOR => {
         remove_line_from_netting_account::process(accounts, data)
      }
      CLOSE_NETTING_ACCOUNT_IX_DISCRIMINATOR => close_netting_account::process(accounts, data),

      // liability account - 150
      WITHDRAW_FROM_LIABILITY_ACCOUNT_IX_DISCRIMINATOR => {
         withdraw_from_liability_account::process(accounts, data)
      }

      // promo issuer admin - 160-168
      INIT_PROMO_ISSUER_IX_DISCRIMINATOR => promo_issuer::process_init(accounts, data),
      REMOVE_PROMO_ISSUER_IX_DISCRIMINATOR => promo_issuer::process_remove(accounts, data),
      WITHDRAW_FREEBET_FUNDS_IX_DISCRIMINATOR => promo_issuer::process_withdraw(accounts, data),
      CREATE_PROMO_ISSUER_ATA_IX_DISCRIMINATOR => promo_issuer::process_create_ata(accounts, data),
      CLOSE_PROMO_ISSUER_ATA_IX_DISCRIMINATOR => promo_issuer::process_close_ata(accounts, data),
      ISSUE_FREEBET_IX_DISCRIMINATOR => issue_freebet::process(accounts, data),
      REVOKE_FREEBET_IX_DISCRIMINATOR => revoke_freebet::process(accounts, data),
      ISSUE_BOOST_IX_DISCRIMINATOR => issue_boost::process(accounts, data),
      REVOKE_BOOST_IX_DISCRIMINATOR => revoke_boost::process(accounts, data),

      // proxies - 200-204
      GET_QUOTE_PROXY_IX_DISCRIMINATOR => get_quote_proxy::process(accounts, data),
      GET_PARLAY_QUOTE_PROXY_IX_DISCRIMINATOR => get_parlay_quote_proxy::process(accounts, data),
      GET_MARKET_QUOTES_PROXY_IX_DISCRIMINATOR => get_market_quotes_proxy::process(accounts, data),
      GET_CASHOUT_QUOTE_PROXY_IX_DISCRIMINATOR => get_cashout_quote_proxy::process(accounts, data),
      GET_PARLAY_CASHOUT_QUOTE_PROXY_IX_DISCRIMINATOR => {
         get_cashout_parlay_quote_proxy::process(accounts, data)
      }

      //message - 220
      MESSAGE_IX_DISCRIMINATOR => message::process(accounts, data),

      // devnet-only admin tooling (254 / 255)
      #[cfg(all(feature = "devnet", not(feature = "mainnet")))]
      254 => write_arbitrary_data::process(accounts, data),
      #[cfg(all(feature = "devnet", not(feature = "mainnet")))]
      255 => force_close_pda::process(accounts),
      _ => {
         log!("unknown instruction discriminator: {}", d);
         Err(ProgramError::InvalidInstructionData)
      }
   }
}
