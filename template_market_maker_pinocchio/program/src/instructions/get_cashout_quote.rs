use pinocchio::{account::AccountView, hint::unlikely, Address};
use pinocchio_log::log;

use crate::{
   checks::{config_ok, event_ok, market_ok},
   instructions::returns::set_cashout,
   price,
};
use spamm_aggregator::{
   helpers::verify_clock_sysvar,
   state::{
      GetCashoutQuoteIxData,
   },
   QuoteResult,
};

pub fn process(
   program_id: &Address,
   accounts: &mut [AccountView],
   full_data: &[u8],
) -> QuoteResult {
   let Ok(ix) = GetCashoutQuoteIxData::decode(full_data) else {
      log!("get_cashout_quote: decode");
      return set_cashout(0);
   };
   let [
      _user,          //
      _frontend,      // system program = none / tracking-only; else signed frontend (CPI: never is_signer)
      clock,        // `verify_clock_sysvar`
      market,       // `market_ok`
      event_state,  // `event_ok`
      config,       // `config_ok`
   ] = accounts else {
      log!("get_cashout_quote: accounts");
      return set_cashout(0);
   };
   if unlikely(
      verify_clock_sysvar(clock).is_err()
         || !config_ok(config, program_id)
         || !market_ok(market, program_id, &ix.market_id)
         || !event_ok(
            event_state,
            program_id,
            &ix.market_id.event_id,
            ix.event_state_sequence,
            &ix.event_game_state,
         ),
   ) {
      log!("get_cashout_quote: account check");
      return set_cashout(0);
   }

   let max_payment = price::cashout_single::payment();
   set_cashout(max_payment)
}
