import { address, type Address } from '@solana/kit';

export const AGGREGATOR_PROGRAM_ID: Address = address(
   'yanoV1SiWVpRFErBBGZiYp6LeRPM1X4CrfFKQZ1DU7k',
);

export const STAGING_AGGREGATOR_PROGRAM_ID: Address = address(
   'yanoStmikzCUsSNt5womtptWKsGTu2Cf6H1tugkzXo3',
);

export const SYSTEM_PROGRAM_ID: Address = address(
   '11111111111111111111111111111111'
);

export const SYSVAR_RENT_ID: Address = address(
   'SysvarRent111111111111111111111111111111111',
);

export const SYSVAR_INSTRUCTIONS_ID: Address = address(
   'Sysvar1nstructions1111111111111111111111111',
);

export const CLOCK_ID: Address = address(
   'SysvarC1ock11111111111111111111111111111111',
);

export const SPL_TOKEN_PROGRAM_ID: Address = address(
   'TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA',
);

export const SPL_ASSOCIATED_TOKEN_PROGRAM_ID: Address = address(
   'ATokenGPvbdGVxr1b2hvZbsiqW5xWH25efTNsLJA8knL',
);

/** RFQ signed-message network domain values (`constants::RFQ_NETWORK_*`). */
export const RFQ_NETWORK_MAINNET = 1;
export const RFQ_NETWORK_DEVNET = 2;

/**
 * Default RFQ signed-message network domain for `DEFAULT_NETWORK` (`mainnet`).
 * For `devnet` / `staging`, use `getRfqNetworkDomain(network)` from `network.ts`.
 */
export const RFQ_NETWORK_DOMAIN = RFQ_NETWORK_MAINNET;

/** RFQ signed-message kind byte (after `networkDomain`). See `types.ts` for wire layouts. */
export const RFQ_BET_MESSAGE_KIND = 1;
export const RFQ_PARLAY_MESSAGE_KIND = 2;
export const RFQ_CASHOUT_MESSAGE_KIND = 3;
export const RFQ_CASHOUT_PARLAY_MESSAGE_KIND = 4;

/** `constants::ODDS_SCALE` — scaled-odds basis where 10000 = 1.0x (e.g. 15000 = 1.5x). */
export const ODDS_SCALE = 10000n;

/** Packed pubkey / `Address` wire size (`constants::ADDRESS_LEN`). */
export const ADDRESS_LEN = 32;
/** `constants::U32_LEN` */
export const U32_LEN = 4;
/** `constants::U64_LEN` */
export const U64_LEN = 8;

/** `constants::MAX_NUMBER_OF_MMS` */
export const MAX_NUMBER_OF_MMS = 5;
/** `constants::MAX_NUMBER_OF_MMS_PROXY` — quote-proxy instructions only. */
export const MAX_NUMBER_OF_MMS_PROXY = 20;

/** `constants::MAX_PARLAY_LEGS` — auction fill / cashout / get-quote max. */
export const MAX_PARLAY_LEGS = 20;

/** `constants::MAX_RFQ_PARLAY_LEGS` — RFQ fill / cashout / message / bet PDA max. */
export const MAX_RFQ_PARLAY_LEGS = 40;

/** Default unix seconds between live cashout fill and permissionless escrow claim. */
export const DEFAULT_LIVE_CASHOUT_DELAY = 30;
/** `constants::MAX_LIVE_CASHOUT_DELAY` — upper bound on `ConfigPdaData::live_cashout_delay` (1 hour). */
export const MAX_LIVE_CASHOUT_DELAY = 3600;
/** `constants::DEFAULT_LIVE_ROLLBACK_BUCKET_SECS` — default bucketed live rollback window (5 min). */
export const DEFAULT_LIVE_ROLLBACK_BUCKET_SECS = 300;
/** `constants::MAX_LIVE_ROLLBACK_BUCKET_SECS` — upper bound on `ConfigPdaData::live_rollback_bucket_secs` (1 hour). */
export const MAX_LIVE_ROLLBACK_BUCKET_SECS = 3600;

/** `constants::SETTLE_BET_TOKEN_BATCH_IX_CAP` */
export const SETTLE_BET_TOKEN_BATCH_IX_CAP = 13;
/** `constants::SETTLE_BET_TOKEN_BATCH_CPI_ACCOUNTS` */
export const SETTLE_BET_TOKEN_BATCH_CPI_ACCOUNTS = SETTLE_BET_TOKEN_BATCH_IX_CAP * 3;

/** `constants::SETTLE_PARLAY_TOKEN_BATCH_IX_CAP` */
export const SETTLE_PARLAY_TOKEN_BATCH_IX_CAP = 8;
/** `constants::SETTLE_PARLAY_TOKEN_BATCH_CPI_ACCOUNTS` */
export const SETTLE_PARLAY_TOKEN_BATCH_CPI_ACCOUNTS = SETTLE_PARLAY_TOKEN_BATCH_IX_CAP * 3;

/** `constants::SETTLE_TOKEN_BATCH_MAX_INNER_DATA` */
export const SETTLE_TOKEN_BATCH_MAX_INNER_DATA = 9;

/** `constants::SAFE_CLOSE_ATA_BATCH_IX_CAP` */
export const SAFE_CLOSE_ATA_BATCH_IX_CAP = 2;
/** `constants::SAFE_CLOSE_ATA_BATCH_CPI_ACCOUNTS` */
export const SAFE_CLOSE_ATA_BATCH_CPI_ACCOUNTS = SAFE_CLOSE_ATA_BATCH_IX_CAP * 3;

/** `constants::MAX_PARLAY_QUOTE_CPI_ACCOUNTS` — `4 + 2 * MAX_PARLAY_LEGS`. */
export const MAX_PARLAY_QUOTE_CPI_ACCOUNTS = 4 + 2 * MAX_PARLAY_LEGS;

/** `constants::MAX_RFQ_PARLAY_QUOTE_CPI_ACCOUNTS` — `4 + 2 * MAX_RFQ_PARLAY_LEGS`. */
export const MAX_RFQ_PARLAY_QUOTE_CPI_ACCOUNTS = 4 + 2 * MAX_RFQ_PARLAY_LEGS;

/** `constants::MAX_PROMO_ALLOWED_MMS` */
export const MAX_PROMO_ALLOWED_MMS = 10;

/** `constants::MAX_PROMO_ALLOWED_OPERATORS` */
export const MAX_PROMO_ALLOWED_OPERATORS = 5;

/** `constants::FREEBET_REINSTATE_SECS` — Push / Cancelled / RolledBack / half-grade window. */
export const FREEBET_REINSTATE_SECS = 3 * 86400;

export const CONFIG_PDA_SEED = 'config' as const;
/** Baked config PDA for devnet/mainnet build (`constants::CONFIG_PDA`). */
export const CONFIG_PDA: Address = address('DSTzgVRod95quSPxa7PL89GSdBFT9K8FcXxbT2eUbL1A');
/** Baked config PDA bump (`constants::CONFIG_PDA_BUMP`). */
export const CONFIG_PDA_BUMP = 253;
/** Baked config PDA for the staging build (`constants::CONFIG_PDA`). */
export const STAGING_CONFIG_PDA: Address = address('6wDnN5qzpnBSkzPuhuDuGiVUGi5o4aarNYQtvV1Af5r7');
/** Baked config PDA bump for the staging build (`constants::CONFIG_PDA_BUMP`). */
export const STAGING_CONFIG_PDA_BUMP = 254;
export const MM_LIST_PDA_SEED = 'mm_list' as const;
/** Baked MM list PDA for devnet/mainnet build (`constants::MM_LIST_PDA`). */
export const MM_LIST_PDA: Address = address('4AtCJG3qPku2ZH74c7qwm1sH5ryUHJV2bW8jbUeEiv1V');
/** Baked MM list PDA bump (`constants::MM_LIST_BUMP`). */
export const MM_LIST_BUMP = 255;
/** Baked MM list PDA for the staging build (`constants::MM_LIST_PDA`). */
export const STAGING_MM_LIST_PDA: Address = address('C151Z6QYJHVPK8htYr4GBauhjzkjX4rkqtRZtdjZjHbR');
/** Baked MM list PDA bump for the staging build (`constants::MM_LIST_BUMP`). */
export const STAGING_MM_LIST_BUMP = 254;
export const BET_ACCOUNT_SEED = 'bet' as const;
/** Parlay bet PDA first seed (`aggregator::state::account_parlay_bet::PARLAY_BET_ACCOUNT_SEED`). */
export const PARLAY_BET_ACCOUNT_SEED = 'parlay' as const;
export const NETTING_PDA_SEED = 'netting' as const;
export const EVENT_RESULT_SEED = 'event_result' as const;
export const MARKET_RESULT_SEED = 'market_result' as const;
export const EVENT_SEQ_SEED = 'event_seq' as const;
export const ACTIVE_BOOK_ROWS_SEED = 'active_book_rows' as const;
export const ACTIVE_BOOK_LEGS_SEED = 'active_book_legs' as const;
export const PROOF_SESSION_SEED = 'proof_session' as const;
export const DELTA_STAGE_SEED = 'delta_stage' as const;

export const BOOK_LOCK_UNLOCKED = 0;
export const BOOK_LOCK_PROOF_SESSION = 1;
export const BOOK_LOCK_DELTA_COMMIT = 2;
export const BOOK_LOCK_COMPACT = 3;

export const ISLAND_FLAG_VALID = 1 << 0;
export const ISLAND_FLAG_DIRTY = 1 << 1;
export const ISLAND_FLAG_PENDING = 1 << 2;

export const RESULT_PDA_HOLD_OPEN_HOURS = 72;
export const RESULT_PDA_HOLD_OPEN_SECS = RESULT_PDA_HOLD_OPEN_HOURS * 3600;
export const MAX_APPROVED_NETTING_OPERATORS = 32;
export const PORTFOLIO_MODE_GRIDS = 0;
export const PORTFOLIO_MODE_STREAMING = 1;
export const PORTFOLIO_MODE_HYBRID = 2;

export const NETTING_ROUTE_GROSS_ONLY = 0;
export const NETTING_ROUTE_MODE0_NETTED = 1;
export const NETTING_ROUTE_MODE1_STREAMING = 2;

export const MODE1_LOG_BUF_MAGIC = new Uint8Array([0x4e, 0x52, 0x42, 0x31]); // "NRB1"
export const MODE1_LOG_BUF_HEADER_LEN = 36;
export const PROOF_FALLBACK_TIMEOUT_SECS = 300;
export const PROOF_ABORT_STALE_SECS = 120;

export const FIXED_GRID_CELLS = 83;
export const MMA_MAX_ROUNDS = 5;
export const BOXING_MAX_ROUNDS = 12;
export const MMA_FIGHT_GRID_CELLS = 95;
export const BOXING_FIGHT_GRID_CELLS = 164;
export const TENNIS_GAMES_PERIOD_MIN = 30;
export const TENNIS_GAMES_PERIOD_MAX = 39;

export const FIGHT_WINNER_A = 0;
export const FIGHT_WINNER_B = 1;
export const FIGHT_WINNER_DRAW = 2;
export const FIGHT_METHOD_KO_TKO = 0;
export const FIGHT_METHOD_SUB = 1;
export const FIGHT_METHOD_DECISION = 2;
export const FIGHT_METHOD_DQ_TECH = 3;

export const MAX_2D_MARGIN_CUTS = 16;
export const MAX_2D_TOTAL_CUTS = 16;
export const MAX_1D_CUTS = 64;
export const MAX_1D_CELLS = MAX_1D_CUTS + 1;

export const MAX_BOOK_OPERATORS = 32;
export const MAX_BOOK_ROWS = 65_535;
export const MAX_CACHED_ISLANDS = 128;
export const NO_ISLAND_ID = 0xffff;
export const MAX_ISLAND_ROWS = 256;
export const MAX_STACK_DEPTH = 48;
export const MAX_CLIQUE_GROUPS = 16;
export const FRAC_WEIGHT_DENOM = 10_000;
export const MAX_FRAME_DROPS = 16;
export const MAX_SINGLE_REALLOC_BYTES = 10_240;

export const DELTA_OP_ADD_EXISTING = 0;
export const DELTA_OP_ADD_NEW = 1;
export const DELTA_OP_REMOVE = 2;
export const DELTA_OP_ROLLBACK_EXISTING = 3;
export const DELTA_OP_ROLLBACK_NEW = 4;

export const TREE_OP_SPLIT_MARKET = 0;
export const TREE_OP_LEAF_SUM = 1;
export const TREE_OP_LEAF_CLIQUES = 2;
export const TREE_OP_LEAF_EVENT_GRID = 3;
export const TREE_OP_LEAF_EVENT_STAIRCASE = 4;
export const TREE_OP_LEAF_FIGHT_GRID = 5;
export const TREE_OP_LEAF_GRID_CHUNK = 6;
export const LEAF_CHUNK_KIND_EVENT_GRID = 1;
export const LEAF_CHUNK_KIND_EVENT_STAIRCASE = 2;
export const LEAF_CHUNK_KIND_FIGHT_GRID = 3;
export const MODE1_LOG_MAGIC = new Uint8Array([0x4e, 0x56, 0x31, 0x4c]); // "NV1L"
export const MODE1_LOG_VERSION = 2;
export const MODE1_LOG_HEADER_LEN = 94;
export const MODE1_LOG_ADD_PREFIX_LEN = 96;
export const MODE1_LOG_ROLLBACK_PREFIX_LEN = MODE1_LOG_HEADER_LEN + 32 + 2;

export const TICKET_KIND_SINGLE = 0;
export const TICKET_KIND_PARLAY = 1;
export const TICKET_KIND_NEGATED_PARLAY = 2;

export const DROP_KIND_EVENT_CANCEL = 1;
export const DROP_KIND_MARKET_PUSH = 2;
export const DROP_KIND_MARKET_HALF_LOST = 3;
export const DROP_KIND_LIVE_ROLLBACK = 4;
export const DROP_KIND_MARKET_WIN = 5;

export const BOOK_ROW_FLAG_IS_PARLAY = 1 << 0;
export const BOOK_ROW_FLAG_IS_MULTI_EVENT = 1 << 1;
export const BOOK_ROW_FLAG_IS_NEGATED = 1 << 2;

export const NETTING_MODE_FLAG_SGP_NETTED = 1 << 0;
/** Per-MM aggregator auth / info / RFQ register PDA (`account_mm_info::MM_INFO_SEED`). */
export const MM_INFO_SEED = 'mm_info' as const;
export const MM_INFO_RFQ_LINES = 20 as const;
export const MM_ENCUMBRANCE_PDA_SEED = 'encumbrance' as const;
export const MM_ACCOUNT_CONFIG_SEED = 'config' as const;
export const EVENT_STATE_SEED = 'event_state' as const;
export const MM_MARKET_DATA_PDA_SEED = 'market_data' as const;

/** MM CPI instruction discriminators (shared by `instructions.ts` and `codex.ts`). */
export const MM_GET_QUOTE_IX_DISCRIMINATOR = 120;
export const MM_FILL_BET_QUOTE_IX_DISCRIMINATOR = 121;
export const MM_GET_QUOTE_PARLAY_IX_DISCRIMINATOR = 122;
export const MM_FILL_QUOTE_PARLAY_IX_DISCRIMINATOR = 123;
export const MM_FILL_BET_RFQ_IX_DISCRIMINATOR = 130;
export const MM_FILL_PARLAY_RFQ_IX_DISCRIMINATOR = 131;
export const MM_PULL_LIABILITY_SHORTFALL_IX_DISCRIMINATOR = 132;
export const MM_GET_CASHOUT_QUOTE_IX_DISCRIMINATOR = 140;
export const MM_FILL_CASHOUT_QUOTE_IX_DISCRIMINATOR = 141;
export const MM_GET_CASHOUT_QUOTE_PARLAY_IX_DISCRIMINATOR = 142;
export const MM_FILL_CASHOUT_PARLAY_QUOTE_IX_DISCRIMINATOR = 143;
export const MM_FILL_CASHOUT_RFQ_IX_DISCRIMINATOR = 144;
export const MM_FILL_CASHOUT_PARLAY_RFQ_IX_DISCRIMINATOR = 145;

/** Live cashout delay escrow PDA (`account_cashout_escrow::CASHOUT_ESCROW_SEED`). */
export const CASHOUT_ESCROW_SEED = 'cashout_escrow' as const;
/** Filling-MM single-bet cashout ticket PDA (`account_cashout::CASHOUT_ACCOUNT_SEED`). */
export const CASHOUT_ACCOUNT_SEED = 'cashout' as const;
/** Filling-MM parlay cashout ticket PDA (`account_cashout_parlay::CASHOUT_PARLAY_ACCOUNT_SEED`). */
export const CASHOUT_PARLAY_ACCOUNT_SEED = 'cashout_parlay' as const;
/** Promo issuer PDA (`account_promo_issuer::PROMO_ISSUER_SEED`). */
export const PROMO_ISSUER_SEED = 'promo_issuer' as const;
/** Freebet PDA (`account_freebet::FREEBET_ACCOUNT_SEED`). */
export const FREEBET_ACCOUNT_SEED = 'freebet' as const;
/** Boost PDA (`account_boost::BOOST_ACCOUNT_SEED`). */
export const BOOST_ACCOUNT_SEED = 'boost' as const;
export const PROMO_NONE = 0;
export const PROMO_FREEBET = 1;
export const PROMO_BOOST = 2;
/** `constants::MAX_BOOST_BPS` — maximum odds boost in basis points (300%). */
export const MAX_BOOST_BPS = 30_000;
