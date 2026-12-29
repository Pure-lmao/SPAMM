# SPAMM Account Migration Specification (`main` → `new-netting`)

Complete, byte-level engineering blueprint for performing an **in-place upgrade** of `spamm_aggregator` (and `spamm_market_maker`) from `main` to `new-netting`, instead of deploying a fresh V2 program ID.

All discriminators, PDA seeds, field offsets, byte lengths, and instruction discriminators in this document are verified directly against `git show main:<path>` and the current `new-netting` working tree.

---

## Section 1 — Migration Strategy Overview & Preconditions

### Why In-Place Upgrade Breaks Without Migration

An in-place BPF upgrade without migrating existing on-chain accounts will immediately fail (or corrupt state) across every subsystem because:

1. **ZeroPod strict length checks & shifted field offsets** — `ConfigPdaData` (+1,029 B), `MmEncumbrancePdaData` (+201 B), `MmInfo` (+80 B), `MmAccountConfig` (+1 B), `FreebetAccountHeader` (+4 B), `BoostAccountHeader` (+4 B), `CashoutEscrow` (+4 B), and all four ticket account types grew and/or widened `u32` Unix timestamps/expiries to `u64`, shifting every subsequent byte offset.
2. **PDA seed change on `NettingPda`** — `main` derived `NettingPda` without `period`:
   - `main`: `["netting", mm_program, event_id_wire, operator, mint]`
   - `new-netting`: `["netting", mm_program, event_id_wire, &[period], operator, mint]`
   Legacy `NettingPda` addresses **cannot even be found** by `new-netting` instruction handlers, and their 38 B + `19N` B `(open_home, open_away, open_draw, lines)` layout is completely incompatible with the 4 new `NettingKind` layouts.
3. **New required config/routing state** — `ConfigPdaData` now gates all Mode 0 netting on an explicit `netting_operators` allowlist (initialized empty to `0` entries), and `MmEncumbrancePdaData` splits collateral into `encumbrance_mode0` and `encumbrance_mode1` plus a `portfolio_mode` (`0`/`1`/`2`).
4. **Removed MM quote buffer PDAs** — `MMQuoteBuffer` (disc `102`) and `MMParlayQuoteBuffer` (disc `103`) were removed from `spamm_market_maker` and from `spamm_aggregator::register_mm`.
5. **Grading model replacement** — `grade_bets` (`100`) and `grade_parlay` (`101`) were replaced by write-once `EventResultPda` (`102`), `MarketResultPda` (`103`), `rollback_bet` (`104`), `apply_results_to_parlay` (`105`), `close_old_result` (`106`), and `post_event_seq` (`107`).

### Drain/Close vs. In-Place Migration

| Account Group | Recommendation | Rationale |
|---|---|---|
| **Persistent core/admin accounts** (`ConfigPda`, `MmListPda`, `MmInfo`, `MmEncumbrancePda`, `MmAccountConfig`) | **Migrate in place** | Long-lived program singletons and vaults; cannot be recreated at the same PDA seeds without losing authority/MM registry/vault ATAs. |
| **Promotional accounts** (`Freebet`, `Boost`, `PromoIssuer`) | **Migrate `Freebet` & `Boost` in place** (or revoke & reissue if few exist) | Only `expiry: u32 → u64` (+4 B) shifted; `PromoIssuer` is unchanged. In-place migration preserves active user vouchers. |
| **Legacy `NettingPda`s** (disc `6`, old seeds) | **Drain / settle & close BEFORE upgrade (strongly recommended)** | Different PDA seeds AND completely different cell math (no `period` seed, no half-atoms, no 2D/1D staircases). Migrating open legacy `NettingPda`s in place is impossible at the same address and would require reading old PDAs + creating new PDAs + re-evaluating every open ticket's contribution. |
| **Open tickets & escrows** (`Bet`, `ParlayBet`, `Cashout`, `CashoutParlay`, `CashoutEscrow`) | **Option A: Drain/settle before upgrade (recommended)**; Option B: Migrate in place (supported below) | See comparison below. |
| **Removed MM buffers** (`MMQuoteBuffer`, `MMParlayQuoteBuffer`) | **Close & reclaim rent after upgrade** | No longer referenced by either program. |

#### Option A (Recommended): Drain Open Tickets, Escrows & Legacy `NettingPda`s Before Upgrade

- Pause new fills/cashouts (`change_config_status` = paused), allow existing events to grade/settle and `CashoutEscrow` delays to claim/revert.
- Close all legacy `NettingPda`s (must have zero open exposure).
- Upgrade binaries in place; run migration instructions ONLY for `ConfigPda`, `MmEncumbrancePda`, `MmInfo`, `MmAccountConfig`, and any still-open `Freebet`/`Boost` vouchers.
- **Pros:** Zero risk of mis-mapping legacy `is_potentially_netted` tickets or `u32` live rollback deadlines; every `MmEncumbrancePda` migrates cleanly with `encumbrance_mode0 = 0`, `encumbrance_mode1 = 0`, `open_cashout_tickets = 0`.
- **Cons:** Requires a maintenance window until active events settle (or force-cancelling open tickets).

#### Option B: In-Place Migration of Open Tickets & Escrows

- Only viable for **gross-only** tickets OR after draining legacy `NettingPda`s first (since legacy `NettingPda`s have different PDA seeds).
- Requires one-shot `migrate_bet`, `migrate_parlay`, `migrate_cashout`, `migrate_cashout_parlay`, and `migrate_cashout_escrow` instructions (see Section 3 for exact byte transforms).
- **Trade-offs:** Avoids waiting for long-dated futures/parlays to settle, **but** any migrated legacy ticket gets `netting_route = NETTING_ROUTE_GROSS_ONLY (0)` / `netting_mode_flags = 0` (losing legacy netting credit and holding full gross payout until settled) and `rollback_deadline = 0` (unless off-chain policy specifies otherwise).

### Solana `10_240`-Byte Realloc Limit

Solana's runtime enforces `MAX_SINGLE_REALLOC_BYTES = 10_240` bytes of account data growth per instruction:

- **All existing migrated accounts** grow by far less than 10,240 bytes (largest single growth is `ConfigPdaData` at `+1,029` bytes), so each `migrate_*` instruction completes in a **single realloc**.
- **New Mode 1 accounts** (`ActiveBookRowsPda`, `ActiveBookLegsPda`, `ProofSessionPda`, and optional `NRB1` ring buffer on `MmEncumbrancePda`) **do** exceed 10 KB at production scale and must be grown incrementally via chunked instructions (`<= 10_240` bytes per tx). `PROOF_SESSION_BASE_LEN = 9,960` bytes is deliberately sized to fit in a single initial creation (`<= 10_240`).

---

## Section 2 — Complete Account Inventory Matrix (`main` vs `new-netting`)

All sizes are in bytes. `N` = dynamic entry/filler/leg count. `M` = `num_mms`, `O` = `num_operators`.

| Account Name | Owner | Disc | PDA Seeds | `main` Size | `new-netting` Size | Status | Migration Action |
|---|---|---:|---|---|---|---|---|
| `ConfigPdaData` | `spamm_aggregator` | `4` | `["config"]` | `38` | `1,067` | **MODIFIED** | Realloc `+1,029 B` in place; init `live_rollback_bucket_secs = 300`, `num_netting_operators = 0`, zeroed `netting_operators`. |
| `MmListPdaData` | `spamm_aggregator` | `3` | `["mm_list"]` | `3 + 32N` | `3 + 32N` | **UNCHANGED** | None. |
| `MmEncumbrancePdaData` | `spamm_aggregator` | `5` | `["encumbrance", mm, mint]` | `14` | `271` *(+ opt. `36 + cap` NRB1)* | **MODIFIED** | Realloc `+257 B` in place; move `encumbrance → encumbrance_mode0`, shift `open_cashout_tickets`, zero new Mode 1 fields, set `portfolio_mode = 0`, write `mm_token_account` + `mm_liability_ata`. |
| `MmInfo` | `spamm_aggregator` | `13` | `["mm_info", mm_program]` | `244` | `356` | **MODIFIED** | Realloc `+112 B` in place; store `mm_program` at `4..36` and widen 20× `RfqRegisterLine.expiry` `u32 → u64` (copy back-to-front!). |
| `NettingPda` *(legacy)* | `spamm_aggregator` | `6` | `["netting", mm, event_id, operator, mint]` | `38 + 19N` *(init `228`)* | *(new seeds)* `24 + variant` | **REPLACED** | **Drain & close before upgrade.** Create new `NettingPda`s on demand via disc `130` with `period` seed. |
| `BetAccountData` | `spamm_aggregator` | `1` | `["bet", user, bet_id_le]` | `259 + 53N` | `272 + 61N` | **MODIFIED** | Prefer drain before upgrade; or realloc `+13 + 8N B` in place (Section 3.5). |
| `ParlayBetAccountData` | `spamm_aggregator` | `2` | `["parlay", user, bet_id_le]` | `193 + L·len` | `232 + L·len` | **MODIFIED** | Prefer drain before upgrade; or realloc `+39 B` in place (Section 3.6; adds `has_live_escrow`). `ParlayLegWire` (`102 B`) is unchanged. |
| `CashoutAccountData` | `spamm_aggregator` | `8` | `["cashout", filling_mm, cashout_id_le]` | `244 + 53N` | `265 + 61N` | **MODIFIED** | Prefer drain before upgrade; or realloc `+21 + 8N B` in place (Section 3.7). |
| `CashoutParlayAccountData` | `spamm_aggregator` | `9` | `["cashout_parlay", filling_mm, cashout_id_le]` | `168 + 112L` | `215 + 112L` | **MODIFIED** | Prefer drain before upgrade; or realloc `+47 B` in place (Section 3.8; adds `has_live_escrow`). `CashoutParlayLeg` (`112 B`) is unchanged. |
| `CashoutEscrow` | `spamm_aggregator` | `7` | `["cashout_escrow", user, orig_bet_id_le, is_parlay_u8]` | `175` | `211` | **MODIFIED** | Prefer claim/revert before upgrade; or realloc `+36 B` in place (widen `timestamp: u32 → u64` + store `escrow_ata`). |
| `PromoIssuer` | `spamm_aggregator` | `10` | `["promo_issuer", auth]` | `38` | `38` | **UNCHANGED** | None. |
| `FreebetAccountData` | `spamm_aggregator` | `11` | `["freebet", auth, mint, freebet_id_le]` | `126 + 32(M+O)` | `130 + 32(M+O)` | **MODIFIED** | Realloc `+4 B` in place; widen `expiry: u32 → u64` and shift tail right by 4 B. |
| `BoostAccountData` | `spamm_aggregator` | `12` | `["boost", auth, mint, boost_id_le]` | `130 + 32(M+O)` | `134 + 32(M+O)` | **MODIFIED** | Realloc `+4 B` in place; widen `expiry: u32 → u64` and shift tail right by 4 B. |
| `MmAccountConfig` | `mm_program` | `101` | `["config"]` | `66` *(min)* | `67` *(min)* | **MODIFIED** | Realloc `+1 B` in place (if `len == 66`); set `allow_rfq_without_pdas = 0` (`false`). |
| `EventStateData` | `mm_program` | `104` | `["event_state", event_id_wire]` | `23` *(header)* | `23` *(header)* | **UNCHANGED** | None. |
| `MmMarketDataPdaData` | `mm_program` | `100` | `["market_data", body, operator, mint]` | `2` *(header)* | `88` *(header)* | **MODIFIED** | Now embeds `market_id: MarketId` (86 B) at offset `2..88`; MM body starts at offset `88`. |
| `MMQuoteBuffer` | `mm_program` | `102` | `["mm_quote_buffer"]` | `144` | *Removed* | **REMOVED** | Close & reclaim rent after upgrade. |
| `MMParlayQuoteBuffer` | `mm_program` | `103` | `["mm_parlay_quote_buffer"]` | `47 + 20·leg_q` | *Removed* | **REMOVED** | Close & reclaim rent after upgrade. |
| `EventResultPda` | `spamm_aggregator` | `14` | `["event_result", operator, event_id_wire, &[period]]` | — | `15` | **NEW** | Created on demand via `post_event_result` (`102`). |
| `MarketResultPda` | `spamm_aggregator` | `15` | `["market_result", operator, event_id_wire, &player_le, &mkt_le, &[period]]` | — | `12` | **NEW** | Created on demand via `post_market_result` (`103`). |
| `EventSeqPda` | `spamm_aggregator` | `16` | `["event_seq", operator, event_id_wire]` | — | `12 + 10N` | **NEW** | Created on demand via `post_event_seq` (`107`). |
| `ActiveBookRowsPda` | `spamm_aggregator` | `17` | `["active_book_rows", mm, mint]` | — | `7,261 + 64R` | **NEW** | Created before Mode 1/2 proving via `grow_active_book` (`136`). |
| `ActiveBookLegsPda` | `spamm_aggregator` | `18` | `["active_book_legs", mm, mint]` | — | `2 + 36L` | **NEW** | Created before Mode 1/2 proving via `grow_active_book` (`136`). |
| `ProofSessionPda` | `spamm_aggregator` | `19` | `["proof_session", mm, mint]` | — | `9,960 + 2R` | **NEW** | Created before Mode 1/2 proving via `grow_proof_session` (`151`). |
| `DeltaStagePda` | `spamm_aggregator` | `20` | `["delta_stage", mm, mint]` | — | `1,152 + ops_len` | **NEW** | Created on demand via `stage_log_delta` (`147`); closed on commit/abort. |

### Verified `UNCHANGED` Accounts

All four unchanged persistent structs were diffed directly against `main`:
- **`MmListPdaData`** (`state/core/account_mm_list.rs`): `discriminator(1) + number_of_mms(2) + [Address; number_of_mms]` — byte-for-byte identical.
- **`PromoIssuer`** (`state/promo/account_promo_issuer.rs`): `git diff` reports `similarity index 100%` (pure file move) — `discriminator(1) + bump(1) + auth(32) + open_count(4) = 38` bytes.
- **`EventStateData`** (`state/core/event_state.rs`): `discriminator(1) + bump(1) + event_id(11) + sequence(2) + game_state(8) = 23` bytes — identical.
- **`MmMarketDataPdaData`** (`state/core/event_state.rs`): **MODIFIED** — `discriminator(1) + bump(1) + market_id(86) = 88` bytes (was `2` bytes).
- **Note on `Freebet` and `Boost`:** **SURPRISE** — neither is unchanged! Both widened `expiry: u32 → u64` (+4 B header).

---

## Section 3 — Exact Byte-Level Diff & Migration Transform

For every `MODIFIED` account below, migration instructions must:
1. Verify `config.authority` (or `mm_admin` for `MmAccountConfig`) is a signer and program is paused.
2. Check `data[0] == DISCRIMINATOR` and **`data.len() == OLD_LEN`** as a strict idempotent version guard so the migration can never run twice on an already-migrated account.
3. Read all shifted/widened old fields into local variables **before** calling `realloc` or overwriting bytes in place.
4. Top up lamports from `payer` to `Rent::get().minimum_balance(new_len)` **before** resizing (`new_len - old_len` bytes).
5. Write the new layout cleanly and zero all new trailing bytes.

All integer fields are **little-endian**. `Address` is 32 raw bytes. All structs are `#[repr(C)]` alignment-1 packed via `zeropod` (no implicit padding).

### 3.1 `ConfigPdaData` (`["config"]`, disc `4`) — `38 B → 1,067 B` (`+1,029 B`)

| Field | `main` Offset | `main` Type | `new-netting` Offset | `new-netting` Type | Change |
|---|---:|---|---:|---|---|
| `discriminator` | `0..1` | `u8` | `0..1` | `u8` | Identical (`4`) |
| `status` | `1..2` | `u8` | `1..2` | `u8` | Identical |
| `authority` | `2..34` | `Address` | `2..34` | `Address` | Identical |
| `live_cashout_delay` | `34..38` | `u32` | `34..38` | `u32` | Identical |
| `live_rollback_bucket_secs` | — | — | `38..42` | `u32` | **NEW** |
| `num_netting_operators` | — | — | `42..43` | `u8` | **NEW** |
| `netting_operators` | — | — | `43..1067` | `[Address; 32]` | **NEW** |

**Transform:**
```rust
assert!(data[0] == 4 && data.len() == 38);
// Existing bytes 0..38 are untouched and remain at identical offsets.
top_up_and_resize(config_pda, payer, rent_sysvar, 1_067)?;
let data = &mut config_pda.try_borrow_mut()?;
data[38..1_067].fill(0);
// DEFAULT_LIVE_ROLLBACK_BUCKET_SECS = 300 (5-10 min unconditional live rollback window)
data[38..42].copy_from_slice(&300u32.to_le_bytes());
data[42] = 0; // num_netting_operators = 0
```
**Rent top-up:** `rent_minimum_balance(1_067) - config_pda.lamports()` (if positive).

### 3.2 `MmEncumbrancePdaData` (`["encumbrance", mm, mint]`, disc `5`) — `14 B → 207 B` (`+193 B`)

| Field | `main` Offset | `main` Type | `new-netting` Offset | `new-netting` Type | Change |
|---|---:|---|---:|---|---|
| `discriminator` | `0..1` | `u8` | `0..1` | `u8` | Identical (`5`) |
| `bump` | `1..2` | `u8` | `1..2` | `u8` | Identical |
| `encumbrance` → `encumbrance_mode0` | `2..10` | `u64` | `2..10` | `u64` | Renamed |
| `encumbrance_mode1` | — | — | `10..18` | `u64` | **NEW** (`0`) |
| `open_cashout_tickets` | `10..14` | `u32` | `18..22` | `u32` | **SHIFTED `+8`** |
| `portfolio_mode` | — | — | `22..23` | `u8` | **NEW** (`0` = `PORTFOLIO_MODE_GRIDS`) |
| `seq` | — | — | `23..31` | `u64` | **NEW** (`0`) |
| `log_hash` | — | — | `31..63` | `[u8; 32]` | **NEW** (`[0u8; 32]`) |
| `open_total_payout_mode1` | — | — | `63..71` | `u64` | **NEW** (`0`) |
| `cum_payout_added` | — | — | `71..79` | `u64` | **NEW** (`0`) |
| `cum_payouts_paid` | — | — | `79..87` | `u64` | **NEW** (`0`) |
| `post_snap_unverified_loss_released` | — | — | `87..95` | `u64` | **NEW** (`0`) |
| `verified_seq` | — | — | `95..103` | `u64` | **NEW** (`0`) |
| `verified_log_hash` | — | — | `103..135` | `[u8; 32]` | **NEW** (`[0u8; 32]`) |
| `last_verified_ts` | — | — | `135..143` | `u64` | **NEW** (`0`) |
| `snap_seq` | — | — | `143..151` | `u64` | **NEW** (`0`) |
| `snap_log_hash` | — | — | `151..183` | `[u8; 32]` | **NEW** (`[0u8; 32]`) |
| `snap_cum_payout_added` | — | — | `183..191` | `u64` | **NEW** (`0`) |
| `snap_cum_payouts_paid` | — | — | `191..199` | `u64` | **NEW** (`0`) |
| `snap_ts` | — | — | `199..207` | `u64` | **NEW** (`0`) |

**Transform:**
```rust
assert!(data[0] == 5 && data.len() == 14);
let bump = data[1];
let old_enc = u64::from_le_bytes(data[2..10].try_into().unwrap());
let old_cashouts = u32::from_le_bytes(data[10..14].try_into().unwrap());
top_up_and_resize(enc_pda, payer, rent_sysvar, 207)?;
let data = &mut enc_pda.try_borrow_mut()?;
data[..207].fill(0);
data[0] = 5;
data[1] = bump;
data[2..10].copy_from_slice(&old_enc.to_le_bytes());       // encumbrance_mode0
// data[10..18] = 0                                        // encumbrance_mode1
data[18..22].copy_from_slice(&old_cashouts.to_le_bytes()); // open_cashout_tickets
// data[22] = 0                                            // PORTFOLIO_MODE_GRIDS
// data[23..207] = 0
```
**Pitfall:** Do NOT zero `encumbrance_mode0` if migrating with open gross-only tickets. If Option A (full drain) was used, assert `old_enc == 0 && old_cashouts == 0`.
**Rent top-up:** `rent_minimum_balance(207) - enc_pda.lamports()`.

### 3.3 `MmInfo` (`["mm_info", mm_program]`, disc `13`) — `244 B → 324 B` (`+80 B`)

| Field | `main` Offset | `main` Type | `new-netting` Offset | `new-netting` Type | Change |
|---|---:|---|---:|---|---|
| `discriminator` | `0..1` | `u8` | `0..1` | `u8` | Identical (`13`) |
| `bump` | `1..2` | `u8` | `1..2` | `u8` | Identical |
| `blacklisted` | `2..3` | `u8` | `2..3` | `u8` | Identical |
| `open_vaults` | `3..4` | `u8` | `3..4` | `u8` | Identical |
| `lines[i].expiry` *(i=0..19)* | `4 + 12i .. 8 + 12i` | `u32` | `4 + 16i .. 12 + 16i` | `u64` | **WIDENED `u32 → u64`, SHIFTED** |
| `lines[i].maker_salt` *(i=0..19)* | `8 + 12i .. 16 + 12i` | `u64` | `12 + 16i .. 20 + 16i` | `u64` | **SHIFTED** |

**Transform (MUST iterate back-to-front `i = 19..=0` so writes never clobber unread slots!):**
```rust
assert!(data[0] == 13 && data.len() == 244);
top_up_and_resize(mm_info_pda, payer, rent_sysvar, 324)?;
let data = &mut mm_info_pda.try_borrow_mut()?;
for i in (0..20).rev() {
   let old_off = 4 + i * 12;
   let new_off = 4 + i * 16;
   let expiry = u32::from_le_bytes(data[old_off..old_off + 4].try_into().unwrap()) as u64;
   let salt = u64::from_le_bytes(data[old_off + 4..old_off + 12].try_into().unwrap());
   data[new_off..new_off + 8].copy_from_slice(&expiry.to_le_bytes());
   data[new_off + 8..new_off + 16].copy_from_slice(&salt.to_le_bytes());
}
```
**Rent top-up:** `rent_minimum_balance(324) - mm_info_pda.lamports()`.

### 3.4 `NettingPda` (disc `6`) — **REPLACED** (Incompatible Seeds & Layout)

- `main`: seeds `["netting", mm_program, event_id_wire, operator, mint]`, header `38 B` (`disc(1) + bump(1) + event_id(11) + open_home(8) + open_away(8) + open_draw(8) + number_of_lines(1)`), trailing `NettingLine` × `N` (`period(1) + mkt(2) + open_0(8) + open_1(8) = 19 B`). Initial alloc `228 B`.
- `new-netting`: seeds `["netting", mm_program, event_id_wire, &[period], operator, mint]`. Common 24 B header:
  - `0..1`: `discriminator` (`6`)
  - `1..2`: `bump`
  - `2..3`: `netting_kind` (`1`..`4`)
  - `3..4`: `period`
  - `4..15`: `event_id` (`EventId`, 11 B)
  - `15..16`: `route_new_to_mode1` (`0` = normal, `1` = frozen)
  - `16..24`: `event_cancelled_payout` (`u64`)
- **Action:** **Do NOT migrate in place.** Drain/settle all exposure and close legacy `NettingPda`s before upgrade. Create new `NettingPda`s via `create_netting_account` (`130`).

### 3.5 `BetAccountData` (`["bet", user, bet_id_le]`, disc `1`) — `259 + 53N → 272 + 61N` (`+13 + 8N B`)

#### Header (`259 B → 272 B`, `+13 B`)

| Field | `main` Offset | `main` Type | `new-netting` Offset | `new-netting` Type | Change |
|---|---:|---|---:|---|---|
| `discriminator..payout` | `0..210` | *(same)* | `0..210` | *(same)* | Identical (`signal_signer` renamed `frontend` at `34..66`) |
| `timestamp` | `210..214` | `u32` | `210..218` | `u64` | **WIDENED `u32 → u64`** |
| `rollback_deadline` | — | — | `218..226` | `u64` | **NEW** (`0`) |
| `mode0_live_cranked` | — | — | `226..227` | `bool` | **NEW** (`0` = `false`) |
| `promo_type` | `214..215` | `PromoType` | `227..228` | `PromoType` | **SHIFTED `+13`** |
| `promo_account` | `215..247` | `Address` | `228..260` | `Address` | **SHIFTED `+13`** |
| `event_state_sequence` | `247..249` | `u16` | `260..262` | `u16` | **SHIFTED `+13`** |
| `event_game_state` | `249..257` | `EventGameState` | `262..270` | `EventGameState` | **SHIFTED `+13`** |
| `result` | `257..258` | `BetResult` | `270..271` | `BetResult` | **SHIFTED `+13`** |
| `num_fillers` | `258..259` | `u8` | `271..272` | `u8` | **SHIFTED `+13`** |

#### `BetFiller` (`53 B → 61 B`, `+8 B` per filler)

| Field | `main` Offset | `main` Type | `new-netting` Offset | `new-netting` Type | Change |
|---|---:|---|---:|---|---|
| `mm_address` | `0..32` | `Address` | `0..32` | `Address` | Identical |
| `amount` | `32..40` | `u64` | `32..40` | `u64` | Identical |
| `reserved_profit` | `40..48` | `u64` | `40..48` | `u64` | Identical |
| `odds_scaled` | `48..52` | `u32` | `48..52` | `u32` | Identical |
| `is_potentially_netted` → `netting_route` | `52..53` | `bool` | `52..53` | `u8` | Renamed; **set to `0` (`NETTING_ROUTE_GROSS_ONLY`)** if legacy netting was drained |
| `mode1_fill_seq` | — | — | `53..61` | `u64` | **NEW** (`0`) |

**Transform (Option B only):**
1. Assert `data[0] == 1`; read `n = data[258] as usize`; assert `1 <= n && data.len() == 259 + 53 * n`.
2. Snapshot `old_ts = u32_le(data[210..214]) as u64`.
3. `top_up_and_resize(bet_pda, payer, rent_sysvar, 272 + 61 * n)`.
4. **Back-to-front** for `i in (0..n).rev()`: copy `data[259 + 53*i .. 259 + 53*i + 52]` to `data[272 + 61*i .. 272 + 61*i + 52]`; set `netting_route = 0` (`data[272 + 61*i + 52] = 0`); set `mode1_fill_seq = 0` (`data[272 + 61*i + 53 .. 272 + 61*i + 61] = 0`).
5. `copy_within(214..259, 227)`.
6. Write `old_ts` to `210..218`, `rollback_deadline = 0` to `218..226`, `mode0_live_cranked = 0` to `226`.

### 3.6 `ParlayBetAccountData` (`["parlay", user, bet_id_le]`, disc `2`) — `193 + L·len → 231 + L·len` (`+38 B`)

#### Header (`193 B → 231 B`, `+38 B`)

- `discriminator..payout`: `0..122` (`1+1+32+32+32+8+8+8 = 122 B`) — identical (`signal_signer` renamed `frontend`).
- `timestamp`: `main 122..126 (u32)` → `new-netting 122..130 (u64)` (widen).
- `rollback_deadline`: **NEW** `130..138 (u64)` = `0`.
- `late_rolled_back_mask`: **NEW** `138..146 (u64)` = `0`.
- `promo_type..num_legs`: `main 126..193 (67 B)` → `new-netting 146..213 (67 B)` (**shifted `+20`**).
- `is_negated`: **NEW** `213..214 (bool)` = `0` (`false`).
- `netting_mode_flags`: **NEW** `214..215 (u8)` = `0` (gross-only).
- `netted_grid_profit`: **NEW** `215..223 (u64)` = `0`.
- `mode1_fill_seq`: **NEW** `223..231 (u64)` = `0`.
- Trailing `ParlayLegWire × num_legs`: **shifted `+38` bytes**, leg layout **UNCHANGED**.

**Transform (Option B only):**
1. Assert `data[0] == 2`; read `n = data[192] as usize`; assert `data.len() == 193 + n * PARLAY_LEG_WIRE_LEN`.
2. Snapshot `old_ts = u32_le(data[122..126]) as u64`.
3. `top_up_and_resize(parlay_pda, payer, rent_sysvar, 231 + n * PARLAY_LEG_WIRE_LEN)`.
4. `copy_within(193..193 + n * PARLAY_LEG_WIRE_LEN, 231)` (shift legs first!).
5. `copy_within(126..193, 146)` (shift `promo_type..num_legs`).
6. Write `old_ts` (`122..130`), zero `130..146`, zero `213..231`.

### 3.7 `CashoutAccountData` (`["cashout", filling_mm, cashout_id_le]`, disc `8`) — `244 + 53N → 265 + 61N` (`+21 + 8N B`)

#### Header (`244 B → 265 B`, `+21 B`)

- `discriminator..payout`: `0..218` (`1+1+32+32+32+8+8+87+1+8+8 = 218 B`) — identical.
- `timestamp`: `main 218..222 (u32)` → `new-netting 218..226 (u64)` (widen).
- `orig_timestamp`: **NEW** `226..234 (u64)` = `old_ts` (conservative fallback; or read from parent `Bet` if available).
- `rollback_deadline`: **NEW** `234..242 (u64)` = `0`.
- `mode0_live_cranked`: **NEW** `242..243 (bool)` = `0`.
- `orig_event_state_sequence..num_fillers`: `main 222..244 (22 B)` → `new-netting 243..265 (22 B)` (**shifted `+21`**).
- Trailing `BetFiller × num_fillers`: same `53 B → 61 B` transform as Section 3.5 (back-to-front!).

**Transform guard:** `data[0] == 8 && data.len() == 244 + 53 * n` where `n = data[243]`.

### 3.8 `CashoutParlayAccountData` (`["cashout_parlay", filling_mm, cashout_id_le]`, disc `9`) — `168 + 113L → 214 + 113L` (`+46 B`)

#### Header (`168 B → 214 B`, `+46 B`)

- `discriminator..payout`: `0..130` (`1+1+32+32+32+8+8+8+8 = 130 B`) — identical.
- `timestamp`: `main 130..134 (u32)` → `new-netting 130..138 (u64)` (widen).
- `orig_timestamp`: **NEW** `138..146 (u64)` = `old_ts`.
- `rollback_deadline`: **NEW** `146..154 (u64)` = `0`.
- `late_rolled_back_mask`: **NEW** `154..162 (u64)` = `0`.
- `result..num_legs`: `main 134..168 (34 B)` → `new-netting 162..196 (34 B)` (**shifted `+28`**).
- `is_negated`: **NEW** `196..197 (bool)` = `0`.
- `netting_mode_flags`: **NEW** `197..198 (u8)` = `0`.
- `netted_grid_profit`: **NEW** `198..206 (u64)` = `0`.
- `mode1_fill_seq`: **NEW** `206..214 (u64)` = `0`.
- Trailing `CashoutParlayLeg × num_legs` (`113 B` each): **shifted `+46` bytes**, leg layout **UNCHANGED**.

**Transform guard:** `data[0] == 9 && data.len() == 168 + 113 * n` where `n = data[167]`.

### 3.9 `CashoutEscrow` (`["cashout_escrow", user, orig_bet_id_le, is_parlay_u8]`, disc `7`) — `175 B → 179 B` (`+4 B`)

- `discriminator..cashout_id`: `0..114` (`1+1+32+32+8+32+8 = 114 B`) — identical.
- `timestamp`: `main 114..118 (u32)` → `new-netting 114..122 (u64)` (widen).
- `amount..is_parlay`: `main 118..175 (57 B)` → `new-netting 122..179 (57 B)` (**shifted `+4`**).

**Transform:** Guard `data[0] == 7 && data.len() == 175`; snapshot `old_ts`; resize to `179`; `copy_within(118..175, 122)`; write `old_ts` as `u64 LE` to `114..122`.

### 3.10 `FreebetAccountData` (`["freebet", auth, mint, freebet_id_le]`, disc `11`) — `126 + 32(M+O) → 130 + 32(M+O)` (`+4 B`)

- `discriminator..freebet_id`: `0..10` (`1+1+1+1+1+1+4 = 10 B`) — identical.
- `expiry`: `main 10..14 (u32)` → `new-netting 10..18 (u64)` (widen).
- `min_odds_scaled..mint` + allow-list tail: `main 14..len` → `new-netting 18..len+4` (**shifted `+4`**).

**Transform guard:** `data[0] == 11`, `m = data[3]`, `o = data[5]`, `data.len() == 126 + 32 * (m + o)`.

### 3.11 `BoostAccountData` (`["boost", auth, mint, boost_id_le]`, disc `12`) — `130 + 32(M+O) → 134 + 32(M+O)` (`+4 B`)

- `discriminator..boost_id`: `0..10` (`1+1+1+1+1+1+4 = 10 B`) — identical.
- `expiry`: `main 10..14 (u32)` → `new-netting 10..18 (u64)` (widen).
- `min_odds_scaled..mint` + allow-list tail: `main 14..len` → `new-netting 18..len+4` (**shifted `+4`**).

**Transform guard:** `data[0] == 12`, `m = data[3]`, `o = data[5]`, `data.len() == 130 + 32 * (m + o)`.

### 3.12 `MmAccountConfig` (`["config"]`, disc `101`, `spamm_market_maker`) — `66 B → 67 B` (`+1 B`)

| Field | `main` Offset | `main` Type | `new-netting` Offset | `new-netting` Type | Change |
|---|---:|---|---:|---|---|
| `discriminator` | `0..1` | `u8` | `0..1` | `u8` | Identical (`101`) |
| `bump` | `1..2` | `u8` | `1..2` | `u8` | Identical |
| `admin` | `2..34` | `Address` | `2..34` | `Address` | Identical |
| `rfq_signer` | `34..66` | `Address` | `34..66` | `Address` | Identical |
| `allow_rfq_without_pdas` | — | — | `66..67` | `bool` | **NEW** (`0` = `false`) |

**Transform:** Guard `data[0] == 101 && data.len() == 66`; resize to `67`; set `data[66] = 0`. *(If an MM already padded `MmAccountConfig` beyond 67 B, simply ensure byte `66` is `0` or `1`.)*

---

## Section 4 — New Accounts & Setup Steps Old `main` Init Instructions Did Not Create

Comparing `init_program`, `register_mm`, `init_mm_mint_vault`, `init_promo_issuer`, and `market_maker::init_program` between `main` and `new-netting`:

### 4.1 Required Immediately After Migration (Before Unpausing)

1. **Approve netting operators on `ConfigPda`** — `set_netting_operator_approved` (disc `134`), signed by `config.authority`. Data: `operator (32 B) + approved (1 B: 0|1)`. Up to `MAX_APPROVED_NETTING_OPERATORS = 32`. Required before any Mode 0 `NettingPda` can be created or Mode 0 fills can net.
2. **Verify `live_rollback_bucket_secs` on `ConfigPda`** — migration sets `300` (`DEFAULT_LIVE_ROLLBACK_BUCKET_SECS`). Optionally override via `set_live_rollback_bucket_secs` (disc `8`, `0..=3600`; `0` disables automatic expiry).
3. **Verify `MmEncumbrancePda.portfolio_mode`** — migration sets `0` (`PORTFOLIO_MODE_GRIDS`). Safe default for every existing vault.

*(No new vault or MM accounts are required for Mode 0-only operation.)*

### 4.2 Required Before Enabling Mode 1 or Mode 2 Per `(mm, mint)` Vault

Switch mode only when the vault has zero encumbrance, zero open Mode 1 payout, zero open cashouts, and no active book:
- Call `set_vault_portfolio_mode` (disc `135`, signed by `mm_admin`), data: `1` (`PORTFOLIO_MODE_STREAMING`) or `2` (`PORTFOLIO_MODE_HYBRID`).

Then initialize the Mode 1 PDAs:

| Account | Seeds | Init / Grow Ix (Disc) | Exact Layout & Sizing |
|---|---|---|---|
| `ActiveBookRowsPda` | `["active_book_rows", mm, mint]` | `grow_active_book` (`136`) | Header **`7,261 B`** (`ActiveBookHeader` `1,117 B` + `128 × CachedIsland(48 B)` `6,144 B`) + `BookRow` (**`64 B`** each). Realloc in chunks `<= 10_240 B`. |
| `ActiveBookLegsPda` | `["active_book_legs", mm, mint]` | `grow_active_book` (`136`) | Header **`2 B`** (`disc(1) + bump(1)`) + `BookLeg` (**`36 B`** each). Realloc in chunks `<= 10_240 B`. |
| `ProofSessionPda` | `["proof_session", mm, mint]` | `grow_proof_session` (`151`) | Base **`9,960 B`** (`ProofSessionPdaData` `1,128 B` + `48 × StackFrame(184 B)` `8,832 B`) + `2 * max_rows` B (`covered_bps: [u16]`). Base fits in one tx (`<= 10_240`). |
| `NRB1` ring buffer *(optional)* | Trailing bytes of `MmEncumbrancePda` | `grow_mode1_log_buf` (`139`) | Header **`36 B`** (`magic "NRB1"(4) + head(4) + tail(4) + used(4) + oldest_seq(8) + newest_seq(8) + capacity(4)`) + `capacity` B. Max `capacity = 10_485_517 B` (`10 MB - 207 - 36`). Grow in chunks `<= 10_240 B`. |
| `DeltaStagePda` | `["delta_stage", mm, mint]` | `stage_log_delta` (`147`) | Created on demand during multi-tx delta sync; closed by `commit_staged_deltas` (`148`) or `abort_delta_stage` (`149`). Header **`1,152 B`** + `ops_len` B. |

### 4.3 Created On Demand During Normal Operation

- **`NettingPda`** (disc `6`) — `create_netting_account` (`130`). Seeds: `["netting", mm_program, event_id_wire, &[period], operator, mint]`. Four `NettingKind` variants:
  - Kind `1` `FixedScorelineGrid`: **`696 B`** (`24` common + `8` peak + `83 × 8` cells).
  - Kind `2` `Dynamic2DStaircase`: header `98 B`; initial alloc `226 B` (16 cells); grows up to `2,410 B` (289 cells).
  - Kind `3` `Separate1DStaircases`: **`1,338 B`** (`298` header + `2 × 65 × 8` cells).
  - Kind `4` `FightGrid`: MMA **`792 B`** (95 cells), Boxing **`1,344 B`** (164 cells).
- **`EventResultPda`** (disc `14`) — `post_event_result` (`102`). Seeds: `["event_result", operator, event_id_wire, &[period]]`. Size: **`15 B`**.
- **`MarketResultPda`** (disc `15`) — `post_market_result` (`103`). Seeds: `["market_result", operator, event_id_wire, &player_le, &mkt_le, &[period]]`. Size: **`12 B`**.
- **`EventSeqPda`** (disc `16`) — `post_event_seq` (`107`). Seeds: `["event_seq", operator, event_id_wire]`. Size: **`12 + 10N B`** (`max 512` entries = `5,132 B`).

### 4.4 `spamm_market_maker` Changes

- **`MmAccountConfig`** (`["config"]`, disc `101`): added `allow_rfq_without_pdas: bool` (`66 B → 67 B`).
- **`init_program` (`100`)**: shrunk from 10 accounts to **4 accounts** (`feepayer`, `config_pda`, `rent_sysvar`, `system_program`); `InitProgramIxPayload` grew from `64 B` to **`65 B`** (`admin + rfq_signer + allow_rfq_without_pdas`).
- **`MMQuoteBuffer` & `MMParlayQuoteBuffer`**: removed completely; no longer created at init or passed to `register_mm` (which shrunk from 10 accounts to **8 accounts**).
- No new persistent `market_maker` PDAs were added.

---

## Section 5 — Recommended End-to-End Migration Runbook

1. **Pause the aggregator** — Call `change_config_status` (`1`) with paused status as `config.authority`.
2. **Snapshot on-chain state** — Export all program accounts (`getProgramAccounts`) for both `spamm_aggregator` and `spamm_market_maker` (record exact pubkeys, owners, data lengths, lamports, and decoded values). Save backup JSON for rollback audit.
3. **Drain before upgrade (Option A — recommended)**
   - Settle/grade all active `Bet` and `ParlayBet` tickets.
   - Claim or revert all `CashoutEscrow` PDAs and settle resulting `Cashout`/`CashoutParlay` tickets.
   - Close all legacy `NettingPda`s (`close_netting_account`).
   - Optionally revoke/settle open `Freebet` and `Boost` vouchers.
   - Assert every `MmEncumbrancePda` has `encumbrance == 0` and `open_cashout_tickets == 0`.
4. **Build & deploy upgraded binaries**
   - `spamm_aggregator`: `cargo build-sbf --arch v3 --manifest-path aggregator/program/Cargo.toml --no-default-features --features bpf-entrypoint,mainnet` *(with temporary one-shot `migrate_*` instructions wired in)*
   - `spamm_market_maker`: `cargo build-sbf --arch v3 --manifest-path market_maker/program/Cargo.toml` *(with one-shot `migrate_mm_config` wired in)*
5. **Run idempotent migration instructions in dependency order**
   1. `migrate_config` (`ConfigPda`: `38 → 1,067 B`)
   2. `migrate_mm_config` per MM (`MmAccountConfig`: `66 → 67 B`)
   3. `migrate_mm_info` per MM (`MmInfo`: `244 → 324 B`)
   4. `migrate_mm_encumbrance` per `(mm, mint)` vault (`MmEncumbrancePda`: `14 → 207 B`)
   5. `migrate_freebet` / `migrate_boost` for every remaining promo PDA (`+4 B` each)
   6. *(Option B only)* `migrate_cashout_escrow`, `migrate_bet`, `migrate_parlay`, `migrate_cashout`, `migrate_cashout_parlay`
6. **Configure post-migration settings**
   - Call `set_netting_operator_approved` (`134`) for each approved grading operator (up to 32).
   - Optionally adjust `live_rollback_bucket_secs` (`8`) from default `300`.
   - For any vault opting into Mode 1 or Mode 2: call `set_vault_portfolio_mode` (`135`), then initialize `ActiveBookRowsPda` & `ActiveBookLegsPda` (`136`), `ProofSessionPda` (`151`), and optionally `NRB1` ring buffer (`139`).
7. **Verify all migrated accounts**
   - Re-fetch every account from Step 2 and assert exact new `data.len()`, discriminator, widened `u64` timestamps/expiries, preserved authorities/balances/allow-lists, and clean deserialization with the `new-netting` SDK.
8. **Close deprecated MM buffers** — Reclaim rent from `MMQuoteBuffer` and `MMParlayQuoteBuffer` PDAs.
9. **Unpause the aggregator** — Call `change_config_status` (`1`) to resume live operations.
10. **Clean up** — In a follow-up upgrade once verified on mainnet, remove the one-shot `migrate_*` instructions from both programs to shrink attack surface and binary size.
