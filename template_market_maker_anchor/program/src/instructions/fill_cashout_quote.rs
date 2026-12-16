use anchor_lang::prelude::*;

use crate::FillCashoutQuote;
use crate::checks::invoked_via_aggregator;
use crate::instructions::token::transfer_from_config;
use crate::wire::WireRest;
use spamm_aggregator::state::{FillCashoutQuoteIxData, FILL_CASHOUT_QUOTE_IX_DISCRIMINATOR};

pub fn handler(ctx: Context<FillCashoutQuote>, rest: WireRest) -> Result<()> {
   invoked_via_aggregator(ctx.accounts.mm_info_pda.as_ref())?;
   let full = rest.with_disc(FILL_CASHOUT_QUOTE_IX_DISCRIMINATOR);
   let ix = FillCashoutQuoteIxData::decode(&full).map_err(|_| ProgramError::InvalidInstructionData)?;
   
   transfer_from_config(
      ctx.program_id,
      ctx.accounts.config.as_ref(),
      ctx.accounts.source.as_ref(),
      ctx.accounts.payment_dest.as_ref(),
      ctx.accounts.token_program.as_ref(),
      ix.amount_to_send,
   )?;
   Ok(())
}
