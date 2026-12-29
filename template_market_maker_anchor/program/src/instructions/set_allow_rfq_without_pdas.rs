use anchor_lang::prelude::*;

use crate::SetAllowRfqWithoutPdas;

pub fn handler(ctx: Context<SetAllowRfqWithoutPdas>, allow_rfq_without_pdas: bool) -> Result<()> {
   ctx.accounts.config.allow_rfq_without_pdas = allow_rfq_without_pdas;
   Ok(())
}
