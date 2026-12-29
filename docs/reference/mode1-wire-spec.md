# Mode 1 Wire Spec

Mode 1 (and the Mode 1 side of Mode 2 Hybrid) replaces per-event payoff tables with a streaming whole-portfolio proof. Four wire formats matter:

1. **`NV1L` v2** — the binary event records emitted via self-CPI `emit_mode1_log` (`153`, immune to Solana's 10 KB `logMessages` truncation) and optionally mirrored into the on-chain `NRB1` ring buffer.
2. **`NRB1` ring buffer** — optional circular buffer appended to `MmEncumbrancePda` via `grow_mode1_log_buf` (`139`) so provers can sync recent deltas in a single `getAccountInfo` call.
3. **`DeltaOp`** — the packed replay payload for `apply_log_delta` (`141`) and `stage_log_delta` (`147`).
4. **`TreeOp`** — the packed verification program for `step_verify_tree` (`144`).

All integers are little-endian. `EventId` is 11 bytes; `Address` is 32 bytes; `BookRow` is 64 bytes; `BookLeg` is 36 bytes.

---

## `NV1L` v2 Event Record

Every Mode 1 `ADD` / `REMOVE` / `ROLLBACK` record starts with a **94-byte** header (`MODE1_LOG_MAGIC = b"NV1L"`, `MODE1_LOG_VERSION = 2`, `MODE1_LOG_HEADER_LEN = 94`):

| Offset | Field | Size |
| ---: | --- | ---: |
| `0` | magic `"NV1L"` | 4 |
| `4` | version `2` | 1 |
| `5` | `op` (`1` ADD, `2` REMOVE, `3` ROLLBACK) | 1 |
| `6` | `encumbrance_pda` | 32 |
| `38` | `seq` | 8 |
| `46` | `stake` | 8 |
| `54` | `reserved_profit` | 8 |
| `62` | `ticket_type_hash` (for `ROLLBACK`: old hash) | 32 |

### `ADD` records (`op = 1`)

Total = **`96 + 67 × num_legs`** bytes:

| Offset | Field | Size |
| ---: | --- | ---: |
| `0` | common header | 94 |
| `94` | `ticket_kind` (`0` single, `1` parlay, `2` negated parlay) | 1 |
| `95` | `num_legs` (`1..=40`) | 1 |
| `96` | canonical legs | `67 × num_legs` |

### `REMOVE` records (`op = 2`)

Exactly **94 bytes** (common header only). Removes `(stake, reserved_profit)` from the row identified by `ticket_type_hash`.

### `ROLLBACK` records (`op = 3`)

Total = **`128 + 67 × num_legs`** bytes (`MODE1_LOG_ROLLBACK_PREFIX_LEN = 128`). Atomically re-keys a live ticket from `ticket_type_hash` (offset `62`) to `new_ticket_type_hash` (with `rollback_deadline = u64::MAX`):

| Offset | Field | Size |
| ---: | --- | ---: |
| `0` | common header (`op = 3`, `ticket_type_hash` = old hash) | 94 |
| `94` | `new_ticket_type_hash` | 32 |
| `126` | `ticket_kind` (`0` single, `1` parlay, `2` negated parlay) | 1 |
| `127` | `num_legs` (`1..=40`) | 1 |
| `128` | canonical legs (with updated `rollback_deadline`) | `67 × num_legs` |

### Canonical leg — **67 bytes** (`CANONICAL_LEG_HASH_LEN = 67`)

| Relative offset | Field | Size |
| ---: | --- | ---: |
| `0` | `event_id` | 11 |
| `11` | `player` | 8 |
| `19` | `mkt` | 2 |
| `21` | `period` | 1 |
| `22` | `operator` | 32 |
| `54` | `side` | 1 |
| `55` | `rollback_deadline` (`u64`) | 8 |
| `63` | `odds_scaled` (`u32`) | 4 |

For `TICKET_KIND_SINGLE` (`0`) and `TICKET_KIND_NEGATED_PARLAY` (`2`), `odds_scaled` is canonicalized to `0` before hashing. `operator` is the full 32-byte address (not the book operator index).

### `ticket_type_hash` & Rolling `log_hash`

```text
ticket_type_hash = SHA256(kind (1 B) || num_legs (1 B) || canonical_leg[0] || ... || canonical_leg[n-1])
```

For `ADD` (`1`) and `REMOVE` (`2`):

```text
log_hash = SHA256(prev_hash || op || ticket_type_hash || stake_le || reserved_profit_le)
```

For `ROLLBACK` (`3`), the program computes a single SHA-256 hash via `fold_rollback_log_hash`:

```text
log_hash = SHA256(prev_hash || 3u8 || from_tth || to_tth || stake_le || reserved_profit_le)
```

(incrementing `seq` once).

---

## `NRB1` On-Chain Ring Buffer

When `grow_mode1_log_buf` (`139`) extends `MmEncumbrancePda` past its **271-byte** fixed header, bytes **`271..307`** hold the **36-byte** `Mode1LogBufferHeader` (`magic = b"NRB1"`, `head_offset u32`, `tail_offset u32`, `used_bytes u32`, `oldest_seq u64`, `newest_seq u64`, `capacity u32`), followed by `capacity` bytes of framed `[u16 LE compact_len][op u8][seq..end]` **compact** entries (omitting the 37 B `magic + version + encumbrance_pda` prefix). Oldest entries are evicted circularly as new records arrive. If `oldest_seq <= synced_seq + 1`, the prover can hydrate all pending deltas from `MmEncumbrancePda` directly without scanning transaction history; otherwise it falls back to `emit_mode1_log` (`153`) inner instructions.

---

## `DeltaOp` Stream (`apply_log_delta` `141` / `stage_log_delta` `147`)

Instruction data is a packed stream of delta ops; byte `0` of each op is its tag:

| Tag | Op | Layout | Total Size |
| ---: | --- | --- | --- |
| `0` | `ADD_EXISTING` | `tag(1) \|\| row_idx(u16) \|\| stake(u64) \|\| reserved_profit(u64)` | **19 B** |
| `1` | `ADD_NEW` | `tag(1) \|\| kind(u8) \|\| stake(u64) \|\| reserved_profit(u64) \|\| num_legs(u8) \|\| legs[67 B × n]` | **`19 + 67n` B** |
| `2` | `REMOVE` | `tag(1) \|\| row_idx(u16) \|\| stake(u64) \|\| reserved_profit(u64)` | **19 B** |
| `3` | `ROLLBACK_EXISTING` | `tag(1) \|\| from_row_idx(u16) \|\| to_row_idx(u16) \|\| stake(u64) \|\| reserved_profit(u64)` | **21 B** |
| `4` | `ROLLBACK_NEW` | `tag(1) \|\| from_row_idx(u16) \|\| kind(u8) \|\| stake(u64) \|\| reserved_profit(u64) \|\| num_legs(u8) \|\| legs[67 B × n]` | **`21 + 67n` B** |

- `apply_log_delta` (`141`) is strictly atomic: it reverts unless `synced_seq == snap_seq` and `synced_log_hash == snap_log_hash` at the end of the instruction.
- For multi-tx delta catch-up, `stage_log_delta` (`147`) appends and hash-verifies ops into `DeltaStagePda` without mutating `ActiveBookRowsPda`. Once `staged_log_hash == snap_log_hash` (`committed = 1`), `commit_staged_deltas` (`148`) applies the verified ops across 1+ transactions and closes `DeltaStagePda`. `abort_delta_stage` (`149`) closes an unapplied stage (`apply_off == 0`).

---

## `TreeOp` Stream (`step_verify_tree` `144`)

Accounts (10): `authority` (S), `mm_program`, `mm_config_pda`, `config_pda`, `mm_encumbrance_pda`, `mint`, `active_book_rows_pda`, `active_book_legs_pda`, `proof_session_pda` (W), `clock_sysvar`.

| Tag | Op | Payload | Size |
| ---: | --- | --- | ---: |
| `0` | `SplitMarket` | `local_row u16`, `leg_idx u8` | 4 B |
| `1` | `LeafSum` | none | 1 B |
| `2` | `LeafCliques` | `num_groups u8`, `num_groups × 32 B` masks | `2 + 32g` B |
| `3` | `LeafEventGrid` | `local_row u16`, `leg_idx u8` | 4 B |
| `4` | `LeafEventStaircase` | `local_row u16`, `leg_idx u8` | 4 B |
| `5` | `LeafFightGrid` | `local_row u16`, `leg_idx u8` | 4 B |
| `6` | `LeafGridChunk` | `kind u8` (`1` EventGrid, `2` EventStaircase, `3` FightGrid), `local_row u16`, `leg_idx u8`, `cell_start u16`, `cell_end u16` | 9 B |

`local_row` indexes the current island's `island_rows` list (`0..island_len`). `LeafCliques` supports `g <= MAX_CLIQUE_GROUPS = 16`. `MAX_STACK_DEPTH = 48`. `LeafGridChunk` evaluates `[cell_start, cell_end)` across 1+ instructions so dense leaves never exceed 1.4M CU; the frame pops when `cell_end` reaches total cell count.

---

## Mode 1 Portfolio & Proof Instructions

| Instruction | Disc | Accounts (in order) | Data |
| --- | ---: | --- | --- |
| `grow_active_book` | `136` | `payer` (SW), `mm_program`, `mm_config_pda`, `config_pda`, `mm_encumbrance_pda`, `mint`, `active_book_rows_pda` (W), `active_book_legs_pda` (W), rent, system, clock | `add_rows_bytes u32`, `add_legs_bytes u32` (8 B) |
| `compact_active_book` | `137` | `authority` (S), `rent_recipient` (W, `mm_admin`), `mm_program`, `mm_config_pda`, `config_pda`, `mm_encumbrance_pda`, `mint`, `active_book_rows_pda` (W), `active_book_legs_pda` (W), rent, clock | none or `max_rows u16 + max_legs u32` (6 B) |
| `close_active_book` | `138` | `authority` (S), `rent_recipient` (W), `mm_program`, `mm_config_pda`, `config_pda`, `mm_encumbrance_pda`, `mint`, `active_book_rows_pda` (W), `active_book_legs_pda` (W), system | none |
| `grow_mode1_log_buf` | `139` | `payer` (SW), `mm_program`, `mm_config_pda`, `config_pda`, `mm_encumbrance_pda` (W), `mint`, rent, system, clock | `add_bytes u32` (4 B) |
| `snapshot_portfolio` | `140` | `authority` (S), `mm_program`, `mm_config_pda`, `config_pda`, `mm_encumbrance_pda` (W), `mint`, `active_book_rows_pda`, clock | none |
| `apply_log_delta` | `141` | `authority` (S), `mm_program`, `mm_config_pda`, `config_pda`, `mm_encumbrance_pda`, `mint`, `active_book_rows_pda` (W), `active_book_legs_pda` (W), clock | `DeltaOp` stream |
| `start_proof_session` | `142` | `payer` (SW), `mm_program`, `mm_config_pda`, `config_pda`, `mm_encumbrance_pda`, `mint`, `active_book_rows_pda` (W), `proof_session_pda` (W), rent, system, clock | none |
| `start_island` | `143` | `authority` (S), `mm_program`, `mm_config_pda`, `config_pda`, `mm_encumbrance_pda`, `mint`, `active_book_rows_pda`, `proof_session_pda` (W), clock | `cap_c u64`, `len u16`, `rows[u16; len]` (+ opt `weights[u16; len]`) |
| `step_verify_tree` | `144` | see above (10 accounts) | `TreeOp` stream |
| `finalize_proof_session` | `145` | `authority` (S), `payer` (W), `mm_program`, `mm_config_pda` (W), `config_pda`, `mm_encumbrance_pda` (W), `mint`, `active_book_rows_pda` (W), `proof_session_pda` (W), clock, system, `mm_info_pda`, `mm_token_account` (W), `mm_liability_token_account` (W), `token_program` (15 accounts) | none or `max_rows u16` (2 B) |
| `abort_proof_session` | `146` | `authority` (S), `payer` (W), `mm_program`, `mm_config_pda`, `config_pda`, `mm_encumbrance_pda`, `mint`, `active_book_rows_pda` (W), `proof_session_pda` (W), clock, system | none |
| `stage_log_delta` | `147` | `payer` (SW), `mm_program`, `mm_config_pda`, `config_pda`, `mm_encumbrance_pda`, `mint`, `active_book_rows_pda`, `delta_stage_pda` (W), rent, system, clock | `DeltaOp` stream |
| `commit_staged_deltas` | `148` | `authority` (S), `payer` (W), `mm_program`, `mm_config_pda`, `config_pda`, `mm_encumbrance_pda`, `mint`, `active_book_rows_pda` (W), `active_book_legs_pda` (W), `delta_stage_pda` (W), clock | none or `max_ops u16` (2 B) |
| `abort_delta_stage` | `149` | `authority` (S), `payer` (W), `mm_program`, `mm_config_pda`, `config_pda`, `mm_encumbrance_pda`, `mint`, `active_book_rows_pda`, `delta_stage_pda` (W), clock | none |
| `grow_proof_session` | `151` | `payer` (SW), `mm_program`, `mm_config_pda`, `config_pda`, `mm_encumbrance_pda`, `mint`, `active_book_rows_pda`, `proof_session_pda` (W), rent, system, clock | `add_bytes u32` (4 B) |
| `close_proof_session` | `152` | `authority` (S), `rent_recipient` (W), `mm_program`, `mm_config_pda`, `config_pda`, `mm_encumbrance_pda`, `mint`, `proof_session_pda` (W), system | none |
| `emit_mode1_log` | `153` | `event_authority` (S == `CONFIG_PDA`) | raw `NV1L` v2 bytes (self-CPI only) |
| `carry_clean_islands` | `154` | `authority` (S), `mm_program`, `mm_config_pda`, `config_pda`, `mm_encumbrance_pda`, `mint`, `active_book_rows_pda`, `proof_session_pda` (W), clock | `island_id u16` + strictly ascending `row_indices u16[]` (verified against `cached.rows_hash`) |
| `cache_last_island` | `155` | `authority` (S), `mm_program`, `mm_config_pda`, `config_pda`, `mm_encumbrance_pda`, `mint`, `active_book_rows_pda` (W), `active_book_legs_pda`, `proof_session_pda` (W), clock | none (auto-pick) or `slot u16` |

## Related pages

- [Account layouts](accounts.md)
- [Your first Mode 1 proof](../tutorials/mm-first-mode1-proof.md)
- [Netting explainer & custom solver guide](../../Netting-Explainer.md)
- [Prover crate README](../../portfolio_prover/README.md)
