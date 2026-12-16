use anchor_lang::prelude::*;

use crate::GetCashoutQuote;
use crate::checks::{config_ok, event_ok, market_ok};
use crate::price;
use crate::wire::WireRest;
use spamm_aggregator::state::{GetCashoutQuoteIxData, GET_CASHOUT_QUOTE_IX_DISCRIMINATOR};

pub fn handler(ctx: Context<GetCashoutQuote>, rest: WireRest) -> Result<u64> {
   let full = rest.with_disc(GET_CASHOUT_QUOTE_IX_DISCRIMINATOR);
   let Ok(ix) = GetCashoutQuoteIxData::decode(&full) else {
      msg!("get_cashout_quote: decode");
      return Ok(0);
   };
   let program_id = ctx.program_id;
   if !config_ok(ctx.accounts.config.as_ref(), program_id)
      || !market_ok(ctx.accounts.market.as_ref(), program_id, &ix.market_id)
      || !event_ok(
         ctx.accounts.event_state.as_ref(),
         program_id,
         &ix.market_id.event_id,
         ix.event_state_sequence,
         &ix.event_game_state,
      )
   {
      msg!("get_cashout_quote: account check");
      return Ok(0);
   }

   let max_payment = price::cashout_single::payment();
   Ok(max_payment)
}
