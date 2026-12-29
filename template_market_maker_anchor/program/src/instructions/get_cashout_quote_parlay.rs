use anchor_lang::prelude::*;
use zeropod::{Layout, ZeroPod};

use crate::GetCashoutQuoteParlay;
use crate::checks::{config_ok, event_ok, market_ok};
use crate::price;
use crate::wire::WireRest;
use spamm_aggregator::{
   constants::MAX_PARLAY_LEGS,
   state::{
      GetCashoutQuoteParlayIxHeader, ParlayLegSel,
      GET_CASHOUT_QUOTE_PARLAY_IX_DISCRIMINATOR, GET_CASHOUT_QUOTE_PARLAY_IX_HEADER_LEN,
      PARLAY_LEG_SEL_LEN,
   },
};

pub fn handler(ctx: Context<GetCashoutQuoteParlay>, rest: WireRest) -> Result<u64> {
   let full = rest.with_disc(GET_CASHOUT_QUOTE_PARLAY_IX_DISCRIMINATOR);
   let program_id = ctx.program_id;
   let leg_accounts = ctx.remaining_accounts;
   if full.len() < GET_CASHOUT_QUOTE_PARLAY_IX_HEADER_LEN {
      return Ok(0);
   }
   let get_cashout_quote_parlay_view =
      match GetCashoutQuoteParlayIxHeader::view(&full[..GET_CASHOUT_QUOTE_PARLAY_IX_HEADER_LEN]) {
         Ok(v) => v,
         Err(_) => return Ok(0),
      };
   let header = GetCashoutQuoteParlayIxHeader::own(get_cashout_quote_parlay_view);
   if header.instruction_discriminator != GET_CASHOUT_QUOTE_PARLAY_IX_DISCRIMINATOR {
      return Ok(0);
   }
   if header.is_negated {
      // Decline negated ("NO") parlay cashouts by default.
      return Ok(0);
   }
   let num_legs = header.num_legs;
   let n = num_legs as usize;
   if n < 2 || n > MAX_PARLAY_LEGS || leg_accounts.len() != 2 * n {
      return Ok(0);
   }
   if full.len() != GET_CASHOUT_QUOTE_PARLAY_IX_HEADER_LEN + n * PARLAY_LEG_SEL_LEN {
      return Ok(0);
   }
   if !config_ok(ctx.accounts.config.as_ref(), program_id)
   {
      return Ok(0);
   }

   for i in 0..n {
      let off = GET_CASHOUT_QUOTE_PARLAY_IX_HEADER_LEN + i * PARLAY_LEG_SEL_LEN;
      let slot = &full[off..off + PARLAY_LEG_SEL_LEN];
      // SAFETY: slot length matches fixed wire size.
      let parlay_leg_view = unsafe { ParlayLegSel::view_unchecked(slot) };
      let leg = ParlayLegSel::own(parlay_leg_view);
      if !market_ok(&leg_accounts[i * 2], program_id, &leg.market_id)
         || !event_ok(
            &leg_accounts[i * 2 + 1],
            program_id,
            &leg.market_id.event_id,
            leg.event_state_sequence,
            &leg.event_game_state,
         )
      {
         return Ok(0);
      }
   }

   let max_payment = price::cashout_parlay::payment();
   Ok(max_payment)
}
