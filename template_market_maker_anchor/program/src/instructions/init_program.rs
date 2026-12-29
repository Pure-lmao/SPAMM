use anchor_lang::prelude::*;

use crate::InitProgram;
use crate::state::{Config};

pub fn handler(ctx: Context<InitProgram>, admin: Pubkey, rfq_signer: Pubkey) -> Result<()> {
   ctx.accounts.config.set_inner(Config {
      bump: ctx.bumps.config,
      admin,
      rfq_signer,
      allow_rfq_without_pdas: false
   });
   Ok(())
}
