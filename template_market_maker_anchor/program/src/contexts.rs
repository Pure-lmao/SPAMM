use anchor_spl::{
   associated_token::AssociatedToken,
   token::{Mint, Token, TokenAccount},
};

use crate::checks::encumbrance_pda;
use crate::errors::TemplateError;
use crate::state::{Config, EventState, Market};
use spamm_aggregator::state::{
   EVENT_STATE_HEADER_LEN, EVENT_STATE_SEED, MM_ACCOUNT_CONFIG_SEED,
   MM_CONFIG_PDA_HEADER_LEN, MM_MARKET_DATA_PDA_MIN_LEN, MM_MARKET_DATA_PDA_SEED,
};

#[derive(Accounts)]
#[instruction(admin: Pubkey, rfq_signer: Pubkey)]
pub struct InitProgram<'info> {
   #[account(mut, constraint = feepayer.key() == admin @ TemplateError::NotAdmin)]
   pub feepayer: Signer<'info>,
   #[account(init, payer = feepayer, space = MM_CONFIG_PDA_HEADER_LEN, seeds = [MM_ACCOUNT_CONFIG_SEED], bump)]
   pub config: Account<'info, Config>,
   pub system_program: Program<'info, System>,
}

#[derive(Accounts)]
pub struct CreateTokenAccount<'info> {
   #[account(mut)]
   pub admin: Signer<'info>,
   #[account(
      seeds = [MM_ACCOUNT_CONFIG_SEED],
      bump = config.bump,
      constraint = config.admin == admin.key() @ TemplateError::NotAdmin
   )]
   pub config: Account<'info, Config>,
   #[account(
      init_if_needed,
      payer = admin,
      associated_token::mint = mint,
      associated_token::authority = config,
   )]
   pub token_account: Account<'info, TokenAccount>,
   pub mint: Account<'info, Mint>,
   pub token_program: Program<'info, Token>,
   pub associated_token_program: Program<'info, AssociatedToken>,
   pub system_program: Program<'info, System>,
}

#[derive(Accounts)]
pub struct SetRfqSigner<'info> {
   pub admin: Signer<'info>,
   #[account(
      mut,
      seeds = [MM_ACCOUNT_CONFIG_SEED],
      bump = config.bump,
      constraint = config.admin == admin.key() @ TemplateError::NotAdmin
   )]
   pub config: Account<'info, Config>,
   /// CHECK: pubkey copied onto config; not a PDA
   pub rfq_signer: UncheckedAccount<'info>,
}

#[derive(Accounts)]
pub struct SetAllowRfqWithoutPdas<'info> {
   pub admin: Signer<'info>,
   #[account(
      mut,
      seeds = [MM_ACCOUNT_CONFIG_SEED],
      bump = config.bump,
      constraint = config.admin == admin.key() @ TemplateError::NotAdmin
   )]
   pub config: Account<'info, Config>,
}

#[derive(Accounts)]
#[instruction(event_id: EventIdArg)]
pub struct InitEvent<'info> {
   #[account(mut)]
   pub feepayer: Signer<'info>,
   #[account(
      seeds = [MM_ACCOUNT_CONFIG_SEED],
      bump = config.bump,
      constraint = config.admin == feepayer.key() @ TemplateError::NotAdmin
   )]
   pub config: Account<'info, Config>,
   #[account(
      init,
      payer = feepayer,
      space = EVENT_STATE_HEADER_LEN,
      seeds = [EVENT_STATE_SEED, event_id.wire.as_ref()],
      bump
   )]
   pub event_state: Account<'info, EventState>,
   pub system_program: Program<'info, System>,
}

#[derive(Accounts)]
#[instruction(market_id: MarketIdArg)]
pub struct InitMarket<'info> {
   #[account(mut)]
   pub feepayer: Signer<'info>,
   #[account(
      seeds = [MM_ACCOUNT_CONFIG_SEED],
      bump = config.bump,
      constraint = config.admin == feepayer.key() @ TemplateError::NotAdmin
   )]
   pub config: Account<'info, Config>,
   #[account(
      init,
      payer = feepayer,
      space = MM_MARKET_DATA_PDA_MIN_LEN,
      seeds = [MM_MARKET_DATA_PDA_SEED, market_id.body(), market_id.operator(), market_id.mint()],
      bump
   )]
   pub market: Account<'info, Market>,
   pub system_program: Program<'info, System>,
}

#[derive(Accounts)]
#[instruction(event_id: EventIdArg)]
pub struct CloseEvent<'info> {
   #[account(mut)]
   pub admin: Signer<'info>,
   #[account(
      seeds = [MM_ACCOUNT_CONFIG_SEED],
      bump = config.bump,
      constraint = config.admin == admin.key() @ TemplateError::NotAdmin
   )]
   pub config: Account<'info, Config>,
   #[account(
      mut,
      seeds = [EVENT_STATE_SEED, event_id.wire.as_ref()],
      bump = event_state.bump,
      close = admin
   )]
   pub event_state: Account<'info, EventState>,
}

#[derive(Accounts)]
#[instruction(market_id: MarketIdArg)]
pub struct CloseMarket<'info> {
   #[account(mut)]
   pub admin: Signer<'info>,
   #[account(
      seeds = [MM_ACCOUNT_CONFIG_SEED],
      bump = config.bump,
      constraint = config.admin == admin.key() @ TemplateError::NotAdmin
   )]
   pub config: Account<'info, Config>,
   #[account(
      mut,
      constraint = market.market_id == market_id.wire @ TemplateError::BadAccount,
      close = admin
   )]
   pub market: Account<'info, Market>,
}

#[derive(Accounts)]
#[instruction(event_id: EventIdArg)]
pub struct UpdateEventState<'info> {
   pub admin: Signer<'info>,
   #[account(
      seeds = [MM_ACCOUNT_CONFIG_SEED],
      bump = config.bump,
      constraint = config.admin == admin.key() @ TemplateError::NotAdmin
   )]
   pub config: Account<'info, Config>,
   #[account(
      mut,
      seeds = [EVENT_STATE_SEED, event_id.wire.as_ref()],
      bump = event_state.bump
   )]
   pub event_state: Account<'info, EventState>,
}

#[derive(Accounts)]
#[instruction(market_id: MarketIdArg)]
pub struct UpdateMarket<'info> {
   pub admin: Signer<'info>,
   #[account(
      seeds = [MM_ACCOUNT_CONFIG_SEED],
      bump = config.bump,
      constraint = config.admin == admin.key() @ TemplateError::NotAdmin
   )]
   pub config: Account<'info, Config>,
   #[account(
      mut,
      constraint = market.market_id == market_id.wire @ TemplateError::BadAccount
   )]
   pub market: Account<'info, Market>,
}

#[derive(Accounts)]
pub struct GetQuote<'info> {
   /// CHECK: unused
   pub user: UncheckedAccount<'info>,
   /// CHECK: system program = none / tracking-only; else signed frontend. Aggregator CPI never sets is_signer — do not use Signer<>.
   pub frontend: UncheckedAccount<'info>,
   pub clock: Sysvar<'info, Clock>,
   /// CHECK: `market_ok` in handler (zero quote if bad)
   pub market: UncheckedAccount<'info>,
   /// CHECK: `event_ok` in handler (zero quote if bad)
   pub event_state: UncheckedAccount<'info>,
   /// CHECK: `config_ok` in handler (zero quote if bad)
   pub config: UncheckedAccount<'info>,
}

#[derive(Accounts)]
pub struct GetQuoteParlay<'info> {
   /// CHECK: unused
   pub user: UncheckedAccount<'info>,
   /// CHECK: system program = none / tracking-only; else signed frontend. Aggregator CPI never sets is_signer — do not use Signer<>.
   pub frontend: UncheckedAccount<'info>,
   pub clock: Sysvar<'info, Clock>,
   /// CHECK: `config_ok` in handler
   pub config: UncheckedAccount<'info>,
}

#[derive(Accounts)]
pub struct GetCashoutQuote<'info> {
   /// CHECK: unused
   pub user: UncheckedAccount<'info>,
   /// CHECK: system program = none / tracking-only; else signed frontend. Aggregator CPI never sets is_signer — do not use Signer<>.
   pub frontend: UncheckedAccount<'info>,
   pub clock: Sysvar<'info, Clock>,
   /// CHECK: `market_ok` in handler
   pub market: UncheckedAccount<'info>,
   /// CHECK: `event_ok` in handler
   pub event_state: UncheckedAccount<'info>,
   /// CHECK: `config_ok` in handler
   pub config: UncheckedAccount<'info>,
}

#[derive(Accounts)]
pub struct GetCashoutQuoteParlay<'info> {
   /// CHECK: unused
   pub user: UncheckedAccount<'info>,
   /// CHECK: system program = none / tracking-only; else signed frontend. Aggregator CPI never sets is_signer — do not use Signer<>.
   pub frontend: UncheckedAccount<'info>,
   pub clock: Sysvar<'info, Clock>,
   /// CHECK: `config_ok` in handler
   pub config: UncheckedAccount<'info>,
}

#[derive(Accounts)]
pub struct FillBetQuote<'info> {
   /// CHECK: unused
   pub user: UncheckedAccount<'info>,
   /// CHECK: aggregator ["mm_info", mm_program] PDA signer; invoked_via_aggregator
   pub mm_info_pda: UncheckedAccount<'info>,
   /// CHECK: aggregator `verify_mm_market_data_pda`
   #[account(mut)]
   pub market: UncheckedAccount<'info>,
   /// CHECK: aggregator `verify_event_state`
   #[account(mut)]
   pub event_state: UncheckedAccount<'info>,
   #[account(mut, seeds = [MM_ACCOUNT_CONFIG_SEED], bump = config.bump)]
   pub config: Account<'info, Config>,
   #[account(mut, token::mint = mint, token::authority = config)]
   pub source: Account<'info, TokenAccount>,
   #[account(
      mut,
      token::mint = mint,
      constraint = liability.owner == encumbrance_pda(mint.key())
   )]
   pub liability: Account<'info, TokenAccount>,
   pub mint: Account<'info, Mint>,
   pub token_program: Program<'info, Token>,
}

#[derive(Accounts)]
pub struct FillBetRfq<'info> {
   /// CHECK: aggregator passes the bet user
   pub user: UncheckedAccount<'info>,
   /// CHECK: system program = none / tracking-only; else signed frontend. Aggregator CPI never sets is_signer — do not use Signer<>.
   pub frontend: UncheckedAccount<'info>,
   /// CHECK: aggregator ["mm_info", mm_program] PDA signer; invoked_via_aggregator
   pub mm_info_pda: UncheckedAccount<'info>,
   /// CHECK: aggregator `verify_mm_market_data_pda` (readonly placeholder when `allow_rfq_without_pdas`)
   pub market: UncheckedAccount<'info>,
   /// CHECK: aggregator `verify_event_state` (readonly placeholder when `allow_rfq_without_pdas`)
   pub event_state: UncheckedAccount<'info>,
   #[account(mut, seeds = [MM_ACCOUNT_CONFIG_SEED], bump = config.bump)]
   pub config: Account<'info, Config>,
   #[account(mut, token::mint = mint, token::authority = config)]
   pub source: Account<'info, TokenAccount>,
   #[account(
      mut,
      token::mint = mint,
      constraint = liability.owner == encumbrance_pda(mint.key())
   )]
   pub liability: Account<'info, TokenAccount>,
   pub mint: Account<'info, Mint>,
   pub token_program: Program<'info, Token>,
}

#[derive(Accounts)]
pub struct FillParlayQuote<'info> {
   /// CHECK: unused
   pub user: UncheckedAccount<'info>,
   /// CHECK: aggregator ["mm_info", mm_program] PDA signer; invoked_via_aggregator
   pub mm_info_pda: UncheckedAccount<'info>,
   #[account(mut, seeds = [MM_ACCOUNT_CONFIG_SEED], bump = config.bump)]
   pub config: Account<'info, Config>,
   #[account(mut, token::mint = mint, token::authority = config)]
   pub source: Account<'info, TokenAccount>,
   #[account(
      mut,
      token::mint = mint,
      constraint = liability.owner == encumbrance_pda(mint.key())
   )]
   pub liability: Account<'info, TokenAccount>,
   pub mint: Account<'info, Mint>,
   pub token_program: Program<'info, Token>,
}

#[derive(Accounts)]
pub struct FillParlayRfq<'info> {
   /// CHECK: aggregator passes the bet user
   pub user: UncheckedAccount<'info>,
   /// CHECK: system program = none / tracking-only; else signed frontend. Aggregator CPI never sets is_signer — do not use Signer<>.
   pub frontend: UncheckedAccount<'info>,
   /// CHECK: aggregator ["mm_info", mm_program] PDA signer; invoked_via_aggregator
   pub mm_info_pda: UncheckedAccount<'info>,
   #[account(mut, seeds = [MM_ACCOUNT_CONFIG_SEED], bump = config.bump)]
   pub config: Account<'info, Config>,
   #[account(mut, token::mint = mint, token::authority = config)]
   pub source: Account<'info, TokenAccount>,
   #[account(
      mut,
      token::mint = mint,
      constraint = liability.owner == encumbrance_pda(mint.key())
   )]
   pub liability: Account<'info, TokenAccount>,
   pub mint: Account<'info, Mint>,
   pub token_program: Program<'info, Token>,
}

#[derive(Accounts)]
pub struct PullLiabilityShortfall<'info> {
   /// CHECK: aggregator ["mm_info", mm_program] PDA signer; invoked_via_aggregator
   pub mm_info_pda: UncheckedAccount<'info>,
   #[account(mut, seeds = [MM_ACCOUNT_CONFIG_SEED], bump = config.bump)]
   pub config: Account<'info, Config>,
   #[account(mut, token::mint = mint, token::authority = config)]
   pub source: Account<'info, TokenAccount>,
   #[account(
      mut,
      token::mint = mint,
      constraint = liability.owner == encumbrance_pda(mint.key())
   )]
   pub liability: Account<'info, TokenAccount>,
   pub mint: Account<'info, Mint>,
   pub token_program: Program<'info, Token>,
}

#[derive(Accounts)]
pub struct FillCashoutQuote<'info> {
   /// CHECK: unused
   pub user: UncheckedAccount<'info>,
   /// CHECK: aggregator ["mm_info", mm_program] PDA signer; invoked_via_aggregator
   pub mm_info_pda: UncheckedAccount<'info>,
   /// CHECK: aggregator `verify_mm_market_data_pda`
   #[account(mut)]
   pub market: UncheckedAccount<'info>,
   /// CHECK: aggregator `verify_event_state`
   #[account(mut)]
   pub event_state: UncheckedAccount<'info>,
   #[account(mut, seeds = [MM_ACCOUNT_CONFIG_SEED], bump = config.bump)]
   pub config: Account<'info, Config>,
   #[account(mut, token::mint = mint, token::authority = config)]
   pub source: Account<'info, TokenAccount>,
   #[account(mut, token::mint = mint)]
   pub payment_dest: Account<'info, TokenAccount>,
   pub mint: Account<'info, Mint>,
   pub token_program: Program<'info, Token>,
}

#[derive(Accounts)]
pub struct FillCashoutRfq<'info> {
   /// CHECK: aggregator passes the ticket user
   pub user: UncheckedAccount<'info>,
   /// CHECK: system program = none / tracking-only; else signed frontend. Aggregator CPI never sets is_signer — do not use Signer<>.
   pub frontend: UncheckedAccount<'info>,
   /// CHECK: aggregator ["mm_info", mm_program] PDA signer; invoked_via_aggregator
   pub mm_info_pda: UncheckedAccount<'info>,
   /// CHECK: aggregator `verify_mm_market_data_pda` (readonly placeholder when `allow_rfq_without_pdas`)
   pub market: UncheckedAccount<'info>,
   /// CHECK: aggregator `verify_event_state` (readonly placeholder when `allow_rfq_without_pdas`)
   pub event_state: UncheckedAccount<'info>,
   #[account(mut, seeds = [MM_ACCOUNT_CONFIG_SEED], bump = config.bump)]
   pub config: Account<'info, Config>,
   #[account(mut, token::mint = mint, token::authority = config)]
   pub source: Account<'info, TokenAccount>,
   #[account(mut, token::mint = mint)]
   pub payment_dest: Account<'info, TokenAccount>,
   pub mint: Account<'info, Mint>,
   pub token_program: Program<'info, Token>,
}

#[derive(Accounts)]
pub struct FillCashoutParlayQuote<'info> {
   /// CHECK: unused
   pub user: UncheckedAccount<'info>,
   /// CHECK: aggregator ["mm_info", mm_program] PDA signer; invoked_via_aggregator
   pub mm_info_pda: UncheckedAccount<'info>,
   #[account(mut, seeds = [MM_ACCOUNT_CONFIG_SEED], bump = config.bump)]
   pub config: Account<'info, Config>,
   #[account(mut, token::mint = mint, token::authority = config)]
   pub source: Account<'info, TokenAccount>,
   #[account(mut, token::mint = mint)]
   pub payment_dest: Account<'info, TokenAccount>,
   pub mint: Account<'info, Mint>,
   pub token_program: Program<'info, Token>,
}

#[derive(Accounts)]
pub struct FillCashoutParlayRfq<'info> {
   /// CHECK: aggregator passes the ticket user
   pub user: UncheckedAccount<'info>,
   /// CHECK: system program = none / tracking-only; else signed frontend. Aggregator CPI never sets is_signer — do not use Signer<>.
   pub frontend: UncheckedAccount<'info>,
   /// CHECK: aggregator ["mm_info", mm_program] PDA signer; invoked_via_aggregator
   pub mm_info_pda: UncheckedAccount<'info>,
   #[account(mut, seeds = [MM_ACCOUNT_CONFIG_SEED], bump = config.bump)]
   pub config: Account<'info, Config>,
   #[account(mut, token::mint = mint, token::authority = config)]
   pub source: Account<'info, TokenAccount>,
   #[account(mut, token::mint = mint)]
   pub payment_dest: Account<'info, TokenAccount>,
   pub mint: Account<'info, Mint>,
   pub token_program: Program<'info, Token>,
}

#[derive(Accounts)]
pub struct Withdraw<'info> {
   pub admin: Signer<'info>,
   #[account(
      seeds = [MM_ACCOUNT_CONFIG_SEED],
      bump = config.bump,
      constraint = config.admin == admin.key() @ TemplateError::NotAdmin
   )]
   pub config: Account<'info, Config>,
   #[account(mut, token::mint = mint, token::authority = config)]
   pub source: Account<'info, TokenAccount>,
   pub mint: Account<'info, Mint>,
   pub token_program: Program<'info, Token>,
   #[account(mut, token::mint = mint)]
   pub destination: Account<'info, TokenAccount>,
}
