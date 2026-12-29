# SPAMM — System Overview (for Contributors & AI Agents)

High-level architectural map of how the **SPAMM Aggregator**, **SPAMM Market Makers**, **TypeScript SDK**, **Mode 1 Prover**, and **Lean 4 Proofs** fit together. Read this first before diving into individual files.

| Doc | Use for |
| --- | --- |
| [`README.md`](README.md) | Landing page, roles, quickstart, build & test commands |
| [`docs/index.md`](docs/index.md) | Full reference & tutorial hub |
| [`docs/reference/mm-cpi-spec.md`](docs/reference/mm-cpi-spec.md) | `MUST` SPAMM MM CPI contract (discriminators `100..=150`) |
| [`docs/reference/instructions.md`](docs/reference/instructions.md) | All 87 aggregator instruction account tables & wire payloads |
| [`docs/reference/accounts.md`](docs/reference/accounts.md) | Exact PDA byte layouts & sizes |
| [`docs/reference/mode1-wire-spec.md`](docs/reference/mode1-wire-spec.md) | `NV1L` v2, `NRB1` ring buffer, `DeltaOp`, `TreeOp` wire spec |
| [`Netting-Explainer.md`](Netting-Explainer.md) | Solvency mental model, Mode 0/1/2 mechanics, custom solver guide |
| [`portfolio_prover/README.md`](portfolio_prover/README.md) | Standalone Mode 1 prover architecture & extension guide |
| [`docs/reference/id-system.md`](docs/reference/id-system.md) | `EventId` / `MarketId` / `mkt` / period / side encoding |
| [`Why-SPAMMs.md`](Why-SPAMMs.md) | Product motivation |

Programs are **Pinocchio** (`no_std`), not Anchor. TypeScript clients use **`@solana/kit`**, never `@solana/web3.js`.

---

## Core Idea

SPAMMs are Solana programs that **quote sports bets**. The **aggregator** routes fills, custodies **MM liability** (encumbrance PDA → liability ATA), verifies netting proofs, and settles. Each `MarketId` embeds a **market operator** who posts write-once **Result PDAs** (`EventResultPda` for score/fight-derived markets, `MarketResultPda` for player props/non-score markets) and append-only `EventSeqPda` live cutoffs; aggregator config `authority` is fallback only. Tickets evaluate deterministically against those Result PDAs on settle.

| Path | Competition | Authenticity |
| --- | --- | --- |
| **Auction** | Re-`get_quote` on-chain; fill best odds first (singles ≤5 MMs; parlays **1** MM) | Quote **return data** from `get_quote`; aggregator re-quotes at fill |
| **RFQ** | Off-chain signed firm quote; one MM (singles, parlays, **negated parlays**, cashouts) | **ed25519** vs on-chain `rfq_signer` + per-offer **`maker_salt`** consumed into `mm_info` |

Also: **negated parlays** (`is_negated = true`, bettor wins if *any* leg loses; any void/push/cancel/half/rollback voids to stake; routes straight to Mode 1 in Mode 1/2 vaults), **cashout** (novate a stake slice to a filling MM, with instant pregame self-fill unwind), **freebets** (issuer ATA funds stake; profit to user / stake back to issuer on win), and **boosts** (user pays stake; issuer ATA pays extra profit on a win).

Outer fill/quote transactions may pass a **`frontend`** account with two intentional modes:
1. **Unsigned (`!is_signer`):** Vanity frontend bet tagging/tracking on `BetAccountHeader.frontend` / `ParlayBetAccountHeader.frontend` — lets any frontend tag bets for attribution/tracking even when it does not act as `feepayer`. The aggregator passes `SYSTEM_ID` as the placeholder to MM CPIs so unsigned frontends cannot spoof partner signals to MMs.
2. **Signed (`is_signer`):** Authenticated server-signer signal forwarded to MMs in quote/fill CPIs, allowing MMs to identify partner frontends and optionally offer more favourable pricing/flow under a commercial arrangement.

---

## Mental Model

User stake and MM profit collateral pool in the filling MM's **liability ATA** (authority = aggregator **encumbrance PDA**). Because the stake is already in the vault, the MM only tops up the shortfall, and encumbrance is measured in total payout (`stake + profit`). Winners and refunds are paid from that ATA; a losing settle moves no tokens and reduces encumbrance by `0` (preserving settlement-order solvency). Token accounts owned by a program PDA must be that owner's canonical ATA.

Each `(mm, mint)` vault selects one of **three** netting modes (`portfolio_mode`):
- **Mode 0 (`PORTFOLIO_MODE_GRIDS = 0`):** Instant per-`(event, period)` `FixedScorelineGrid`, `Dynamic2DStaircase`, `Separate1DStaircases`, or `FightGrid` for singles & SGPs (zero off-chain infra).
- **Mode 1 (`PORTFOLIO_MODE_STREAMING = 1`):** Whole-portfolio streaming DFS proofs over `ActiveBookRowsPda` + `ActiveBookLegsPda` + `ProofSessionPda` covering multi-game parlays, negated parlays, SGPs, props, and singles, with optional `NRB1` ring buffer on `MmEncumbrancePda`, incremental island caching (`rows_hash`), and 1.4M CU-safe chunking.
- **Mode 2 (`PORTFOLIO_MODE_HYBRID = 2`):** Per-ticket routing (`encumbrance_mode0 + encumbrance_mode1`). Eligible singles/SGPs enter Mode 0 immediately unless the game's `NettingPda` has `route_new_to_mode1 = 1` (`set_netting_route_freeze`); multi-game parlays, negated parlays, and frozen games route to Mode 1. Existing tickets can migrate live between Mode 0 and Mode 1 via `migrate_{bet,parlay}_mode{0_to_1,1_to_0}` (`156–159`).

---

## Repo Map

| Path | Role |
| --- | --- |
| `aggregator/program` | Aggregator. Router: `lib.rs` → `instructions/mod.rs`. Thematic `instructions/{admin,cashout,fill,grading,netting,portfolio,promo,proxy,settle}/` and `state/{core,grading,ix,mm_cpi,netting,promo,tickets}/`. Shared: `helpers/`. |
| `aggregator/sdk/ts` | `@solana/kit` SDK: codecs, ix builders, PDAs, RFQ builders/verifiers, account readers, errors |
| `portfolio_prover/` | Standalone Rust Mode 1 prover (`spamm-prover`): `NRB1` + `emit_mode1_log` indexer, `BookMirror`, island solver (`LeafGridChunk`, island caching), CU/wire tx packer |
| `formal/Solvency.lean` | Standalone Lean 4 formal solvency proofs (Mode 0, Mode 1 DFS, `#2A` catch-up, Mode 2 migration, cached islands `rows_hash`, half-atom rounding, settlement order) |
| `template_market_maker_rfq/` | RFQ-only Pinocchio SPAMM template + TS SDK |
| `template_market_maker_pinocchio/` | Clean Pinocchio SPAMM template + TS SDK (recommended for new MMs) |
| `template_market_maker_anchor/` | Anchor port of the template (heavier CU; illustrative) |
| `market_maker/program` | Legacy example SPAMM used by Mollusk tests |
| `docs/` | Protocol reference specs (`docs/reference/`) and tutorials (`docs/tutorials/`) |
| `.agents/rules/mollusk-tests.md` | How to `cargo build-sbf` and run Mollusk tests |

---

## Actors (Trust in One Line)

| Actor | Trust |
| --- | --- |
| Aggregator authority | Pause, blacklist/unblacklist MMs, deregister, approve netting operators, grade/rollback fallback (no on-chain delinquency timelock) |
| Market operator | Honest grades and live `EventSeqPda` cutoffs on markets bearing their pubkey in `MarketId` |
| MM admin / `rfq_signer` | Odds quality / firm RFQ — **not** custody of user stake; Mode 1 prover is completely untrusted |
| Feepayer | Rent for bet/cashout PDAs; returned on close |
| Promo issuer | Funds freebet stake at fill and boost profit at a winning settle; optional MM + operator whitelists |

**Re-quote at fill time** makes spoofing build-time auction quotes pointless. RFQ parlays trust the **signed message** (no per-leg PDAs). Each market settles in the classic SPL `mint` on its `MarketId` (1–10 decimals). `RFQ_NETWORK_DOMAIN` is baked in `constants.rs`. Program ID: `yanoV1SiWVpRFErBBGZiYp6LeRPM1X4CrfFKQZ1DU7k`.

---

## Identifiers (Sketch — Details in [`docs/reference/id-system.md`](docs/reference/id-system.md))

- **`EventId`**: `event: u64` + `league: u16` + `sport: u8` (`Sport` in `state/ids.rs`, 11 B).
- **`MarketId`**: `EventId` + `player: u64` + `mkt: u16` + `period: u8` + **`operator: Address`** + **`mint: Address`** (86 B). Market-data PDA seeds are `body (22 B), operator, mint`. Minimum stake/filler slice is `10^(decimals - 1)`. Parlay legs must share one mint.
- **Event state** (MM PDA `["event_state", event_id]`): `sequence: u16` (`0` = uninit, `1` = pregame, `≥2` = live) + 8-byte `EventGameState`.
- **Odds**: `ODDS_SCALE = 10_000`. Profit = `amount * (odds - scale) / scale`. Standard parlay ticket odds = product of **positive** leg odds (`0` = SGP companion). Negated parlays enforce `leg.odds_scaled == 0` on all legs.
- **`bet_id`**: user `u64`. Seeds `["bet" | "parlay", user, bet_id_le]`.

---

## Accounts at a Glance

**Aggregator-owned** (discs **0–99**; full layouts in [`docs/reference/accounts.md`](docs/reference/accounts.md)):
- `config` `["config"]` (disc `4`, 1,067 B): `live_cashout_delay`, `live_rollback_bucket_secs`, up to 32 approved netting operators.
- `mm_list` `["mm_list"]` (disc `3`), `mm_info` `["mm_info", mm]` (disc `13`, **356 B**: 36 B header w/ `mm_program: Address` + 20 × 16 B `RfqRegisterLine` with `u64` expiry/salt).
- `mm_encumbrance` `["encumbrance", mm, mint]` (disc `5`, **271 B** w/ `mm_token_account` + `mm_liability_ata` + optional trailing `NRB1` ring buffer at `271..307`): `encumbrance_mode0`, `encumbrance_mode1`, `open_cashout_tickets`, `portfolio_mode` (`0`/`1`/`2`), Mode 1 rolling `seq` / `log_hash` / `open_total_payout_mode1` / `cum_payout_added` / `cum_payouts_paid` / `post_snap_unverified_loss_released` + snapshot & `verified_seq` checkpoints (`u64` timestamps).
- `bet` (disc `1`, header **272 B** + `BetFiller` 61 B each w/ `netting_route` + `mode1_fill_seq`), `parlay` (disc `2`, header **232 B** w/ `is_negated` + `mode1_fill_seq` + `has_live_escrow`), `cashout_escrow` (disc `7`, **211 B** w/ `escrow_ata`), `cashout` (disc `8`, header **265 B**), `cashout_parlay` (disc `9`, header **215 B** w/ `has_live_escrow`).
- Mode 0 `netting` `["netting", mm, event, period, operator, mint]` (disc `6`, 24 B `NettingCommonHeader` w/ `route_new_to_mode1`: Kind `1` `FixedScorelineGrid`, Kind `2` `Dynamic2DStaircase`, Kind `3` `Separate1DStaircases`, Kind `4` `FightGrid`).
- Promo `promo_issuer` (`10`), `freebet` (`11`), `boost` (`12`).
- Grading: `event_result` (`14`, 15 B), `market_result` (`15`, 12 B), `event_seq` (`16`, 12 B header + 10 B entries).
- Mode 1: `active_book_rows` (`17`, **7,261 B** header = 1,117 B prefix w/ `operators[32]` + 128 × 48 B `CachedIsland` w/ `rows_hash`, plus 64 B `BookRow`s), `active_book_legs` (`18`, 2 B + 36 B `BookLeg`s w/ `u64` `rollback_deadline`), `proof_session` (`19`, **9,960 + 2×rows** persistent PDA, 48 × 184 B `StackFrame`s), `delta_stage` (`20`, **1,152 + ops_len**).

**MM-owned** (discs **≥100**): `config` `["config"]` (`admin`, `rfq_signer`), `event_state` (`104`), `market_data` (`100`, `["market_data", body, operator, mint]`), MM collateral ATA (one per mint).

| Cap | Value |
| --- | --- |
| Auction MMs / cashout auction MMs | 5 |
| Quote proxy MMs | ≤20 (return-data limited) |
| Auction parlay legs / RFQ parlay legs | 20 / 40 |
| `mm_info` RFQ salt slots per MM | 20 |
| Promo whitelist MMs / operators | 10 / 5 (`0` = any) |
| Mode 1 active book rows / operators / cached islands | 65,535 (`MAX_BOOK_ROWS`) / 32 / 128 |

---

## Flows (Concise)

- **Auction / RFQ Fills & Settles:** Fills pass `aggregator_program` (for self-CPI `emit_mode1_log` `153`, immune to 10 KB `logMessages` truncation). Live fills stamp bucketed `u64` `rollback_deadline = ((now / bucket) + 2) * bucket`. Settling a live ticket checks `EventSeqPda` (`BetOutsideValidSeqRange` if invalid until rolled back). Mode 1 settles with `fill_seq <= verified_seq` release `0` on loss; pre-verification (`fill_seq > verified_seq`) losses release `stake + reserved_profit` via `#2A` (`post_snap_unverified_loss_released`).
- **Cashout & Self-Fill Netting:** Novates a slice to `["cashout"|"cashout_parlay", filling_mm, cashout_id]`. Pregame self-fills unwind immediately and burn the self-filled slice; live self-fills defer unwind into `claim_cashout_escrow` (`94`, + optional `event_seq_pdas`) after `live_cashout_delay`. Freebets and boosts cannot cash out.
- **Mode 1 Proving & CU Safety:** `snapshot_portfolio` (`140`) → `apply_log_delta` (`141`) or staged `stage_log_delta`/`commit_staged_deltas` (`147`/`148`, ops `0..=4`) → `grow_proof_session` (`151`) → `start_proof_session` (`142`) → `carry_clean_islands` (`154`, verifies `sha256(rows) == cached.rows_hash`) + `start_island` (`143`) + `step_verify_tree` (`144`, ops `0..=6` including `LeafGridChunk` for 1.4M CU-safe cell chunking) + `cache_last_island` (`155`) → chunked `finalize_proof_session` (`145`, 15 accounts, optional `max_rows`, pulls any post-rollback collateral shortfall) → chunked `compact_active_book` (`137`, optional `max_rows` + `max_legs`).
- **Vault Closure (`close_mm_mint_vault` `5`):** Requires 17 accounts; verifies all 4 vault-associated Mode 1 PDAs (`active_book_rows`, `active_book_legs`, `proof_session`, `delta_stage`) are closed or closes them if idle/unlocked, refunding rent to `mm_admin`.

---

## Discriminators (87 Aggregator Instructions: 85 Non-Devnet + 2 Devnet-Only)

- **Aggregator:** `0–9` admin/register/vaults/blacklist/cashout-delay/rollback-bucket/transfer-authority · `10–13` fills · `20–23` freebet fills · `30–33` boosted fills · `90–95` cashout · `102–107` Result PDAs / rollback / parlay apply / EventSeq · `110–115` settle · `130–133` Mode 0 netting, live crank & route freeze · `134–139` operator whitelist, portfolio mode, active book & `NRB1` log buf · `140–149` Mode 1 streaming proofs & staged deltas · `150` withdraw liability · `151–152` grow/close proof session · `153` `emit_mode1_log` self-CPI · `154–155` incremental island caching · `156–159` Mode 0 ↔ Mode 1 ticket migration · `160–168` promo issuer · `200–204` proxies · `220` message · `254–255` devnet-only admin.
- **MM:** `100–102` init/signer/ATA · `110–114` event/market · `120–123` auction quote/fill · `130–131` RFQ fill · `140–145` cashout quote/fill · `150` withdraw. Quote CPIs **must never error** — return `(0, 0)` / `max_payment = 0`.

---

## Where to Change Code

| Task | Start |
| --- | --- |
| Fill / settle / cashout / promo math | `instructions/{fill,settle,cashout,promo}/`, `helpers/{fill,cashout,freebet,boost}_helpers.rs`, `state/{tickets,promo}/` |
| Result PDAs / grading / rollbacks | `instructions/grading/`, `state/grading/{account_result,account_event_seq,ix_result}.rs` |
| Mode 0 grids/staircases, Mode 2 migration & Mode 1 proofs | `instructions/{netting,portfolio}/`, `state/netting/{account_netting,netting_grids,account_portfolio,portfolio_verifier,ix_netting,ix_portfolio}.rs`, `portfolio_prover/` |
| IDs / sides / netting eligibility | `state/ids.rs`, `docs/reference/id-system.md`, `state/ix/ix_common.rs` |
| RFQ bytes / salts / `mm_info` | `state/mm_cpi/rfq_message.rs`, `state/core/account_mm_info.rs`, `aggregator/sdk/ts/src/rfq.ts` |
| New aggregator ix | `instructions/mod.rs` + `state/*/ix_*.rs` + `aggregator/sdk/ts/` + `docs/reference/` |
| New SPAMM | [`docs/reference/mm-cpi-spec.md`](docs/reference/mm-cpi-spec.md) + `template_market_maker_pinocchio/` |

**Tests:** Mollusk SBF integration suite (`390+` tests, `--test-threads=1` on Windows, see `.agents/rules/mollusk-tests.md`); standalone prover unit tests (`cargo test --manifest-path portfolio_prover/Cargo.toml`, `14` tests); native `proptest` solvency fuzzing (`cargo test --manifest-path aggregator/program/Cargo.toml --test fuzz_solvency`, `7` suites); TypeScript SDK (`bun run check && bun run build`); Lean 4 formal proofs (`lean formal/Solvency.lean`).
