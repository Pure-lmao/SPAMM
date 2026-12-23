# Mode 1 wire spec

Mode 1 replaces per-event payoff tables with a streaming whole-portfolio proof. Three
wire formats matter:

1. **`NV1L` v2** — the `sol_log_data` records emitted by fills and settles, which the
   off-chain indexer replays into the active book.
2. **`DeltaOp`** — the packed replay payload for `apply_log_delta`.
3. **`TreeOp`** — the packed verification program for `step_verify_tree`.

All integers are little-endian. `EventId` is 11 bytes; `Address` is 32 bytes;
`BookRow` is 64 bytes; `BookLeg` is 32 bytes.

## `NV1L` v2 log record

Every Mode 1 `ADD`/`REMOVE` record starts with a **94-byte** header:

| Offset | Field | Size |
| ---: | --- | ---: |
| 0 | magic `"NV1L"` | 4 |
| 4 | version `2` | 1 |
| 5 | `op` (`1` ADD, `2` REMOVE) | 1 |
| 6 | `encumbrance_pda` | 32 |
| 38 | `seq` | 8 |
| 46 | `stake` | 8 |
| 54 | `reserved_profit` | 8 |
| 62 | `ticket_type_hash` | 32 |

Version `1` records are not accepted. The current constants are
`MODE1_LOG_MAGIC = b"NV1L"`, `MODE1_LOG_VERSION = 2`,
`MODE1_LOG_HEADER_LEN = 94`.

### `ADD` records

An `ADD` record appends a **96-byte prefix** plus canonical legs:

| Offset | Field | Size |
| ---: | --- | ---: |
| 0 | common header | 94 |
| 94 | `ticket_kind` (`0` single, `1` parlay) | 1 |
| 95 | `num_legs` | 1 |
| 96 | canonical legs | `63 × num_legs` |

Total = `96 + 63 × num_legs`. A single ticket has `num_legs = 1`; a parlay has
`2..=40`.

### `REMOVE` records

A `REMOVE` record is **exactly 94 bytes**: the common header only. It removes the row
identified by `(encumbrance_pda, seq, ticket_type_hash)` and carries the same `stake`
and `reserved_profit` as the original add.

### Canonical leg — **63 bytes**

| Relative offset | Field | Size |
| ---: | --- | ---: |
| 0 | `event_id` | 11 |
| 11 | `player` | 8 |
| 19 | `mkt` | 2 |
| 21 | `period` | 1 |
| 22 | `operator` | 32 |
| 54 | `side` | 1 |
| 55 | `rollback_deadline` | 4 |
| 59 | `odds_scaled` | 4 |

`CANONICAL_LEG_HASH_LEN = 63`. Operator is the full 32-byte address, **not** a book
operator index; the index is assigned when rows enter the active book.

### `ticket_type_hash`

The hash is SHA-256 over:

```text
kind (1 byte) || num_legs (1 byte) || canonical_leg[0] || ... || canonical_leg[n-1]
```

where `kind` is `TICKET_KIND_SINGLE = 0` or `TICKET_KIND_PARLAY = 1`. The buffer is
`2 + MAX_RFQ_PARLAY_LEGS × 63` bytes, but only `2 + n × 63` bytes are hashed. Two
tickets with the same legs in a different order produce different hashes; clients must
use the canonical order.

### Rolling `log_hash`

The book hash is folded per event:

```text
log_hash = SHA256(prev_hash || op || ticket_type_hash || stake_le || reserved_profit_le)
```

`op` is `1` for ADD and `2` for REMOVE. `seq` increases by one per ADD. The indexer must
replay every record in sequence or the on-chain
`apply_log_delta` returns `ProofLogHashMismatch`.

## `apply_log_delta` (`141`)

Accounts (9): `authority` (S), `mm_program` (R), `mm_config_pda` (R), `config_pda` (R),
`mm_encumbrance_pda` (R), `mint` (R), `active_book_rows_pda` (W),
`active_book_legs_pda` (W), `clock_sysvar` (R).

The instruction data is a stream of delta ops. The first byte of each op is its tag:

### `ADD_EXISTING` — tag `0`, **19 bytes**

| Offset | Field | Size |
| ---: | --- | ---: |
| 0 | tag `0` | 1 |
| 1 | `row_idx` | 2 |
| 3 | `stake` | 8 |
| 11 | `reserved_profit` | 8 |

Adds stake/profit to an existing row. `row_idx` indexes `BookRow` in
`ActiveBookRowsPda`.

### `ADD_NEW` — tag `1`, **18 + 63 × num_legs bytes**

| Offset | Field | Size |
| ---: | --- | ---: |
| 0 | tag `1` | 1 |
| 1 | `kind` (`0` single, `1` parlay) | 1 |
| 2 | `stake` | 8 |
| 10 | `reserved_profit` | 8 |
| 18 | `num_legs` | 1 |
| 19 | legs | `63 × num_legs` |

New legs use `DeltaAddNewLegWire` (63 B), the same canonical leg layout as the log.

### `REMOVE` — tag `2`, **19 bytes**

| Offset | Field | Size |
| ---: | --- | ---: |
| 0 | tag `2` | 1 |
| 1 | `row_idx` | 2 |
| 3 | `stake` | 8 |
| 11 | `reserved_profit` | 8 |

Removes stake/profit from a row. `apply_log_delta` is strictly atomic: it verifies that
`synced_seq == snap_seq` and `synced_log_hash == snap_log_hash` at the end of the
instruction, reverting cleanly on any mismatch so `ActiveBookRowsPda` is never corrupted.

For multi-transaction delta catch-up (when pending deltas exceed one transaction), use
`stage_log_delta` (`147`) to append and hash-verify chunks into `DeltaStagePda` without
mutating `ActiveBookRowsPda`. Once `staged_log_hash == snap_log_hash` (`committed = 1`),
`commit_staged_deltas` (`148`) applies the verified ops across 1+ transactions and closes
`DeltaStagePda`. If any staged chunk is wrong, `abort_delta_stage` (`149`) closes
`DeltaStagePda` (`apply_off == 0`) and refunds rent with `ActiveBookRowsPda` untouched.

## `step_verify_tree` (`144`)

Accounts (10): `authority` (S), `mm_program` (R), `mm_config_pda` (R), `config_pda` (R),
`mm_encumbrance_pda` (R), `mint` (R), `active_book_rows_pda` (R),
`active_book_legs_pda` (R), `proof_session_pda` (W), `clock_sysvar` (R).

The data is a packed stream of tree ops. The first byte is the tag:

| Tag | Op | Payload | Size |
| ---: | --- | --- | ---: |
| `0` | `SplitMarket` | `local_row u16`, `leg_idx u8` | 4 |
| `1` | `LeafSum` | none | 1 |
| `2` | `LeafCliques` | `num_groups u8`, `num_groups × 32` mask bytes | `2 + 32g` |
| `3` | `LeafEventGrid` | `local_row u16`, `leg_idx u8` | 4 |
| `4` | `LeafEventStaircase` | `local_row u16`, `leg_idx u8` | 4 |
| `5` | `LeafFightGrid` | `local_row u16`, `leg_idx u8` | 4 |

`local_row` is a `u16` index into the current island's `island_rows` list, not a global
`BookRow` index. `leg_idx` selects a leg within that row. `LeafCliques` masks are four
`u64` words (256 island bits) per group; `g <= MAX_CLIQUE_GROUPS = 16`.

A `SplitMarket` pushes a frame; a leaf returns the local payoff and continues with the
next branch. The stack is capped at `MAX_STACK_DEPTH = 48`.

## Proof-session instructions

| Instruction | Disc | Accounts (in order) | Data |
| --- | ---: | --- | --- |
| `grow_active_book` | `136` | `payer` (SW), `mm_program`, `mm_config_pda`, `config_pda`, `mm_encumbrance_pda`, `mint`, `active_book_rows_pda` (W), `active_book_legs_pda` (W), rent, system, clock | 8 B |
| `compact_active_book` | `137` | `authority` (S), `mm_program`, `mm_config_pda`, `config_pda`, `mm_encumbrance_pda`, `mint`, `active_book_rows_pda` (W), `active_book_legs_pda` (W), clock | none |
| `close_active_book` | `138` | `authority` (S), `rent_recipient` (W), `mm_program`, `mm_config_pda`, `config_pda`, `mm_encumbrance_pda`, `mint`, `active_book_rows_pda` (W), `active_book_legs_pda` (W), system | none |
| `snapshot_portfolio` | `140` | `authority` (S), `mm_program`, `mm_config_pda`, `config_pda`, `mm_encumbrance_pda` (W), `mint`, `active_book_rows_pda`, clock | none |
| `apply_log_delta` | `141` | see above | delta stream (atomic 1-tx sync) |
| `stage_log_delta` | `147` | `payer` (SW), `mm_program`, `mm_config_pda`, `config_pda`, `mm_encumbrance_pda`, `mint`, `active_book_rows_pda`, `delta_stage_pda` (W), rent, system, clock | delta stream (multi-tx stage) |
| `commit_staged_deltas` | `148` | `authority` (S), `payer` (W), `mm_program`, `mm_config_pda`, `config_pda`, `mm_encumbrance_pda`, `mint`, `active_book_rows_pda` (W), `active_book_legs_pda` (W), `delta_stage_pda` (W), clock | none or `max_ops u16` |
| `abort_delta_stage` | `149` | `authority` (S), `payer` (W), `mm_program`, `mm_config_pda`, `config_pda`, `mm_encumbrance_pda`, `mint`, `delta_stage_pda` (W), clock | none |
| `start_proof_session` | `142` | `payer` (SW), `mm_program`, `mm_config_pda`, `config_pda`, `mm_encumbrance_pda`, `mint`, `active_book_rows_pda` (W), `proof_session_pda` (W), rent, system, clock | none |
| `start_island` | `143` | `authority` (S), `mm_program`, `mm_config_pda`, `config_pda`, `mm_encumbrance_pda`, `mint`, `active_book_rows_pda`, `proof_session_pda` (W), clock | 10 B + `u16[]` (+ opt `u16[]` weights) |
| `step_verify_tree` | `144` | see above | tree-op stream |
| `finalize_proof_session` | `145` | `authority` (S), `payer` (W), `mm_program`, `mm_config_pda`, `config_pda`, `mm_encumbrance_pda` (W), `mint`, `active_book_rows_pda` (W), `proof_session_pda` (W), clock, system | none |
| `abort_proof_session` | `146` | `authority` (S), `payer` (W), `mm_program`, `mm_config_pda`, `config_pda`, `mm_encumbrance_pda`, `mint`, `active_book_rows_pda` (W), `proof_session_pda` (W), clock, system | none |
| `grow_proof_session` | `151` | `payer` (SW), `mm_program`, `mm_config_pda`, `config_pda`, `mm_encumbrance_pda`, `mint`, `active_book_rows_pda`, `proof_session_pda` (W), rent, system, clock | `add_bytes u32` |
| `close_proof_session` | `152` | `authority` (S), `rent_recipient` (W), `mm_program`, `mm_config_pda`, `config_pda`, `mm_encumbrance_pda`, `mint`, `proof_session_pda` (W), system | none |

`start_island` data: `island_cap_c u64`, `island_len u16`, `island_len × u16` row indices,
and optionally `island_len × u16` fractional weights in bps (`1..=10_000`, defaulting to
`10_000` when omitted). `island_len` must be 1–256 (`MAX_ISLAND_ROWS`); payload length is
`10 + 2 × island_len` (unweighted) or `10 + 4 × island_len` (weighted).

## Proof session lifecycle

```mermaid
sequenceDiagram
    participant Prover
    participant Program
    participant Book as ActiveBookRowsPda
    Prover->>Program: snapshot_portfolio (seq, log_hash, snap_ts)
    alt 1-tx delta sync
        Prover->>Program: apply_log_delta (atomic; reverts unless log_hash == snap_log_hash)
    else multi-tx delta sync
        Prover->>Program: stage_log_delta (1+ txs into DeltaStagePda; abort_delta_stage if wrong)
        Prover->>Program: commit_staged_deltas (1+ txs; applies verified ops & closes stage)
    end
    Program->>Book: advance synced_seq / synced_log_hash
    Prover->>Program: start_proof_session (locks book)
    loop each island
        Prover->>Program: start_island(cap, rows)
        Prover->>Program: step_verify_tree(TreeOps)
    end
    Prover->>Program: finalize_proof_session
    Program->>Program: verified_seq = snap_seq, last_verified_ts = now
```

All Mode 1 proving, delta-staging, and abort instructions are strictly gated to `mm_admin`
or `config.authority` (no permissionless fallback or third-party stale-session abort).

## Related pages

- [Account layouts](accounts.md)
- [Your first Mode 1 proof](../tutorials/mm-first-mode1-proof.md)
- [Netting explainer & custom solver guide](../../Netting-Explainer.md)
