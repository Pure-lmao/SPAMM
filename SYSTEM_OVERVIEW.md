# SPAMM — system overview (for agents)

Agent-oriented map of how the **aggregator** and **SPAMMs** fit together. Prefer this over reading the whole repo first.

| Doc | Use for |
| --- | --- |
| [`README.md`](README.md) | Instruction account tables, `MUST` SPAMM contract, full flows, errors |
| [`id-system.md`](id-system.md) | `mkt` / period / side encoding |
| [`Why-SPAMMs.md`](Why-SPAMMs.md) | Product motivation |
| This file | Mental model, repo map, where code lives, caps, disc ranges |

**Out of scope:** UI, API internals, example MM pricing math.

Programs are **Pinocchio** (`no_std`), not Anchor. Clients use **`@solana/kit`**, not `@solana/web3.js`.

---

## Idea

SPAMMs are Solana programs that **quote sports bets**. The **aggregator** routes fills, holds **MM liability** (encumbrance PDA → liability ATA), and settles. Each `MarketId` embeds a **market operator** who posts write-once **Result PDAs** (`EventResultPda` for score-derived markets, `MarketResultPda` for player props/non-score markets); aggregator config `authority` is fallback only. Tickets are evaluated deterministically against those Result PDAs on settle.

| Path | Competition | Authenticity |
| --- | --- | --- |
| **Auction** | Re-`get_quote` on-chain; fill best odds first (singles ≤5 MMs; parlays **1** MM) | Quote **return data** from `get_quote`; aggregator re-quotes at fill |
| **RFQ** | Off-chain signed firm quote; one MM | **ed25519** vs on-chain `rfq_signer` + per-offer **`maker_salt`** consumed into `mm_info` |

Also: **cashout** (novate a stake slice to a filling MM), **freebets** (issuer ATA funds stake; profit to user / stake back to issuer on win), **boosts** (user pays stake; issuer ATA pays extra profit on a win). Outer fill/quote txs may pass a **`frontend`** account for platform identity: if it signed the outer tx its address is CPI'd to the SPAMM, otherwise the system program is passed as a placeholder. Never with the signer bit.

---

## Mental model

User stake and MM profit collateral → filling MM’s **liability ATA** (authority = aggregator **encumbrance PDA**); the pooled stake counts toward the reserve, so the MM only tops up the shortfall, and encumbrance is measured in total payout (stake + profit). Winners and refunds are paid from that ATA; a losing settle moves no tokens. Token accounts owned by a program PDA must be that owner’s canonical ATA. Each `(mm, mint)` vault selects either **Mode 0** (instant per-event/period `FixedScorelineGrid`, `Dynamic2DStaircase`, or `Separate1DStaircases` for singles & SGPs) or **Mode 1** (whole-portfolio streaming DFS proofs over `ActiveBookRowsPda` + `ActiveBookLegsPda` + `ProofSessionPda` covering multi-game parlays, SGPs, and singles). Operator posts immutable Result PDAs (plus live-only `rollback_bet`); **anyone** applies parlay results and settles. API publishes ids / live snapshots and RFQ fan-out — **no funds**.

---

## Repo map

| Path | Role |
| --- | --- |
| `aggregator/program` | Aggregator. Router: `lib.rs` → `instructions/mod.rs`. Thematic `instructions/{admin,cashout,fill,grading,netting,portfolio,promo,proxy,settle}/` and `state/{core,grading,ix,mm_cpi,netting,promo,tickets}/`. Shared: `helpers/`. |
| `aggregator/sdk/ts` | Kit SDK: codecs, ix builders, PDAs, RFQ builders, errors |
| `aggregator/client` | Dev scripts only — not the protocol |
| `formal/Solvency.lean` | Standalone Lean 4 formal solvency proofs (Mode 0, Mode 1 DFS, async catch-up, settlement-order) |
| `market_maker/program` | Legacy example SPAMM (prefer templates for new work) |
| `template_market_maker_pinocchio/` | Clean Pinocchio SPAMM template + SDK |
| `template_market_maker_anchor/` | Anchor port of the template (heavier CU; illustrative) |
| `api/` | Catalog, live `EventGameState`+sequence, RFQ hub |
| `.agents/rules/mollusk-tests.md` | How to build-sbf + run Mollusk tests |

---

## Actors (trust in one line)

| Actor | Trust |
| --- | --- |
| Aggregator authority | Pause, blacklist/unblacklist MMs, deregister, grade fallback, admin tooling |
| Market operator | Honest grades on markets bearing their pubkey in `MarketId` |
| MM admin / `rfq_signer` | Odds quality / firm RFQ — **not** custody of user stake |
| Feepayer | Rent for bet PDA/ATA; returned on close |
| Promo issuer | Funds freebet stake at fill and boost profit at a winning settle; optional MM + operator whitelists |

**Re-quote at fill time** makes spoofing build-time auction quotes pointless. RFQ parlays trust the **signed message** (no per-leg PDAs). Each market settles in the classic SPL `mint` on its `MarketId` (1–10 decimals). `RFQ_NETWORK_DOMAIN` is **baked** (`constants.rs`). Program id: `yanoV1SiWVpRFErBBGZiYp6LeRPM1X4CrfFKQZ1DU7k`.

---

## Identifiers (sketch — details in README / `id-system.md`)

- **`EventId`**: `event:u64` + `league:u16` + `sport:u8` (`Sport` in `state/ids.rs`).
- **`MarketId`**: `EventId` + `player` + `mkt` + `period` + `is_pregame` + **`operator`** + **`mint`**. Market-data PDA seeds are body, operator, mint. Minimum stake or filler slice is `10^(decimals − 1)`. Parlay legs must share that mint.
- **Event state** (MM PDA `["event_state", event_id]`): `sequence` 0=uninit, **1=pregame**, **≥2=live** + 8-byte `EventGameState`. Auction/RFQ singles must match fill snapshot or the MM is skipped/fails.
- **Odds**: `ODDS_SCALE = 10_000`. Profit = `amount * (odds − scale) / scale`. Parlay ticket odds = product of **positive** leg odds; `0` leg odds = same-event companion (SGP).
- **`bet_id`**: user `u64`. Seeds `["bet"|"parlay", user, bet_id_le]`.

---

## Accounts at a glance

**Aggregator-owned** (discs **0–99**): config `["config"]` (1,067B; `live_cashout_delay`, `live_rollback_bucket_secs`, up to 32 approved netting operators), mm_list, bet/parlay (`BetAccountHeader`/`CashoutAccountHeader` carry `u64` `timestamp`/`rollback_deadline` + `mode0_live_cranked`; `ParlayBetAccountHeader` carries `netting_mode_flags` + `netted_grid_profit`), encumbrance `["encumbrance", mm, mint]` (191B; `encumbrance`, `open_cashout_tickets`, `portfolio_mode`, Mode 1 rolling `seq`/`log_hash`/`open_total_payout`/`cum_payout_added`/`cum_payouts_paid` + snapshot/verified checkpoints), liability ATA, Mode 0 netting `["netting", mm, event, period, operator, mint]` (disc `6`; Kind `1` 83-cell `FixedScorelineGrid`, Kind `2` `Dynamic2DStaircase`, Kind `3` `Separate1DStaircases`, Kind `4` `FightGrid`), cashout escrow / cashout / cashout-parlay, **MM info** `["mm_info", mm]` (disc `13`), promo issuer / freebet / boost (`10–12`), **EventResultPda** `["event_result", operator, event, period]` (disc `14`, 15B), **MarketResultPda** `["market_result", operator, event, player_le, mkt_le, period]` (disc `15`, 12B), **EventSeqPda** `["event_seq", operator, event]` (disc `16`, append-only `(seq: u16, max_valid_ts: u64)` cutoffs), Mode 1 **ActiveBookRowsPda** `["active_book_rows", mm, mint]` (disc `17`), **ActiveBookLegsPda** `["active_book_legs", mm, mint]` (disc `18`), **ProofSessionPda** `["proof_session", mm, mint]` (disc `19`), **DeltaStagePda** `["delta_stage", mm, mint]` (disc `20`). Full table: README “Accounts at a Glance”.

**MM-owned** (discs **≥100**): config `["config"]` (`admin`, `rfq_signer`), event state `104`, market data `100` (`["market_data", body, operator, mint]`), MM collateral ATA (one per mint, `create_token_account`).

| Cap | Value |
| --- | --- |
| Auction MMs / cashout auction MMs | 5 |
| Quote proxy MMs | ≤20 (return-data limited) |
| Auction parlay legs | 20 |
| RFQ parlay legs | 40 |
| `mm_info` RFQ salt slots per MM | 20 |
| Promo whitelist MMs / operators | 10 / 5 (`0` = any); freebets and boosts |

---

## Flows (what happens, not account metas)

**Auction single** → simulate proxies optional → `fill_bet` (re-quote → sort → `fill_bet_quote` CPI → stake in → Mode 0 grid/staircase or Mode 1 log append) → `post_event_result` / `post_market_result` → `settle_bet` (evaluates Result PDA on settle).

**Auction parlay** → same with `fill_parlay` / one MM / optional Mode 0 SGP `mm_netting_pda` or Mode 1 log append / legs 2..=20 → `post_*_result` → either `settle_parlay` early-loss fast path (1 losing leg Result PDA) or `apply_results_to_parlay` + `settle_parlay`.

**RFQ** → `register_mm` creates `mm_info` (`blacklisted = 1` until authority clears via `set_mm_blacklist`) → `rfq_signer` + `/ws/mm` hello → `POST /api/rfq` → signed quote (`maker_salt` unique per offer) → `fill_rfq_*` checks `!blacklisted`, consumes salt into `mm_info` (dup → `RfqMakerIdAlreadyUsed`; full → `RfqRegisterFull`) then CPIs the MM (signed by `mm_info`). Domain byte + kind `1`–`4` in `state/rfq_message.rs`. Open-quote signature covers `max_stake` (+ `maker_salt`), **not** fill `amount`. RFQ parlay: **no** per-leg PDAs.

**Cashout** → novate slice to `["cashout"|"cashout_parlay", filling_mm, cashout_id]`. Auction `90`/`91`, RFQ `92`/`93` (RFQ also consumes `maker_salt`); each MM slice includes `mm_netting_pda`. Payment = free liability first, then MM `amount_to_send` remainder. **Self-fill netting**: pregame self-fills unwind immediately (Mode 0 `NettingPda` grid/SGP, Mode 1 `NV1L REMOVE` with `min(next_enc, next_open)` cap, or unnetted drop), apply the freed `mm_liability_token_account` balance (auction `90` runs MM CPI first before committing unwind), and burn the self-filled slice (skipping `CashoutAccount`/`CashoutParlayAccount` on full self-fill, or zeroing the slot in place on multi-filler singles). Live self-fills defer the identical unwind into the 16-account `claim_cashout_escrow` (`94`, writable `cashout_pda` + `mm_encumbrance_pda` + `mm_netting_pda`) once `config.live_cashout_delay` clears, keeping `revert_cashout` unchanged on rollback. Opening a non-burned cashout increments the filling MM’s `open_cashout_tickets`; settle, revert, and full self-fill claim decrement it. **Freebets and boosts cannot cash out.** Settle cashouts pay filling MM **liability ATA**.

**Freebet** → issuer ATA funds stake (`freebet_fill_*` `20–23`: `freebet_id` prefix + fill body; RFQ sig still **unprefixed**). The ticket stores that freebet PDA in `promo_account`. All-or-nothing amount. Settle `112`/`113` matches that PDA: leftovers → issuer; profit → user; reinstate on void/half.

**Boost** → user pays stake (`boosted_fill_*` `30–33`: `boost_id` prefix + fill body). The ticket stores that boost PDA in `promo_account`. The auction must fill the requested amount. Issuer ATA is checked at fill and pays `actual_profit * boost_bps / 10_000` at a winning settle (`114`/`115`). Settle checks `issuer_auth` the same way as a freebet, and rent returns there. `actual_profit` is the liability payment, including a single `HalfWon` and a parlay `ModifiedWin`. `10_000` = 100% of that profit; any non-zero `boost_bps` is accepted. Void reinstates.

**Grading & Rollbacks** → Write-once `EventResultPda` (`102`, score-derived markets; Soccer `mkt 0` routes to `MarketResultPda`) and `MarketResultPda` (`103`, player props / non-score markets), plus append-only `EventSeqPda` (`107`, sorted `(seq: u16, max_valid_ts: u64)` cutoffs checked at settle — live bets with `timestamp > max_valid_ts` or skipped `seq` fail with `BetOutsideValidSeqRange` until rolled back). Live-only `rollback_bet` (`104`; `authority`, `config`, ticket, `clock`, then a `(mm_program, mm_encumbrance, mm_liability[, mm_netting])` group per active filler) marks a live single or live parlay leg `RolledBack` (`ModifiedWin` continuation). Live fills stamp a bucketed `u64` `rollback_deadline = ((now / bucket) + 2) * bucket` (`config.live_rollback_bucket_secs`, default 300s, set via `8`). Mode 1 rollbacks emit an atomic `LOG_OP_ROLLBACK` (`3`, `NV1L` v2) re-keying the ticket to `rollback_deadline = u64::MAX` (zero bump on-time; late rollbacks also bump encumbrance & `cum_payout_added`, with any shortfall pulled from MM collateral ATA on `finalize_proof_session`). Late Mode 0 rollbacks on cranked tickets (`mode0_live_cranked = true`) pass the 4-account stride with `mm_netting_pda`, restore the live reserve, bump encumbrance, and require `liability >= new encumbrance` (`LateRollbackInsufficientBuffer`). `apply_results_to_parlay` (`105`) permissionlessly stamps Result PDAs onto parlays. `close_old_result` (`106`) lets `config.authority` reclaim rent from `EventResultPda`, `MarketResultPda`, or `EventSeqPda` after `RESULT_PDA_HOLD_OPEN_HOURS` (72h).

**Netting (Mode 0 & Mode 1)** → Requires operator on `config.netting_operators` (`134`). **Mode 0** (`portfolio_mode = 0`): instant per-`(event, period)` `FixedScorelineGrid`, `Dynamic2DStaircase` (add-on-first-bet), `Separate1DStaircases`, or `FightGrid` covering singles & same-game SGPs in total-payout cells, with `event_cancelled_payout` in the header (effective peak `max(grid, cancel)`; live SGPs reserve `stake + p_mod` unnetted). Live Mode 0 singles reserve `2 * stake` in `Lost` and `HalfLost` cells until `now > rollback_deadline`, when permissionless `crank_live_netting` (`131`) drops the live rollback reserve, reduces encumbrance, and sets `mode0_live_cranked = true` (leaving `rollback_deadline` intact for any Mode 1 co-fillers). **Mode 1** (`portfolio_mode = 1`): fills/settles/rollbacks append a rolling SHA-256 `log_hash` and unconditionally emit `NV1L` v2 `sol_log_data` records (`ADD`/`REMOVE`/`ROLLBACK`); fills reserve `stake + reserved_profit` and settles decrement encumbrance only by the actual payout (`0` on losses). Standalone prover (`portfolio_prover/` / `spamm-prover`) hydrates `BookMirror` from on-chain PDAs, indexes `NV1L` deltas, replays (`140–141`, or multi-tx staged `147–149`; ops `0..=4` including `ROLLBACK_EXISTING`/`ROLLBACK_NEW`) into `ActiveBookRows/Legs` (`136–138`), and proves worst-case liability via chunked DFS (`142–146`: `SplitMarket`, `LeafSum`, `LeafCliques`, `LeafEventGrid`, `LeafEventStaircase`, `LeafFightGrid`; `full`/`mod`/`stake_only` masks; live legs stay reserved until their rollback deadline) with async catch-up and shortfall pull on `finalize_proof_session` (`145`). Realistic 60-game weekend: MM-funded collateral down 81–87%. Details: README “Liability Netting”.

---

## Discriminators (ranges)

**Aggregator:** `0–8` admin/register/vaults/blacklist/cashout-delay/rollback-bucket · `10–13` fills · `20–23` freebet fills · `30–33` boosted fills · `90–95` cashout · `102–107` Result PDAs / rollback / parlay apply / EventSeq · `110–115` settle · `130–131, 133` Mode 0 netting & live crank · `134–138` operator whitelist / portfolio mode / active book · `140–149` Mode 1 streaming proofs & staged deltas · `150` withdraw liability · `160–168` promo issuer · `200–204` proxies · `220` message · `250–251` migrations · `254–255` devnet admin.

**MM:** `100–102` init/signer/ATA · `110–114` event/market · `120–123` auction quote/fill · `130–131` RFQ fill · `140–145` cashout quote/fill · `150` withdraw · `254–255` admin. Quote CPIs **must never error** — return `(0,0)` / `max_payment=0`.

Full names: README tables.

---

## Where to change code

| Task | Start |
| --- | --- |
| Fill / settle / cashout / promo math | `instructions/{fill,settle,cashout,promo}/`, `helpers/{fill,cashout,freebet,boost}_helpers.rs`, `state/{tickets,promo}/` |
| Result PDAs / grading / rollbacks | `instructions/grading/`, `state/grading/{account_result,ix_result}.rs` |
| Mode 0 grids/staircases & Mode 1 proofs | `instructions/{netting,portfolio}/`, `state/netting/{account_netting,netting_grids,account_portfolio,portfolio_verifier,ix_netting,ix_portfolio}.rs`, `portfolio_prover/` |
| Ids / sides / netting eligibility | `state/ids.rs`, `id-system.md`, `state/ix/ix_common.rs` |
| User ix wire | `state/ix/ix_*.rs` |
| RFQ bytes / salts / `mm_info` | `state/mm_cpi/rfq_message.rs`, `state/core/account_mm_info.rs`, `sdk/ts/src/rfq.ts` |
| New aggregator ix | `instructions/mod.rs` + `state/*/ix_*.rs` + SDK |
| New SPAMM | README framework + `template_market_maker_pinocchio/` (or Anchor twin) |
| Client txs | `aggregator/sdk/ts` only |

**Tests:** Mollusk SBF integration suite (`301` tests) needs `cargo build-sbf` for aggregator **and** example MM, then `cargo test -p spamm_aggregator --features test-sbf --test spamm_mollusk -- --test-threads=1` (see `.agents/rules/mollusk-tests.md`). Standalone prover tests: `cargo test --manifest-path portfolio_prover/Cargo.toml` (`6` tests). Native `proptest` solvency fuzzing: `cargo test --manifest-path aggregator/program/Cargo.toml --test fuzz_solvency` (`7` suites). Formal proofs: `formal/Solvency.lean`.
