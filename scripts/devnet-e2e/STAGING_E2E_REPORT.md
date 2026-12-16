# Staging Devnet E2E Test Report & Diary

**Aggregator (staging):** `yanoStmikzCUsSNt5womtptWKsGTu2Cf6H1tugkzXo3`  
**Market Maker:** `DUMBu4faqgx9KJWKAp8xRzKMiHEcBUvuH7pMkvMneMTt`  
**USDC Mint (devnet):** `Gh9ZwEmdLJ8DscKNTkTqPbNwLNNBjuSzaG9Vp2KGtKJr`

---

## 1. Initial Inspection & SDK / Client Fixes

### Findings
1. **Unclosed JSDoc comment in `aggregator/sdk/ts/src/helpers/encoding.ts`:**
   - Line 68 had an unclosed `/**` comment that swallowed `export function getEventGameState(...)` up to the next `/** ... */` at line 80.
   - `tsc --noEmit` did not catch this because `getEventGameState` wasn't imported internally in the SDK, but importing it from `scripts/devnet-e2e/01_check_setup.ts` immediately threw `SyntaxError: Export named 'getEventGameState' not found`.
   - **Fix:** Closed/removed the stray `/**` and imported `type EventGameState` in `aggregator/sdk/ts/src/helpers/encoding.ts`.

2. **Staging network not wired into `aggregator/sdk/ts`:**
   - `aggregator/sdk/ts/src/network.ts` already defined `NETWORK_CONFIGS.staging` (`STAGING_AGGREGATOR_PROGRAM_ID`, `STAGING_CONFIG_PDA`, `STAGING_MM_LIST_PDA`, `RFQ_NETWORK_DEVNET`), **but** `helpers/pdas.ts`, `readers.ts`, and all 11 instruction builders in `instructions/*.ts` hardcoded `AGGREGATOR_PROGRAM_ID` (`yanoV1Si...`) instead of reading from `network.ts`.
   - **DX Note:** Having `network.ts` presets that aren't actually respected by PDA helpers, readers, or instruction builders is a trap—everything silently targets `yanoV1Si...` unless wired in.
   - **Fix:** Added `setActiveNetwork(network)`, `getActiveNetwork()`, and `getAggregatorProgramId()` (also reading `SPAMM_NETWORK` env var when in Node/Bun) in `aggregator/sdk/ts/src/network.ts`, and updated `helpers/pdas.ts`, `readers.ts`, and `instructions/*.ts` to call `getAggregatorProgramId()`. `tsc --noEmit` passes on both `aggregator/sdk/ts` and `market_maker/sdk/ts`.

3. **Environment & RPC config in `aggregator/client/txSend.ts`:**
   - `aggregator/client/.env` sets `CHAINSTACK_URL = api.mainnet.solana.com` while also setting `SOLANA_RPC_URL` to Helius devnet. `aggregator/client/txSend.ts` reads `CHAINSTACK_URL` first, which would hit mainnet if run directly without overriding.
   - `scripts/devnet-e2e/common.ts` uses `SOLANA_RPC_URL` from `market_maker/backend/.env` / `aggregator/client/.env` (Alchemy/Helius devnet), which works cleanly.

### Initial Devnet State (`01_check_setup.ts`)
- `routerAdmin`: `YRaUthm33xMBRRUNBpuRN8w8XqEmrufHKok9iSGTC5U` (3.0815 SOL)
- `marketOperator`: `YLmoSQiCt8UmM6f29DorWCx2CPqwij5XiFuWt38MnP8` (2.0450 SOL)
- `user`: `91TJhqkbsKr4MJU6keTMaxuN9oEogAqHzYw3z9DZXQPe` (0.7862 SOL, 73,628.519736 USDC)
- `mmAdmin`: `BqQKZKbnYMpmQEtoCjvaDVTdhfpbaCQuBiSngNKu6YQW` (90.2861 SOL, 100,000,000 USDC)
- Staging Aggregator `config` (`6wDnN5qzpnBSkzPuhuDuGiVUGi5o4aarNYQtvV1Af5r7`) and `mm_list` (`C151Z6QYJHVPK8htYr4GBauhjzkjX4rkqtRZtdjZjHbR`): **Not created yet**.
- Market Maker `DUMBu4faqgx9KJWKAp8xRzKMiHEcBUvuH7pMkvMneMTt`: `MM config` already initialized (`admin: BqQK...`, `rfqSigner: BqQK...`), `MM token ATA` has `5,265.483122 USDC`, `MM encumbrance` / `MM liability ATA` / `MM info PDA` under staging aggregator: **Not created yet**.

---

## 2. Aggregator & Market Maker Setup (`01b_setup_aggregator_and_mm.ts`)

### Succeeded
- `initProgram` on staging aggregator `yanoStmikzCUsSNt5womtptWKsGTu2Cf6H1tugkzXo3`: tx `215xdSfnGW6z5pMTP3obF87TghpxCy1ezszAAVqXMtUubDikPJGjb8uJB6AFN9xY4Vh9GijnRAm9FtBCB8eSxGyn`
- `changeConfigStatus(1)` + `setNettingOperatorApproved(YLmoSQiCt8UmM6f29DorWCx2CPqwij5XiFuWt38MnP8, true)`: tx `57nBPSg2xqF53H52sUhX4QPQNbhBxrhD8MhShEJFg7hcxvEiee4b1Bf9QHT1jsQuiy8MqTZ435UPpmih8vAyaSiq`
- `registerMm(DUMBu4faqgx9KJWKAp8xRzKMiHEcBUvuH7pMkvMneMTt)`: tx `2PSr2dowk1cPeGj9WiKArAy2Qsjrezijn16WfWGGGV1CNhLLpR4FWASvMV9d9Cb2sWHiVVjVG3au9pGX1v7kbVqw`
- `initMmMintVault` for USDC (`Gh9ZwEmdLJ8DscKNTkTqPbNwLNNBjuSzaG9Vp2KGtKJr`): tx `581C3JhTHr7qpcieRyfu3LTyvzPNov6kLkmMoZxQqGvdbYV7fvbn9Sk9i2APk6trGmHWkNM845s4m8gs7mFtBWeE`
- `setMmBlacklist(DUMBu4..., false)`: tx `53ajTFd8yix8URUPoj1rGd8TuiAETN5gwsL7Z86xTrpFCCEzv43jjv6iXxAbRha3CdSjJH89fYem2trdNV7VizMM`

### DX / API Notes
- `register_mm` initializes `mm_info_pda` with `blacklisted = 1`, so an MM cannot fill bets until `routerAdmin` calls `set_mm_blacklist(mm, false)`. Because staging is built without `feature = "log"`, `fill_bet` silently skips the blacklisted MM and only logs `fill_bet: no quotes were filled`, which is confusing to debug.

---

## 3. Mode 0 Market Seeding (`02_seed_mode0_markets.ts`)

### Succeeded
- Seeded **Event A** (Soccer `sport=1, league=999, event=17974324541`, `FixedScorelineGrid`) + **Event B** (Basketball `sport=4, league=999, event=17974324542`, `Separate1DStaircases`), Mode 0 netting accounts, and 6 markets (`A1..A4`, `B1..B2`).
- `getGetQuoteProxyIx` succeeded and returned `{ maxAmount: 1000000n, oddsScaled: 20000n }` for `A1` side 0.

---

## 4. Mode 0 Bet Placement Blocker (`03_test_mode0_netting.ts`)

### Issue Found — Program Build Mismatch (`DUMBu4...` vs `yanoSt...`)
When running `03_test_mode0_netting.ts`, `fill_bet` successfully CPI'd into `DUMBu4faqgx9KJWKAp8xRzKMiHEcBUvuH7pMkvMneMTt` for `get_quote` (`max_amount: 2000000, odds_scaled: 20000`), and then CPI'd into `DUMBu4...` for `fill_bet_quote`, which failed with:

```
Program log: verify_invoked_via_aggregator: mm_info pda must be owned by aggregator
Program DUMBu4faqgx9KJWKAp8xRzKMiHEcBUvuH7pMkvMneMTt failed: Invalid account owner
```

**Root Cause:**
In `market_maker/program/Cargo.toml`, `spamm_aggregator` is imported with `default-features = false`, and `market_maker/program/Cargo.toml` has no `staging` feature (e.g. `staging = ["spamm_aggregator/staging"]`). As a result, `DUMBu4faqgx9KJWKAp8xRzKMiHEcBUvuH7pMkvMneMTt` was compiled with `spamm_aggregator::constants::ID == yanoV1SiWVpRFErBBGZiYp6LeRPM1X4CrfFKQZ1DU7k` (devnet/mainnet) instead of `yanoStmikzCUsSNt5womtptWKsGTu2Cf6H1tugkzXo3` (staging). When the staging aggregator passes its own `mm_info` PDA (owned by `yanoSt...`), `verify_invoked_via_aggregator` rejects it with `InvalidAccountOwner`.

**Suggested Fix:**
1. Add `staging = ["spamm_aggregator/staging"]` to `market_maker/program/Cargo.toml` `[features]`.
2. Rebuild and redeploy `spamm_market_maker` (`DUMBu4faqgx9KJWKAp8xRzKMiHEcBUvuH7pMkvMneMTt`) with `--features staging` (or deploy a staging MM instance).
3. Also note for later (Mode 1): `portfolio_prover/Cargo.toml` will similarly need `staging = ["spamm_aggregator/staging"]` in `[features]`.

### Mode 0 Resolution & Results (`03_test_mode0_netting.ts` & `04_test_mode0_grade_settle.ts`)
- **Redeploy confirmed:** `DUMBu4faqgx9KJWKAp8xRzKMiHEcBUvuH7pMkvMneMTt` redeployed with `--features staging`.
- **Important nuance discovered in Mode 0 encumbrance accounting:**
  - `fill_bet` initializes `encumbrance` on the first bet to the **full payout** (`stake + reservedProfit`, e.g. `4.0 USDC` for 2 USDC @ 2.0x), matching `netA.peakLiability = 4.0 USDC` (2 USDC user stake into `mmLiabilityAta` + 2 USDC MM profit into `mmLiabilityAta`).
  - On **Bet 2** (opposing 1X2 Away: 2 USDC @ 3.8x = 7.6 USDC payout), `FixedScorelineGrid` netted it against Bet 1: `netA.peakLiability` rose from `4.0` to `7.6 USDC` (+3.6 USDC instead of +7.6 USDC). The user sent 2 USDC, so the MM only had to lock **1.6 USDC** (instead of 5.6 USDC!).
  - **Bet 3** (Soccer Player Prop `mkt=1000, player=1`): 1 USDC @ 1.8x = 1.8 USDC payout; graded via `MarketResultPda`, did not net in `FixedScorelineGrid` (+1.8 USDC encumbrance, MM locked 0.8 USDC).
  - **Bet 4** (2-leg Parlay: `A2` Soccer `mkt=12` + `B1` Basketball `mkt=0`): 1 USDC @ 1.9 × 1.9 = 3.61x (3.61 USDC payout; +3.61 USDC encumbrance, MM locked 2.61 USDC).
- **Grading & Settlement (`04_test_mode0_grade_settle.ts`):**
  - Posted `EventResultPda` for Event A (`3-1`) and Event B (`105-98`), and `MarketResultPda` for `A2` (`mkt=12`, `side=0`) and `A4` (`mkt=1000, player=1`, `side=0`).
  - **Note on `mkt=12`:** Soccer `mkt=12` routes to `MarketResultPda` (not `EventResultPda`). Passing `EventResultPda` to `apply_results_to_parlay` for `mkt=12` failed with `InvalidAccountData`; switching leg 0 to `MarketResultPda` succeeded (`parlay.result = Won`).
  - Settled all 4 bets: Bet 1 (+4.0 USDC), Bet 2 (0 USDC, lost), Bet 3 (+1.8 USDC), Parlay (+3.61 USDC). All bet PDAs closed.
  - Post-settlement: `encumbrance === 0`, and `mmLiabilityAta` held `3.600000 USDC` (the MM's retained profit from netted Bet 2). Withdrew `3.6 USDC` via `getWithdrawFromLiabilityAccountIx` (note: `amount` is the **first** argument in the SDK!) and closed both Mode 0 netting PDAs.

---

## 5. Mode 1 Setup & Simple Opposing Bets (`05_setup_mode1.ts` & `06_test_mode1_simple.ts`)

### Setup (`05_setup_mode1.ts`)
- Switched `(DUMBu4..., USDC)` vault from `portfolioMode = 0` to `portfolioMode = 1` via `getSetVaultPortfolioModeIx`.
- Created and grew `ActiveBookRowsPda` and `ActiveBookLegsPda` (`4096` bytes each) via `getGrowActiveBookIx`.
- Seeded **Event C** (Basketball) and **Event D** (Soccer) with 6 markets (`C1..C3`, `D1..D3`).

### Simple Opposing Bets (`06_test_mode1_simple.ts`)
- **Bet 1:** C2 (`mkt=199`, AH -0.5/+0.5) Side 0, 10 USDC @ 1.9x -> payout 19 USDC (`encumbrance = 19 USDC`, `openTotalPayout = 19 USDC`, `seq = 1`, MM locked 9 USDC).
- **Bet 2:** C2 Side 1 (opposing), 10 USDC @ 1.9x -> payout 19 USDC (`encumbrance = 38 USDC`, `openTotalPayout = 38 USDC`, `seq = 2`, MM locked another 9 USDC).
- **Prover (`spamm-prover.exe run --once --program-id yanoSt...`):**
  - Proved the two opposing bets net to a max payout of `20.000000 USDC` (the two 10 USDC user stakes; since `19 < 20`, the vault's worst-case liability is bounded by the user stakes—actually wait: max payout on either outcome is 19 USDC, and the prover's `projected_encumbrance` was `20.000000 USDC`, saving `18.000000 USDC`, i.e., **all 18 USDC of MM's locked funds were unlocked!**).
  - Withdrew the `18.000000 USDC` excess from `mmLiabilityAta` back to `mmTokenAta`, leaving the MM with **0 USDC** of its own funds locked while both bets were open.
- **Grading & Settlement:**
  - Posted `EventResultPda` for Event C (`105-98`), settled Bet 1 (+19 USDC to user) and Bet 2 (0 USDC, lost).
  - Re-ran `spamm-prover`: `openTotalPayout === 0`, `encumbrance === 0`, `seq = 4`, `verifiedSeq = 4`.
  - Withdrew remaining `1.000000 USDC` MM profit from `mmLiabilityAta`, leaving `mmLiab === 0`.

### Build / Tooling Note (`portfolio_prover`)
- Added `staging = ["spamm_aggregator/staging"]` to `portfolio_prover/Cargo.toml`.
- Rebuilding `spamm-prover.exe` locally on Windows failed because `cl.exe` / `link.exe` (MSVC Build Tools) are not installed in this environment, **but** the pre-built `portfolio_prover/target/debug/spamm-prover.exe` accepts `--program-id yanoStmikzCUsSNt5womtptWKsGTu2Cf6H1tugkzXo3` at runtime and works cleanly against staging!

---

## 6. Mode 1 Complex Parlays & SGP (`07_test_mode1_parlays_sgp.ts`)

### Test Portfolio (Coupled Event E Basketball + Event F Soccer Island)
1. **S1:** Event E ML Home (`10 USDC @ 1.9` = `19.00 USDC`)
2. **S2:** Event E ML Away (`10 USDC @ 1.9` = `19.00 USDC`) — opposes S1 & P1
3. **S3:** Event F 1X2 Draw (`5 USDC @ 3.8` = `19.00 USDC`) — opposes P2 leg 2 & P3 leg 1
4. **P1 (SGP on E):** E ML Home + E O/U 200.5 Over (`5 USDC @ 3.61` = `18.05 USDC`)
5. **P2 (Cross-Event E+F):** E ML Away + F 1X2 Home (`5 USDC @ 3.8` = `19.00 USDC`)
6. **P3 (SGP on F):** F 1X2 Home + F O/U 2.5 Over (`5 USDC @ 3.8` = `19.00 USDC`)

- **Gross `openTotalPayout`:** `113.050000 USDC` (`40 USDC` user stakes + `73.05 USDC` MM funds).

### Prover & Netting Results
- **RPC-provider tx size note:** `spamm-prover` defaults to `V1_MAX_TX_BYTES = 3800`. While devnet itself supports larger transactions, Alchemy's devnet RPC (`solana-devnet.g.alchemy.com`) rejected a `2288`-byte batch with `-32602: base64 encoded data too large: 2288 bytes (max: encoded/raw 1644/1232)`. Passing `--legacy` (caps at `1180` bytes) worked cleanly in 4 transactions.
- **Netted `encumbrance`:** Reduced from `113.050000 USDC` to **`57.000000 USDC`** (worst-case outcome: E Away + F Home & Over 2.5 = `S2(19) + P2(19) + P3(19)` = `57.00 USDC`), saving **`56.050000 USDC`** (~49.6%).
- Withdrew `56.050000 USDC` excess from `mmLiabilityAta` back to `mmTokenAta` (`tx: 3wmg5aQR...`).

### Grading & Settlement Results
- Posted `EventResultPda` for Event E (`105-98`) and Event F (`2-1`).
- `applyResultsToParlay` graded `P1 = Won`, `P2 = Lost`, `P3 = Won`.
- Settled all 6 bets with exact USDC transfers:
  - `S1`: `+19.000000 USDC`
  - `S2`: `0 USDC` (Lost)
  - `S3`: `0 USDC` (Lost)
  - `P1` (SGP E): `+18.050000 USDC`
  - `P2` (Cross E+F): `0 USDC` (Lost)
  - `P3` (SGP F): `+19.000000 USDC`
- Total paid to user: `56.050000 USDC` out of `57.000000 USDC` in `mmLiabilityAta`, leaving **`0.950000 USDC`** MM profit in `mmLiabilityAta`.
- Post-settlement `spamm-prover` compacted the active book (`compacted: true`), confirming `encumbrance = 0`, `openTotalPayout = 0`, `seq = 20`, `verifiedSeq = 20`.

---

## 7. Summary of Changes & Stepable Scripts

### SDK & Cargo Changes
- [aggregator/sdk/ts/src/helpers/encoding.ts](file:///c:/Users/euanp/Documents/GitHub/SPAMM/aggregator/sdk/ts/src/helpers/encoding.ts): Fixed unclosed JSDoc comment hiding `getEventGameState`.
- [aggregator/sdk/ts/src/network.ts](file:///c:/Users/euanp/Documents/GitHub/SPAMM/aggregator/sdk/ts/src/network.ts), [pdas.ts](file:///c:/Users/euanp/Documents/GitHub/SPAMM/aggregator/sdk/ts/src/helpers/pdas.ts), [readers.ts](file:///c:/Users/euanp/Documents/GitHub/SPAMM/aggregator/sdk/ts/src/readers.ts), and `aggregator/sdk/ts/src/instructions/*.ts`: Wired `setActiveNetwork('staging')` / `getAggregatorProgramId()` so all PDA derivations, readers, and instructions target `yanoStmikzCUsSNt5womtptWKsGTu2Cf6H1tugkzXo3`.
- [portfolio_prover/Cargo.toml](file:///c:/Users/euanp/Documents/GitHub/SPAMM/portfolio_prover/Cargo.toml): Added `staging = ["spamm_aggregator/staging"]` feature.

### Stepable Devnet E2E Scripts (`scripts/devnet-e2e/`)
1. [01_check_setup.ts](file:///c:/Users/euanp/Documents/GitHub/SPAMM/scripts/devnet-e2e/01_check_setup.ts) — Inspect signers, balances, staging aggregator, and MM state.
2. [01b_setup_aggregator_and_mm.ts](file:///c:/Users/euanp/Documents/GitHub/SPAMM/scripts/devnet-e2e/01b_setup_aggregator_and_mm.ts) — Idempotently init aggregator, approve operator, register & unblacklist MM, init USDC vault.
3. [02_seed_mode0_markets.ts](file:///c:/Users/euanp/Documents/GitHub/SPAMM/scripts/devnet-e2e/02_seed_mode0_markets.ts) — Seed Mode 0 events, netting accounts, and markets (persisted to `staging_state.json`).
4. [03_test_mode0_netting.ts](file:///c:/Users/euanp/Documents/GitHub/SPAMM/scripts/devnet-e2e/03_test_mode0_netting.ts) — Place Mode 0 singles & parlay, verify `FixedScorelineGrid` netting & USDC flows.
5. [04_test_mode0_grade_settle.ts](file:///c:/Users/euanp/Documents/GitHub/SPAMM/scripts/devnet-e2e/04_test_mode0_grade_settle.ts) — Post results, `applyResultsToParlay`, settle Mode 0 bets, withdraw profit, close netting accounts.
6. [05_setup_mode1.ts](file:///c:/Users/euanp/Documents/GitHub/SPAMM/scripts/devnet-e2e/05_setup_mode1.ts) — Switch vault to `portfolioMode = 1`, grow ActiveBook PDAs, seed Mode 1 markets.
7. [06_test_mode1_simple.ts](file:///c:/Users/euanp/Documents/GitHub/SPAMM/scripts/devnet-e2e/06_test_mode1_simple.ts) — Test 2 opposing 10 USDC @ 1.9x bets, run `spamm-prover`, withdraw all 18 USDC MM collateral, grade & settle.
8. [07_test_mode1_parlays_sgp.ts](file:///c:/Users/euanp/Documents/GitHub/SPAMM/scripts/devnet-e2e/07_test_mode1_parlays_sgp.ts) — Test coupled 6-bet island (singles + 2 SGPs + cross-event parlay), run `spamm-prover`, withdraw 56.05 USDC excess, grade & settle.

---

## 8. Follow-up Fixes & V1 Transaction Verification

### 1. `spamm-prover` V1 Transactions (`portfolio_prover/Cargo.toml` & `portfolio_prover/src/runner.rs`)
- **Root Cause Fixed:** `portfolio_prover` previously depended on `solana-transaction = "3"` (which only supports Legacy and V0 messages) and called `Transaction::new_signed_with_payer`, sending legacy transactions despite packing up to `V1_MAX_TX_BYTES`.
- **Fix:**
  - Upgraded `solana-message`, `solana-transaction`, `solana-pubkey`, `solana-instruction`, `solana-rpc-client`, `solana-rpc-client-api`, and `solana-transaction-status-client-types` to `4.x` in [portfolio_prover/Cargo.toml](file:///c:/Users/euanp/Documents/GitHub/SPAMM/portfolio_prover/Cargo.toml).
  - Updated [runner.rs](file:///c:/Users/euanp/Documents/GitHub/SPAMM/portfolio_prover/src/runner.rs#L1028-L1072): added `V1_PACKET_DATA_SIZE = 4_096` (`V1_MAX_TX_BYTES = 3_950`), and when `cfg.max_tx_bytes > LEGACY_MAX_TX_BYTES`, `send_and_confirm_batch` compiles a `v1::Message::try_compile_with_config` with `v1::TransactionConfig::empty().with_compute_unit_limit(cu_limit).with_loaded_accounts_data_size_limit(64 * 1024 * 1024)` (and optional `.with_priority_fee(...)`) and wraps it in `VersionedTransaction::try_new(VersionedMessage::V1(msg), &[payer])`.
  - Note: V1 `TransactionConfig` defaults `loaded_accounts_data_size_limit` to `0` when omitted, so `64 * 1024 * 1024` must be set explicitly.
- **Devnet Verification (`07_test_mode1_parlays_sgp.ts` without `--legacy`):**
  - Rebuilt `spamm-prover.exe` with `--features staging` and re-ran `07_test_mode1_parlays_sgp.ts`.
  - `spamm-prover` proved the 6-bet coupled island in **2 V1 transactions** (`encumbrance`: `113.05 USDC -> 57.00 USDC`, `56.05 USDC` saved), withdrew excess, graded & settled all 6 bets, and compacted the book (`encumbrance = 0`, `openTotalPayout = 0`, `seq = 32`, `verifiedSeq = 32`).

### 2. `getWithdrawFromLiabilityAccountIx` Parameter Order
- Updated [admin.ts](file:///c:/Users/euanp/Documents/GitHub/SPAMM/aggregator/sdk/ts/src/instructions/admin.ts#L373-L378) and its JSDoc to `(mmAdmin, mmProgram, mint, amount)` to match every other instruction builder in `admin.ts`.
- Updated all callers in [dispatch.ts](file:///c:/Users/euanp/Documents/GitHub/SPAMM/aggregator/sdk/ts/src/instructions/dispatch.ts#L866), [market_maker/client/admin.ts](file:///c:/Users/euanp/Documents/GitHub/SPAMM/market_maker/client/admin.ts#L272), [04_test_mode0_grade_settle.ts](file:///c:/Users/euanp/Documents/GitHub/SPAMM/scripts/devnet-e2e/04_test_mode0_grade_settle.ts), [06_test_mode1_simple.ts](file:///c:/Users/euanp/Documents/GitHub/SPAMM/scripts/devnet-e2e/06_test_mode1_simple.ts), and [07_test_mode1_parlays_sgp.ts](file:///c:/Users/euanp/Documents/GitHub/SPAMM/scripts/devnet-e2e/07_test_mode1_parlays_sgp.ts). Both TS SDKs pass `tsc --noEmit`.

### 3. Market ID Ranges & Scripts (`id-system.md` & `scripts/devnet-e2e/`)
- Clarified in [id-system.md](file:///c:/Users/euanp/Documents/GitHub/SPAMM/docs/reference/id-system.md#L112-L140) that Soccer always uses quarter-line ranges (`51..=99` for O/U and `300..=499` for AH spreads), while non-quarterball sports (Basketball, Baseball, NFL, etc.) use half-line ranges (`100..=299` for spreads and `1000..=1999` for O/U).
- Updated [02_seed_mode0_markets.ts](file:///c:/Users/euanp/Documents/GitHub/SPAMM/scripts/devnet-e2e/02_seed_mode0_markets.ts) labels so `mkt=12` / `mkt=10` are explicitly labeled as `MarketResult`-settled margin/outright markets, and updated Soccer markets in [05_setup_mode1.ts](file:///c:/Users/euanp/Documents/GitHub/SPAMM/scripts/devnet-e2e/05_setup_mode1.ts) (`398` AH, `60` O/U 2.5) and [07_test_mode1_parlays_sgp.ts](file:///c:/Users/euanp/Documents/GitHub/SPAMM/scripts/devnet-e2e/07_test_mode1_parlays_sgp.ts) (`60` O/U 2.5).
