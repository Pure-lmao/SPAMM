//! MM `get_cashout_quote` (disc 140): soft-fail quote of cash C for a ticket slice.
//!
//! Accounts (7) — match aggregator CPI:
//! 0. `user`
//! 1. `signal_signer` (readonly)
//! 2. `clock_sysvar`
//! 3. `mm_market_data_pda`
//! 4. `event_state_pda`
//! 5. `mm_config_pda`
//! 6. `mm_quote_buffer`
//!
//! Return data: 8-byte LE `max_payment` (0 = no quote).
//! Quote buffer `odds_scaled` is 0 — cashout fill matcher does not check odds.

use pinocchio::{AccountView, Address, hint::unlikely};

use crate::{
   instructions::quote_helpers::{odds_from_market_data_body, set_cashout_return, validate_quote_leg_context},
   mm_helpers::{mm_config_address_ok, mm_market_data_pda_ok, quote_buffer_address_ok, verify_event_state},
   state::GetCashoutQuoteIxPayload,
};
use spamm_aggregator::{
   QuoteResult,
   constants::ODDS_SCALE,
   state::{
      MMQuoteBuffer, MM_QUOTE_BUFFER_LEN,
      mm_quote::MM_QUOTE_BUFFER_DISCRIMINATOR,
   },
};

pub fn process(program_id: &Address, accounts: &mut [AccountView], data: &[u8]) -> QuoteResult {
   let [
      user,
      _signal_signer,
      _clock,
      mm_market_data_pda,
      event_state_pda,
      mm_config_pda,
      mm_quote_buffer,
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
   if unlikely(!quote_buffer_address_ok(mm_quote_buffer, program_id)) {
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
      Ok(d) if d.len() >= 6 => d,
      _ => {
         set_cashout_return(0)?;
         return Ok(());
      }
   };
   let body = &market_data[6..];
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

   // Cashout fill matcher ignores odds; live odds are only used above for fair payment.
   let quote = MMQuoteBuffer {
      discriminator: MM_QUOTE_BUFFER_DISCRIMINATOR,
      is_used: 0,
      user_address: *user.address(),
      market_id: parsed.market_id,
      side: parsed.side,
      max_amount: fair,
      odds_scaled: 0,
      event_game_state: parsed.event_game_state,
      event_state_sequence: parsed.event_state_sequence,
   };
   if let Ok(mut buf) = mm_quote_buffer.try_borrow_mut() {
      if buf.len() == MM_QUOTE_BUFFER_LEN {
         if quote.write_wire(&mut buf).is_err() {
            set_cashout_return(0)?;
            return Ok(());
         }
      } else {
         set_cashout_return(0)?;
         return Ok(());
      }
   } else {
      set_cashout_return(0)?;
      return Ok(());
   }

   set_cashout_return(fair)?;
   Ok(())
}
