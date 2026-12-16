# How SPAMM Liability Netting Works (and How to Build Your Own Solver)

## Part 1: The 3-Minute Mental Model

If you understand how a prediction market or sportsbook book works, you already understand the core problem SPAMM netting solves: **gross payout is a terrible measure of true risk, but on Solana you can't just let a market maker self-report their net exposure.**

Here is the intuition you need to understand the system and explain it—before diving into the Solana accounts, opcodes, and solver math in Parts 2–4.

---

### 1. The collateral problem onchain

When a market maker (MM) accepts a bet on SPAMM, the bettor's stake goes straight into the MM's onchain **liability vault** (a token account). The program tracks **encumbrance**: the total payout (`stake + profit`) the vault must guarantee for all open bets. The MM can never withdraw tokens if doing so would drop the vault below `encumbrance`.

Because the bettor's stake is already sitting in the vault, the MM only has to fund the difference: `encumbrance - open_stakes`.

Now suppose an MM takes two bets on the same Arsenal vs. Chelsea match:
- \$100 on Arsenal to win at 2.00x (payout \$200)
- \$100 on Chelsea to win at 2.00x (payout \$200)

Without netting, a naive contract adds them up and locks **\$400** of encumbrance—forcing the MM to post \$200 of their own capital on top of the \$200 in bettor stakes. That makes no sense economically: Arsenal and Chelsea can't both win. If either wins, the vault pays \$200; if the match is cancelled, it refunds \$200. The true worst-case payout is **\$200**, so the MM should need **\$0 of their own capital**.

On a centralized exchange or sportsbook, an internal risk engine computes that worst case off-chain and reuses collateral across opposing outcomes, spreads, totals, and parlays. Onchain, you can't trust an MM's off-chain risk engine: if an MM under-reports exposure and withdraws from the vault, winning bettors don't get paid.

The Solana program itself has to **deterministically verify** that the vault covers every possible combination of outcomes—including parlays, same-game parlays (SGPs), pushes, quarter-ball Asian lines, cancellations, partial cashouts, and live in-play rollbacks—without blowing Solana's compute unit (CU) or transaction size limits, and without locking up hot accounts during busy games.

---

### 2. How SPAMM solves it: two modes

SPAMM lets each MM vault choose between two ways of proving its worst-case payout:

#### Mode 0: Instant per-game tables (zero off-chain infra)
For single-game straight bets and SGPs, the program maintains a compact payoff table per game right inside the bet-fill transaction—a scoreline grid for soccer/hockey, a margin × total staircase for NBA/NFL, or a fight-outcome grid for MMA/boxing. When a new bet comes in, the program updates the cells and sets encumbrance to the peak cell. It's instant and requires no off-chain solver, though it doesn't net across different games.

#### Mode 1: Asynchronous portfolio proofs (the full-book engine)
Real books have cross-game parlays, player props, and thousands of open tickets. Evaluating the exact worst case across all of them inside a single `fill_bet` transaction would hit Solana's CU and account-lock limits immediately.

Instead, Mode 1 separates **taking bets** from **proving risk** using an off-chain prover / onchain verifier pattern:

1. **Hot path stays dirt-cheap:** When a bet fills or settles, the program doesn't touch the big portfolio state or run any risk math. It just adds the new bet's gross payout to `encumbrance` (safe by default) and folds the bet's details into a **rolling SHA-256 hash chain** (`log_hash`), emitting a compact binary log record.
2. **Off-chain solver does the heavy lifting:** An off-chain solver reads the open book and the log stream, breaks the portfolio into manageable independent chunks ("islands"), and searches for a tight upper bound on the worst-case payout across all outcome combinations.
3. **Onchain verifier checks the proof:** The solver streams a compact decision-tree proof back to Solana. The program verifies the math step-by-step and lowers `encumbrance` to the newly proved worst-case bound—unlocking the MM's capital **without ever pausing fills or settlements**.

On realistic multi-league weekend books (singles, SGPs, props, and 3–8 leg parlays), this cuts total-payout encumbrance by **~54–68%** and MM-funded capital by **~81–87%**.

---

### 3. Why you can't cheat it

Five guarantees keep the vault solvent regardless of what the MM or solver does:

1. **The solver is untrusted:** The onchain verifier checks every branch of the proof. A buggy or malicious solver can only fail a transaction or prove a *looser* (higher) bound—it can never under-collateralize the vault.
2. **You can't cherry-pick the book:** Every fill, settlement, cashout, and rollback is chained into a rolling SHA-256 `log_hash`. Before a proof session can start, the synced onchain book's hash must match the snapshot hash byte-for-byte. Dropping or altering a single ticket is cryptographically impossible.
3. **Trading never pauses while proving:** A proof takes multiple transactions to stream. Meanwhile, live bets keep filling and old bets keep settling. New fills after the snapshot stay reserved at 100% gross until the next proof cycle; payouts actually sent out subtract from the bound.
4. **Settlement order can't rug the vault:** Suppose Arsenal vs. Chelsea is netted to \$200, and Arsenal wins. If the MM settles the *losing* Chelsea bet first and encumbrance dropped on a loss, the MM could withdraw before Arsenal gets paid. In SPAMM, **settling a loser reduces `encumbrance` by \$0**—encumbrance only drops by tokens actually paid out of the vault.
5. **One source of truth for grading:** Opposing bets can only net against each other if they share an approved oracle/operator and resolve against the same write-once onchain result account (e.g., one final `(home_score, away_score)` for the whole match). Contradictory grading across markets is structurally impossible.

---

> **Where to go next:** Parts 2–4 below cover the exact Solana PDAs, instruction layouts, `NV1L` log format, tree-verification opcodes, solver heuristics, and real benchmark numbers. Once you've got the mental model above down, you can feed those sections to an AI assistant alongside the repo to start building or tuning a custom solver.

---

## Part 2: How the onchain System Guarantees Solvency

### Core onchain objects

- **Operator:** The oracle/grader pubkey assigned to a market. Only operators whitelisted in `ConfigPda.netting_operators` (up to 32 pubkeys) are **approved netting operators**. Unapproved operators still work permissionlessly on SPAMM, but their bets always require 100% gross collateral.
- **`EventResultPda`:** Write-once PDA per `(operator, event_id, period)` holding final scores (`home_score`, `away_score`), fight outcome metadata, or `Cancelled`. Every score-derived or fight-derived market on that event/period evaluates deterministically from this single account.
- **`MarketResultPda`:** Write-once PDA per `(operator, event_id, player, mkt, period)` holding `Resolved(winning_side)`, `Push`, `HalfWin`, or `Cancelled` for non-score markets (player props, goalscorers, futures).
- **`MmEncumbrancePda` (183 bytes):** Per-`(mm_program, mint)` accounting header storing `encumbrance`, `open_total_payout`, `portfolio_mode`, rolling `seq` and `log_hash`, lifetime monotonic `cum_payout_added` and `cum_payouts_paid`, snapshot fields (`snap_seq`, `snap_log_hash`, `snap_ts`, `snap_cum_payout_added`, `snap_cum_payouts_paid`), `last_verified_ts`, and open vault/ticket counters.
- **`ActiveBookRowsPda` & `ActiveBookLegsPda` (Mode 1):** Reallocatable PDAs holding the synced active book: up to `8` operator pubkeys, up to `4,096` `BookRow`s (64 bytes each), and a pool of `BookLeg`s (32 bytes each). Identical tickets (same legs, sides, operators, rollback deadlines, and—for parlays—leg odds) collapse into one `BookRow` whose `stake` and `reserved_profit` are summed.

### The five solvency pillars

#### 1. Contradictory grading cannot break netting
Two legs can only net or mutually exclude each other if they share the **same approved operator** and (for score/fight markets) evaluate against the same write-once `EventResultPda`. If a match finishes 2-1, every 1X2, spread, total, BTTS, and correct-score market on that `EventResultPda` computes its grade from `(2, 1)` deterministically. Bets from unapproved operators are never netted.

#### 2. Settlement order cannot drain the vault
Suppose an MM has \$100 on Arsenal and \$100 on Chelsea netted to \$200 encumbrance. Arsenal wins. If the MM settles the *losing* Chelsea bet first and encumbrance dropped on a loss, the MM could withdraw before the Arsenal winner settled.

SPAMM enforces one strict rule: **settlement only reduces `encumbrance` by the actual tokens paid out of the liability vault.**

- **Loss:** \$0 paid out → `encumbrance` does **not** decrease.
- **Push / Cancel:** \$100 stake refunded → `encumbrance` drops by \$100.
- **Win (2.00x):** \$200 paid out → `encumbrance` drops by \$200.

Because remaining worst-case liability never exceeds `initial_worst_case - payouts_already_made`, settling in any adversarial order (losers first, winners first, or mixed) can never cause insolvency. After losers are removed from the active book, the next proof cycle lowers `encumbrance` to match the smaller remaining book.

#### 3. Rolling SHA-256 `log_hash` prevents cherry-picking
In Mode 1, `fill_bet` and `settle_bet` do not touch `ActiveBookRowsPda` or `ActiveBookLegsPda` (keeping hot paths fast and avoiding write-lock contention). Instead, every Mode 1 fill, settlement, cashout, or rollback updates `MmEncumbrancePda`:

```text
seq      += 1
log_hash  = sha256(prev_log_hash || op || ticket_type_hash || stake_le || reserved_profit_le)
```

where `op` is `1` (`ADD`) or `2` (`REMOVE`), and unconditionally emits an `NV1L` v2 binary log record via `sol_log_data`. When the prover replays those deltas into `ActiveBookRowsPda` via `apply_log_delta`, the program folds the identical SHA-256 chain into `synced_log_hash` and increments `synced_seq`. `start_proof_session` requires `synced_seq == snap_seq` and `synced_log_hash == snap_log_hash`—making it cryptographically impossible to drop, alter, or reorder a single ticket.

Zero-profit partial cashout slices (e.g., a 1-atom dust partial cashout whose floor profit is `0`) are kept alive in `ActiveBookRowsPda` as long as `row.stake > 0 || row.reserved_profit > 0`, and cleanly replay `REMOVE(stake, 0)` on settlement.

#### 4. Non-blocking async catch-up (trading never pauses)
A proof cycle spans multiple transactions while new bets keep filling and old bets keep settling. `MmEncumbrancePda` tracks two lifetime monotonic counters:

- `cum_payout_added`: cumulative `stake + reserved_profit` added by fills (plus any post-deadline late-rollback bumps)
- `cum_payouts_paid`: cumulative tokens paid out of the liability vault by settlements

`snapshot_portfolio` copies `(seq, log_hash, clock.unix_timestamp, cum_payout_added, cum_payouts_paid)` into snapshot fields on `MmEncumbrancePda`. Live fills and settlements continue advancing the live counters. When `finalize_proof_session` finishes proving that the snapshot book had worst-case payout `C`:

```text
added_since     = cum_payout_added - snap_cum_payout_added
paid_since      = cum_payouts_paid - snap_cum_payouts_paid
new_encumbrance = min(current_encumbrance, saturating_sub(C + added_since, paid_since))
```

Bets filled after the snapshot stay reserved at 100% gross (`+ added_since`) until the next proof cycle nets them; payouts already transferred out subtract (`- paid_since`); and `min(current_encumbrance, ...)` guarantees a loose proof can never accidentally raise encumbrance.

#### 5. Mode 1 streaming DFS tree verification
Because worst-case payout is subadditive:

```text
max_w (P_A(w) + P_B(w))  <=  max_w P_A(w)  +  max_w P_B(w)
```

a proof partitions all live rows (up to `4,096`) into disjoint **islands** of up to `256` rows each. `ProofSessionPda` (4,550 bytes) tracks a 4,096-bit `covered_mask` so `finalize_proof_session` can verify every live row was covered by at least one island, and accumulates `running_total_c += island_cap_c`.

Inside each island, the verifier maintains an explicit LIFO DFS stack of up to `24` `StackFrame`s. Each frame holds:

- `full_mask` (256 bits): rows that can still win at full `stake + reserved_profit`.
- `mod_mask` (256 bits): rows with at least one voided/pushed/half-graded/rolled-back leg on this branch, paying `stake + eval_mod_row_profit(row, drops)`.
- `stake_only_mask` (256 bits): rows that can only refund `stake` (pushed/cancelled singles, or losing live singles still inside their rollback window).
- `drops` (up to `8` `PathDrop` entries): exact records of dropped/halved legs along the current DFS path, tightening `ModifiedWin` math.

`start_island` pushes one root frame with all island rows in `full_mask`. The prover then streams any combination of **6 opcodes** (`TreeOp`) via `step_verify_tree` until stack height reaches `0`:

| Opcode | Name | Wire Size | What the onchain verifier checks |
| :---: | --- | --- | --- |
| `0` | `SplitMarket(local_row, leg_idx)` | 3 B | Pops top frame, branches into every winning side of that approved market, plus a Cancel/Push child (scoping `DROP_KIND_EVENT_CANCEL` only to legs sharing the same `ResultPda`) and Quarter-Ball `HalfWin`/`HalfLost` children where applicable. Live legs with `session.snap_ts <= leg.rollback_deadline` are **never killed** on a loss (parlays downgrade to `mod_mask`; singles move to `stake_only_mask`). Pushes all children onto the stack. |
| `1` | `LeafSum` | 1 B | Pops top frame and verifies `sum(full: stake+profit) + sum(mod: stake+mod_profit) + sum(stake_only: stake) <= cap_c`. |
| `2` | `LeafCliques(num_groups, masks)` | `2 + 32*g` B | Partitions all alive rows into `1..=8` groups. Within each multi-row group, every pair must strictly conflict on an approved, pregame, non-pushable market (excluding 2-sided `MarketResultPda` legs). Shared-`ResultPda` cliques charge `max(max_full, sum_mod)`; independent-`ResultPda` cliques (e.g. distinct-player `Nth Scorer`) charge `sum_cancel + max(full_r - cancel_r)` so simultaneous DNPs are covered. |
| `3` | `LeafEventGrid(local_row, leg_idx)` | 3 B | Projects eligible pregame score-derived rows on one `(operator, event_id, period)` onto a stack-local 83-cell scoreline grid (`0..=7 x 0..=7` + 19 `8+` overflow cells), plus `cancel_total` scoped to `EventResultPda` legs. Non-eligible/other-event rows add conservatively on top. Verifies `max(grid_peak, cancel_total) + extra <= cap_c`. |
| `4` | `LeafEventStaircase(local_row, leg_idx)` | 3 B | High-scoring-sport counterpart (NBA/NFL/etc.): projects ML, 1X2, spreads, totals, and SGPs on one `(operator, event_id, period)` onto a stack-local Margin × Total staircase of up to `12 x 12` cuts (169 cells), skipping mathematically impossible `(margin, total)` boxes. Captures exact cross-line implications in **1 op**. |
| `5` | `LeafFightGrid(local_row, leg_idx)` | 3 B | Combat-sports counterpart (MMA/Boxing): projects fight winner, method of victory, round, and go-the-distance markets/SGPs on one `(operator, event_id, period)` onto a stack-local fight-outcome grid. |

**Security property:** The prover is **completely untrusted**. A buggy or malicious prover can only cause a transaction to fail or produce a *looser* (higher) encumbrance bound—it can never under-collateralize the vault.

#### Prover permissions & atomic delta replay
- All Mode 1 book-sync, staging, proof-session, and abort instructions are strictly gated to **`mm_config.admin`** or **`config.authority`** — there is no permissionless fallback or third-party stale-session abort, preventing external griefing or book-lock spam.
- `start_island`, `step_verify_tree`, and `finalize_proof_session` bind the signer to `session.payer`.
- **Single-tx atomic sync (`apply_log_delta`):** Always requires `synced_seq == snap_seq` and `synced_log_hash == snap_log_hash` at the end of the instruction. Any malformed or incomplete delta reverts the transaction atomically, leaving `ActiveBookRowsPda` untouched.
- **Multi-tx atomic catch-up (`DeltaStagePda`):** When a delta gap exceeds one transaction, `stage_log_delta` (`147`) appends and SHA-256-verifies chunks (including `REMOVE` non-underflow checks) into a temporary `DeltaStagePda` **without mutating `ActiveBookRowsPda`**. Once `staged_log_hash == snap_log_hash`, `committed` flips to `1` and `commit_staged_deltas` (`148`) applies the verified ops across 1+ transactions before closing `DeltaStagePda` and refunding rent. If any staged chunk is wrong, `abort_delta_stage` (`149`) closes `DeltaStagePda` (`apply_off == 0`) with zero impact on `ActiveBookRowsPda`.

### Mode 0 (Instant Per-Event Netting) in detail

For MMs who want zero off-chain prover infrastructure, Mode 0 (`portfolio_mode = 0`) creates a `NettingPda` per `(mm_program, event_id, period, operator, mint)` with a shared 23-byte `NettingCommonHeader` and one of **4** payoff structures:

| `NettingKind` | Initial / Fixed Size | Best For | Mechanics |
| :---: | --- | --- | --- |
| `1` — `FixedScorelineGrid` | 695 B (fixed) | Soccer, hockey, baseball | 83-cell scoreline table (`0..=7 x 0..=7` + 19 `8+` overflow cells). |
| `2` — `Dynamic2DStaircase` | Starts at 225 B, grows on demand | NBA, NFL, moving spreads/totals | Starts 1×1, inserts margin/total cuts on first bet at a new line (up to `16 × 16` cuts), skipping impossible `(margin, total)` boxes. |
| `3` — `Separate1DStaircases` | 1,337 B (fixed) | Ultra-volatile live games | Independent 1D margin and 1D total axes when 2D cut budgets would fill up. |
| `4` — `FightGrid` | Fixed per fight rounds | MMA, Boxing | Exact outcome grid over fighter × method × round + draw/no-contest. |

**Half-atom (`2x`) linear cell storage:** All Mode 0 cells store payouts in **half-atoms** (`2 * token_atoms`) so quarter-ball `HalfWon` (`2*stake + profit`) and `HalfLost` (`stake`) deltas are exact integers without floor/ceil rounding drift. Odd partial cashouts (e.g., cashing out `49,999` of `100,000` on an `O/U 0.25` line) unwind to exact `0` on settlement, allowing `close_netting_account` to reclaim rent cleanly. `peak` and `event_cancelled_payout` remain in `1x` token atoms via `ceil_half_atoms`, and vault encumbrance is updated by `max(peak, event_cancelled_payout)` directly inside `fill_bet` / `fill_parlay`.

---

## Part 3: Building Your Own Mode 1 Solver

Because the onchain verifier only checks proof validity—not how you found the proof—any MM can replace or customize the solver in [`portfolio_prover/`](portfolio_prover/Cargo.toml) to match their book's bet mix, latency target, and priority-fee budget.

### 1. Required Inputs

To build a proof cycle for one `(mm_program, mint)` vault, your solver needs four inputs:

1. **PDA addresses (deterministic):**
   - `config_pda`: `["config"]`
   - `mm_config_pda`: `["mm_config", mm_program]` (owned by `mm_program`)
   - `mm_encumbrance_pda`: `["encumbrance", mm_program, mint]`
   - `active_book_rows_pda`: `["active_book_rows", mm_program, mint]`
   - `active_book_legs_pda`: `["active_book_legs", mm_program, mint]`
   - `proof_session_pda`: `["proof_session", mm_program, mint]`
   - `delta_stage_pda`: `["delta_stage", mm_program, mint]` *(multi-tx delta catch-up only)*
2. **Protocol config (`ConfigPda`):** Read `netting_operators[..num_netting_operators]` (approved operators allowed in `SplitMarket`, `LeafCliques`, and event-grid/staircase/fight leaves) and `live_rollback_bucket_secs` (default `300`).
3. **onchain vault & book state:**
   - From `MmEncumbrancePda`: live `seq`, `log_hash`, `encumbrance`, `open_total_payout`, `portfolio_mode`, and snapshot fields (`snap_seq`, `snap_log_hash`, `snap_ts`).
   - From `ActiveBookRowsPda` + `ActiveBookLegsPda`: `synced_seq`, `synced_log_hash`, `session_locked`, the vault's operator table (up to `8` pubkeys), all `BookRow`s (64 B each), and all `BookLeg`s (32 B each, including `rollback_deadline`: `0` pregame, bucketed timestamp for live, `u32::MAX` after late rollback).
   - Pick a solver `eval_ts` **no later than** the onchain `snap_ts` (e.g., `now - 30s` if solving ahead of `snapshot_portfolio`, or the exact onchain `snap_ts` after `snapshot_portfolio` lands) so your live rollback-window checks match the verifier.
4. **The delta stream (`synced_seq + 1 ..= snap_seq`):**
   - Either directly from your MM's own fill/settle database, **or** parsed from Solana transaction logs via `NV1L` v2 binary `sol_log_data` records:

| Offset | Size | Field |
| --- | --- | --- |
| `0` | 4 | Magic `"NV1L"` |
| `4` | 1 | Version (`2`) |
| `5` | 1 | `op`: `1` = `ADD`, `2` = `REMOVE` |
| `6` | 32 | `mm_encumbrance_pda` pubkey |
| `38` | 8 | `seq` (`u64` LE) |
| `46` | 8 | `stake` (`u64` LE) |
| `54` | 8 | `reserved_profit` (`u64` LE) |
| `62` | 32 | `ticket_type_hash` (`[u8; 32]`) |
| *(REMOVE ends here — 94 bytes)* | | |
| `94` | 1 | `kind` (`0` = single, `1` = parlay) |
| `95` | 1 | `num_legs` (`u8`, `1..=40`) |
| `96` | `num_legs * 63` | Canonical legs: `event_id(11) \|\| player(8) \|\| mkt(2) \|\| period(1) \|\| operator(32) \|\| side(1) \|\| rollback_deadline(4) \|\| odds_scaled(4)` |

**Canonical `ticket_type_hash` rules** (must match onchain byte-for-byte):
- **Singles (`kind = 0`):** `odds_scaled` is zeroed to `0` before hashing, so all singles on the same `(market, side, rollback_deadline)` merge into one `BookRow` regardless of execution odds.
- **Parlays (`kind = 1`):** Legs are sorted canonically and keep their `odds_scaled` (scaled by `10_000`, so `2.50x = 25_000`), because `ModifiedWin` divides out dropped legs' odds.

### 2. Required Outputs: Exact onchain Instructions & Account Lists

Every Mode 1 proof cycle executes these instructions against the SPAMM aggregator program in order (standard accounts shorthand: `mm` = `mm_program`, `mm_cfg` = `mm_config_pda`, `cfg` = `config_pda`, `enc` = `mm_encumbrance_pda`, `rows` = `active_book_rows_pda`, `legs` = `active_book_legs_pda`, `ps` = `proof_session_pda`, `ds` = `delta_stage_pda`, `clk` = `clock_sysvar`, `rent` = `rent_sysvar`, `sys` = `system_program`; `w` = writable, `s` = signer):

| Disc | Instruction | Accounts (in exact order) | Wire Data |
| :---: | --- | --- | --- |
| `136` | `grow_active_book` *(optional)* | `[payer(ws), mm, mm_cfg, cfg, enc, mint, rows(w), legs(w), rent, sys, clk]` | `[136, add_rows_bytes(u32 LE), add_legs_bytes(u32 LE)]` (max `10,240` B per ix) |
| `140` | `snapshot_portfolio` | `[auth(s), mm, mm_cfg, cfg, enc(w), mint, rows, clk]` | `[140]` |
| `141` | `apply_log_delta` *(1-tx atomic sync)* | `[auth(s), mm, mm_cfg, cfg, enc, mint, rows(w), legs(w), clk]` | `[141, op_stream...]` (must converge to `snap_log_hash` or reverts atomically)<br>• `0`: `ADD_EXISTING(row_idx: u16, stake: u64, profit: u64)`<br>• `1`: `ADD_NEW(kind: u8, stake: u64, profit: u64, num_legs: u8, legs[63B * n])`<br>• `2`: `REMOVE(row_idx: u16, stake: u64, profit: u64)` |
| `147` | `stage_log_delta` *(multi-tx catch-up)* | `[payer(ws), mm, mm_cfg, cfg, enc, mint, rows, ds(w), rent, sys, clk]` | `[147, op_stream...]` (appends & hash-verifies into `DeltaStagePda` without mutating `rows`; sets `committed = 1` on `snap_log_hash` match) |
| `148` | `commit_staged_deltas` *(multi-tx catch-up)* | `[auth(s), payer(w), mm, mm_cfg, cfg, enc, mint, rows(w), legs(w), ds(w), clk]` | `[148]` or `[148, max_ops(u16 LE)]` (applies verified ops from `ds` to `rows`/`legs`; closes `ds` refunding rent when done) |
| `149` | `abort_delta_stage` *(recovery)* | `[auth(s), payer(w), mm, mm_cfg, cfg, enc, mint, ds(w), clk]` | `[149]` (closes unapplied `ds` when `apply_off == 0`, refunding rent with `rows` untouched) |
| `142` | `start_proof_session` | `[payer(ws), mm, mm_cfg, cfg, enc, mint, rows(w), ps(w), rent, sys, clk]` | `[142]` (allocates 4,550 B `ProofSessionPda` and locks book) |
| `143` | `start_island` *(once/island)* | `[auth(s), mm, mm_cfg, cfg, enc, mint, rows, ps(w), clk]` | `[143, cap_c(u64 LE), num_rows(u16 LE), global_row_0(u16 LE), ...]` |
| `144` | `step_verify_tree` *(1+ ixs/island)* | `[auth(s), mm, mm_cfg, cfg, enc, mint, rows, legs, ps(w), clk]` | `[144, TreeOp_0, TreeOp_1, ...]` (concatenated opcodes `0..=5`) |
| `145` | `finalize_proof_session` | `[auth(s), session_payer(w), mm, mm_cfg, cfg, enc(w), mint, rows(w), ps(w), clk, sys]` | `[145]` (updates `encumbrance`, unlocks book, closes `ps` refunding rent) |
| `137` | `compact_active_book` *(maintenance)* | `[auth(s), mm, mm_cfg, cfg, enc, mint, rows(w), legs(w), clk]` | `[137]` (drops dead rows with `stake == 0 && reserved_profit == 0`, compacts leg pool, and evicts unused operators from the 8-slot operator table) |
| `146` | `abort_proof_session` *(recovery)* | `[auth(s), session_payer(w), mm, mm_cfg, cfg, enc, mint, rows(w), ps(w), clk, sys]` | `[146]` (unlocks book and closes `ps` if a cycle aborts partway) |

> **Critical LIFO ordering rule:** When `SplitMarket` pushes `k` child frames onto the stack, it pushes `children[0], children[1], ..., children[k - 1]` in order. Because the DFS stack is LIFO, the verifier pops **`children[k - 1]` first** and `children[0]` last. Your serialized `TreeOp` stream must emit child subtrees in **reverse order** (`k - 1` down to `0`).

### 3. Core Engineering Principles for Designing a Solver

A Mode 1 solver makes four coupled decisions: **(1) island partitioning**, **(2) per-island `cap_c`**, **(3) DFS split ordering**, and **(4) leaf selection & transaction packing**.

#### Principle 1: Decompose by subadditivity, not connected components
Naive Union-Find (putting any two rows that share a game into one island) blows up on real slates: a handful of 4–6 leg cross-league lottery parlays bridge 24 games into one giant 18-game connected component whose `SplitMarket` tree has `2^18`–`3^18` leaves.

Because splitting an island is **always valid** (it only trades away cross-island netting, never solvency), cut weak bridges deliberately:
1. **Bucket rows by exact event set first:** Singles/SGPs/props on Game A go into `{A}`; 2-leg parlays on A+B go into `{A, B}`.
2. **Collapse single-game buckets in 1 op:** Almost every `{A}` bucket closes immediately with `LeafEventGrid`, `LeafEventStaircase`, `LeafFightGrid`, or `LeafCliques`.
3. **Greedily merge high-savings neighbors:** Merge `{A}` and `{A, B}` only if their union stays small (e.g., `<= 4–5` events and `<= 256` rows) and a fast probe shows real collateral savings over `cap(A) + cap(B)`.
4. **Absorb bridge parlays selectively:** Absorb a multi-game parlay into an existing island only if it saves capital without blowing up event count; otherwise isolate it so a \$5 longshot never poisons a \$50k cluster.
5. **Coalesce pure `LeafSum` rows:** Unapproved-operator or isolated unnetted rows cannot net; pack them all into one `LeafSum` island (1 op total) to save `start_island` + `step_verify_tree` overhead.

#### Principle 2: Lower-bound rollouts + binary search for `cap_c`
Inside each island:
1. **Monte Carlo lower bound (`L`):** Run 100–200 randomized outcome rollouts + 1-flip local hill climbing on the island's markets to find a concrete achievable outcome payout `L`. No valid proof can ever prove `< L`.
2. **Binary search on `cap_c ∈ [L, gross]`:** For each candidate `cap_c`, run a bounded DFS builder (e.g. `256–512` ops):
   - Try `LeafSum` first (1 byte, minimal CU).
   - Next try `LeafCliques` (greedy maximal pairwise-conflicting partition into `<= 8` groups), `LeafEventGrid`, `LeafEventStaircase`, and `LeafFightGrid` for eligible games in the frame.
   - Otherwise pick the highest-leverage split market (highest opposing conflict weight across sides, preferring low-branching 2-way/3-way non-pushable markets) and recurse on its children.
   - Stop once `hi - lo` is within your relative tolerance (e.g., `20 bps` for fast cycles, `0 bps` for exact optimality).

#### Principle 3: Pack transactions by both wire size and CU budget
Never send one instruction per transaction. Pack multiple instructions (`snapshot_portfolio` + `apply_log_delta` + `start_proof_session` + multiple `start_island` / `step_verify_tree` + `finalize_proof_session`) into each transaction while respecting:
- **Wire limit:** `~3,800 B` for Solana V1 transactions (4 KB max) or `~1,180 B` for legacy 1,232 B transactions.
- **CU budget:** Estimate CU per `TreeOp` (`LeafEventStaircase`, `LeafEventGrid`, `LeafFightGrid`, and `LeafCliques` cost more than `SplitMarket` / `LeafSum`) and pack up to `~900k–1.1M` CU per tx (with `SetComputeUnitLimit` around `1,300,000`).

#### Principle 4: Never re-implement the onchain verifier math by hand
Subtle drift between your off-chain simulator and the onchain verifier (e.g., quarter-ball branching, `eval_mod_row_profit` after multiple `PathDrop`s, independent-`ResultPda` clique pricing, or LIFO child ordering) wastes debugging time.

Import `spamm_aggregator` directly as a normal Rust library with `default-features = false` (just like [`portfolio_prover/Cargo.toml`](portfolio_prover/Cargo.toml)) to call the **exact** onchain primitives:
- `build_split_children`
- `eval_leaf_sum`, `eval_leaf_cliques`, `eval_leaf_event_grid`, `eval_leaf_event_staircase`, `eval_leaf_fight_grid`
- `eval_mod_row_profit`
- `compute_book_row_ticket_type_hash` and `fold_log_hash`

Any proof constructed against these primitives is guaranteed to pass onchain verification on the first try.

#### Where a custom solver can beat the reference prover
1. **ILP / min-cut island partitioning:** Replacing greedy pairwise merging with an integer linear program or weighted min-cut partitioner can save another 5–15% on round-robin parlay books.
2. **1-step / 2-step lookahead split ordering:** Minimizing the worst child upper bound rather than immediate conflict weight shrinks trees on asymmetric books where one large parlay dominates.
3. **Exact maximum-weight clique cover (`LeafCliques`):** Using Bron–Kerbosch or exact `<= 8`-clique cover on heavy prop books (30–100 props on one match) tightens `LeafCliques` leaves beyond the greedy heuristic.
4. **Dynamic fee vs. capital-efficiency tuning:** Run tight `0 bps` proofs before kickoff when volume peaks, and fast/cheap loose proofs during quiet periods.

---

## Part 4: Real Collateral Reduction Examples

All figures below report **total-payout encumbrance** (`stake + profit`). Because bettor stakes are already pooled in the liability vault, the **MM-funded capital** is `encumbrance - open_stakes`.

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
- **4-game complete 16-parlay book** (every combination of 4 binary games): \$2,560 gross → **\$160 proved** (**16x / 93.75% reduction**, exact theoretical minimum—one combination wins \$160, and a full cancel refunds the same \$160 of stakes).
- **Multi-line NFL game (`LeafEventStaircase`):** ML, -3.0, -3.5, -6.5, 44.5, 47.5 (both sides) + spread × total SGPs: \$3,459.83 gross → **\$1,775.22 proved** (**48.7% total-payout reduction**, exact worst case in **1 op**, ~61k CU).
- **EPL First Goalscorer + Correct Score ladder (`LeafCliques` + `LeafEventGrid`):** \$850 gross → **\$450 proved** (accounting for independent `MarketResultPda` simultaneous-DNP cancel refunds on distinct players alongside the exact scoreline grid peak).
- **Live parlay with in-play rollback protection:** \$5,100 gross → **\$3,600 proved** (**29.4% reduction** while keeping full `snap_ts`-anchored rollback reserve so the vault stays solvent after an in-play leg rolls back and settles as `ModifiedWin`).
- **Balanced 2-way straight book (Mode 0 or Mode 1):** \$200 on Home @ 2.00x + \$200 on Away @ 2.00x = \$800 gross → **\$400 proved** (**50% total-payout reduction**, **100% MM-funded capital reduction**—\$0 of MM equity locked).
