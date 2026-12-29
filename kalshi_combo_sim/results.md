# Kalshi Combo Simulation — Collateral Netting Results

Benchmarks comparing **SPAMM's on-chain portfolio netting** (`portfolio_prover` / `spamm_aggregator`) against **naive (un-netted) collateral** and **Kalshi's Collateral Return (CR)** system using real Kalshi sports combo (`KXMVE*`) and single-market trade flow.

All collateral numbers below are reported apples-to-apples as **MM-funded collateral** (`total_worst_case_payout - total_escrowed_taker_stakes`) under **100% worst-case solvency** (zero default risk).

---

## Executive Summary

| Benchmark | Naive MM Collateral | Kalshi CR | **SPAMM (Mode 1)** | **SPAMM Saved vs. Naive** | **SPAMM Lower vs. Kalshi CR** |
|---|---:|---:|---:|---:|---:|
| **1-Hour Live Snapshot** (11 MMs, 299,547 trades, 477 events) | $62,765,512 | $56,494,622 (−9.99%) | **$29,928,468** | **52.32%** ($32.84M freed) | **47.02%** ($26.57M more freed) |
| **4-Day NFL Weekend — `mm_main_1`** (mixed, avg / peak) | $5.66M / $17.97M | $3.55M / $12.82M | **$2.60M / $9.02M** | **54.04% / 49.84%** *(up to 71.5%)* | **26.73% / 29.69%** ($3.81M at peak) |
| **4-Day NFL Weekend — `mm_main_2`** (combos only, avg / peak) | $2.00M / $8.28M | $2.00M / $8.28M *(0%)* | **$1.37M / $5.36M** | **31.42% / 35.29%** | **31.42% / 35.29%** ($2.92M at peak) |
| **4-Day NFL Weekend — `mm_small_4`** (small mixed, avg / peak) | $310k / $1.14M | $185k / $566k | **$151k / $436k** | **51.12% / 61.69%** | **18.09% / 23.05%** ($131k at peak) |

**Key findings:**
- **Combos dominate liability—and Kalshi CR nets 0% of them:** On the 1-hour snapshot, combos account for **83.6%** (`$52.47M`) of total MM liability. Kalshi CR nets singles (`60.94%` saved on singles alone) but **0.00%** on `KXMVE*` combos; SPAMM nets across singles, spreads, totals, player props, SGPs, and multi-game parlays simultaneously.
- **Within 1–3 percentage points of the mathematical ceiling:** On real favorite-heavy retail flow, SPAMM captures **93.9%–98.4%** of the theoretical maximum savings achievable by *any* 100%-solvent system.
- **Fast enough for production cadences:** On a 26,468-row NFL Sunday peak book (`mm_main_1`), full Mode 1 proofs complete in **4.64s avg / 9.10s p95 / 10.89s max**; Mode 2 (Hybrid) cuts prove times another **1.55×–3.4×** while giving up only **0.35–2.88 pp** of netting.

---

## 1. 1-Hour Live Kalshi Snapshot (11 Simulated MMs)

- **Data:** 1 hour of public Kalshi trades (`895,573` raw trades → `299,547` standardized sports trades: `63,533` combos + `236,014` singles across `477` merged sports events), deterministically assigned across 11 MM profiles (1 large mixed, 1 large combo-only, 2 large, 3 medium, 4 small).
- **Kalshi CR baseline:** Exact worst-case netting inside `mutually_exclusive = 1` `GAME` events, binary YES/NO netting on identical `SPREAD`/`TOTAL`/`PROP` markets, and zero netting on `KXMVE*` combos.

| MM | Profile | Unique Rows | Islands | Naive MM ($) | Kalshi CR ($) | Kalshi Saved | **SPAMM MM ($)** | **SPAMM Saved** |
|---|---|---:|---:|---:|---:|---:|---:|---:|
| `mm_main_1` | Main combo + singles | 17,196 | 686 | $22,509,560 | $20,631,596 | 8.34% | **$10,699,080** | **52.47%** |
| `mm_main_2` | Main combo-only | 13,224 | 444 | $17,948,411 | $17,948,411 | 0.00% | **$9,197,657** | **48.76%** |
| `mm_big_2` | Large filler | 6,577 | 328 | $6,991,324 | $5,548,985 | 20.63% | **$2,967,694** | **57.55%** |
| `mm_big_1` | Large filler | 5,928 | 292 | $6,388,801 | $5,129,410 | 19.71% | **$2,953,199** | **53.78%** |
| `mm_mid_3` | Medium filler | 3,451 | 200 | $2,517,336 | $2,075,858 | 17.54% | **$1,130,479** | **55.09%** |
| `mm_mid_2` | Medium filler | 2,880 | 177 | $2,047,552 | $1,592,345 | 22.23% | **$902,190** | **55.94%** |
| `mm_mid_1` | Medium filler | 2,763 | 178 | $1,930,431 | $1,501,434 | 22.22% | **$929,588** | **51.85%** |
| `mm_small_4` | Small filler | 1,547 | 95 | $827,870 | $722,801 | 12.69% | **$369,798** | **55.33%** |
| `mm_small_2` | Small filler | 1,302 | 90 | $739,777 | $676,669 | 8.53% | **$341,235** | **53.87%** |
| `mm_small_1` | Small filler | 1,453 | 108 | $504,232 | $369,716 | 26.68% | **$253,085** | **49.81%** |
| `mm_small_3` | Small filler | 1,187 | 86 | $360,218 | $297,396 | 17.44% | **$184,463** | **48.79%** |
| **Total (11 MMs)** | — | — | — | **$62,765,512** | **$56,494,622** | **9.99%** | **$29,928,468** | **52.32%** |

*(With later pivot-market Phase D and single-pass best-first tree upgrades, `mm_small_4` improved to **56.29%** and `mm_big_2` to **59.34%** while cutting prove times to `14–31s` per MM.)*

---

## 2. 4-Day NFL Week 16 Rolling Weekend Simulation

To measure realistic multi-day operation with continuous fills and real market settlements (`close_time`), we replayed **4,405,103 trades** from Fri Dec 19 – Mon Dec 22, 2025 (NFL Week 16) across three representative MM profiles using `sim_rolling` with `FinderConfig::production(1024)` and fractional row-splitting:

| MM | Profile & Cadence | Standardized Fills (Events) | Peak Open Rows | Metric | Naive Liability | Kalshi CR | **SPAMM (Mode 1)** | **Saved vs. Naive** | **Lower vs. Kalshi** | Prove Time (avg / p95 / max) |
|---|---|---|---:|---|---:|---:|---:|---:|---:|---|
| **`mm_small_4`** | Small mixed (2.5% combos), 10m (576 ticks) | 62,685 (498) | 1,929 | **Avg** | $309,889 | $184,916 (−40.33%) | **$151,459** | **51.12%** | **18.09%** (−$33k) | 0.75s / 3.76s / 15.59s |
| | | | | **Peak** | $1,137,372 | $566,251 (−50.21%) | **$435,729** | **61.69%** | **23.05%** (−$131k) | |
| **`mm_main_2`** | Pure combo (100% combos), 60m (96 ticks) | 67,465 (500) | 20,455 | **Avg** | $2,001,442 | $2,001,442 (0.00%) | **$1,372,549** | **31.42%** | **31.42%** (−$629k) | 2.92s / 7.06s / 9.50s |
| | | | | **Peak** | $8,283,845 | $8,283,845 (0.00%) | **$5,360,470** | **35.29%** | **35.29%** (−$2.92M) | |
| **`mm_main_1`** | Large mixed (6.9% combos + 846k singles), 60m (96 ticks) | 920,805 (654) | 26,468 | **Avg** | $5,663,337 | $3,552,418 (−37.27%) | **$2,602,721** | **54.04%** | **26.73%** (−$950k) | **4.64s / 9.10s / 10.89s** |
| | | | | **Peak** | $17,973,451 | $12,822,647 (−28.66%) | **$9,027,172** | **49.77%** | **29.60%** (−$3.80M) | |

On `mm_main_1`'s Sunday evening slate (`Mon 00:00Z`), savings peaked at **71.47%** (`$16.70M` naive → `$4.77M` SPAMM, **36.4%** lower than Kalshi CR).

---

## 3. Proximity to the Provable Mathematical Ceiling

Real retail sportsbook flow is heavily skewed toward favorites, overs, and popular player props—so there exists a single real outcome world (favorites win + overs hit + star TDs score) where a large fraction of the book pays out simultaneously. Using 40-restart coordinate ascent over all game outcomes and monotone stat/spread/total ladders (`analyze_mm_main_2_ceiling.ts`), we constructed real outcome worlds giving a **provable lower bound** on the minimum collateral *any* 100%-solvent system must hold:

| MM | Peak Snapshot | Open Rows | Naive Liability | Kalshi CR | **SPAMM Actual** | **Provable Math Min** | **Theoretical Max Savings** | **SPAMM Saved** | **% of Math Max Captured** | Gap to Ceiling |
|---|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| **`mm_small_4`** | Sun 04:20Z (Peak Liab) | 996 | $1,137,372 | $492,387 (−56.71%) | **$407,778** | $395,904 | ≤ 65.19% | **64.15%** | **98.4%** | 1.04 pp ($11.9k) |
| **`mm_small_4`** | Sun 21:20Z (Peak SPAMM) | 1,873 | $733,803 | $564,284 (−23.10%) | **$435,729** | $427,461 | ≤ 41.75% | **40.62%** | **97.3%** | 1.13 pp ($8.3k) |
| **`mm_main_2`** | Fri 04:00Z (Fri Peak) | 4,352 | $1,718,836 | $1,718,836 (0.00%) | **$1,101,476** | $1,074,780 | ≤ 37.47% | **35.92%** | **95.9%** | 1.55 pp ($26.7k) |
| **`mm_main_2`** | Sun 21:00Z (Sun Peak) | 20,455 | $8,283,845 | $8,283,845 (0.00%) | **$5,360,470** | $5,220,450 | ≤ 36.98% | **35.29%** | **95.4%** | 1.69 pp ($140.0k) |
| **`mm_main_1`** | Sun 21:00Z (Sun Peak) | 26,468 | $17,973,451 | $12,822,647 (−28.66%) | **$9,015,769** | $8,433,820 | ≤ 53.08% | **49.84%** | **93.9%** | 3.24 pp ($581.9k) |

SPAMM's prover already captures **93.9%–98.4%** of the exact mathematical ceiling on real retail flow.

---

## 4. Mode 1 vs. Mode 2 (Hybrid) Netting

In **Mode 2 (Hybrid)**, grid-eligible singles and same-event, same-period SGPs net synchronously in Mode 0 (`NettingPda`) at fill time, while multi-event parlays, negated parlays, and player props route to Mode 1 (`ActiveBook`).

| MM | Mode | Avg SPAMM | Avg Saved | Lower vs. Kalshi | Peak SPAMM | Mode 0 / Mode 1 Collateral (avg) | Avg Rows (M0 / M1) | Prove Time (avg / p95 / max) |
|---|---|---:|---:|---:|---:|---|---|---|
| **`mm_small_4`** (10m, 576 ticks) | **Mode 1** | $151,459 | **51.12%** | 18.09% | $435,729 | — | — | 0.75s / 3.76s / 15.59s |
| | **Mode 2** | $160,405 | **48.24%** (−2.88 pp) | 13.26% | $467,654 | 66.7% / 33.3% | 354 / 253 | **0.22s / 1.17s / 7.88s** (**3.4× faster**) |
| **`mm_main_2`** (60m, 96 ticks) | **Mode 1** | $1,372,549 | **31.42%** | 31.42% | $5,360,470 | — | — | 2.92s / 7.06s / 9.50s |
| | **Mode 2** | $1,379,589 | **31.07%** (−0.35 pp) | 31.07% | $5,391,144 | 1.4% / 98.6% | 191 / 4,787 | **2.66s / 7.93s / 12.52s** |
| **`mm_main_1`** (60m, 96 ticks) | **Mode 1** | $2,602,721 | **54.04%** | 26.73% | $9,027,172 | — | — | 4.64s / 9.10s / 10.89s |
| | **Mode 2** | $2,677,309 | **52.73%** (−1.31 pp) | 24.63% | $9,305,947 | 38.1% / 61.9% | 1,262 / 5,853 | **2.99s / 7.59s / 8.44s** (**1.55× faster**) |

**Takeaway:** Mode 2 trades only **0.35–2.88 pp** of cross-netting between Mode 0 singles/SGPs and Mode 1 parlays in exchange for handling **96% of fills** (`885,612 / 920,805` on `mm_main_1`) synchronously in Mode 0, cutting Mode 1 prove times **1.55×–3.4×** and reducing Mode 1 log/ring-buffer traffic dramatically.

---

## 5. Effect of Netting-Aware Quoting (Balanced Flow)

Because opposing bets (underdogs, unders, opposing props) have **$0 or negative marginal collateral cost** when an MM is skewed toward favorites, an MM quoting sharper odds on underrepresented sides actively unlocks USDC:

- Injecting 9 targeted underdog ML singles (`+$1.93M` of naive liability across Sunday afternoon games on `mm_main_1`) **increased** Kalshi CR collateral by **`+$881,670`** at `18:00Z`, while **reducing** SPAMM's required collateral by **`−$167,675`** (jumping savings from `39.07% → 48.33%`, **+9.26 pp**).
- Across the full 4-day weekend, average savings rose from `54.04% → 54.92%` and peak savings rose from `49.77% → 52.12%` (**31.38%** lower than Kalshi CR).
