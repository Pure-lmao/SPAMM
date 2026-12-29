//! MM `get_cashout_quote` (disc 140): soft-fail quote of cash C for a ticket slice.
//!
//! Accounts (6) — match aggregator CPI:
//! 0. `user`
//! 1. `frontend` (readonly)
//! 2. `clock_sysvar`
//! 3. `mm_market_data_pda`
//! 4. `event_state_pda`
//! 5. `mm_config_pda`
//!
//! Return data: 8-byte LE `max_payment` (0 = no quote).

use pinocchio::{AccountView, Address, hint::unlikely};

use crate::{
   instructions::quote_helpers::{odds_from_market_data_body, set_cashout_return, validate_quote_leg_context},
   mm_helpers::{
      MM_MARKET_DATA_BODY_OFFSET, mm_config_address_ok, mm_market_data_pda_ok, verify_event_state,
   },
   state::GetCashoutQuoteIxPayload,
};
use spamm_aggregator::{QuoteResult, constants::ODDS_SCALE};

pub fn process(program_id: &Address, accounts: &mut [AccountView], data: &[u8]) -> QuoteResult {
   let [
      _user,
      _frontend,
      _clock,
      mm_market_data_pda,
      event_state_pda,
      mm_config_pda,
   ] = accounts else {
      set_cashout_return(0)?;
      return Ok(());
   };

   let parsed = match GetCashoutQuoteIxPayload::decode(data) {
      Ok(p) => p,
      _ => {
         set_cashout_return(0)?;
         return Ok(());
      }
   };

   if unlikely(!mm_config_address_ok(mm_config_pda, program_id)) {
      set_cashout_return(0)?;
      return Ok(());
   }
   if unlikely(validate_quote_leg_context(
      &parsed.market_id,
      parsed.side,
      parsed.event_state_sequence,
   ).is_err()) {
      set_cashout_return(0)?;
      return Ok(());
   }
   if unlikely(!verify_event_state(
      event_state_pda,
      program_id,
      &parsed.market_id.event_id,
      &parsed.event_game_state,
      parsed.event_state_sequence,
   )) {
      set_cashout_return(0)?;
      return Ok(());
   }
   if unlikely(!mm_market_data_pda_ok(mm_market_data_pda, program_id, &parsed.market_id)) {
      set_cashout_return(0)?;
      return Ok(());
   }

   let market_data = match mm_market_data_pda.try_borrow() {
      Ok(d) if d.len() >= MM_MARKET_DATA_BODY_OFFSET => d,
      _ => {
         set_cashout_return(0)?;
         return Ok(());
      }
   };
   let body = &market_data[MM_MARKET_DATA_BODY_OFFSET..];
   let current_odds = match odds_from_market_data_body(&parsed.market_id, body, parsed.side) {
      Ok(o) if o > ODDS_SCALE as u32 => o,
      _ => {
         set_cashout_return(0)?;
         return Ok(());
      }
   };

   // Fair value of the cashed slice: its face payout at the fill odds (`payout` =
   // proportional payout removed from the ticket) re-priced at the live odds.
   // Unchanged odds => the stake slice back; shortened odds => profit; drifted => loss.
   let fair = ((parsed.payout as u128)
      .checked_mul(ODDS_SCALE).and_then(|x|
         x.checked_div(current_odds as u128))
      .unwrap_or(0)) as u64;
   // `min_payout` is a floor on payment: soft-fail with 0 rather than quote below it.
   // The aggregator enforces the same floor via `accept_cashout_payment`.
   if fair == 0 || fair < parsed.min_payout {
      set_cashout_return(0)?;
      return Ok(());
   }

   set_cashout_return(fair)?;
   Ok(())
}
