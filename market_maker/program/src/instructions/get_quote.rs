//! CPI entry used by the aggregator (and RPC) to read a quote for one MM.
//! Validates PDAs, event state, market-data layout, and sets return data (matches
//! [`spamm_aggregator::state::GetQuoteIxData`] wire after the router byte).
//!
//! Accounts **(6)** — must match aggregator CPI account order:
//! 0. `user`
//! 1. `frontend` (readonly)
//! 2. `clock_sysvar`
//! 3. `mm_market_data_pda` — [`crate::mm_helpers::mm_market_data_pda_ok`]; layout `[disc u8][bump u8][market_id][u32 seq LE][u32 odds…]` (`init_market`)
//! 4. `event_state_pda` — [`crate::mm_helpers::verify_event_state`]
//! 5. `mm_config_pda` — MM `["config"]` PDA
//!
//! Instruction `data` (bytes after the router discriminator): [`crate::state::GetQuoteIxPayload`]
//! (`amount` u64, `odds_scaled` u32 min-odds hint, `MarketId`, `side` u8, `EventGameState`, `event_state_sequence` u16).
//!
//! Return data (`sol_set_return_data`): packed `max_amount` (u64 LE) + `odds_scaled` (u32 LE).

use pinocchio::{AccountView, Address, hint::unlikely};
#[cfg(any(target_os = "solana", target_arch = "bpf"))]
use pinocchio::syscalls::sol_set_return_data;
use pinocchio_log::log;
use zeropod::ZeroPod;

use crate::{
   constants::MAX_QUOTE_STAKE_UNITS,
   instructions::quote_helpers::{odds_from_market_data_body, validate_quote_leg_context},
   mm_helpers::{
      MM_MARKET_DATA_BODY_OFFSET, mm_config_address_ok, mm_market_data_pda_ok, verify_event_state,
   },
   state::{GetQuoteIxPayload, GetQuoteReturnWire},
};
use spamm_aggregator::QuoteResult;

pub fn process(program_id: &Address, accounts: &mut [AccountView], data: &[u8]) -> QuoteResult {
   let [
      _user,
      _frontend,
      _clock_sysvar,
      mm_market_data_pda,
      event_state_pda,
      mm_config_pda,
   ] = accounts else {
      log!("get_quote: mm accounts mismatch");
      set_get_quote_return_data(0, 0)?;
      return Ok(());
   };
   let parsed_data = match GetQuoteIxPayload::decode(data) {
      Ok(p) => p,
      Err(_) => {
         log!("get_quote: decode failed");
         set_get_quote_return_data(0, 0)?;
         return Ok(());
      }
   };
   log!(
      "get_quote: decoded amount {} min_odds_scaled {} side {} ev_seq {} mkt {} sport {}",
      parsed_data.amount,
      parsed_data.odds_scaled,
      parsed_data.side,
      parsed_data.event_state_sequence,
      parsed_data.market_id.mkt,
      parsed_data.market_id.event_id.sport as u8
   );
   let side = parsed_data.side;
   let market_id = parsed_data.market_id;
   if unlikely(validate_quote_leg_context(&market_id, side, parsed_data.event_state_sequence).is_err()) {
      log!("get_quote: invalid leg context");
      set_get_quote_return_data(0, 0)?;
      return Ok(());
   }

   let event_state_sequence = parsed_data.event_state_sequence;
   let event_game_state = parsed_data.event_game_state;

   if unlikely(!mm_config_address_ok(mm_config_pda, program_id)) {
      log!("get_quote: mm config pda invalid");
      set_get_quote_return_data(0, 0)?;
      return Ok(());
   }

   if unlikely(!verify_event_state(
      event_state_pda,
      program_id,
      &market_id.event_id,
      &event_game_state,
      event_state_sequence,
   )) {
      log!("get_quote: event state invalid (see verify_event_state logs)");
      set_get_quote_return_data(0, 0)?;
      return Ok(());
   }

   if unlikely(!mm_market_data_pda_ok(mm_market_data_pda, program_id, &market_id)) {
      log!("get_quote: market data pda invalid");
      set_get_quote_return_data(0, 0)?;
      return Ok(());
   }

   let market_data = match mm_market_data_pda.try_borrow() {
      Ok(d) if d.len() >= MM_MARKET_DATA_BODY_OFFSET => d,
      _ => {
         log!("get_quote: market data borrow failed or too short");
         set_get_quote_return_data(0, 0)?;
         return Ok(());
      }
   };
   log!("get_quote: market_data_len {}", market_data.len());
   let body = &market_data[MM_MARKET_DATA_BODY_OFFSET..] as &[u8];
   log!("get_quote: body_len {} side {}", body.len(), side);
   let odds_scaled = match odds_from_market_data_body(&market_id, body, side) {
      Ok(o) => o,
      Err(_e) => {
         log!("get_quote: odds_from_market_data_body failed");
         set_get_quote_return_data(0, 0)?;
         return Ok(());
      }
   };

   if unlikely(odds_scaled < parsed_data.odds_scaled) {
      log!("get_quote: odds below caller min hint");
      set_get_quote_return_data(0, 0)?;
      return Ok(());
   }

   let max_amount = core::cmp::min(parsed_data.amount, MAX_QUOTE_STAKE_UNITS);
   log!("get_quote: max_amount: {}, odds_scaled: {} (min_odds_scaled {})", 
      max_amount, odds_scaled, parsed_data.odds_scaled);

   set_get_quote_return_data(max_amount, odds_scaled)?;
   Ok(())
}

#[inline(always)]
fn set_get_quote_return_data(max_amount: u64, odds_scaled: u32) -> QuoteResult {
   let ret = GetQuoteReturnWire {
      max_amount,
      odds_scaled,
   };
   let mut out = [0u8; match GetQuoteReturnWire::SIZE {
      Some(n) => n,
      None => panic!("GetQuoteReturnWire must be fixed-size"),
   }];
   let _ = zeropod::write(&ret, &mut out);
   #[cfg(any(target_os = "solana", target_arch = "bpf"))]
   unsafe {
      sol_set_return_data(out.as_ptr(), out.len() as u64);
      log!("get_quote: sol_set_return_data len {}", out.len());
   }
   #[cfg(not(any(target_os = "solana", target_arch = "bpf")))]
   {
      let _ = out;
      log!("get_quote: sol_set_return_data skipped (host build)");
   }
   Ok(())
}
