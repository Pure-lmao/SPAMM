import { address, type Address } from '@solana/kit';

/** Anchor template SPAMM. `4ADgF21dBH2wwtaSkEYq37uYJuio73xnKLc94mv9BQkV`. */
export const ANCHOR_TEMPLATE_MM_PROGRAM_ID: Address = address(
   '4ADgF21dBH2wwtaSkEYq37uYJuio73xnKLc94mv9BQkV',
);

/** `["config"]` under the Anchor template program. */
export const ANCHOR_TEMPLATE_MM_CONFIG_PDA: Address = address(
   '7UZsZkzUc3LJQNUDPG5G2AkKYF4SNXd98Firro7V5JED',
);

export const INIT_PROGRAM_IX_DISCRIMINATOR = 100;
export const SET_RFQ_SIGNER_IX_DISCRIMINATOR = 101;
export const SET_ALLOW_RFQ_WITHOUT_PDAS_IX_DISCRIMINATOR = 103;
export const INIT_EVENT_IX_DISCRIMINATOR = 110;
export const INIT_MARKET_IX_DISCRIMINATOR = 111;
export const CLOSE_EVENT_IX_DISCRIMINATOR = 112;
export const CLOSE_MARKET_IX_DISCRIMINATOR = 113;
export const UPDATE_EVENT_STATE_IX_DISCRIMINATOR = 114;
export const UPDATE_MARKET_IX_DISCRIMINATOR = 115;
export const PULL_LIABILITY_SHORTFALL_IX_DISCRIMINATOR = 132;
export const WITHDRAW_FROM_TOKEN_ACCOUNT_IX_DISCRIMINATOR = 150;
