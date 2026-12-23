# Account layouts

Exact byte layouts for aggregator-owned accounts and the MM-owned accounts the
aggregator reads. All structs are `#[repr(C)]` `ZeroPod` wire layouts: fields are
packed in declaration order with no implicit padding, and every integer is
little-endian.

Offsets are computable from the `Size` column; byte `0` is always the account
discriminator and byte `1` is the bump for PDAs that store one. `Address` = 32 bytes,
`u16` = 2, `u32` = 4, `u64` = 8, `bool` = 1, `EventGameState` = 8 bytes. Account sizes
below were verified against the current source.

## Core accounts

### `ConfigPda` — discriminator `4`, **1,067 bytes**

| Offset | Field | Size |
| ---: | --- | ---: |
| 0 | `discriminator` | 1 |
| 1 | `status` (`0` paused, `1` active) | 1 |
| 2 | `authority` | 32 |
| 34 | `live_cashout_delay` | 4 |
| 38 | `live_rollback_bucket_secs` | 4 |
| 42 | `num_netting_operators` | 1 |
| 43 | `netting_operators[32]` | 1,024 |
| 1067 | end | |

### `MmListPda` — discriminator `3`, `3 + 32n` bytes

| Offset | Field | Size |
| ---: | --- | ---: |
| 0 | `discriminator` | 1 |
| 1 | `number_of_mms` | 2 |
| 3 | `entries[n]` | 32 each |

### `MmInfo` — discriminator `13`, **244 bytes**

| Offset | Field | Size |
| ---: | --- | ---: |
| 0 | `discriminator` | 1 |
| 1 | `bump` | 1 |
| 2 | `blacklisted` | 1 |
| 3 | `open_vaults` | 1 |
| 4 | `lines[20]` (`expiry u32`, `maker_salt u64`) | 240 |

A fresh registration is created with `blacklisted = 1`. The RFQ register is 20 lines;
`RfqMakerIdAlreadyUsed` and `RfqRegisterFull` protect it.

### `MmEncumbrancePda` — discriminator `5`, **183 bytes**

| Offset | Field | Size |
| ---: | --- | ---: |
| 0 | `discriminator` | 1 |
| 1 | `bump` | 1 |
| 2 | `encumbrance` | 8 |
| 10 | `open_cashout_tickets` | 4 |
| 14 | `portfolio_mode` (`0`/`1`) | 1 |
| 15 | `seq` | 8 |
| 23 | `log_hash` | 32 |
| 55 | `open_total_payout` | 8 |
| 63 | `cum_payout_added` | 8 |
| 71 | `cum_payouts_paid` | 8 |
| 79 | `verified_seq` | 8 |
| 87 | `verified_log_hash` | 32 |
| 119 | `last_verified_ts` | 4 |
| 123 | `snap_seq` | 8 |
| 131 | `snap_log_hash` | 32 |
| 163 | `snap_cum_payout_added` | 8 |
| 171 | `snap_cum_payouts_paid` | 8 |
| 179 | `snap_ts` | 4 |

## Tickets

### `Bet` — discriminator `1`

Header **263 bytes**, then `BetFiller[5]` at 53 bytes each.
Minimum account = 316 bytes; maximum = 528 bytes.

| Offset | Field | Size |
| ---: | --- | ---: |
| 0 | `discriminator` | 1 |
| 1 | `bump` | 1 |
| 2 | `owner` | 32 |
| 34 | `frontend` | 32 |
| 66 | `feepayer` | 32 |
| 98 | `bet_id` | 8 |
| 106 | `market_id` | 87 |
| 193 | `side` | 1 |
| 194 | `amount` | 8 |
| 202 | `payout` | 8 |
| 210 | `timestamp` | 4 |
| 214 | `rollback_deadline` | 4 |
| 218 | `promo_type` (`0` none, `1` freebet, `2` boost) | 1 |
| 219 | `promo_account` | 32 |
| 251 | `event_state_sequence` | 2 |
| 253 | `event_game_state` | 8 |
| 261 | `result` | 1 |
| 262 | `num_fillers` | 1 |

`BetFiller` (53 B): `mm_address` 32, `amount` 8, `reserved_profit` 8,
`odds_scaled` 4, `is_potentially_netted` 1.

`BetResult`: `Pending = 0`, `Won = 1`, `Lost = 2`, `HalfWon = 3`, `HalfLost = 4`,
`Push = 5`, `Cancelled = 6`, `RolledBack = 7`, `ModifiedWin = 8`, `CashedOut = 9`.

### `ParlayBet` — discriminator `2`

Header **214 bytes**, then `ParlayLegWire[40]` at 103 bytes each.
Minimum (2 legs) = 420 bytes; maximum = 4,334 bytes.

| Offset | Field | Size |
| ---: | --- | ---: |
| 0 | `discriminator` | 1 |
| 1 | `bump` | 1 |
| 2 | `owner` | 32 |
| 34 | `frontend` | 32 |
| 66 | `feepayer` | 32 |
| 98 | `bet_id` | 8 |
| 106 | `amount` | 8 |
| 114 | `payout` | 8 |
| 122 | `timestamp` | 4 |
| 126 | `rollback_deadline` | 4 |
| 130 | `late_rolled_back_mask` | 8 |
| 138 | `promo_type` | 1 |
| 139 | `promo_account` | 32 |
| 171 | `filler_address` | 32 |
| 203 | `result` | 1 |
| 204 | `num_legs` | 1 |
| 205 | `netting_mode_flags` | 1 |
| 206 | `netted_grid_profit` | 8 |

`ParlayLegWire` (103 B): `market_id` 87, `side` 1, `event_state_sequence` 2,
`event_game_state` 8, `odds_scaled` 4, `result` 1.

### `Cashout` — discriminator `8`

Header **248 bytes**, then `BetFiller[5]` at 53 bytes each. Max 513 bytes.

| Offset | Field | Size |
| ---: | --- | ---: |
| 0 | `discriminator` | 1 |
| 1 | `bump` | 1 |
| 2 | `mm` | 32 |
| 34 | `feepayer` | 32 |
| 66 | `orig_owner` | 32 |
| 98 | `orig_bet_id` | 8 |
| 106 | `cashout_id` | 8 |
| 114 | `market_id` | 87 |
| 201 | `side` | 1 |
| 202 | `amount` | 8 |
| 210 | `payout` | 8 |
| 218 | `timestamp` | 4 |
| 222 | `rollback_deadline` | 4 |
| 226 | `orig_event_state_sequence` | 2 |
| 228 | `orig_event_game_state` | 8 |
| 236 | `cashout_event_state_sequence` | 2 |
| 238 | `cashout_event_game_state` | 8 |
| 246 | `result` | 1 |
| 247 | `num_fillers` | 1 |

### `CashoutEscrow` — discriminator `7`, **175 bytes**

| Offset | Field | Size |
| ---: | --- | ---: |
| 0 | `discriminator` | 1 |
| 1 | `bump` | 1 |
| 2 | `owner` | 32 |
| 34 | `feepayer` | 32 |
| 66 | `orig_bet_id` | 8 |
| 74 | `mint` | 32 |
| 106 | `cashout_id` | 8 |
| 114 | `timestamp` | 4 |
| 118 | `amount` | 8 |
| 126 | `payout_removed` | 8 |
| 134 | `payment` | 8 |
| 142 | `market_maker` | 32 |
| 174 | `is_parlay` | 1 |

### `CashoutParlay` — discriminator `9`

Header **189 bytes**, then `CashoutParlayLeg[40]` at 113 bytes each.
Minimum (2 legs) = 415 bytes; maximum = 4,709 bytes.

| Offset | Field | Size |
| ---: | --- | ---: |
| 0 | `discriminator` | 1 |
| 1 | `bump` | 1 |
| 2 | `mm` | 32 |
| 34 | `feepayer` | 32 |
| 66 | `orig_owner` | 32 |
| 98 | `orig_bet_id` | 8 |
| 106 | `cashout_id` | 8 |
| 114 | `amount` | 8 |
| 122 | `payout` | 8 |
| 130 | `timestamp` | 4 |
| 134 | `rollback_deadline` | 4 |
| 138 | `late_rolled_back_mask` | 8 |
| 146 | `result` | 1 |
| 147 | `original_filler_address` | 32 |
| 179 | `num_legs` | 1 |
| 180 | `netting_mode_flags` | 1 |
| 181 | `netted_grid_profit` | 8 |

`CashoutParlayLeg` (113 B): `market_id` 87, `side` 1, `orig_event_state_sequence` 2,
`orig_event_game_state` 8, `cashout_event_state_sequence` 2,
`cashout_event_game_state` 8, `odds_scaled` 4, `result` 1.

## Results

### `EventResultPda` — discriminator `14`, **11 bytes**

| Offset | Field | Size |
| ---: | --- | ---: |
| 0 | `discriminator` | 1 |
| 1 | `bump` | 1 |
| 2 | `status` | 1 |
| 3 | `home_score` | 2 |
| 5 | `away_score` | 2 |
| 7 | `finalized_at` | 4 |

`EventResultStatus`: `Pending = 0`, `Final = 1`, `Cancelled = 2`.
The fight grid packs a `FightOutcome` into `home_score`/`away_score`:
`home = winner | (method << 8)`, `away = round | (half << 8)`.

### `MarketResultPda` — discriminator `15`, **8 bytes**

| Offset | Field | Size |
| ---: | --- | ---: |
| 0 | `discriminator` | 1 |
| 1 | `bump` | 1 |
| 2 | `status` | 1 |
| 3 | `winning_side` | 1 |
| 4 | `finalized_at` | 4 |

`MarketResultStatus`: `Resolved = 1`, `Cancelled = 2`, `Push = 3`, `HalfWin = 4`.

## Event state (MM-owned)

### `EventState` — discriminator `104`, **23 bytes**

| Offset | Field | Size |
| ---: | --- | ---: |
| 0 | `discriminator` | 1 |
| 1 | `bump` | 1 |
| 2 | `event_id` | 11 |
| 13 | `sequence` | 2 |
| 15 | `game_state` | 8 |

`EventGameState` (8 B): `game_phase[4]`, `home_primary`, `away_primary`,
`home_secondary`, `away_secondary`.

### `MmMarketData` — discriminator `100`
Minimum 2 bytes (`discriminator`, `bump`); the remainder is MM-defined. The aggregator
validates the PDA seeds and owner, not the body.

## Mode 0 netting

### Common header — **23 bytes**

| Offset | Field | Size |
| ---: | --- | ---: |
| 0 | `discriminator` (`6`) | 1 |
| 1 | `bump` | 1 |
| 2 | `netting_kind` (`1..=4`) | 1 |
| 3 | `period` | 1 |
| 4 | `event_id` | 11 |
| 15 | `event_cancelled_payout` | 8 |

Cells store **half-atoms** (`2×` token units). Peak fields and
`event_cancelled_payout` are in `1×` atoms.

### `FixedScorelineGrid` — kind `1`, **695 bytes**
Common header (23) + `peak u64` (8) + `cells[83]` (664).

### `Dynamic2DStaircase` — kind `2`, initial **225 bytes**

| Offset | Field | Size |
| ---: | --- | ---: |
| 0 | common header | 23 |
| 23 | `num_m` | 1 |
| 24 | `num_t` | 1 |
| 25 | `m_cuts[16]` (`i16`) | 32 |
| 57 | `t_cuts[16]` (`i16`) | 32 |
| 89 | `peak` | 8 |
| 97 | `cells` (16 initially) | 128 |

The account can grow up to `MAX_2D_CELLS = 289` cells (17 × 17). Growth is bounded by
`MAX_SINGLE_REALLOC_BYTES`.

### `Separate1DStaircases` — kind `3`, **1,337 bytes**

| Offset | Field | Size |
| ---: | --- | ---: |
| 0 | common header | 23 |
| 23 | `num_m` | 1 |
| 24 | `num_t` | 1 |
| 25 | `m_peak` | 8 |
| 33 | `t_peak` | 8 |
| 41 | `m_cuts[64]` | 128 |
| 169 | `t_cuts[64]` | 128 |
| 297 | `m_cells[65]` | 520 |
| 817 | `t_cells[65]` | 520 |

`MAX_1D_CUTS = 64`, `MAX_1D_CELLS = 65`.

### `FightGrid` — kind `4`, **`31 + 8 × cells` bytes**
Common header (23) + `peak u64` (8) + `cells`. Cell count depends on sport:
`MMA_FIGHT_GRID_CELLS = 95` (791 bytes) and `BOXING_FIGHT_GRID_CELLS = 164`
(1,343 bytes). `MAX_FIGHT_GRID_CELLS = 164`.

## Mode 1 portfolio accounts

### `ActiveBookRowsPda` — discriminator `17`
`ActiveBookHeader` is **308 bytes**, followed by `BookRow[64]` at 64 bytes each.
Capacity is `MAX_BOOK_ROWS = 65_535` rows; the account grows on demand.

| Offset | Field | Size |
| ---: | --- | ---: |
| 0 | `discriminator` | 1 |
| 1 | `bump` | 1 |
| 2 | `synced_seq` | 8 |
| 10 | `synced_log_hash` | 32 |
| 42 | `session_locked` | 1 | (`0` unlocked, `1` proof session, `2` delta commit) |
| 43 | `num_operators` | 1 |
| 44 | `operators[8]` | 256 |
| 300 | `num_rows` | 2 |
| 302 | `live_rows` | 2 |
| 304 | `leg_pool_len` | 4 |

`BookRow` (64 B): `ticket_type_hash` 32, `stake` 8, `reserved_profit` 8,
`modified_win_max_profit` 8, `leg_start` 4, `num_legs` 1, `flags` 1, `_pad` 2.
Flags: `IS_PARLAY = 1 << 0`, `IS_MULTI_EVENT = 1 << 1`.

### `ActiveBookLegsPda` — discriminator `18`
Header 2 bytes (`discriminator`, `bump`), then `BookLeg` entries at 32 bytes each.

`BookLeg` (32 B): `event_id` 11, `player` 8, `mkt` 2, `period` 1, `operator_idx` 1,
`side` 1, `rollback_deadline` 4, `odds_scaled` 4.

### `ProofSessionPda` — discriminator `19`, **8,015 + `2 × num_rows` bytes** (persistent, variable-tail)

| Offset | Field | Size |
| ---: | --- | ---: |
| 0 | `discriminator` (`19`) | 1 |
| 1 | `bump` | 1 |
| 2 | `session_active` (`0` idle, `1` active) | 1 |
| 3 | `payer` | 32 |
| 35 | `started_at` | 8 |
| 43 | `snap_ts` | 8 |
| 51 | `snap_seq` | 8 |
| 59 | `running_total_c` | 8 |
| 67 | `island_active` | 1 |
| 68 | `island_cap_c` | 8 |
| 76 | `island_len` | 2 |
| 78 | `island_rows[256]` | 512 |
| 590 | `island_weights[256]` (`u16` bps, `1..=10_000`) | 512 |
| 1102 | `stack_len` | 1 |
| 1103 | `stack[48]` | 6,912 |
| 8015 | `covered_bps[num_rows]` (`u16` bps per book row) | `2 × num_rows` |

`ProofSessionPda` persists idle (`session_active = 0`) across sessions so large books do not
re-allocate on every proof. Grow with `grow_proof_session` (`151`) and reclaim rent when idle
with `close_proof_session` (`152`).

`StackFrame` is **144 bytes**: three 256-bit masks (96 B), `drop_legs[8]` (32 B),
`drop_meta[8]` (8 B), `num_drops` (1 B), `_pad[7]` (7 B).

### `DeltaStagePda` — discriminator `20`, **127 + `ops_len` bytes**

Ephemeral staging account for atomic multi-tx Mode 1 delta replay (`stage_log_delta` → `commit_staged_deltas`).

| Offset | Field | Size |
| ---: | --- | ---: |
| 0 | `discriminator` (`20`) | 1 |
| 1 | `bump` | 1 |
| 2 | `payer` | 32 |
| 34 | `base_seq` | 8 |
| 42 | `base_log_hash` | 32 |
| 74 | `base_num_rows` | 2 |
| 76 | `staged_seq` | 8 |
| 84 | `staged_log_hash` | 32 |
| 116 | `staged_num_rows` | 2 |
| 118 | `committed` (`0` staging, `1` verified) | 1 |
| 119 | `apply_off` | 4 |
| 123 | `ops_len` | 4 |
| 127 | `ops_bytes` | `ops_len` |

## Promo accounts

### `PromoIssuer` — discriminator `10`, **38 bytes**
`discriminator` 1, `bump` 1, `auth` 32, `open_count u32` 4.

### `Freebet` — discriminator `11`
Header **126 bytes** + `allowed_mms[10]` + `allowed_operators[5]`.
Maximum 606 bytes.

| Offset | Field | Size |
| ---: | --- | ---: |
| 0 | `discriminator` | 1 |
| 1 | `bump` | 1 |
| 2 | `state` (`0` available, `1` used) | 1 |
| 3 | `num_mms` | 1 |
| 4 | `min_legs` | 1 |
| 5 | `num_operators` | 1 |
| 6 | `freebet_id` | 4 |
| 10 | `expiry` | 4 |
| 14 | `min_odds_scaled` | 4 |
| 18 | `max_odds_scaled` | 4 |
| 22 | `amount` | 8 |
| 30 | `issuer_auth` | 32 |
| 62 | `user` | 32 |
| 94 | `mint` | 32 |
| 126 | `allowed_mms[]` | 32 each |
| ... | `allowed_operators[]` | 32 each |

### `Boost` — discriminator `12`
Header **130 bytes** + `allowed_mms[10]` + `allowed_operators[5]`.
Maximum 610 bytes.

Header fields: `discriminator`, `bump`, `state`, `num_mms`, `min_legs`,
`num_operators`, `boost_id u32`, `expiry u32`, `min_odds_scaled u32`,
`max_odds_scaled u32`, `boost_bps u32`, `max_stake u64`, `issuer_auth`,
`user`, `mint`.

## Instruction-side wire structs

| Struct | Size | Fields |
| --- | ---: | --- |
| `FillBetIxData` | 118 | `bet_id 8`, `market_id 87`, `side 1`, `amount 8`, `min_odds_scaled 4`, `seq 2`, `game_state 8` |
| `FillCashoutIxData` | 42 | `orig_bet_id 8`, `cashout_id 8`, `amount 8`, `min_payout 8`, `seq 2`, `game_state 8` |
| `ParlayLegSel` | 98 | `market_id 87`, `side 1`, `seq 2`, `game_state 8` |
| `ParlayLegQuoted` | 102 | `ParlayLegSel` + `odds_scaled 4` |
| `ParlayLegWire` | 103 | `ParlayLegQuoted` + `result 1` |
| `CashoutSnapshot` | 10 | `seq 2`, `game_state 8` |
| `FillParlayIxHeader` | 21 | `bet_id 8`, `amount 8`, `min_odds 4`, `num_legs 1` |
| `FillRfqParlayIxHeader` | 41 | `bet_id 8`, `amount 8`, `odds 4`, `max_stake 8`, `expiry 4`, `salt 8`, `num_legs 1` |
| `FillParlayCashoutIxHeader` | 33 | `orig_bet_id 8`, `cashout_id 8`, `amount 8`, `min_payout 8`, `num_legs 1` |
| `FillRfqParlayCashoutIxHeader` | 53 | cashout header + `max_payment 8`, `expiry 4`, `salt 8` |
| `IssueFreebetIxHeader` | 27 | `id 4`, `expiry 4`, `amount 8`, `min_odds 4`, `max_odds 4`, `min_legs 1`, `num_mms 1`, `num_operators 1` |
| `IssueBoostIxHeader` | 31 | `id 4`, `expiry 4`, `max_stake 8`, `min_odds 4`, `max_odds 4`, `boost_bps 4`, `min_legs 1`, `num_mms 1`, `num_operators 1` |
| `MarketId` | 87 | `event_id 11`, `player 8`, `mkt 2`, `period 1`, `is_pregame 1`, `operator 32`, `mint 32` |
| `EventId` | 11 | `event 8`, `league 2`, `sport 1` |
| `GrowActiveBookIxData` | 8 | `add_rows_bytes 4`, `add_legs_bytes 4` |
| `NettingScopeIxData` | 76 | `event_id 11`, `period 1`, `operator 32`, `mint 32` |
| `CreateNettingIxData` | 77 | `NettingScopeIxData` + `netting_kind 1` |

## Related pages

- [Instruction reference](instructions.md)
- [Program IDs and PDAs](program-ids-and-pdas.md)
- [Mode 1 wire spec](mode1-wire-spec.md)
