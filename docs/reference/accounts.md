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

### `MmInfo` — discriminator `13`, **356 bytes**

| Offset | Field | Size |
| ---: | --- | ---: |
| 0 | `discriminator` | 1 |
| 1 | `bump` | 1 |
| 2 | `blacklisted` | 1 |
| 3 | `open_vaults` | 1 |
| 4 | `mm_program` | 32 |
| 36 | `lines[20]` (`RfqRegisterLine`: `expiry u64`, `maker_salt u64`) | 320 |

A fresh registration is created with `blacklisted = 1`. The RFQ register is 20 lines of
16 bytes each; `RfqMakerIdAlreadyUsed` and `RfqRegisterFull` protect it.

### `MmEncumbrancePda` — discriminator `5`, **271 bytes** (+ optional trailing `NRB1` ring buffer)

| Offset | Field | Size |
| ---: | --- | ---: |
| 0 | `discriminator` | 1 |
| 1 | `bump` | 1 |
| 2 | `encumbrance_mode0` | 8 |
| 10 | `encumbrance_mode1` | 8 |
| 18 | `open_cashout_tickets` | 4 |
| 22 | `portfolio_mode` (`0` grids, `1` streaming, `2` hybrid) | 1 |
| 23 | `seq` | 8 |
| 31 | `log_hash` | 32 |
| 63 | `open_total_payout_mode1` | 8 |
| 71 | `cum_payout_added` | 8 |
| 79 | `cum_payouts_paid` | 8 |
| 87 | `post_snap_unverified_loss_released` | 8 |
| 95 | `verified_seq` | 8 |
| 103 | `verified_log_hash` | 32 |
| 135 | `last_verified_ts` | 8 |
| 143 | `snap_seq` | 8 |
| 151 | `snap_log_hash` | 32 |
| 183 | `snap_cum_payout_added` | 8 |
| 191 | `snap_cum_payouts_paid` | 8 |
| 199 | `snap_ts` | 8 |
| 207 | `mm_token_account` | 32 |
| 239 | `mm_liability_ata` | 32 |

When grown with `grow_mode1_log_buf` (`139`), a 36-byte `Mode1LogBufferHeader`
(`NRB1` magic) and `capacity` bytes of compact ring buffer follow at offset `271`:

| Relative offset | Field | Size |
| ---: | --- | ---: |
| 0 | `magic` (`b"NRB1"`) | 4 |
| 4 | `head_offset` | 4 |
| 8 | `tail_offset` | 4 |
| 12 | `used_bytes` | 4 |
| 16 | `oldest_seq` | 8 |
| 24 | `newest_seq` | 8 |
| 32 | `capacity` | 4 |

## Tickets

### `Bet` — discriminator `1`

Header **272 bytes**, then `BetFiller[5]` at 61 bytes each.
Minimum account = 333 bytes; maximum = 577 bytes.

| Offset | Field | Size |
| ---: | --- | ---: |
| 0 | `discriminator` | 1 |
| 1 | `bump` | 1 |
| 2 | `owner` | 32 |
| 34 | `frontend` | 32 |
| 66 | `feepayer` | 32 |
| 98 | `bet_id` | 8 |
| 106 | `market_id` | 86 |
| 192 | `side` | 1 |
| 193 | `amount` | 8 |
| 201 | `payout` | 8 |
| 209 | `timestamp` | 8 |
| 217 | `rollback_deadline` | 8 |
| 225 | `mode0_live_cranked` | 1 |
| 226 | `promo_type` (`0` none, `1` freebet, `2` boost) | 1 |
| 227 | `promo_account` | 32 |
| 259 | `event_state_sequence` | 2 |
| 261 | `event_game_state` | 8 |
| 269 | `result` | 1 |
| 270 | `num_fillers` | 1 |
| 271 | `has_live_escrow` | 1 |

`frontend` stores the passed `frontend` account pubkey on-chain for attribution/tracking even when unsigned (`!is_signer`); in MM CPIs, the aggregator forwards `frontend` only when `is_signer` (otherwise `SYSTEM_ID`) so unsigned frontends cannot spoof partner signals to MMs.

`BetFiller` (61 B): `mm_address` 32, `amount` 8, `reserved_profit` 8,
`odds_scaled` 4, `netting_route` 1 (`0` gross-only Mode 0, `1` Mode 0 `NettingPda`,
`2` Mode 1 streaming), `mode1_fill_seq` 8.

`BetResult`: `Pending = 0`, `Won = 1`, `Lost = 2`, `HalfWon = 3`, `HalfLost = 4`,
`Push = 5`, `Cancelled = 6`, `RolledBack = 7`, `ModifiedWin = 8`, `CashedOut = 9`.

### `ParlayBet` — discriminator `2`

Header **232 bytes**, then `ParlayLegWire[40]` at 102 bytes each.
Minimum (2 legs) = 436 bytes; maximum = 4,312 bytes.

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
| 122 | `timestamp` | 8 |
| 130 | `rollback_deadline` | 8 |
| 138 | `late_rolled_back_mask` | 8 |
| 146 | `promo_type` | 1 |
| 147 | `promo_account` | 32 |
| 179 | `filler_address` | 32 |
| 211 | `result` | 1 |
| 212 | `num_legs` | 1 |
| 213 | `is_negated` | 1 |
| 214 | `netting_mode_flags` | 1 |
| 215 | `netted_grid_profit` | 8 |
| 223 | `mode1_fill_seq` | 8 |
| 231 | `has_live_escrow` | 1 |

`ParlayLegWire` (102 B): `market_id` 86, `side` 1, `event_state_sequence` 2,
`event_game_state` 8, `odds_scaled` 4, `result` 1.

### `Cashout` — discriminator `8`

Header **265 bytes**, then `BetFiller[5]` at 61 bytes each. Min 326 bytes; max 570 bytes.

| Offset | Field | Size |
| ---: | --- | ---: |
| 0 | `discriminator` | 1 |
| 1 | `bump` | 1 |
| 2 | `mm` | 32 |
| 34 | `feepayer` | 32 |
| 66 | `orig_owner` | 32 |
| 98 | `orig_bet_id` | 8 |
| 106 | `cashout_id` | 8 |
| 114 | `market_id` | 86 |
| 200 | `side` | 1 |
| 201 | `amount` | 8 |
| 209 | `payout` | 8 |
| 217 | `timestamp` | 8 |
| 225 | `orig_timestamp` | 8 |
| 233 | `rollback_deadline` | 8 |
| 241 | `mode0_live_cranked` | 1 |
| 242 | `orig_event_state_sequence` | 2 |
| 244 | `orig_event_game_state` | 8 |
| 252 | `cashout_event_state_sequence` | 2 |
| 254 | `cashout_event_game_state` | 8 |
| 262 | `result` | 1 |
| 263 | `num_fillers` | 1 |
| 264 | `has_live_escrow` | 1 |

### `CashoutEscrow` — discriminator `7`, **211 bytes**

| Offset | Field | Size |
| ---: | --- | ---: |
| 0 | `discriminator` | 1 |
| 1 | `bump` | 1 |
| 2 | `owner` | 32 |
| 34 | `feepayer` | 32 |
| 66 | `orig_bet_id` | 8 |
| 74 | `mint` | 32 |
| 106 | `cashout_id` | 8 |
| 114 | `timestamp` | 8 |
| 122 | `amount` | 8 |
| 130 | `payout_removed` | 8 |
| 138 | `payment` | 8 |
| 146 | `market_maker` | 32 |
| 178 | `is_parlay` | 1 |
| 179 | `escrow_ata` | 32 |

### `CashoutParlay` — discriminator `9`

Header **215 bytes**, then `CashoutParlayLeg[40]` at 112 bytes each.
Minimum (2 legs) = 439 bytes; maximum = 4,695 bytes.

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
| 130 | `timestamp` | 8 |
| 138 | `orig_timestamp` | 8 |
| 146 | `rollback_deadline` | 8 |
| 154 | `late_rolled_back_mask` | 8 |
| 162 | `result` | 1 |
| 163 | `original_filler_address` | 32 |
| 195 | `num_legs` | 1 |
| 196 | `is_negated` | 1 |
| 197 | `netting_mode_flags` | 1 |
| 198 | `netted_grid_profit` | 8 |
| 206 | `mode1_fill_seq` | 8 |
| 214 | `has_live_escrow` | 1 |

`CashoutParlayLeg` (112 B): `market_id` 86, `side` 1, `orig_event_state_sequence` 2,
`orig_event_game_state` 8, `cashout_event_state_sequence` 2,
`cashout_event_game_state` 8, `odds_scaled` 4, `result` 1.

## Results and event sequences

### `EventResultPda` — discriminator `14`, **15 bytes**

| Offset | Field | Size |
| ---: | --- | ---: |
| 0 | `discriminator` | 1 |
| 1 | `bump` | 1 |
| 2 | `status` | 1 |
| 3 | `home_score` | 2 |
| 5 | `away_score` | 2 |
| 7 | `finalized_at` | 8 |

`EventResultStatus`: `Pending = 0`, `Final = 1`, `Cancelled = 2`.
The fight grid packs a `FightOutcome` into `home_score`/`away_score`:
`home = winner | (method << 8)`, `away = round | (half << 8)`.

### `MarketResultPda` — discriminator `15`, **12 bytes**

| Offset | Field | Size |
| ---: | --- | ---: |
| 0 | `discriminator` | 1 |
| 1 | `bump` | 1 |
| 2 | `status` | 1 |
| 3 | `winning_side` | 1 |
| 4 | `finalized_at` | 8 |

`MarketResultStatus`: `Resolved = 1`, `Cancelled = 2`, `Push = 3`, `HalfWin = 4`.

### `EventSeqPda` — discriminator `16`, **`12 + 10 × count` bytes**

Seeds: `["event_seq", operator, event_id_wire]`. Append-only sorted table of
`(seq: u16, max_valid_ts: u64)` entries capped at `MAX_EVENT_SEQ_ENTRIES = 512`.

| Offset | Field | Size |
| ---: | --- | ---: |
| 0 | `discriminator` (`16`) | 1 |
| 1 | `bump` | 1 |
| 2 | `count` | 2 |
| 4 | `updated_at` | 8 |
| 12 | `entries[count]` (`EventSeqEntry`: `seq u16`, `max_valid_ts u64`) | `10 × count` |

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

### `MmMarketData` — discriminator `100`, **88-byte header**
`discriminator` (1 B) + `bump` (1 B) + `market_id: MarketId` (86 B); the remainder is
MM-defined. The aggregator validates owner, discriminator, and `market_id_matches`
(matching the stored 86-byte `MarketId` against the expected wire bytes).

## Mode 0 netting

### Common header — **24 bytes**

| Offset | Field | Size |
| ---: | --- | ---: |
| 0 | `discriminator` (`6`) | 1 |
| 1 | `bump` | 1 |
| 2 | `netting_kind` (`1..=4`) | 1 |
| 3 | `period` | 1 |
| 4 | `event_id` | 11 |
| 15 | `route_new_to_mode1` (`0` normal, `1` frozen to Mode 1 in Hybrid) | 1 |
| 16 | `event_cancelled_payout` | 8 |

Cells store **half-atoms** (`2×` token units). Peak fields and
`event_cancelled_payout` are in `1×` atoms.

### `FixedScorelineGrid` — kind `1`, **696 bytes**
Common header (24) + `peak u64` (8) + `cells[83]` (664).

### `Dynamic2DStaircase` — kind `2`, initial **226 bytes**

| Offset | Field | Size |
| ---: | --- | ---: |
| 0 | common header | 24 |
| 24 | `num_m` | 1 |
| 25 | `num_t` | 1 |
| 26 | `m_cuts[16]` (`i16`) | 32 |
| 58 | `t_cuts[16]` (`i16`) | 32 |
| 90 | `peak` | 8 |
| 98 | `cells` (16 initially) | 128 |

The account can grow up to `MAX_2D_CELLS = 289` cells (17 × 17). Growth is bounded by
`MAX_SINGLE_REALLOC_BYTES`.

### `Separate1DStaircases` — kind `3`, **1,338 bytes**

| Offset | Field | Size |
| ---: | --- | ---: |
| 0 | common header | 24 |
| 24 | `num_m` | 1 |
| 25 | `num_t` | 1 |
| 26 | `m_peak` | 8 |
| 34 | `t_peak` | 8 |
| 42 | `m_cuts[64]` | 128 |
| 170 | `t_cuts[64]` | 128 |
| 298 | `m_cells[65]` | 520 |
| 818 | `t_cells[65]` | 520 |

`MAX_1D_CUTS = 64`, `MAX_1D_CELLS = 65`.

### `FightGrid` — kind `4`, **`32 + 8 × cells` bytes**
Common header (24) + `peak u64` (8) + `cells`. Cell count depends on sport:
`MMA_FIGHT_GRID_CELLS = 95` (792 bytes) and `BOXING_FIGHT_GRID_CELLS = 164`
(1,344 bytes). `MAX_FIGHT_GRID_CELLS = 164`.

## Mode 1 portfolio accounts

### `ActiveBookRowsPda` — discriminator `17`
Fixed prefix (`ActiveBookHeader`) is **1,117 bytes**, followed by
`CachedIsland[128]` (48 bytes each, 6,144 bytes total), giving a **7,261-byte**
header before `BookRow[capacity]` at 64 bytes each. Capacity is
`MAX_BOOK_ROWS = 65_535` rows; the account grows on demand.

| Offset | Field | Size |
| ---: | --- | ---: |
| 0 | `discriminator` | 1 |
| 1 | `bump` | 1 |
| 2 | `synced_seq` | 8 |
| 10 | `synced_log_hash` | 32 |
| 42 | `session_locked` (`0` unlocked, `1` proof session, `2` delta commit, `3` compact) | 1 |
| 43 | `num_operators` | 1 |
| 44 | `operators[32]` | 1,024 |
| 1068 | `num_rows` | 2 |
| 1070 | `live_rows` | 2 |
| 1072 | `leg_pool_len` | 4 |
| 1076 | `compact_read_row` | 2 |
| 1078 | `compact_write_row` | 2 |
| 1080 | `compact_write_leg` | 4 |
| 1084 | `compact_new_num_ops` | 1 |
| 1085 | `compact_op_remap[32]` | 32 |
| 1117 | `cached_islands[128]` (`CachedIsland`, 48 B each) | 6,144 |
| 7261 | `rows[]` (`BookRow`, 64 B each) | `64 × cap` |

`CachedIsland` (48 B): `cap_c` 8, `op_mask` 4, `live_rows` 2, `flags` 1
(`ISLAND_FLAG_VALID = 1 << 0`, `ISLAND_FLAG_DIRTY = 1 << 1`,
`ISLAND_FLAG_PENDING = 1 << 2`), `_pad` 1, `rows_hash` 32.

`BookRow` (64 B): `ticket_type_hash` 32, `stake` 8, `reserved_profit` 8,
`modified_win_max_profit` 8, `leg_start` 4, `num_legs` 1, `flags` 1, `island_id` 2.
Flags: `IS_PARLAY = 1 << 0`, `IS_MULTI_EVENT = 1 << 1`,
`BOOK_ROW_FLAG_IS_NEGATED = 1 << 2`.

### `ActiveBookLegsPda` — discriminator `18`
Header 2 bytes (`discriminator`, `bump`), then `BookLeg` entries at 36 bytes each.

`BookLeg` (36 B): `event_id` 11, `player` 8, `mkt` 2, `period` 1, `operator_idx` 1,
`side` 1, `rollback_deadline` 8, `odds_scaled` 4.

### `ProofSessionPda` — discriminator `19`, **9,960 + `2 × num_rows` bytes** (persistent, variable-tail)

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
| 1103 | `verified_row_cursor` | 2 |
| 1105 | `leaf_eval_active` | 1 |
| 1106 | `leaf_eval_next_cell` | 2 |
| 1108 | `leaf_eval_local_row` | 2 |
| 1110 | `leaf_eval_leg_idx` | 1 |
| 1111 | `last_island_cacheable` | 1 |
| 1112 | `carried_island_mask[2]` | 16 |
| 1128 | `stack[48]` (`StackFrame`, 184 B each) | 8,832 |
| 9960 | `covered_bps[num_rows]` (`u16` bps per book row) | `2 × num_rows` |

`ProofSessionPda` persists idle (`session_active = 0`) across sessions so large books do not
re-allocate on every proof. Grow with `grow_proof_session` (`151`) and reclaim rent when idle
with `close_proof_session` (`152`).

`StackFrame` is **184 bytes**: three 256-bit masks (96 B), `drop_legs[16]` (64 B),
`drop_meta[16]` (16 B), `num_drops` (1 B), `_pad[7]` (7 B). `MAX_FRAME_DROPS = 16`.

### `DeltaStagePda` — discriminator `20`, **1,152 + `ops_len` bytes**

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
| 127 | `staged_num_operators` | 1 |
| 128 | `staged_operators[32]` | 1,024 |
| 1152 | `ops_bytes` | `ops_len` |

## Promo accounts

### `PromoIssuer` — discriminator `10`, **38 bytes**
`discriminator` 1, `bump` 1, `auth` 32, `open_count u32` 4.

### `Freebet` — discriminator `11`
Seeds: `["freebet", auth, mint, freebet_id_le]`.
Header **130 bytes** + `allowed_mms[10]` + `allowed_operators[5]`.
Maximum 610 bytes.

| Offset | Field | Size |
| ---: | --- | ---: |
| 0 | `discriminator` | 1 |
| 1 | `bump` | 1 |
| 2 | `state` (`0` available, `1` used) | 1 |
| 3 | `num_mms` | 1 |
| 4 | `min_legs` | 1 |
| 5 | `num_operators` | 1 |
| 6 | `freebet_id` | 4 |
| 10 | `expiry` | 8 |
| 18 | `min_odds_scaled` | 4 |
| 22 | `max_odds_scaled` | 4 |
| 26 | `amount` | 8 |
| 34 | `issuer_auth` | 32 |
| 66 | `user` | 32 |
| 98 | `mint` | 32 |
| 130 | `allowed_mms[]` | 32 each |
| ... | `allowed_operators[]` | 32 each |

### `Boost` — discriminator `12`
Seeds: `["boost", auth, mint, boost_id_le]`.
Header **134 bytes** + `allowed_mms[10]` + `allowed_operators[5]`.
Maximum 614 bytes.

Header fields: `discriminator`, `bump`, `state`, `num_mms`, `min_legs`,
`num_operators`, `boost_id u32`, `expiry u64`, `min_odds_scaled u32`,
`max_odds_scaled u32`, `boost_bps u32` (max `MAX_BOOST_BPS = 30_000`, i.e. 300%),
`max_stake u64`, `issuer_auth`, `user`, `mint`.

## Instruction-side wire structs

| Struct | Size | Fields |
| --- | ---: | --- |
| `FillBetIxData` | 117 | `bet_id 8`, `market_id 86`, `side 1`, `amount 8`, `min_odds_scaled 4`, `seq 2`, `game_state 8` |
| `FillRfqBetIxData` | 141 | `bet_id 8`, `market_id 86`, `side 1`, `amount 8`, `odds_scaled 4`, `seq 2`, `game_state 8`, `max_stake 8`, `offer_expiry 8`, `maker_salt 8` (+ 64-B sig = 205 B) |
| `FillCashoutIxData` | 42 | `orig_bet_id 8`, `cashout_id 8`, `amount 8`, `min_payout 8`, `seq 2`, `game_state 8` |
| `FillRfqCashoutIxData` | 66 | `orig_bet_id 8`, `cashout_id 8`, `amount 8`, `min_payout 8`, `max_payment 8`, `offer_expiry 8`, `maker_salt 8`, `seq 2`, `game_state 8` (+ 64-B sig = 130 B) |
| `ParlayLegSel` | 97 | `market_id 86`, `side 1`, `seq 2`, `game_state 8` |
| `ParlayLegQuoted` | 101 | `ParlayLegSel` + `odds_scaled 4` |
| `ParlayLegWire` | 102 | `ParlayLegQuoted` + `result 1` |
| `CashoutSnapshot` | 10 | `seq 2`, `game_state 8` |
| `FillParlayIxHeader` | 22 | `bet_id 8`, `amount 8`, `min_odds 4`, `is_negated 1`, `num_legs 1` |
| `FillRfqParlayIxHeader` | 46 | `bet_id 8`, `amount 8`, `odds 4`, `max_stake 8`, `offer_expiry 8`, `salt 8`, `is_negated 1`, `num_legs 1` |
| `FillParlayCashoutIxHeader` | 33 | `orig_bet_id 8`, `cashout_id 8`, `amount 8`, `min_payout 8`, `num_legs 1` |
| `FillRfqParlayCashoutIxHeader` | 57 | cashout header + `max_payment 8`, `offer_expiry 8`, `salt 8` |
| `PostEventSeqIxHeader` | 43 | `event_id 11`, `operator 32` (+ `[EventSeqEntry; N]`, 10 B each) |
| `IssueFreebetIxHeader` | 31 | `id 4`, `expiry 8`, `amount 8`, `min_odds 4`, `max_odds 4`, `min_legs 1`, `num_mms 1`, `num_operators 1` |
| `IssueBoostIxHeader` | 35 | `id 4`, `expiry 8`, `max_stake 8`, `min_odds 4`, `max_odds 4`, `boost_bps 4`, `min_legs 1`, `num_mms 1`, `num_operators 1` |
| `MarketId` | 86 | `event_id 11`, `player 8`, `mkt 2`, `period 1`, `operator 32`, `mint 32` |
| `EventId` | 11 | `event 8`, `league 2`, `sport 1` |
| `GrowActiveBookIxData` | 8 | `add_rows_bytes 4`, `add_legs_bytes 4` |
| `NettingScopeIxData` | 76 | `event_id 11`, `period 1`, `operator 32`, `mint 32` |
| `CreateNettingIxData` | 77 | `NettingScopeIxData` + `netting_kind 1` |

## Related pages

- [Instruction reference](instructions.md)
- [Program IDs and PDAs](program-ids-and-pdas.md)
- [Mode 1 wire spec](mode1-wire-spec.md)
