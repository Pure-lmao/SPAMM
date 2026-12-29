# How SPAMM Liability Netting Works (and How to Build Your Own Solver)

- **The goal:** Let market makers lock only their *true worst-case payout* across opposing bets, parlays, and props—never trusting them to self-report risk.
- **Real impact (Kalshi benchmarks):** On 299,547 real Kalshi trades, SPAMM cuts MM collateral by **52.3%** (`$62.8M` → `$29.9M`)—**47% lower than Kalshi's own Collateral Return** (`$56.5M`), which nets 0% of combos.
- **Near-optimal:** On 4-day NFL Week 16 flow, SPAMM captures **93.9%–98.4%** of the theoretical maximum savings possible under 100% solvency.
- **Fast & non-blocking:** An untrusted off-chain solver streams compact proofs back on Solana (**4.6s avg** on a 26k-row NFL Sunday peak) without ever pausing bets or withdrawals.
- **Safe by construction:** The on-chain verifier checks every branch of the proof, a rolling hash prevents dropping tickets, and settlement order can't drain the vault.
- **Three modes:** **Mode 0** (instant per-game tables), **Mode 1** (full-book async proofs), or **Mode 2** (hybrid of both—**1.55×–3.4× faster** proving).

## Part 1: The 3-Minute Mental Model

If you understand how a prediction market or sportsbook book works, you already understand the core problem SPAMM netting solves: **gross payout is a terrible measure of true risk, but on Solana you can't just let a market maker self-report their net exposure.**

Here is the intuition you need to understand the system and explain it—before diving into the Solana accounts, opcodes, and solver math in Parts 2–4.

---

### 1. The collateral problem on-chain

When a market maker (MM) accepts a bet on SPAMM, the bettor's stake goes straight into the MM's on-chain **liability vault** (a token account). The program tracks **encumbrance**: the total payout (`stake + profit`) the vault must guarantee for all open bets. The MM can never withdraw tokens if doing so would drop the vault below `encumbrance`.

Because the bettor's stake is already sitting in the vault, the MM only has to fund the difference: `encumbrance - open_stakes`.

Now suppose an MM takes two bets on the same Arsenal vs. Chelsea match:
- \$100 on Arsenal to win at 2.00x (payout \$200)
- \$100 on Chelsea to win at 2.00x (payout \$200)

Without netting, a naive contract adds them up and locks **\$400** of encumbrance—forcing the MM to post \$200 of their own capital on top of the \$200 in bettor stakes. That makes no sense economically: Arsenal and Chelsea can't both win. If either wins, the vault pays \$200; if the match is cancelled, it refunds \$200. The true worst-case payout is **\$200**, so the MM should need **\$0 of their own capital**.

On a centralized exchange or sportsbook, an internal risk engine computes that worst case off-chain and reuses collateral across opposing outcomes, spreads, totals, and parlays. On-chain, you can't trust an MM's off-chain risk engine: if an MM under-reports exposure and withdraws from the vault, winning bettors don't get paid.

The Solana program itself has to **deterministically verify** that the vault covers every possible combination of outcomes—including parlays, negated parlays, same-game parlays (SGPs), pushes, quarter-ball Asian lines, cancellations, partial cashouts, and live in-play rollbacks—without blowing Solana's 1.4M compute unit (CU) or transaction size limits, and without locking up hot accounts during busy games.

---

### 2. How SPAMM solves it: three modes

SPAMM lets each `(mm, mint)` vault choose among three netting modes (`portfolio_mode`):

#### Mode 0 (`portfolio_mode = 0`): Instant per-game tables (zero off-chain infra)
For single-game straight bets and SGPs, the program maintains a compact payoff table per game right inside the bet-fill transaction—a scoreline grid for soccer/hockey, a margin × total staircase for NBA/NFL, separate 1D staircases for volatile live games, or a fight-outcome grid for MMA/boxing. When a new bet comes in, the program updates the cells and sets encumbrance to the peak cell. It's instant and requires no off-chain solver, though it doesn't net across different games or support negated parlays.

#### Mode 1 (`portfolio_mode = 1`): Asynchronous portfolio proofs (the full-book engine)
Real books have cross-game parlays, negated parlays, player props, and thousands of open tickets. Evaluating the exact worst case across all of them inside a single `fill_bet` transaction would hit Solana's CU and account-lock limits immediately.

Instead, Mode 1 separates **taking bets** from **proving risk** using an off-chain prover / on-chain verifier pattern:

1. **Hot path stays dirt-cheap:** When a bet fills or settles, the program doesn't touch the big portfolio state or run any risk math. It just adds the new bet's gross payout to `encumbrance_mode1` (safe by default), folds the bet's details into a **rolling SHA-256 hash chain** (`log_hash`), appends a compact record to the optional `NRB1` ring buffer on `MmEncumbrancePda`, and emits an `NV1L` v2 event via self-CPI (`emit_mode1_log`, immune to Solana's 10 KB `logMessages` truncation).
2. **Off-chain solver does the heavy lifting:** An off-chain solver reads the open book and the log stream, breaks the portfolio into manageable independent chunks ("islands"), carries forward untouched cached islands in 1 instruction, and searches for a tight upper bound on the worst-case payout across dirty islands.
3. **On-chain verifier checks the proof:** The solver streams a compact decision-tree proof back to Solana (chunking heavy leaf grids across instructions if needed to stay well below 1.4M CU). The program verifies the math step-by-step and lowers `encumbrance_mode1` to the newly proved worst-case bound—unlocking the MM's capital **without ever pausing fills or settlements**.

On realistic multi-league weekend books (singles, SGPs, props, and 3–8 leg parlays), this cuts total-payout encumbrance by **~54–68%** and MM-funded capital by **~81–87%**.

#### Mode 2 (`portfolio_mode = 2`): Hybrid (best of both worlds)
Mode 2 splits the vault's encumbrance into two independent buckets (`encumbrance_mode0 + encumbrance_mode1`). Eligible singles and SGPs enter Mode 0 instantly at fill time, while multi-game parlays, negated parlays, and props route to Mode 1. An MM can also freeze new Mode 0 routing on a specific game (`set_netting_route_freeze` `132`) and migrate individual open tickets between Mode 0 and Mode 1 (`migrate_{bet,parlay}_mode{0_to_1,1_to_0}` `156–159`)—for example, moving a large single from Mode 0 into Mode 1 so it nets against a cross-game parlay.

---

### 3. Why you can't cheat it

Five guarantees keep the vault solvent regardless of what the MM or solver does:

1. **The solver is untrusted:** The on-chain verifier checks every branch of the proof. A buggy or malicious solver can only fail a transaction or prove a *looser* (higher) bound—it can never under-collateralize the vault.
2. **You can't cherry-pick the book:** Every fill, settlement, cashout, and rollback is chained into a rolling SHA-256 `log_hash`. Before a proof session can start, the synced on-chain book's hash must match the snapshot hash byte-for-byte. Dropping or altering a single ticket is cryptographically impossible.
3. **Trading never pauses while proving:** A proof takes multiple transactions to stream. Meanwhile, live bets keep filling and old bets keep settling. New fills after the snapshot stay reserved at 100% gross until the next proof cycle; payouts actually sent out subtract from the bound.
4. **Settlement order can't rug the vault:** Suppose Arsenal vs. Chelsea is netted to \$200, and Arsenal wins. If the MM settles the *losing* Chelsea bet first and encumbrance dropped on a loss, the MM could withdraw before Arsenal gets paid. In SPAMM, **settling a verified loser reduces `encumbrance` by \$0**—encumbrance only drops by tokens actually paid out of the vault (unverified fills with `fill_seq > verified_seq` still sit at 100% gross and can safely release on loss via `#2A` tracking).
5. **One source of truth for grading:** Opposing bets can only net against each other if they share an approved oracle/operator and resolve against the same write-once on-chain result account (e.g., one final `(home_score, away_score)` for the whole match). Contradictory grading across markets is structurally impossible.

---

> **Where to go next:** Parts 2–4 below cover the exact Solana PDAs, instruction layouts, `NV1L`/`NRB1` log formats, tree-verification opcodes, incremental island caching, solver heuristics, and real benchmark numbers. For the reference Rust implementation, see [`portfolio_prover/README.md`](portfolio_prover/README.md) and [`docs/reference/mode1-wire-spec.md`](docs/reference/mode1-wire-spec.md).

---

## Part 2: How the On-Chain System Guarantees Solvency

### Core on-chain objects

- **Operator:** The oracle/grader pubkey assigned to a market. Only operators whitelisted in `ConfigPda.netting_operators` (up to 32 pubkeys) are **approved netting operators**. Unapproved operators still work permissionlessly on SPAMM, but their bets always require 100% gross collateral.
- **`EventResultPda` (15 B):** Write-once PDA per `(operator, event_id, period)` holding final scores (`home_score`, `away_score`), fight outcome metadata, or `Cancelled`. Every score-derived or fight-derived market on that event/period evaluates deterministically from this single account.
- **`MarketResultPda` (12 B):** Write-once PDA per `(operator, event_id, player, mkt, period)` holding `Resolved(winning_side)`, `Push`, `HalfWin`, or `Cancelled` for non-score markets (player props, goalscorers, futures).
- **`EventSeqPda` (12 B + 10 B/entry):** Append-only `(seq: u16, max_valid_ts: u64)` cutoffs checked at settle/claim for live tickets.
- **`MmEncumbrancePda` (271 B + optional `NRB1` ring buffer at `271..307`):** Per-`(mm_program, mint)` accounting header storing `encumbrance_mode0`, `encumbrance_mode1`, `open_cashout_tickets`, `portfolio_mode` (`0`/`1`/`2`), rolling `seq` and `log_hash`, `open_total_payout_mode1`, lifetime monotonic `cum_payout_added` and `cum_payouts_paid`, `post_snap_unverified_loss_released`, snapshot fields (`snap_seq`, `snap_log_hash`, `snap_ts`, `snap_cum_payout_added`, `snap_cum_payouts_paid`), `verified_seq` / `verified_log_hash` / `last_verified_ts`, `mm_token_account`, and `mm_liability_ata`. Calling `grow_mode1_log_buf` (`139`) appends a 36-byte `NRB1` ring-buffer header + circular byte buffer of compact records (omitting the 37 B `magic + version + encumbrance_pda` prefix) so provers can sync recent deltas with a single `getAccountInfo` RPC call.
- **`ActiveBookRowsPda` (7,261 B header + 64 B/row) & `ActiveBookLegsPda` (2 B + 36 B/leg):** Reallocatable PDAs holding the synced active book: up to `32` operator pubkeys, up to `128` `CachedIsland` slots (48 B each, each storing a 32-byte `rows_hash`), up to `65,535` (`u16::MAX`) `BookRow`s (64 B each), and a pool of `BookLeg`s (36 B each, with `u64` `rollback_deadline`). Identical tickets (same kind, legs, sides, operators, rollback deadlines, and—for standard parlays—leg odds) collapse into one `BookRow` whose `stake` and `reserved_profit` are summed.
- **`ProofSessionPda` (9,960 B + `2 * max_rows`):** Persistent PDA allocated/grown via `grow_proof_session` (`151`) and closed via `close_proof_session` (`152`). Holds the 48-frame DFS stack (184 B per `StackFrame`, up to 16 `PathDrop`s), chunked leaf evaluation state (`LeafGridChunk`), island carry bitmask (`carried_island_mask: [u64; 2]`), resumable finalization cursor (`verified_row_cursor`), and per-row fractional coverage (`[u16; max_rows]` in bps, `10_000 = 100%`).

### The five solvency pillars

#### 1. Contradictory grading cannot break netting
Two legs can only net or mutually exclude each other if they share the **same approved operator** and (for score/fight markets) evaluate against the same write-once `EventResultPda`. If a match finishes 2-1, every 1X2, spread, total, BTTS, and correct-score market on that `EventResultPda` computes its grade from `(2, 1)` deterministically. Bets from unapproved operators are never netted.

#### 2. Settlement order cannot drain the vault (`#2A` tail release)
Suppose an MM has \$100 on Arsenal and \$100 on Chelsea netted to \$200 encumbrance. Arsenal wins. If the MM settles the *losing* Chelsea bet first and encumbrance dropped on a loss, the MM could withdraw before the Arsenal winner settled.

SPAMM enforces:
- **Verified tickets (`fill_seq <= verified_seq`, or `fill_seq == 0`):** Settlement only reduces `encumbrance_mode1` by the **actual tokens paid out** of the liability vault (`0` on loss, `stake` on push/cancel, `payout` on win). After losers are removed from the active book, the next proof cycle lowers `encumbrance_mode1`.
- **Unverified post-proof fills (`fill_seq > verified_seq`):** Because these tickets are still reserved at 100% gross on top of the last proved bound, settling a losing unverified ticket can safely release its `stake + reserved_profit` immediately; if `fill_seq <= snap_seq` (between `verified_seq` and an in-flight snapshot), that release is recorded in `post_snap_unverified_loss_released` so `finalize_proof_session` never double-counts it.

#### 3. Rolling SHA-256 `log_hash` prevents cherry-picking
In Mode 1 (and Mode 1 legs of Mode 2), `fill_*`, `settle_*`, `cashout_*`, `rollback_bet`, and `migrate_*` never touch `ActiveBookRowsPda` or `ActiveBookLegsPda`. Instead, every Mode 1 book mutation updates `MmEncumbrancePda`:

```text
seq      += 1
log_hash  = sha256(prev_log_hash || op || ticket_type_hash || stake_le || reserved_profit_le)
```

where `op` is `1` (`ADD`), `2` (`REMOVE`), or `3` (`ROLLBACK` — a single SHA-256 `fold_rollback_log_hash` over `prev_hash || 3u8 || from_tth || to_tth || stake_le || reserved_profit_le` replacing the old `ticket_type_hash` with the rolled-back `ticket_type_hash` at `rollback_deadline = u64::MAX`), writes a compact record into the optional `NRB1` ring buffer, and emits an `NV1L` v2 record via self-CPI `emit_mode1_log` (`153`). When the prover replays deltas into `ActiveBookRowsPda`, the program folds the identical SHA-256 chain into `synced_log_hash` and increments `synced_seq`. `start_proof_session` requires `synced_seq == snap_seq` and `synced_log_hash == snap_log_hash`.

Zero-profit partial cashout slices stay alive in `ActiveBookRowsPda` as long as `row.stake > 0 || row.reserved_profit > 0`, and cleanly replay `REMOVE(stake, 0)` on settlement.

#### 4. Non-blocking async catch-up (trading never pauses)
`MmEncumbrancePda` tracks two lifetime monotonic counters:
- `cum_payout_added`: cumulative `stake + reserved_profit` added by Mode 1 fills, migrations into Mode 1, and late-rollback bumps.
- `cum_payouts_paid`: cumulative tokens paid out of the liability vault by Mode 1 settlements / migrations out.

`snapshot_portfolio` copies `(seq, log_hash, clock.unix_timestamp, cum_payout_added, cum_payouts_paid)` into snapshot fields. When `finalize_proof_session` finishes verifying that the snapshot book had worst-case payout `C`:

```text
added_since        = cum_payout_added - snap_cum_payout_added
paid_since         = cum_payouts_paid - snap_cum_payouts_paid
unverified_rel     = post_snap_unverified_loss_released
candidate          = saturating_sub(C + added_since, paid_since + unverified_rel)
new_encumbrance_m1 = min(min(encumbrance_mode1, candidate), open_total_payout_mode1)
```

Any post-rollback collateral shortfall (`encumbrance_mode0 + new_encumbrance_m1 > liability_balance`) is automatically pulled from the MM's collateral ATA into its liability ATA during `finalize_proof_session`.

#### 5. Mode 1 streaming DFS verification, fractional splitting, CU chunking & island caching
Because worst-case payout is subadditive:

```text
max_w (P_A(w) + P_B(w))  <=  max_w P_A(w)  +  max_w P_B(w)
```

a proof covers all live rows (up to `65,535`) with **islands** of up to `256` rows each. Rows may even be **fractionally split** across islands via optional `u16` basis-point weights (`1..=10_000`, summing to `>= 10_000` per live row in `ProofSessionPda.row_covered_bps`), allowing a bridge parlay to be shared across two islands.

Inside each island, the verifier maintains an explicit LIFO DFS stack of up to `48` `StackFrame`s (`full_mask`, `mod_mask`, `stake_only_mask`, plus up to `16` `PathDrop` entries for exact `ModifiedWin` math and negated-parlay won-leg tracking). `start_island` pushes one root frame; the prover then streams **7 opcodes** (`TreeOp`) via `step_verify_tree` until stack height reaches `0`:

| Opcode | Name | Wire Size | What the on-chain verifier checks |
| :---: | --- | --- | --- |
| `0` | `SplitMarket(local_row, leg_idx)` | 4 B | Pops top frame, branches into every winning side of that approved market, plus Cancel/Push and Quarter-Ball `HalfWin`/`HalfLost` children. Live legs with `session.snap_ts <= leg.rollback_deadline` are never killed on loss. Supports negated parlays (`BOOK_ROW_FLAG_IS_NEGATED`: a losing leg wins the ticket; winning legs accumulate `DROP_KIND_MARKET_WIN` until all legs win → dead; any void/push/cancel/half/rollback voids to `stake_only_mask`). |
| `1` | `LeafSum` | 1 B | Pops top frame and verifies `sum(full: stake+profit) + sum(mod: stake+mod_profit) + sum(stake_only: stake) <= cap_c`. |
| `2` | `LeafCliques(num_groups, masks)` | `2 + 32*g` B | Partitions all alive rows into `1..=16` groups. Pairwise-conflicting pregame non-pushable groups charge `max(max_full, sum_mod)` (shared `ResultPda`) or `sum_cancel + max(full_r - cancel_r)` (independent `ResultPda`, covering simultaneous DNPs). Negated parlays use yes-superset disjointness. |
| `3` | `LeafEventGrid(local_row, leg_idx)` | 4 B | Projects eligible pregame score-derived rows on one `(operator, event_id, period)` onto a stack-local 83-cell scoreline grid + `cancel_total` + conservative `extra <= cap_c` (negated parlays and live multi-leg rows fall back to `extra`). |
| `4` | `LeafEventStaircase(local_row, leg_idx)` | 4 B | High-scoring-sport counterpart (NBA/NFL): projects ML, 1X2, spreads, totals, and SGPs onto a Margin × Total staircase of up to `16 × 16` cuts (289 cells), skipping impossible `(margin, total)` boxes. |
| `5` | `LeafFightGrid(local_row, leg_idx)` | 4 B | Combat-sports counterpart (MMA/Boxing): projects fight winner, method, round, and go-the-distance markets/SGPs onto a fight-outcome grid (95 cells MMA / 164 cells Boxing). |
| `6` | `LeafGridChunk(kind, local_row, leg_idx, cell_start, cell_end)` | 9 B | **1.4M CU-safe chunked leaf evaluator:** Evaluates a contiguous cell slice `[cell_start, cell_end)` of `EventGrid` (`1`), `EventStaircase` (`2`), or `FightGrid` (`3`), persisting `leaf_eval_next_cell` on `ProofSessionPda` across transactions and popping the frame on the final chunk. Guarantees no leaf can ever exceed Solana's 1.4M CU cap even on dense 256-row islands. |

**Incremental dirty-island caching (`154` / `155`):**
After proving a full-weight (`10_000` bps) island, `cache_last_island` (`155`) stores `{ cap_c, op_mask, live_rows, flags: PENDING, rows_hash: sha256(sorted_rows) }` in one of 128 `CachedIsland` slots on `ActiveBookRowsPda` and stamps `row.island_id`. `finalize_proof_session` promotes clean `PENDING` slots to `VALID` (any slot marked `DIRTY` mid-session remains `DIRTY` and reusable, never promoted); any subsequent delta touching a row marks its island `DIRTY`. On the next proof cycle, untouched `VALID` islands are carried forward in a single `carry_clean_islands` (`154`) call (which re-checks operator approval and verifies `sha256(row_indices) == cached.rows_hash` and `row.island_id == slot`), skipping `step_verify_tree` entirely.

### Negated Parlays (`is_negated = true`)

A **negated parlay** ("NOT all of these legs win" — the complement of a standard parlay) lets bettors lay a multi-leg combination in a single ticket (`BOOK_ROW_FLAG_IS_NEGATED`, `TICKET_KIND_NEGATED_PARLAY = 2`, available across standard, RFQ, freebet, boosted, and cashout parlays):

- **Precedence-2 grading (`ParlayFoldState::finish`):**
  1. Any `RolledBack` leg voids the whole ticket to `RolledBack` (stake refund).
  2. Any `Push`, `Cancelled`, `HalfWon`, or `HalfLost` leg voids the whole ticket to `Cancelled` (stake refund) — there is no `ModifiedWin` on negated parlays.
  3. Any `Lost` leg wins the negated parlay (`Won`, full payout); it only loses (`Lost`, pays `0`) if **every** leg is `Won`.
- **Canonical odds & routing:** Individual legs carry `odds_scaled == 0` (the combined parlay price lives on the ticket header, and identical negated parlays merge into one `BookRow` regardless of execution odds). Negated parlays are **never** placed in Mode 0 grids—in Mode 0 vaults they stay gross-reserved, and in Mode 1 or Mode 2 (Hybrid) vaults they route straight to Mode 1.
- **How Mode 1 nets negated parlays against standard parlays & singles:**
  - Suppose bettor A takes a 2-leg standard parlay `(Arsenal Win AND Lakers Win)` and bettor B takes the negated parlay `NOT(Arsenal Win AND Lakers Win)`. They are exact complements—both cannot win simultaneously.
  - **`SplitMarket` (`0`):** On a child branch where a leg *loses* (and is not live-rollbackable), the negated parlay stays in `full_mask` (it has already won). On a child branch where a leg *wins*, the verifier records a `DROP_KIND_MARKET_WIN` drop on the `StackFrame`; once *all* legs of a pregame negated parlay have won on the current DFS path, the negated parlay is killed (removed from `full_mask`), so it never stacks with the standard parlay on the all-win branch. Any void/push/cancel/half branch demotes it to `stake_only_mask` (stake refund).
  - **`LeafCliques` (`2`):** Pairs a negated parlay against a standard parlay (or single) whenever the standard ticket's required winning legs are a superset of the negated parlay's legs (*yes-superset disjointness*: if the standard ticket wins, every leg of the negated parlay won, so the negated parlay must lose).
  - **`LeafEventGrid` / `LeafEventStaircase` / `LeafFightGrid`:** Conservatively route negated parlays to `other_extra += gross` unless already split out via `SplitMarket` or netted via `LeafCliques`.
- **Settlement & late rollbacks:** The early-loss fast path is disabled for negated parlays (a single losing leg is a win, not a loss). A late rollback on any leg of a negated parlay can flip an otherwise losing (all-won) ticket to a `stake` refund, so `rollback_bet` bumps Mode 1 encumbrance conservatively by `stake` when needed.

### Mode 2 (Hybrid) Routing, Route Freeze & Bidirectional Migrations

Mode 2 (`portfolio_mode = 2`) splits vault accounting into `encumbrance_mode0 + encumbrance_mode1` with strict isolation (total withdrawal limit checks `encumbrance_mode0 + encumbrance_mode1`; switching `portfolio_mode` via `set_vault_portfolio_mode` requires zero Mode 0/1 encumbrance, zero `open_total_payout_mode1`, zero `open_cashout_tickets`, and a closed `ActiveBookRowsPda`):

- **Default routing at fill time:**
  - Eligible singles and single-game SGPs enter **Mode 0** (`NettingPda`) instantly at fill time—*unless* the MM froze that event's `NettingPda` via `set_netting_route_freeze` (`132`, setting `NettingCommonHeader.route_new_to_mode1 = 1`), in which case new fills route to **Mode 1**.
  - Multi-game parlays, **negated parlays**, player props / non-grid markets, and fills without an eligible Mode 0 `NettingPda` route straight to **Mode 1**.
- **Bidirectional live ticket migrations (`156–159`, gated to `mm_config.admin` / `config.authority`):**
  - `migrate_bet_mode0_to_mode1` (`156`) / `migrate_parlay_mode0_to_mode1` (`158`): Unwinds the ticket from its Mode 0 `NettingPda`, adds it to `encumbrance_mode1` + `log_hash` (`ADD`), and automatically pulls any temporary collateral shortfall from `mm_token_account` into the liability vault—useful for pulling a big Mode 0 single into Mode 1 so it nets against cross-game or negated parlays.
  - `migrate_bet_mode1_to_mode0` (`157`) / `migrate_parlay_mode1_to_mode0` (`159`): Emits a Mode 1 `REMOVE` delta, inserts the ticket into an eligible Mode 0 `NettingPda` (**bypassing `route_new_to_mode1`** so an MM can freeze incoming fills while selectively moving tickets back), and pulls any Mode 0 peak shortfall automatically. Negated parlays are always rejected on `1 → 0` migration.

### Freebets & Boosts in Netting

- **Freebets (`freebet_fill_*`):** The promo issuer ATA funds the stake into the MM liability vault at fill time (and receives stake returns at settlement while the bettor receives net profit), so from the MM's liability vault perspective the ticket has the exact same `stake + reserved_profit` total-payout exposure and participates in Mode 0, Mode 1, and Mode 2 netting identically to regular tickets.
- **Boosts (`boosted_fill_*`):** The MM's vault only reserves and nets the **unboosted** base payout (`stake + base_profit`) across Mode 0/1/2; the extra boosted profit top-up is paid separately out of the promo issuer ATA at `settle_boosted_*` time, so boosts never inflate MM encumbrance or distort Mode 1 proofs.

#### Prover permissions & atomic delta replay
- All Mode 1 book-sync, staging, proof-session, and abort instructions are gated to **`mm_config.admin`** or **`config.authority`**.
- `start_island`, `step_verify_tree`, `carry_clean_islands`, `cache_last_island`, and `finalize_proof_session` bind the signer to `session.payer`.
- **Single-tx atomic sync (`apply_log_delta` `141`):** Reverts atomically unless `synced_seq == snap_seq` and `synced_log_hash == snap_log_hash`.
- **Multi-tx atomic catch-up (`DeltaStagePda` `147–149`):** `stage_log_delta` verifies chunks into `DeltaStagePda` without mutating `ActiveBookRowsPda`; once `staged_log_hash == snap_log_hash`, `commit_staged_deltas` (`148`) applies the verified ops across 1+ txs and closes `DeltaStagePda`. `abort_delta_stage` (`149`) safely cancels an unapplied stage.

### Mode 0 (Instant Per-Event Netting) in detail

For MMs who want zero off-chain prover infrastructure (or instant per-game netting inside Mode 2 Hybrid), Mode 0 creates a `NettingPda` per `(mm_program, event_id, period, operator, mint)` with a shared 24-byte `NettingCommonHeader` (including `route_new_to_mode1: u8` and `event_cancelled_payout: u64`) and one of **4** payoff structures:

| `NettingKind` | Initial / Fixed Size | Best For | Mechanics |
| :---: | --- | --- | --- |
| `1` — `FixedScorelineGrid` | 696 B (fixed) | Soccer, hockey, baseball | 83-cell scoreline table (`0..=7 × 0..=7` + 19 `8+` overflow cells). |
| `2` — `Dynamic2DStaircase` | Starts at 226 B, grows on demand | NBA, NFL, moving spreads/totals | Starts 1×1, inserts margin/total cuts on first bet at a new line (up to `16 × 16` cuts), skipping impossible `(margin, total)` boxes. |
| `3` — `Separate1DStaircases` | 1,338 B (fixed) | Ultra-volatile live games | Independent 1D margin and 1D total axes when 2D cut budgets would fill up. |
| `4` — `FightGrid` | 792 B (MMA, 95 cells) / 1,344 B (Boxing, 164 cells) | MMA, Boxing | Exact outcome grid over fighter × method × round × half + decision/draw/no-contest. |

**Half-atom (`2x`) linear cell storage:** All Mode 0 cells store payouts in **half-atoms** (`2 * token_atoms`) so quarter-ball `HalfWon` (`2*stake + profit`) and `HalfLost` (`stake`) deltas are exact integers with zero rounding drift across partial cashouts. `peak` and `event_cancelled_payout` remain in `1x` token atoms via `ceil_half_atoms`. Live Mode 0 singles hold a rollback reserve until `now > rollback_deadline`, when permissionless `crank_live_netting` (`131`) drops it and sets `mode0_live_cranked = true`.

---

## Part 3: Building Your Own Mode 1 Solver

Because the on-chain verifier only checks proof validity—not how you found the proof—any MM can replace or customize the solver in [`portfolio_prover/`](portfolio_prover/README.md) to match their book's bet mix, latency target, and priority-fee budget.

### 1. Required Inputs

To build a proof cycle for one `(mm_program, mint)` vault, your solver needs four inputs:

1. **PDA addresses (deterministic):** `config_pda`, `mm_config_pda`, `mm_info_pda`, `mm_encumbrance_pda`, `active_book_rows_pda`, `active_book_legs_pda`, `proof_session_pda`, and (for multi-tx catch-up) `delta_stage_pda`.
2. **Protocol config (`ConfigPda`):** Read `netting_operators[..num_netting_operators]` and `live_rollback_bucket_secs`.
3. **On-chain vault & book state:**
   - From `MmEncumbrancePda`: live `seq`, `log_hash`, `encumbrance_mode0`, `encumbrance_mode1`, `open_total_payout_mode1`, `portfolio_mode`, snapshot fields (`snap_seq`, `snap_log_hash`, `snap_ts`), and (if enabled) the trailing `NRB1` ring buffer.
   - From `ActiveBookRowsPda` + `ActiveBookLegsPda`: `synced_seq`, `synced_log_hash`, `session_locked`, operator table (up to `32` pubkeys), `CachedIsland[128]`, all `BookRow`s (64 B), and all `BookLeg`s (36 B, `u64` `rollback_deadline`).
   - Pick `eval_ts <= snap_ts` so live rollback-window checks match the verifier.
4. **The delta stream (`synced_seq + 1 ..= snap_seq`):**
   - Read from the on-chain `NRB1` ring buffer (1 RPC call, fast path), or from `emit_mode1_log` (`153`) self-CPI `innerInstructions` (`NV1L` v2 records — immune to 10 KB log truncation), or from your own MM database.
   - See [`docs/reference/mode1-wire-spec.md`](docs/reference/mode1-wire-spec.md) for the exact `NV1L` v2 header (94 B), `ADD` (`96 + 67 × num_legs` B), `REMOVE` (94 B), `ROLLBACK` (`128 + 67 × num_legs` B), and `NRB1` ring-buffer byte layouts.

**Canonical `ticket_type_hash` rules** (must match on-chain byte-for-byte):
- **Singles (`kind = 0`) & Negated Parlays (`kind = 2`):** `odds_scaled` is zeroed to `0` before hashing so identical tickets merge into one `BookRow` regardless of execution odds.
- **Standard Parlays (`kind = 1`):** Legs are sorted canonically and keep their `odds_scaled` (`10_000` scale) for `ModifiedWin` math.

### 2. Required Outputs: On-Chain Instruction Sequence

See [`docs/reference/mode1-wire-spec.md`](docs/reference/mode1-wire-spec.md) for exact account lists and byte layouts. High-level cycle:

1. *(Optional, once or as needed)* `grow_active_book` (`136`), `grow_mode1_log_buf` (`139`), `grow_proof_session` (`151`).
2. `snapshot_portfolio` (`140`) — anchors `(snap_seq, snap_log_hash, snap_ts)`.
3. Delta sync: `apply_log_delta` (`141`, 1-tx atomic) or `stage_log_delta` (`147`) + `commit_staged_deltas` (`148`, multi-tx atomic), using `DeltaOp` tags `0..=4` (`ADD_EXISTING`, `ADD_NEW`, `REMOVE`, `ROLLBACK_EXISTING`, `ROLLBACK_NEW`).
4. `start_proof_session` (`142`) — locks `ActiveBookRowsPda` and resets the persistent `ProofSessionPda`.
5. For each untouched `VALID` cached island: `carry_clean_islands` (`154`).
6. For each remaining dirty/new island: `start_island` (`143`, optional fractional bps weights) → `step_verify_tree` (`144`, `TreeOp` tags `0..=6` including `LeafGridChunk` for heavy leaves) → optional `cache_last_island` (`155`).
7. `finalize_proof_session` (`145`, 15 accounts, optional `max_rows` chunking) — verifies 100% row coverage, promotes `PENDING` cached islands to `VALID`, updates `encumbrance_mode1` + `verified_seq`, pulls any collateral shortfall, and unlocks the book.
8. *(Maintenance)* `compact_active_book` (`137`, optional `max_rows + max_legs` chunking) — reclaims dead rows, dead legs, and unused operators.
9. *(Recovery)* `abort_proof_session` (`146`) or `abort_delta_stage` (`149`) if a cycle fails mid-flight; `close_proof_session` (`152`) / `close_active_book` (`138`) to reclaim rent when shutting down.

> **Critical LIFO ordering rule:** When `SplitMarket` pushes `k` child frames onto the stack, it pushes `children[0], ..., children[k - 1]` in order. Because the DFS stack is LIFO, the verifier pops **`children[k - 1]` first** and `children[0]` last. Serialize child subtrees in **reverse order** (`k - 1` down to `0`).

### 3. Core Engineering Principles for Designing a Solver

1. **Decompose by subadditivity, not connected components:** Naive Union-Find lets a few 4–6 leg cross-league parlays merge 20+ games into one huge island. Instead: bucket rows by exact event set, close single-game buckets in 1 op (`LeafEventGrid`/`LeafEventStaircase`/`LeafFightGrid`/`LeafCliques`), greedily merge high-savings neighbors within `<= 4–5` events and `<= 256` rows, isolate low-value bridge parlays (or split them fractionally with bps weights), and pack unnettable rows into one `LeafSum` island.
2. **Lower-bound rollouts + binary search for `cap_c`:** Run randomized outcome rollouts + 1-flip local hill climbing to get an achievable payout lower bound `L`, then binary-search `cap_c ∈ [L, gross]` using a bounded DFS builder until within your relative tolerance (e.g. `20 bps` fast, `0 bps` exact).
3. **Pack transactions by both wire size and CU budget:** Pack multiple instructions per tx respecting wire limits (~1,180 B legacy / ~3,800 B V1) and CU budgets (~900k–1.1M CU/tx). For dense `EventGrid`/`EventStaircase`/`FightGrid` leaves whose estimated CU approaches 1.4M, split them into `LeafGridChunk` (`6`) cell ranges across instructions.
4. **Import the on-chain verifier directly:** Import `spamm_aggregator` as a Rust library with `default-features = false` (as [`portfolio_prover/Cargo.toml`](portfolio_prover/Cargo.toml) does) and call `build_split_children`, `eval_leaf_*`, `eval_mod_row_profit`, `compute_book_row_ticket_type_hash`, and `fold_log_hash` directly. Proofs verified against these functions are guaranteed to pass on-chain.

#### Where a custom solver can beat the reference prover
- **ILP / min-cut island partitioning & fractional bridge splitting:** Saves another 5–15% on dense round-robin parlay books.
- **1-step / 2-step lookahead split ordering:** Shrinks proof trees on asymmetric books where one large parlay dominates.
- **Exact maximum-weight clique cover (`LeafCliques`):** Bron–Kerbosch or exact `<= 16`-clique cover on heavy prop books.
- **Dynamic fee vs. capital-efficiency tuning:** Tight `0 bps` proofs before kickoff; fast cached-island updates during quiet windows.

---

## Part 4: Real Collateral Reduction Examples

All figures below report **total-payout encumbrance** (`stake + profit`). Because bettor stakes are already pooled in the liability vault, **MM-funded capital** is `encumbrance - open_stakes`.

### 1. 60-game realistic weekend (`ix_portfolio_realistic_weekend`)
1,056 tickets across 60 games in 5 leagues (EPL, Euro Soccer, NBA, NHL, NFL) mixing singles, doubles, SGPs, SGP+ tickets, 3–8 leg parlays, and player props:

| Scenario | Gross Payout (No Netting) | Proved Encumbrance | Total-Payout Reduction | MM-Funded Capital (No Netting → Proved) | MM-Funded Reduction |
| --- | ---: | ---: | ---: | ---: | ---: |
| All-at-once | \$1,273,497.95 | \$586,752.86 | **53.9%** | \$816,787.95 → \$130,042.86 | **84.1%** |
| 3-wave, Wave 1 | \$516,054.96 | \$238,576.62 | **53.8%** | \$340,904.96 → \$63,426.62 | **81.4%** |
| 3-wave, Wave 2 | \$485,395.92 | \$228,812.11 | **52.9%** | \$295,455.92 → \$38,872.11 | **86.8%** |
| 3-wave, Wave 3 | \$324,514.84 | \$144,207.54 | **55.6%** | \$208,174.84 → \$27,867.54 | **86.6%** |

### 2. 24-game mixed weekend (`ix_portfolio_weekend_sim`)
24 games across EPL (8), NBA (8), and NFL (8) with 130 live `BookRow`s mixing straights, spreads, totals, BTTS, Correct Score ladders, First Goalscorer cliques, SGPs, cross-league parlays, 15-leg longshots, partial cashouts, live rollbacks, freebets, and boosted parlays:

| Solver Configuration | Gross Payout | Proved Encumbrance | Reduction | Transactions | Total CUs |
| --- | ---: | ---: | ---: | ---: | ---: |
| Subadditive islands + V1/CU batching | \$11,662.63 | \$3,683.69 | **68.4%** | **13** | **3.12M** |

After the 8 EPL matches settle, Wave 3 proves **\$1,944.52**. Stress-testing that exact remaining book against **2,000 adversarial random outcomes** (settling winners before losers) yields a maximum realized payout of **\$1,608.96**—zero solvency violations.

### 3. Focused book reductions
- **4-game complete 16-parlay book:** \$2,560 gross → **\$160 proved** (**16× / 93.75% reduction**, exact theoretical minimum).
- **Multi-line NFL game (`LeafEventStaircase`):** ML, -3.0, -3.5, -6.5, 44.5, 47.5 + spread × total SGPs: \$3,459.83 gross → **\$1,775.22 proved** (**48.7% reduction** in **1 op**, ~61k CU).
- **EPL First Goalscorer + Correct Score ladder (`LeafCliques` + `LeafEventGrid`):** \$850 gross → **\$450 proved**.
- **Live parlay with in-play rollback protection:** \$5,100 gross → **\$3,600 proved** (**29.4% reduction** while keeping full `snap_ts`-anchored rollback reserve).
- **Balanced 2-way straight book (Mode 0, 1, or 2):** \$200 Home @ 2.00x + \$200 Away @ 2.00x = \$800 gross → **\$400 proved** (**50% total-payout reduction**, **100% MM-funded capital reduction**—\$0 of MM equity locked).
