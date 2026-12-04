//! CPI entry used by the aggregator to consume a parlay quote buffer and pull collateral from the MM ATA.
//! Validates config + parlay buffer PDA, quote vs instruction, transfer, marks buffer used.
//!
//! Accounts **(8)** (aggregator order):
//! 0. `user`
//! 1. `config_pda` — aggregator config (readonly signer)
//! 2. `mm_config_pda`
//! 3. `mm_parlay_quote_buffer`
//! 4. `mm_token_account`
//! 5. `liability_account`
//! 6. `mint` (readonly)
//! 7. `token_program` (readonly)

use pinocchio::{
   AccountView, Address, ProgramResult, address::address_eq, error::ProgramError, hint::{likely, unlikely},
};
use pinocchio_log::log;

use crate::{
   instructions::token_transfer::transfer_mm_config_signed,
   mm_helpers::{mm_config_address_ok, parlay_quote_buffer_address_ok},
   state::FillParlayQuoteIxPayload,
};
use spamm_aggregator::{
   helpers::verify_invoked_via_aggregator,
   state::MMParlayQuoteBuffer,
};

pub fn process(program_id: &Address, accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
   let [
      user,
      config_pda,
      mm_config_pda,
      mm_parlay_quote_buffer,
      mm_token_account,
      liability_account,
      _mint,
      _token_program,
   ] = accounts else {
      log!("fill_parlay_quote: accounts mismatch");
      return Err(ProgramError::NotEnoughAccountKeys);
   };

   verify_invoked_via_aggregator(config_pda, program_id)?;

   if unlikely(!mm_config_address_ok(mm_config_pda, program_id)) {
      log!("fill_parlay_quote: mm config pda invalid");
      return Err(ProgramError::InvalidSeeds);
   }

   if unlikely(!parlay_quote_buffer_address_ok(mm_parlay_quote_buffer, program_id)) {
      log!("fill_parlay_quote: parlay quote buffer invalid");
      return Err(ProgramError::InvalidAccountData);
   }

   let ix_data = FillParlayQuoteIxPayload::decode(data)?;

   let mut buf = mm_parlay_quote_buffer.try_borrow_mut()?;
   let quote = MMParlayQuoteBuffer::view_mut(buf.as_mut())?;

   if unlikely(quote.is_used() != 0) {
      log!("fill_parlay_quote: buffer already used");
      return Err(ProgramError::InvalidAccountData);
   }
   if unlikely(!address_eq(quote.user_address(), user.address())) {
      log!("fill_parlay_quote: user mismatch");
      return Err(ProgramError::InvalidAccountData);
   }
   if unlikely(quote.odds_scaled() != ix_data.odds_scaled) {
      log!("fill_parlay_quote: odds_scaled mismatch vs buffer");
      return Err(ProgramError::InvalidInstructionData);
   }
   if unlikely(ix_data.amount_to_fill > quote.max_amount()) {
      log!("fill_parlay_quote: amount_to_fill exceeds quoted max");
      return Err(ProgramError::InvalidInstructionData);
   }

   if likely(ix_data.amount_to_send > 0) {
      transfer_mm_config_signed(
         mm_config_pda,
         mm_token_account,
         liability_account,
         ix_data.amount_to_send,
      )?;
   }

   quote.set_is_used(1)?;

   Ok(())
}
