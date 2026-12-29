use pinocchio::{account::AccountView, hint::unlikely, Address};
use pinocchio_log::log;
use zeropod::{Layout, ZeroPod};

use crate::{
   checks::{config_ok, event_ok, market_ok},
   instructions::returns::set_parlay,
   price,
};
use spamm_aggregator::{
   constants::MAX_PARLAY_LEGS,
   helpers::verify_clock_sysvar,
   state::{
      mm_parlay_quote::GetQuoteParlayIxHeader, ParlayLegSel,
      GET_QUOTE_PARLAY_IX_DISCRIMINATOR, GET_QUOTE_PARLAY_IX_HEADER_LEN,
      PARLAY_LEG_SEL_LEN,
   },
   QuoteResult,
};

pub fn process(
   program_id: &Address,
   accounts: &mut [AccountView],
   full_data: &[u8],
) -> QuoteResult {
   let [
      _user,          //
      _frontend,      // system program = none / tracking-only; else signed frontend (CPI: never is_signer)
      clock,             // `verify_clock_sysvar`
      config,            // `config_ok`
      leg_accounts @ .., // per leg: `market_ok`, `event_ok`
   ] = accounts else {
      log!("get_quote_parlay: accounts");
      return set_parlay(0, 0, 0, &[]);
   };
   if unlikely(full_data.len() < GET_QUOTE_PARLAY_IX_HEADER_LEN) {
      log!("get_quote_parlay: short");
      return set_parlay(0, 0, 0, &[]);
   }
   let get_quote_parlay_view =
      match GetQuoteParlayIxHeader::view(&full_data[..GET_QUOTE_PARLAY_IX_HEADER_LEN]) {
         Ok(v) => v,
         Err(_) => return set_parlay(0, 0, 0, &[]),
      };
   let header = GetQuoteParlayIxHeader::own(get_quote_parlay_view);
   if unlikely(header.instruction_discriminator != GET_QUOTE_PARLAY_IX_DISCRIMINATOR) {
      return set_parlay(0, 0, 0, &[]);
   }
   if unlikely(header.is_negated) {
      // Decline negated ("NO") parlays by default; implement custom negated pricing here.
      return set_parlay(0, 0, 0, &[]);
   }
   let num_legs = header.num_legs;
   let n = num_legs as usize;
   if unlikely(n < 2 || n > MAX_PARLAY_LEGS || leg_accounts.len() != 2 * n) {
      log!("get_quote_parlay: legs");
      return set_parlay(0, 0, 0, &[]);
   }
   if unlikely(full_data.len() != GET_QUOTE_PARLAY_IX_HEADER_LEN + n * PARLAY_LEG_SEL_LEN) {
      log!("get_quote_parlay: len");
      return set_parlay(0, 0, 0, &[]);
   }
   if unlikely(verify_clock_sysvar(clock).is_err() || !config_ok(config, program_id)) {
      log!("get_quote_parlay: account check");
      return set_parlay(0, 0, 0, &[]);
   }

   let offer = price::parlay::offer(n);
   for i in 0..n {
      let off = GET_QUOTE_PARLAY_IX_HEADER_LEN + i * PARLAY_LEG_SEL_LEN;
      let slot = &full_data[off..off + PARLAY_LEG_SEL_LEN];
      // SAFETY: slot length matches fixed wire size.
      let parlay_leg_view = unsafe { ParlayLegSel::view_unchecked(slot) };
      let leg = ParlayLegSel::own(parlay_leg_view);
      let market = &leg_accounts[i * 2];
      let event_state = &leg_accounts[i * 2 + 1];
      if unlikely(
         !market_ok(market, program_id, &leg.market_id)
            || !event_ok(
               event_state,
               program_id,
               &leg.market_id.event_id,
               leg.event_state_sequence,
               &leg.event_game_state,
            ),
      ) {
         log!("get_quote_parlay: leg accounts");
         return set_parlay(0, 0, 0, &[]);
      }
   }

   set_parlay(offer.max_amount, offer.odds_scaled, num_legs, &offer.leg_odds)
}
