use pinocchio::{account::AccountView, error::ProgramError, Address, ProgramResult};
use pinocchio_log::log;

use crate::instructions::token::transfer_from_config;
use spamm_aggregator::{
   helpers::verify_invoked_via_aggregator,
   state::{FillBetQuoteIxData},
};

pub fn process(
   program_id: &Address,
   accounts: &mut [AccountView],
   full_data: &[u8],
) -> ProgramResult {
   let [
      _user,          //
      mm_info_pda,     // aggregator ["mm_info", mm_program] PDA signer
      _market,        // aggregator `verify_mm_market_data_pda`
      _event_state,   // aggregator `verify_event_state`
      config,         // aggregator `verify_mm_config_pda`; `transfer_from_config`
      source,         // aggregator `verify_token_account` (owner = config)
      liability,      // aggregator `verify_token_account` (owner = encumbrance)
      _mint,          // aggregator `verify_mint`
      _token_program, // aggregator `verify_token_program`
   ] = accounts else {
      log!("fill_bet_quote: accounts");
      return Err(ProgramError::NotEnoughAccountKeys);
   };
   verify_invoked_via_aggregator(mm_info_pda, program_id)?;
   let ix = FillBetQuoteIxData::decode(full_data)?;
   transfer_from_config(program_id, config, source, liability, ix.amount_to_send)?;
   Ok(())
}
