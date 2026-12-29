use anchor_lang::prelude::*;

#[error_code]
pub enum TemplateError {
   #[msg("signer is not the config admin")]
   NotAdmin,
   #[msg("token vault is empty")]
   EmptyVault,
   #[msg("market account does not match market_id")]
   BadAccount,
}
