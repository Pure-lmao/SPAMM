use pinocchio::Address;

// Cluster-specific values: always exported (single item) so IDE/rust-analyzer never sees
// missing imports. `mainnet` wins when enabled; otherwise `staging`, then `devnet` (including default builds).

pub const ID: Address = if cfg!(all(feature = "staging", not(feature = "mainnet"))) {
   Address::from_str_const("yanoStmikzCUsSNt5womtptWKsGTu2Cf6H1tugkzXo3")
} else {
   Address::from_str_const("yanoV1SiWVpRFErBBGZiYp6LeRPM1X4CrfFKQZ1DU7k")
};

pub const CONFIG_PDA_SEED: &[u8] = b"config";
pub const CONFIG_PDA_BUMP: u8 = if cfg!(all(feature = "staging", not(feature = "mainnet"))) {
   254
   //6wDnN5qzpnBSkzPuhuDuGiVUGi5o4aarNYQtvV1Af5r7 (staging)
} else {
   253
   // DSTzgVRod95quSPxa7PL89GSdBFT9K8FcXxbT2eUbL1A (devnet/mainnet)
};

pub const CONFIG_PDA: Address = Address::derive_address_const(
   &[CONFIG_PDA_SEED],
   Some(CONFIG_PDA_BUMP),
   &ID,
);

pub const MM_LIST_PDA_SEED: &[u8] = b"mm_list";
pub const MM_LIST_BUMP: u8 = if cfg!(all(feature = "staging", not(feature = "mainnet"))) {
   254
   // C151Z6QYJHVPK8htYr4GBauhjzkjX4rkqtRZtdjZjHbR (staging)
} else {
   255
   // 4AtCJG3qPku2ZH74c7qwm1sH5ryUHJV2bW8jbUeEiv1V (devnet/mainnet)
};
pub const MM_LIST_PDA: Address = Address::derive_address_const(
   &[MM_LIST_PDA_SEED],
   Some(MM_LIST_BUMP),
   &ID,
);

pub const ADDRESS_LEN: usize = core::mem::size_of::<Address>();
pub const U32_LEN: usize = core::mem::size_of::<u32>();
pub const U64_LEN: usize = core::mem::size_of::<u64>();

pub const MAX_NUMBER_OF_MMS: usize = 5;

/// Max MMs per `get_quote_proxy` / `get_parlay_quote_proxy` (quote-only; larger than fill cap).
pub const MAX_NUMBER_OF_MMS_PROXY: usize = 20;

/// Max SPL token sub-instructions in one `settle_bet` CPI batch (tight bound):
/// 5 fillers × (1 enc→user + 1 bet→…) + bet→user (stake) + bet→user (dust) + ATA close = 13.
pub const SETTLE_BET_TOKEN_BATCH_IX_CAP: usize = 13;

/// Flattened CPI account slots for that batch (`Transfer` / `CloseAccount` each use 3 accounts).
pub const SETTLE_BET_TOKEN_BATCH_CPI_ACCOUNTS: usize = SETTLE_BET_TOKEN_BATCH_IX_CAP * 3;

/// Max SPL token sub-instructions in `settle_parlay` batch CPI.
pub const SETTLE_PARLAY_TOKEN_BATCH_IX_CAP: usize = 8;

/// Flattened CPI account slots for `settle_parlay` batch (`Transfer` / `CloseAccount` each use 3 accounts).
pub const SETTLE_PARLAY_TOKEN_BATCH_CPI_ACCOUNTS: usize = SETTLE_PARLAY_TOKEN_BATCH_IX_CAP * 3;

/// Max `Transfer::DATA_LEN` / `CloseAccount::DATA_LEN` in batch is 9; use 9 for buffer sizing.
pub const SETTLE_TOKEN_BATCH_MAX_INNER_DATA: usize = 9;

/// Max SPL token sub-instructions in `safe_close_ata` (optional transfer + close).
pub const SAFE_CLOSE_ATA_BATCH_IX_CAP: usize = 2;

/// Flattened CPI account slots for `safe_close_ata` batch.
pub const SAFE_CLOSE_ATA_BATCH_CPI_ACCOUNTS: usize = SAFE_CLOSE_ATA_BATCH_IX_CAP * 3;

/// Max legs for auction fill / cashout / get-quote (per-leg market + event PDAs).
pub const MAX_PARLAY_LEGS: usize = 20;

/// Max legs for RFQ fill / cashout, signed messages, and RFQ-created bet PDAs.
pub const MAX_RFQ_PARLAY_LEGS: usize = 40;

/// `user` + `frontend` + `clock` + `config` + 2 accounts per leg.
pub const MAX_PARLAY_QUOTE_CPI_ACCOUNTS: usize = 4 + 2 * MAX_PARLAY_LEGS;

pub const ODDS_SCALE: u128 = 10000;

/// Upper bound on `ConfigPdaData::live_cashout_delay` (1 hour).
pub const MAX_LIVE_CASHOUT_DELAY: u32 = 3600;

/// Default live rollback bucket size (5 minutes -> 5-10 min unconditional rollback window).
pub const DEFAULT_LIVE_ROLLBACK_BUCKET_SECS: u32 = 300;

/// Upper bound on `ConfigPdaData::live_rollback_bucket_secs` (1 hour).
pub const MAX_LIVE_ROLLBACK_BUCKET_SECS: u32 = 3600;

/// Smallest accepted SPL mint decimals. `0` cannot represent 0.1 of a token.
pub const MIN_MINT_DECIMALS: u8 = 1;

/// Largest accepted SPL mint decimals. If this changes, update `min_amount_for_decimals` in `account_verify.rs`.
pub const MAX_MINT_DECIMALS: u8 = 10;

/// CPI account slots for an RFQ-sized parlay quote (`4 + 2 * MAX_RFQ_PARLAY_LEGS`).
pub const MAX_RFQ_PARLAY_QUOTE_CPI_ACCOUNTS: usize = 4 + 2 * MAX_RFQ_PARLAY_LEGS;

/// Max MM program ids on a freebet whitelist (`num_mms == 0` means any MM).
pub const MAX_PROMO_ALLOWED_MMS: usize = 10;

/// Max market operators on a freebet whitelist (`num_operators == 0` means any operator).
pub const MAX_PROMO_ALLOWED_OPERATORS: usize = 5;

/// Push / Cancelled / RolledBack / half-grade freebet reinstatement window: 3 days
pub const FREEBET_REINSTATE_SECS: u32 = 3 * 24 * 60 * 60;

/// Hold-open cooldown before `config.authority` may close an immutable Result PDA.
pub const RESULT_PDA_HOLD_OPEN_HOURS: u32 = 72;
pub const RESULT_PDA_HOLD_OPEN_SECS: u32 = RESULT_PDA_HOLD_OPEN_HOURS * 3600;

/// Max operators approved for netting on `ConfigPdaData`.
pub const MAX_APPROVED_NETTING_OPERATORS: usize = 32;

/// Seconds after `last_verified_ts` before permissionless Mode 1 proof fallback opens.
pub const PROOF_FALLBACK_TIMEOUT_SECS: u32 = 300;

/// Seconds after proof session start before anyone may abort a stale session.
pub const PROOF_ABORT_STALE_SECS: u32 = 120;

/// RFQ signed-message network domain values (first byte of canonical quote messages; kind is second).
pub const RFQ_NETWORK_MAINNET: u8 = 1;
pub const RFQ_NETWORK_DEVNET: u8 = 2;
pub const RFQ_NETWORK_LOCAL: u8 = 3;

/// Baked into RFQ ed25519 messages so a quote from another cluster cannot verify here.
pub const RFQ_NETWORK_DOMAIN: u8 = if cfg!(feature = "mainnet") {
   RFQ_NETWORK_MAINNET
} else {
   RFQ_NETWORK_DEVNET
};

