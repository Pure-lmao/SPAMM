# Kalshi Combo Simulation — Work So Far

Benchmarking SPAMM's portfolio netting prover (`portfolio_prover`) against naive collateral and Kalshi's Collateral Return system using real Kalshi combo (`KXMVE*`) and single-market trade flow.

---

## 1. Data Collection

Used Kalshi's **unauthenticated public REST API** (`https://external-api.kalshi.com/trade-api/v2`) — no API key required — and stored all data incrementally in `kalshi_combo_sim/data/kalshi.sqlite` (`bun:sqlite`, WAL mode, gitignored).

- **Window:** `2026-12-22T19:04:13Z` → `2026-12-22T20:04:12Z` (1 hour)
- **Total DB size:** ~961 MB (includes `raw_json` on metadata tables)

| Table | Count | Notes |
|---|---:|---|
| `trades` | **895,573** | `124,324` combo (`13.9%`) / `771,249` non-combo |
| `combos` | **63,503** | Unique `KXMVE*` combo markets |
| `combo_legs` | **662,107** | Normalized legs (2 legs up to 137 legs) |
| `markets` | **51,545** | All combo leg markets + all non-combo trade markets |
| `events` | **3,331** | Parent events (`title`, `category`, `series_ticker`, `mutually_exclusive`) |

**Link integrity:** `0` missing combos, `0` missing non-combo trade markets, `0` missing leg markets, `0` missing leg events, `0` missing market parent events.

Scripts: [fetch_trades.ts](file:///c:/Users/euanp/Documents/GitHub/SPAMM/kalshi_combo_sim/fetch_trades.ts), [db.ts](file:///c:/Users/euanp/Documents/GitHub/SPAMM/kalshi_combo_sim/db.ts), [api.ts](file:///c:/Users/euanp/Documents/GitHub/SPAMM/kalshi_combo_sim/api.ts), [stats.ts](file:///c:/Users/euanp/Documents/GitHub/SPAMM/kalshi_combo_sim/stats.ts).

---

## 2. Simulated Market Maker Assignment

[assign_mms.ts](file:///c:/Users/euanp/Documents/GitHub/SPAMM/kalshi_combo_sim/assign_mms.ts) assigns every trade deterministically (seeded Mulberry32 PRNG, `--seed 42`) into separate `market_makers` and `trade_mm_assignments` tables so raw `trades` is never mutated and assignments can be redone when more data is collected.

- `mm_main_1`: main combo filler **+ singles** (38% combos / 28% singles target)
- `mm_main_2`: main **combo-only** filler (34% combos / 0% singles target)
- 2 large, 3 medium, and 4 small random fillers splitting the remaining 28% of combos and 72% of singles

---

## 3. Standardization to SPAMM Format

[standardize.ts](file:///c:/Users/euanp/Documents/GitHub/SPAMM/kalshi_combo_sim/standardize.ts) maps Kalshi sports trades into SPAMM's `id-system.md` and `evaluate_score_market` encoding (`std_events`, `std_rows`, `std_row_legs`):

- **Sports only** (`category = 'Sports'`; `92.7%` of combo leg references).
- **Merged event IDs:** Kalshi splits `GAME`, `SPREAD`, `TOTAL`, and player props into separate `event_ticker`s; standardized by merging onto one shared `EventId { sport, league, event }` per matchup so cross-market netting applies.
- **Market encodings:**
  - 2-way ML (`mkt = 0`), 3-way soccer 1X2 (`mkt = 1`) & double chance (`mkt = 5`)
  - Spreads `ah` x.5 (`mkt = 200 + 2*L`, sign matched to `evaluate_score_market`)
  - Totals `ou` x.5 (`mkt = 1000 + 2*L`)
  - NBA player props (`PTS` / `REB` / `AST` / `3PT` → `mkt >= 11000`)
- **Fixed bug caught during export:** `KXESOCCER` league ID was initially `90001` (overflowed `u16`), fixed to `19501`.
- **Skipped items:**
  - `single_unmapped_or_nonsports`: `535,235`
  - `combo_unmapped_or_nonsports_leg`: `35,929`
  - `combo_taker_no`: `20,681` (since `¬(A ∧ B)` is not a single conjunction `BookRow`)
  - `combo_misses_or_too_many_legs` (`allowed_leg_misses > 0` or `> 40` legs): `4,181`
- **Kept:** **`299,547`** standardized trades (`63,533` combos + `236,014` singles) across **`477`** shared sports events (**`$62,765,512`** total naive MM liability).

[export_portfolios.ts](file:///c:/Users/euanp/Documents/GitHub/SPAMM/kalshi_combo_sim/export_portfolios.ts) aggregates identical `(kind, legs)` rows per MM into TSVs (`1,187` to `17,196` unique rows — all well under `MAX_BOOK_ROWS` / `u16` index limits).

---

## 4. Baseline Results: Naive vs. Kalshi Collateral Return vs. SPAMM

[sim_kalshi_cr.ts](file:///c:/Users/euanp/Documents/GitHub/SPAMM/kalshi_combo_sim/sim_kalshi_cr.ts) simulates Kalshi's Collateral Return rules:
- Exact worst-case netting inside `mutually_exclusive = 1` `GAME` events (2-way ML, 3-way soccer 1X2 + DC).
- Binary YES/NO netting only on the exact same market for `SPREAD`, `TOTAL`, and `PROP`.
- Zero cross-combo or combo-vs-single netting for `KXMVE*` combos.

[kalshi_bench](file:///c:/Users/euanp/Documents/GitHub/SPAMM/kalshi_combo_sim/bench_prover/src/main.rs) runs `portfolio_prover::find_portfolio_proof_with_config` with `FinderConfig::production(1024)` (`0.2%` relative tolerance, `MAX_ISLAND_ROWS = 256`). MM collateral under SPAMM is measured apples-to-apples as `total_c - total_stake` (since bettor stakes are escrowed).

### Totals across all 11 MMs

| System | Total MM Collateral ($) | Saved vs. Naive |
|---|---:|---:|
| **Naive (un-netted)** | **$62,765,512** | — |
| **Kalshi Collateral Return** | **$56,494,622** | $6,270,890 (**9.99%**) |
| **SPAMM (`portfolio_prover`, baseline 256)** | **$29,928,468** | $32,837,044 (**52.32%**) |

SPAMM freed up **`$26,566,154` more collateral than Kalshi Collateral Return (`47.02%` lower than Kalshi CR)**.
On singles alone (`$10.29M` naive), Kalshi CR saved **`60.94%`** (`$4.02M`). On combos (`$52.47M` naive — **83.6%** of total MM liability), Kalshi CR saved **`0.00%`**.

### Per-MM baseline breakdown

| `mm_id` | Role | Unique rows | Islands | Naive MM ($) | Kalshi CR ($) | Kalshi Saved | SPAMM MM ($) | SPAMM Saved | Prove time |
|---|---|---:|---:|---:|---:|---:|---:|---:|---:|
| `mm_main_1` | Main combo + singles | 17,196 | 686 | $22,509,560 | $20,631,596 | 8.34% | $10,699,080 | **52.47%** | 14m 15s |
| `mm_main_2` | Main combo-only | 13,224 | 444 | $17,948,411 | $17,948,411 | 0.00% | $9,197,657 | **48.76%** | 14m 02s |
| `mm_big_2` | Large filler | 6,577 | 328 | $6,991,324 | $5,548,985 | 20.63% | $2,967,694 | **57.55%** | 1m 59s |
| `mm_big_1` | Large filler | 5,928 | 292 | $6,388,801 | $5,129,410 | 19.71% | $2,953,199 | **53.78%** | 1m 50s |
| `mm_mid_3` | Medium filler | 3,451 | 200 | $2,517,336 | $2,075,858 | 17.54% | $1,130,479 | **55.09%** | 1m 28s |
| `mm_mid_2` | Medium filler | 2,880 | 177 | $2,047,552 | $1,592,345 | 22.23% | $902,190 | **55.94%** | 39.9s |
| `mm_mid_1` | Medium filler | 2,763 | 178 | $1,930,431 | $1,501,434 | 22.22% | $929,588 | **51.85%** | 40.4s |
| `mm_small_4` | Small filler | 1,547 | 95 | $827,870 | $722,801 | 12.69% | $369,798 | **55.33%** | 22.9s |
| `mm_small_2` | Small filler | 1,302 | 90 | $739,777 | $676,669 | 8.53% | $341,235 | **53.87%** | 16.0s |
| `mm_small_1` | Small filler | 1,453 | 108 | $504,232 | $369,716 | 26.68% | $253,085 | **49.81%** | 6.4s |
| `mm_small_3` | Small filler | 1,187 | 86 | $360,218 | $297,396 | 17.44% | $184,463 | **48.79%** | 5.6s |

---

## 5. Why Savings Stopped at ~52% Instead of 90%

[analyze_limits.ts](file:///c:/Users/euanp/Documents/GitHub/SPAMM/kalshi_combo_sim/analyze_limits.ts) and [true_ceiling.ts](file:///c:/Users/euanp/Documents/GitHub/SPAMM/kalshi_combo_sim/true_ceiling.ts) separated **mathematical flow limits** from **solver/algorithm limits**:

### A. Flow-shape ceiling (unavoidable on this 1-hour snapshot)
- **91.5%** of combo liability is `≥ 20x` parlays built by stacking the same slate of heavy favorites:
  - `26DEC22JKSTLT`: **97% / 3%** ($10.43M vs. $0.32M)
  - `26DEC22STONBRWN`: **98.5% / 1.5%** ($9.58M vs. $0.15M)
  - `26DEC22NJNYR`: **96% / 4%** ($8.73M vs. $0.39M)
  - More balanced games exist too: `26DEC22COLGCLEM` (**65% / 35%**) and `26DEC22TXSORICE` (**67% / 33%**).
- Even on single ML/spread/total markets (zero fragmentation), opposing sides only cancel **31.7%** of gross payout.
- Coordinate-ascent search over all 477 events simultaneously (5 restarts, 9 candidate scorelines/event) found real outcome vectors capping **maximum possible savings** even with `MAX_ISLAND_ROWS = ∞`:

| MM | SPAMM baseline (`256`) | Worst real outcome found | Upper bound on savings (`∞`) |
|---|---:|---:|---:|
| **`mm_main_2`** | **48.76%** ($9.20M) | ≥ $3,666,918 | **≤ 79.57%** |
| **`mm_main_1`** | **52.47%** ($10.70M) | ≥ $4,927,502 | **≤ 78.11%** |

**Conclusion:** **90%** is mathematically impossible on this chalk-skewed 1-hour retail slate, **but** there is roughly **+15 to +30 pp** of real headroom between `~50%` and the `≤ 78–79.6%` ceiling.

### B. Solver/structural bottlenecks found
- **`71.2%`** of `mm_main_2`’s liability (`$12.77M`) and **`59.3%`** of `mm_main_1`’s (`$13.35M`) sit in **`> 5`-event parlays** (`bridge_rows`), while `max_events = 5` kept them out of Phase A/B.
- Player props are only **`13.4–14.6%`** of combo liability (minor factor).
- In the original `finder.rs`:
  - **Phase C** looped serially over thousands of bridge rows, ranking candidates by *shared event count* instead of *opposing markets*, causing thousands of wasted full DFS re-solves.
  - **Phase D (`group_conflicting_residual_rows`)** hard-capped residual groups at **`16` rows** and chained arbitrary opposing legs across unrelated games, leaving multi-event parlays without a shared pivot market to split cleanly on.

---

## 6. Experiments Tried & What Happened

### 1. `MAX_ISLAND_ROWS = 1024` + `max_events = 10` — **REVERTED (regression)**
Made clean structural tweaks so `1024` compiles safely (`ISLAND_MASK_WORDS = 16`, `ISLAND_MASK_BYTES = 128`, `local_row: u16`, `members: [u16; MAX_ISLAND_ROWS]` to avoid overflowing SBF's 4 KB stack).
- `mm_small_4` (`1,547` rows): dropped from **`55.33%` → `51.34%` (−3.99 pp)**, `95 → 96` islands, `19.3s`.
- `mm_big_2`: slowed from `1m 59s` to **`> 5 min`** (cancelled).
- **Why it failed:** Raising `max_events` to `10` pulled sparse 6–10 leg parlays out of bridge absorption and formed sprawling, weakly-overlapping 10-event clusters that exhausted `MAX_STACK_DEPTH = 24` / `max_ops_per_island = 1024` without splitting tightly.

### 2. `MAX_ISLAND_ROWS = 1024` + `max_events = 5` — **REVERTED (negligible gain, 3.6× slower)**
- `mm_small_4`: `$369,798` (**`55.33%`**, identical to `256`), `24.6s` (vs. `22.9s`).
- `mm_big_2`: `$2,960,003` (**`57.66%`**, only **`+0.11 pp` / `$7.7K`** over `256`), `327` islands (vs. `328`), **`7m 12s`** (**3.6× slower**).
- `mm_main_2`: still running after **19m 41s** (vs. `14m 02s` at `256`, cancelled).
- **Why it wasn't worth it:** Without changing how `finder.rs` groups opposing bridge parlays, raising `MAX_ISLAND_ROWS` alone added 3× `ProofSessionPda` size (`~4.5 KB → ~14 KB`) and 3.6× runtime for `+0.11 pp`.
- Reverted `MAX_ISLAND_ROWS` back to **`256`** while keeping `ISLAND_MASK_WORDS`, `local_row: u16`, and `members: [u16; MAX_ISLAND_ROWS]` in place so changing it later is a one-line constant tweak.

### 3. Parallelizing `finder.rs` (`std::thread::scope`) — **KEPT (clean infrastructure)**
Added zero-dependency `par_map` across connected components, Phase A buckets, Phase B/E merge probes, Phase C candidate probes, and Phase D residual groups.
- Exact parity on `mm_small_4` (`$369,798`, `55.33%`), but only `22.9s → 22.1s` because almost all rows fuse into 1 connected component and Phase C remained a serial outer loop.

### 4. Opposing-Market Phase C Filter + Pivot-Market Phase D Grouping — **KEPT (verified win)**
Two targeted changes in [finder.rs](file:///c:/Users/euanp/Documents/GitHub/SPAMM/portfolio_prover/src/finder.rs) with **zero on-chain changes** (still `MAX_ISLAND_ROWS = 256`):
1. **Phase C:** Only probe candidate clusters that actually **oppose** the bridge row on ≥ 1 splittable approved market (ranked by opposing-market count, then shared events).
2. **Phase D (`group_conflicting_residual_rows`):** Replaced the 16-row arbitrary chaining with **pivot-market grouping up to `MAX_ISLAND_ROWS` (256)** — scoring splittable markets by exact cancellable payout (`total - max_side`), interleaving the largest opposing rows evenly, and solving all pivot islands in parallel across all 8 cores.

| MM | Before (old Phase C/D, 256) | After (new Phase C + pivot Phase D, 256) | Improvement |
|---|---:|---:|---:|
| **`mm_small_4`** (`1,547` rows) | $369,798 (**55.33%**, 95 islands, 22.9s) | **$361,827 (56.29%, 92 islands, 70.9s)** | **+$7,971 (+0.96 pp, −3 islands)** |
| **`mm_big_2`** (`6,577` rows) | $2,967,694 (**57.55%**, 328 islands, 1m 59s) | **$2,842,656 (59.34%, 317 islands, 4m 36s)** | **+$125,038 (+1.79 pp, −11 islands)** |

*(Trade-off: prove time increased because Phase D now solves dense 256-row pivot islands instead of tiny 16-row islands.)*

---

## 7. Major On-Chain Program & Prover Upgrades (Committed to Program Design)

Following the 1-hour baseline experiments above, we upgraded both **`spamm_aggregator`** (on-chain SBF program) and **`portfolio_prover`** (off-chain solver). All changes are committed into the program design and verified end-to-end against Mollusk SBF tests.

### A. On-Chain `spamm_aggregator` Changes
- **Expanded protocol limits:**
  - `MAX_BOOK_ROWS = 65_535` (handles 26,468+ unique open rows on NFL Sunday peak without overflow)
  - `MAX_STACK_DEPTH = 48` (up from 24)
  - `MAX_CLIQUE_GROUPS = 16`
  - `MAX_ISLAND_ROWS = 256` (`ISLAND_MASK_WORDS = 4`, `local_row: u16`)
- **LIFO `build_split_children` push-order fix** in `portfolio_verifier.rs` so off-chain DFS serialization matches the on-chain stack pop order cleanly.
- **Persistent variable-tail `ProofSessionPda` + Fractional Row-Splitting (`u16` bps):**
  - `FRAC_WEIGHT_DENOM = 10_000` bps (`1..=10_000` per row-island assignment; `scale_book_row_ceil` scales `stake` and `reserved_profit` conservatively upward on-chain).
  - `start_island` accepts either compact unweighted rows (defaulting to `10_000` bps) or explicit `u16` per-row weights; `finalize_proof_session` enforces that every live row's accumulated weight sums to `>= 10_000` bps using fast `book_row_is_live`.
  - Added `grow_proof_session` (disc `151`) and `close_proof_session` (disc `152`) so large books can grow past Solana's 10 KiB single-realloc limit across multiple instructions while reusing a persistent PDA across sessions.
- **SBF verification:** Rebuilt with `cargo build-sbf --arch v3 --features devnet,fast-sha512`; all Mollusk portfolio suites passed (`ix_portfolio_netting` 23/23, `ix_live_rollback_netting` 7/7, `ix_portfolio_realistic_weekend` 2/2, `ix_portfolio_weekend_sim` 1/1).

### B. Off-Chain `portfolio_prover` (`finder.rs`) Changes
- **Single-pass Best-First (Max-Heap) tree builder** with precomputed `side_survive` bitmasks + hybrid greedy island merging: cut 1-hour bench prove times to `14–31s` per MM while raising capture to **85–89%** of the theoretical max.
- **Multi-round parallel Fractional Row-Splitting (Step 4 in `decompose_and_solve_component`):**
  - `IslandProof` now carries `row_weights: Vec<u16>`, and `encode_start_island()` automatically emits the compact unweighted payload when all weights are `10_000` bps and the weighted payload when any row is fractionally split.
  - `IslandCtx` precomputes `scaled_rows` via `scale_book_row_ceil`, matching on-chain `read_scaled_island_row` bit-for-bit.
  - Step 4 runs up to 12 parallel rounds splitting heavy rows (e.g. large singles or crowded parlays) across multiple opposing `<= MAX_ISLAND_ROWS` islands while strictly preserving `sum(weights) == 10_000` bps per live row and preventing duplicate global rows inside coalesced `LeafSum` batches.
  - Verified against all **23/23** Mollusk SBF tests in [ix_portfolio_netting.rs](file:///c:/Users/euanp/Documents/GitHub/SPAMM/aggregator/program/tests/spamm_mollusk/ix_portfolio_netting.rs).

---

## 8. 4-Day NFL Week 16 Weekend Dataset (`kalshi_weekend.sqlite`)

To benchmark realistic multi-day operation (fills arriving continuously, markets settling on real close times, and MMs re-proving on a rolling cadence), we built a separate 4-day SQLite database at `kalshi_combo_sim/data/kalshi_weekend.sqlite` (leaving the original 1-hour `kalshi.sqlite` untouched).

- **Source:** HuggingFace [`TrevorJS/kalshi-trades`](https://huggingface.co/datasets/TrevorJS/kalshi-trades) (`trades-0014.parquet`, 292.2 MB cached in `kalshi_combo_sim/data/hf_cache/`), imported via [import_hf_weekend.py](file:///c:/Users/euanp/Documents/GitHub/SPAMM/kalshi_combo_sim/import_hf_weekend.py) (DuckDB).
- **Window:** `2025-12-19T00:00:00Z` → `2025-12-23T00:00:00Z` (**Fri Dec 19 – Mon Dec 22, 2025**, NFL Week 16).
- **Volume:** **4,405,103 trades** (`227,732` combo fills, `164,062` unique combos, `22,193` unique non-combo markets):
  - Fri Dec 19: `1,129,769` trades (`38,730` combos)
  - Sat Dec 20: `1,457,121` trades (`46,641` combos)
  - Sun Dec 21: `1,517,376` trades (`121,735` combos, `688,002` NFL)
  - Mon Dec 22: `300,837` trades (`20,626` combos; note `06:10Z–17:30Z` has an overnight/morning lull in the HF shard)
- **Kalshi Historical API discovery:** Settled Dec 2025 `KXMVE*` combo tickers return `404` on `/trade-api/v2/markets?tickers=...`, **but return `200 OK` with full `mve_selected_legs`, `result`, and `close_time` on `/trade-api/v2/historical/markets?tickers=...`** (batchable 50 at a time). Added `fetchHistoricalMarketsBatch` in [api.ts](file:///c:/Users/euanp/Documents/GitHub/SPAMM/kalshi_combo_sim/api.ts) and single-MM enrichment in [enrich_mm.ts](file:///c:/Users/euanp/Documents/GitHub/SPAMM/kalshi_combo_sim/enrich_mm.ts).
- **Standardization upgrades ([standardize.ts](file:///c:/Users/euanp/Documents/GitHub/SPAMM/kalshi_combo_sim/standardize.ts)):**
  - Added `--mm <mm_id>` flag so a single MM can be standardized without scanning un-enriched rows.
  - Added NFL player props (`KXNFLPASSYDS`, `KXNFLRSHYDS`, `KXNFLRECYDS`, `KXNFLREC`, `KXNFLPASSTDS`, `KXNFLANYTD` + `KXNFL2TD` on a shared monotone TD count ladder, `KXNFLFIRSTTD`), `KXNHLGOAL`, `KXEFLCHAMPIONSHIP`, and `KXCBAGAME` — resulting in **0 unmapped combo legs** on `mm_main_2` and `mm_main_1`!
- **MM assignments (`--seed 42`):** All 11 MMs are assigned in `kalshi_weekend.sqlite`. **`mm_small_4`, `mm_main_2`, and `mm_main_1` are already 100% enriched** (combos, markets, events, and leg markets cached in `kalshi_weekend.sqlite`).

---

## 9. 4-Day Rolling Netting Results & Mathematical Ceilings

[export_rolling.ts](file:///c:/Users/euanp/Documents/GitHub/SPAMM/kalshi_combo_sim/export_rolling.ts) exports standardized fills with real Kalshi `close_time` (`100%` coverage). [sim_rolling.rs](file:///c:/Users/euanp/Documents/GitHub/SPAMM/kalshi_combo_sim/bench_prover/src/bin/sim_rolling.rs) replays fills over time, settles expired markets at `close_time`, runs `FinderConfig::production(1024)` + exact Kalshi CR at each tick, and writes per-tick CSVs (`ts_ms,naive_usd,kalshi_usd,spamm_usd,open_fills,open_rows,prove_ms`).

### Headline Results Across 3 Weekend MMs

| MM | Profile & Cadence | Standardized Fills (Events) | Peak Open Rows | Metric | Naive Liability | Kalshi CR | **SPAMM Req** | **SPAMM Saved vs Naive** | **SPAMM Lower vs Kalshi** | Prove Time (avg / p95 / max) |
|---|---|---|---:|---|---:|---:|---:|---:|---:|---|
| **`mm_small_4`** | Small mixed (2.5% combos), 10m (576 ticks) | 62,685 (498) | 1,929 | **Avg** | $309,889 | $184,916 (-40.33%) | **$151,459** | **51.12%** | **18.09%** (-$33k) | 0.75s / 3.76s / 15.59s |
| | | | | **Peak** | $1,137,372 | $566,251 (-50.21%) | **$435,729** | **61.69%** | **23.05%** (-$131k) | |
| **`mm_main_2`** | Large pure-combo (100% combos), 60m (96 ticks) | 67,465 (500) | 20,455 | **Avg** | $2,001,442 | $2,001,442 (0.00%) | **$1,372,549** | **31.42%** | **31.42%** (-$629k) | 2.92s / 7.06s / 9.50s |
| | | | | **Peak** | $8,283,845 | $8,283,845 (0.00%) | **$5,360,470** | **35.29%** | **35.29%** (-$2.92M) | |
| **`mm_main_1`** *(w/ frac split)* | Large mixed (6.9% combos + 846k singles), 60m (96 ticks) | 920,805 (654) | 26,468 | **Avg** | $5,663,337 | $3,552,418 (-37.27%) | **$2,604,243** | **54.02%** | **26.69%** (-$948k) | 6.70s / 14.07s / 19.63s |
| | | | | **Peak** | $17,973,451 | $12,822,647 (-28.66%) | **$9,015,769** | **49.84%** | **29.69%** (-$3.81M) | |

*(Note: `mm_small_4` and `mm_main_2` ran just before fractional row-splitting was wired into `finder.rs`; `mm_main_1` ran with fractional row-splitting enabled. Peak savings on `mm_main_1` reached **71.47%** on Sunday evening `Mon 00:00Z`: `$16.70M` → `$4.77M`, **36.4% lower than Kalshi**.)*

### Provable Mathematical Ceilings at Peak Snapshots

[analyze_mm_main_2_ceiling.ts](file:///c:/Users/euanp/Documents/GitHub/SPAMM/kalshi_combo_sim/analyze_mm_main_2_ceiling.ts) runs 40-restart coordinate-ascent over all game outcomes and monotone stat/spread/total ladders to construct a real valid outcome world — giving a **provable lower bound** on the true mathematical minimum collateral any 100%-solvent system must hold:

| MM | Peak Snapshot | Open Rows | Naive Liability | Kalshi CR | **SPAMM Actual** | **Provable Math Min** | **Theoretical Max Savings** | **SPAMM Saved** | **% of Math Max Captured** | Gap to Ceiling |
|---|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| **`mm_small_4`** | Peak Liability (Sun 04:20Z) | 996 | $1,137,372 | $492,387 (-56.71%) | **$407,778** | $395,904 | **≤ 65.19%** | **64.15%** | **98.4%** | 1.04 pp ($11.9k) |
| **`mm_small_4`** | Peak SPAMM (Sun 21:20Z) | 1,873 | $733,803 | $564,284 (-23.10%) | **$435,729** | $427,461 | **≤ 41.75%** | **40.62%** | **97.3%** | 1.13 pp ($8.3k) |
| **`mm_main_2`** | Fri Peak (Fri 04:00Z) | 4,352 | $1,718,836 | $1,718,836 (0.00%) | **$1,101,476** | $1,074,780 | **≤ 37.47%** | **35.92%** | **95.9%** | 1.55 pp ($26.7k) |
| **`mm_main_2`** | Sun Peak (Sun 21:00Z) | 20,455 | $8,283,845 | $8,283,845 (0.00%) | **$5,360,470** | $5,220,450 | **≤ 36.98%** | **35.29%** | **95.4%** | 1.69 pp ($140.0k) |
| **`mm_main_1`** | Sun Peak (Sun 21:00Z) | 26,468 | $17,973,451 | $12,822,647 (-28.66%) | **$9,015,769** | $8,433,820 | **≤ 53.08%** | **49.84%** | **93.9%** | 3.24 pp ($581.9k) |

Raw per-tick CSVs: `rolling_mm_small_4_10m.csv`, `rolling_mm_main_2_60m.csv`, `rolling_mm_main_1_60m.csv` (all in `kalshi_combo_sim/data/`).

---

## 10. Adverse (Favorite-Heavy) Bet Distribution & Blue-Sky Paths Beyond ~50%

### Why Real Data Caps at ~37–65% Instead of ~90%
- Synthetic tests with uniform random parlay legs hit ~90% savings because every game/side cancels symmetrically.
- On **real Kalshi retail flow**, bettors pile overwhelmingly onto **favorites, overs, and popular player props**. On `mm_main_1`'s Sunday peak, there is a literal valid single-world outcome (favorites win + overs hit + star TDs score) where **$8.43M of the $17.97M** wins simultaneously (and **$5.22M of $8.28M** on `mm_main_2`).
- Under **100% worst-case (0% default risk) solvency** on passive fills in an isolated vault, SPAMM is already capturing **93.9%–98.4% of the mathematical ceiling** — further solver tweaks can only recover the final ~1–3 pp.

### Levers to Break Past the ~50% Wall
1. **Netting-Aware Quoting (works today, zero protocol changes, 100% solvent):**
   - Opposing bets (underdogs, unders, opposing props) have **$0 or negative marginal collateral cost** in SPAMM because they immediately unlock USDC.
   - Quoting tighter/sharper odds on underrepresented sides attracts sharp/arb takers (posting *their* USDC stake) and actively balances the vault.
   - *Important note:* An MM **cannot** free capital by self-betting via a second wallet they own (`Wallet B`), because `Wallet B`'s taker stake comes out of the MM's own balance sheet ($0 net capital freed). Someone else's capital must be on the other side.
2. **Native In-Vault Hedging (Long Rows, 100% solvent — medium/high complexity):**
   - Allowing an MM to buy opposing tickets from another SPAMM MM and pledge them as **Long (negative-liability) rows** in `ActiveBook` requires: (a) signed arithmetic in `eval_leaf_*` (crediting Long rows only when *all* legs are guaranteed to win in that branch), (b) vault PDA custody/locking of the hedge bet account, and (c) anti-circularity rules (e.g., restricting pledged Long hedges to Mode-0 cash-backed counterparties or bilateral atomic clearing).
3. **Cross-MM Clearing / Risk Swaps (100% solvent):**
   - Netting opposing skew across multiple MMs before posting collateral.
4. **Hybrid Deterministic Within-Game + Cross-Game VaR / Insurance Tranche (80–90%+ savings):**
   - Keep 100% exact on-chain tree/grid proofs *within* each game (where outcomes are strongly correlated), but across *independent* games collateralize the **99.9% tail** (e.g., Chernoff/Hoeffding bound using implied odds) backed by a shared protocol insurance fund/reinsurance tranche covering the $10^{-6}$ "all 14 favorites hit" tail.

---

## 11. Operational Notes & Gotchas for Future Agents

- **Do not overwrite `kalshi.sqlite`:** Keep 1-hour work in `kalshi.sqlite` and 4-day NFL weekend work in `kalshi_weekend.sqlite`.
- **Nested thread oversubscription in `sim_rolling.exe`:** `finder.rs` already parallelizes internally across all CPU cores via `par_map`. Always run `sim_rolling.exe` with `outer_threads = 1` (4th CLI arg) so it doesn't spawn $N^2$ threads and inflate `prove_ms`.
- **Windows sandbox reminders:**
  - `cargo build --release`, `cargo test --features test-sbf`, `cargo build-sbf`, DuckDB (`sqlite` extension), and Kalshi/HF network fetches require `BypassSandbox: true`.
  - Once `sim_rolling.exe` is compiled, running the binary directly works inside the sandbox.
  - Before `cargo build-sbf`, check `Remove-Item Env:CARGO_TARGET_DIR` if the `.so` timestamp doesn't update (see `.agents/rules/mollusk-tests.md`).
- **Running another MM from `kalshi_weekend.sqlite`:**
  ```powershell
  bun run kalshi_combo_sim/enrich_mm.ts --db kalshi_combo_sim/data/kalshi_weekend.sqlite --mm <mm_id>
  bun run kalshi_combo_sim/standardize.ts --db kalshi_combo_sim/data/kalshi_weekend.sqlite --mm <mm_id>
  bun run kalshi_combo_sim/export_rolling.ts --db kalshi_combo_sim/data/kalshi_weekend.sqlite --mm <mm_id>
  .\kalshi_combo_sim\bench_prover\target\release\sim_rolling.exe kalshi_combo_sim/data/rolling_<mm_id>.tsv 60 kalshi_combo_sim/data/rolling_<mm_id>_60m.csv 1
  ```
- **Checking the mathematical ceiling on any tick:**
  ```powershell
  bun run kalshi_combo_sim/analyze_mm_main_2_ceiling.ts <rolling_tsv> <tick_ms> <spamm_usd> "<label>"
  ```
- **Good next experiments:**
  1. Simulate **Netting-Aware Quoting** (injecting modest synthetic sharp/arb opposing single flow on the top 10–20 crowded markets) to measure how much closer to 75–85% savings an active SPAMM MM gets under 100% worst-case solvency.
  2. Prototype the **Hybrid Within-Game Exact + Cross-Game 99.9% VaR** math on `mm_main_1` and `mm_main_2`'s Sunday peaks to quantify exact VaR savings vs. insurance-tranche sizing.
  3. Measure **on-chain CU & tx count** of `mm_main_1`'s fractional-split proof plan via `encode_step_chunks_with_cu` / Mollusk SBF.
