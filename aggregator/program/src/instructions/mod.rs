use pinocchio::{AccountView, ProgramResult, error::ProgramError};
use pinocchio_log::log;

pub mod admin;
pub mod cashout;
pub mod fill;
pub mod grading;
pub mod netting;
pub mod portfolio;
pub mod promo;
pub mod proxy;
pub mod settle;

pub use admin::*;
pub use cashout::*;
pub use fill::*;
pub use grading::*;
pub use netting::*;
pub use portfolio::{
   ABORT_DELTA_STAGE_IX_DISCRIMINATOR, ABORT_PROOF_SESSION_IX_DISCRIMINATOR,
   APPLY_LOG_DELTA_IX_DISCRIMINATOR, CACHE_LAST_ISLAND_IX_DISCRIMINATOR,
   CARRY_CLEAN_ISLANDS_IX_DISCRIMINATOR, CLOSE_ACTIVE_BOOK_IX_DISCRIMINATOR,
   CLOSE_PROOF_SESSION_IX_DISCRIMINATOR, COMMIT_STAGED_DELTAS_IX_DISCRIMINATOR,
   COMPACT_ACTIVE_BOOK_IX_DISCRIMINATOR, EMIT_MODE1_LOG_IX_DISCRIMINATOR,
   FINALIZE_PROOF_SESSION_IX_DISCRIMINATOR, GROW_ACTIVE_BOOK_IX_DISCRIMINATOR,
   GROW_MODE1_LOG_BUF_IX_DISCRIMINATOR, GROW_PROOF_SESSION_IX_DISCRIMINATOR,
   SNAPSHOT_PORTFOLIO_IX_DISCRIMINATOR,
   STAGE_LOG_DELTA_IX_DISCRIMINATOR, START_ISLAND_IX_DISCRIMINATOR,
   START_PROOF_SESSION_IX_DISCRIMINATOR, STEP_VERIFY_TREE_IX_DISCRIMINATOR,
};
pub use promo::*;
pub use proxy::*;
pub use settle::*;

pub use crate::state::{
   CASHOUT_SNAPSHOT_LEN, CREATE_NETTING_IX_LEN, CreateNettingIxData, FILL_BET_IX_DATA_LEN,
   FILL_CASHOUT_IX_DATA_LEN, FILL_PARLAY_CASHOUT_IX_HEADER_LEN, FILL_PARLAY_IX_HEADER_LEN,
   FILL_RFQ_BET_IX_DATA_LEN, FILL_RFQ_CASHOUT_IX_DATA_LEN, FILL_RFQ_PARLAY_CASHOUT_IX_HEADER_LEN,
   FILL_RFQ_PARLAY_IX_HEADER_LEN, FillBetIxData, FillCashoutIxData, FillParlayCashoutIxData,
   FillParlayIxData, FillRfqBetIxData, FillRfqCashoutIxData, FillRfqParlayCashoutIxData,
   FillRfqParlayIxData, ISSUE_FREEBET_IX_HEADER_LEN, IssueFreebetIxData, NETTING_SCOPE_IX_LEN,
   NettingScopeIxData, POST_EVENT_RESULT_IX_LEN, POST_MARKET_RESULT_IX_LEN, PostEventResultIxData,
   PostMarketResultIxData,
};

#[inline(never)]
pub fn dispatch(d: u8, data: &[u8], accounts: &mut [AccountView]) -> ProgramResult {
   match d {
      // set up - 0-9
      INIT_PROGRAM_IX_DISCRIMINATOR => admin::init_program::process(accounts, data),
      CHANGE_CONFIG_STATUS_IX_DISCRIMINATOR => admin::change_config_status::process(accounts, data),
      REGISTER_MM_IX_DISCRIMINATOR => admin::register_mm::process(accounts, data),
      DEREGISTER_MM_IX_DISCRIMINATOR => admin::deregister_mm::process(accounts, data),
      INIT_MM_MINT_VAULT_IX_DISCRIMINATOR => admin::init_mm_mint_vault::process(accounts, data),
      CLOSE_MM_MINT_VAULT_IX_DISCRIMINATOR => admin::close_mm_mint_vault::process(accounts, data),
      SET_MM_BLACKLIST_IX_DISCRIMINATOR => admin::set_mm_blacklist::process(accounts, data),
      SET_LIVE_CASHOUT_DELAY_IX_DISCRIMINATOR => {
         admin::set_live_cashout_delay::process(accounts, data)
      }
      SET_LIVE_ROLLBACK_BUCKET_SECS_IX_DISCRIMINATOR => {
         admin::set_live_rollback_bucket_secs::process(accounts, data)
      }
      TRANSFER_AUTHORITY_IX_DISCRIMINATOR => admin::transfer_authority::process(accounts, data),

      // bets - 10-13
      FILL_BET_IX_DISCRIMINATOR => fill::fill_bet::process(accounts, data),
      FILL_PARLAY_IX_DISCRIMINATOR => fill::fill_parlay::process(accounts, data),
      FILL_RFQ_BET_IX_DISCRIMINATOR => fill::fill_rfq_bet::process(accounts, data),
      FILL_RFQ_PARLAY_IX_DISCRIMINATOR => fill::fill_rfq_parlay::process(accounts, data),

      // freebet fill - 20-23
      FREEBET_FILL_BET_IX_DISCRIMINATOR => fill::freebet_fill_bet::process(accounts, data),
      FREEBET_FILL_PARLAY_IX_DISCRIMINATOR => fill::freebet_fill_parlay::process(accounts, data),
      FREEBET_FILL_RFQ_BET_IX_DISCRIMINATOR => fill::freebet_fill_rfq_bet::process(accounts, data),
      FREEBET_FILL_RFQ_PARLAY_IX_DISCRIMINATOR => {
         fill::freebet_fill_rfq_parlay::process(accounts, data)
      }

      // boosted fill - 30-33
      BOOSTED_FILL_BET_IX_DISCRIMINATOR => fill::boosted_fill_bet::process(accounts, data),
      BOOSTED_FILL_PARLAY_IX_DISCRIMINATOR => fill::boosted_fill_parlay::process(accounts, data),
      BOOSTED_FILL_RFQ_BET_IX_DISCRIMINATOR => fill::boosted_fill_rfq_bet::process(accounts, data),
      BOOSTED_FILL_RFQ_PARLAY_IX_DISCRIMINATOR => {
         fill::boosted_fill_rfq_parlay::process(accounts, data)
      }

      // cashout - 90-95
      FILL_CASHOUT_IX_DISCRIMINATOR => cashout::cashout_bet::process(accounts, data),
      FILL_PARLAY_CASHOUT_IX_DISCRIMINATOR => cashout::cashout_parlay::process(accounts, data),
      FILL_RFQ_CASHOUT_IX_DISCRIMINATOR => cashout::cashout_rfq_bet::process(accounts, data),
      FILL_RFQ_PARLAY_CASHOUT_IX_DISCRIMINATOR => {
         cashout::cashout_rfq_parlay::process(accounts, data)
      }
      CLAIM_CASHOUT_ESCROW_IX_DISCRIMINATOR => cashout::claim_cashout_escrow::process(accounts),
      REVERT_CASHOUT_IX_DISCRIMINATOR => cashout::revert_cashout::process(accounts),

      // result PDAs & live rollbacks - 102-107
      POST_EVENT_RESULT_IX_DISCRIMINATOR => grading::post_event_result::process(accounts, data),
      POST_MARKET_RESULT_IX_DISCRIMINATOR => grading::post_market_result::process(accounts, data),
      ROLLBACK_BET_IX_DISCRIMINATOR => grading::rollback_bet::process(accounts, data),
      APPLY_RESULTS_TO_PARLAY_IX_DISCRIMINATOR => {
         grading::apply_results_to_parlay::process(accounts, data)
      }
      CLOSE_OLD_RESULT_IX_DISCRIMINATOR => grading::close_old_result::process(accounts, data),
      POST_EVENT_SEQ_IX_DISCRIMINATOR => grading::post_event_seq::process(accounts, data),

      // settle - 110-115
      SETTLE_BET_IX_DISCRIMINATOR => settle::settle_bet::process(accounts),
      SETTLE_PARLAY_IX_DISCRIMINATOR => settle::settle_parlay::process(accounts, data),
      SETTLE_FREEBET_IX_DISCRIMINATOR => settle::settle_freebet::process(accounts),
      SETTLE_FREEBET_PARLAY_IX_DISCRIMINATOR => {
         settle::settle_freebet_parlay::process(accounts, data)
      }
      SETTLE_BOOSTED_BET_IX_DISCRIMINATOR => settle::settle_boosted_bet::process(accounts),
      SETTLE_BOOSTED_PARLAY_IX_DISCRIMINATOR => {
         settle::settle_boosted_parlay::process(accounts, data)
      }

      // Mode 0 netting PDA & vault admin - 130-131, 133-139
      CREATE_NETTING_ACCOUNT_IX_DISCRIMINATOR => {
         netting::create_netting_account::process(accounts, data)
      }
      CRANK_LIVE_NETTING_IX_DISCRIMINATOR => netting::crank_live_netting::process(accounts, data),
      SET_NETTING_ROUTE_FREEZE_IX_DISCRIMINATOR => {
         netting::set_netting_route_freeze::process(accounts, data)
      }
      CLOSE_NETTING_ACCOUNT_IX_DISCRIMINATOR => {
         netting::close_netting_account::process(accounts, data)
      }
      SET_NETTING_OPERATOR_APPROVED_IX_DISCRIMINATOR => {
         admin::set_netting_operator_approved::process(accounts, data)
      }
      SET_VAULT_PORTFOLIO_MODE_IX_DISCRIMINATOR => {
         admin::set_vault_portfolio_mode::process(accounts, data)
      }
      GROW_ACTIVE_BOOK_IX_DISCRIMINATOR => portfolio::active_book::process_grow(accounts, data),
      COMPACT_ACTIVE_BOOK_IX_DISCRIMINATOR => {
         portfolio::active_book::process_compact(accounts, data)
      }
      CLOSE_ACTIVE_BOOK_IX_DISCRIMINATOR => portfolio::active_book::process_close(accounts, data),
      GROW_MODE1_LOG_BUF_IX_DISCRIMINATOR => {
         portfolio::active_book::process_grow_log_buf(accounts, data)
      }

      // Mode 1 streaming proofs & migrations - 140-149, 151-152, 156-159
      SNAPSHOT_PORTFOLIO_IX_DISCRIMINATOR => {
         portfolio::snapshot_and_delta::process_snapshot(accounts, data)
      }
      APPLY_LOG_DELTA_IX_DISCRIMINATOR => {
         portfolio::snapshot_and_delta::process_apply_delta(accounts, data)
      }
      START_PROOF_SESSION_IX_DISCRIMINATOR => {
         portfolio::proof_session::process_start_session(accounts, data)
      }
      START_ISLAND_IX_DISCRIMINATOR => portfolio::proof_session::process_start_island(accounts, data),
      STEP_VERIFY_TREE_IX_DISCRIMINATOR => {
         portfolio::proof_session::process_step_verify_tree(accounts, data)
      }
      FINALIZE_PROOF_SESSION_IX_DISCRIMINATOR => {
         portfolio::proof_session::process_finalize_session(accounts, data)
      }
      ABORT_PROOF_SESSION_IX_DISCRIMINATOR => {
         portfolio::proof_session::process_abort_session(accounts, data)
      }
      STAGE_LOG_DELTA_IX_DISCRIMINATOR => {
         portfolio::delta_stage::process_stage_delta(accounts, data)
      }
      COMMIT_STAGED_DELTAS_IX_DISCRIMINATOR => {
         portfolio::delta_stage::process_commit_staged_deltas(accounts, data)
      }
      ABORT_DELTA_STAGE_IX_DISCRIMINATOR => {
         portfolio::delta_stage::process_abort_delta_stage(accounts, data)
      }
      GROW_PROOF_SESSION_IX_DISCRIMINATOR => {
         portfolio::proof_session::process_grow_session(accounts, data)
      }
      CLOSE_PROOF_SESSION_IX_DISCRIMINATOR => {
         portfolio::proof_session::process_close_session(accounts, data)
      }
      MIGRATE_BET_MODE0_TO_MODE1_IX_DISCRIMINATOR => {
         netting::migrate_ticket::process_bet_mode0_to_mode1(accounts, data)
      }
      MIGRATE_BET_MODE1_TO_MODE0_IX_DISCRIMINATOR => {
         netting::migrate_ticket::process_bet_mode1_to_mode0(accounts, data)
      }
      MIGRATE_PARLAY_MODE0_TO_MODE1_IX_DISCRIMINATOR => {
         netting::migrate_ticket::process_parlay_mode0_to_mode1(accounts, data)
      }
      MIGRATE_PARLAY_MODE1_TO_MODE0_IX_DISCRIMINATOR => {
         netting::migrate_ticket::process_parlay_mode1_to_mode0(accounts, data)
      }

      // liability account - 150
      WITHDRAW_FROM_LIABILITY_ACCOUNT_IX_DISCRIMINATOR => {
         admin::withdraw_from_liability_account::process(accounts, data)
      }
      // Mode 1 self-CPI event emission - 153
      EMIT_MODE1_LOG_IX_DISCRIMINATOR => portfolio::emit_mode1_log::process(accounts, data),
      // Mode 1 incremental dirty-island caching - 154-155
      CARRY_CLEAN_ISLANDS_IX_DISCRIMINATOR => {
         portfolio::proof_session::process_carry_clean_islands(accounts, data)
      }
      CACHE_LAST_ISLAND_IX_DISCRIMINATOR => {
         portfolio::proof_session::process_cache_last_island(accounts, data)
      }

      // promo issuer admin - 160-168
      INIT_PROMO_ISSUER_IX_DISCRIMINATOR => promo::promo_issuer::process_init(accounts, data),
      REMOVE_PROMO_ISSUER_IX_DISCRIMINATOR => promo::promo_issuer::process_remove(accounts, data),
      WITHDRAW_FREEBET_FUNDS_IX_DISCRIMINATOR => {
         promo::promo_issuer::process_withdraw(accounts, data)
      }
      CREATE_PROMO_ISSUER_ATA_IX_DISCRIMINATOR => {
         promo::promo_issuer::process_create_ata(accounts, data)
      }
      CLOSE_PROMO_ISSUER_ATA_IX_DISCRIMINATOR => {
         promo::promo_issuer::process_close_ata(accounts, data)
      }
      ISSUE_FREEBET_IX_DISCRIMINATOR => promo::issue_freebet::process(accounts, data),
      REVOKE_FREEBET_IX_DISCRIMINATOR => promo::revoke_freebet::process(accounts, data),
      ISSUE_BOOST_IX_DISCRIMINATOR => promo::issue_boost::process(accounts, data),
      REVOKE_BOOST_IX_DISCRIMINATOR => promo::revoke_boost::process(accounts, data),

      // proxies - 200-204
      GET_QUOTE_PROXY_IX_DISCRIMINATOR => proxy::get_quote_proxy::process(accounts, data),
      GET_PARLAY_QUOTE_PROXY_IX_DISCRIMINATOR => {
         proxy::get_parlay_quote_proxy::process(accounts, data)
      }
      GET_MARKET_QUOTES_PROXY_IX_DISCRIMINATOR => {
         proxy::get_market_quotes_proxy::process(accounts, data)
      }
      GET_CASHOUT_QUOTE_PROXY_IX_DISCRIMINATOR => {
         proxy::get_cashout_quote_proxy::process(accounts, data)
      }
      GET_PARLAY_CASHOUT_QUOTE_PROXY_IX_DISCRIMINATOR => {
         proxy::get_cashout_parlay_quote_proxy::process(accounts, data)
      }

      // message - 220
      MESSAGE_IX_DISCRIMINATOR => admin::message::process(accounts, data),

      // devnet-only admin tooling (254 / 255)
      #[cfg(all(feature = "devnet", not(feature = "mainnet")))]
      254 => admin::write_arbitrary_data::process(accounts, data),
      #[cfg(all(feature = "devnet", not(feature = "mainnet")))]
      255 => admin::force_close_pda::process(accounts),
      _ => {
         log!("unknown instruction discriminator: {}", d);
         Err(ProgramError::InvalidInstructionData)
      }
   }
}
