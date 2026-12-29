# `portfolio_prover` (`spamm-prover`)

Standalone Rust crate and CLI daemon for proving **Mode 1** (streaming portfolio netting) vaults on the SPAMM aggregator. It mirrors the on-chain active book, indexes `NV1L` fill/settle/rollback logs, searches for compact subadditive proof trees over the exact on-chain verification primitives, and packs CU- and packet-size-safe Solana transactions.

For background on the math, wire layout, and a step-by-step walkthrough:

- [Netting Explainer](../Netting-Explainer.md)
- [Mode 1 Wire Spec](../docs/reference/mode1-wire-spec.md)
- [Tutorial: Your First Mode 1 Proof](../docs/tutorials/mm-first-mode1-proof.md)

## Features & Cargo Build

`portfolio_prover/Cargo.toml` defines:

- **Default features:** `devnet`, `rpc`
- **Cluster features:** `devnet`, `staging`, `mainnet` (forwarded to `spamm_aggregator`)
- **Optional `rpc` feature:** enables `SolanaRpcClient`, `build_proof_plan_rpc`, `run_proof_cycle_rpc`, and the `spamm-prover` binary

```bash
# Run unit tests (15 tests in tests/prover_unit.rs)
cargo test --manifest-path portfolio_prover/Cargo.toml

# Build the CLI binary in release mode (default: devnet)
cargo build --release -p portfolio_prover --bin spamm-prover

# Build for mainnet
cargo build --release -p portfolio_prover --bin spamm-prover --no-default-features --features mainnet,rpc

# Library-only check without RPC dependencies
cargo check --manifest-path portfolio_prover/Cargo.toml --no-default-features --features devnet
```

## Module Map

| File | Responsibility |
| --- | --- |
| `src/lib.rs` | Crate root re-exporting public types, codecs, instruction builders, and RPC runners. |
| `src/mirror.rs` | `BookMirror` off-chain mirror of `ActiveBookRowsPda` + `ActiveBookLegsPda`, cold-start hydration (`from_onchain_accounts`), `DeltaEvent` replay, `needed_growth_for_events`, delta encoding (`apply_events_and_encode_deltas`), and `compact`. |
| `src/indexer.rs` | `NV1L` wire codec (`encode_NV1L_event`, `decode_NV1L_bytes`), `emit_mode1_log` self-CPI parser (`parse_NV1L_from_inner_instructions`), `NRB1` ring buffer decoder (`decode_ring_buffer`), rolling hash gap verifier (`order_and_verify_log_gap`), and `SolanaRpcClient` (behind `rpc` feature). |
| `src/finder.rs` | Smart Finder: connected components over approved `(operator_idx, event_id)`, single-event buckets, balanced-payout pivot seeds, parallel greedy island merging, single-pass best-first tree builder, and CU-aware `step_verify_tree` / `LeafGridChunk` chunking. |
| `src/runner.rs` | PDA derivation (`derive_vault_pdas`), instruction builders for all Mode 1 instructions, exact wire-size estimator (`estimate_tx_wire_bytes`), transaction packer (`pack_tx_batches`), offline planner (`build_proof_plan_from_state`), and live RPC cycle runner (`build_proof_plan_rpc`, `run_proof_cycle_rpc`). |
| `src/main.rs` | `spamm-prover` CLI with `plan`, `run`, and `daemon` subcommands. |

Because `portfolio_prover` depends directly on `spamm_aggregator` (`default-features = false`), it reuses the exact on-chain verification primitives: `build_split_children`, `eval_leaf_cliques`, `eval_leaf_event_grid`, `eval_leaf_event_staircase`, `eval_leaf_event_staircase_chunk`, `eval_leaf_fight_grid`, `eval_leaf_sum`, `fold_log_hash`, `fold_rollback_log_hash`, `compute_book_row_ticket_type_hash`, and `compute_book_row_mod_max_profit`.

## How Indexing Works (`NRB1` Ring Buffer + `emit_mode1_log`)

Every Mode 1 fill, settle, and rollback appends to the vault's rolling `log_hash` and increments `seq`. To sync the gap `(synced_seq + 1)..=target_seq`:

1. **Ring-buffer fast path (0 extra RPC calls):** `SolanaRpcClient::fetch_NV1L_delta_gap_ring_first` calls `decode_ring_buffer` on the trailing `NRB1` ring buffer inside `MmEncumbrancePdaData`. If `oldest_seq <= synced_seq + 1 && newest_seq >= target_seq`, it verifies the rolling hash locally and returns immediately.
2. **Self-CPI fallback (`innerInstructions`):** If the ring buffer is absent (not yet initialized with `grow_mode1_log_buf`), too small, or has wrapped past `synced_seq`, the indexer falls back to `fetch_NV1L_delta_gap_since`. It paginates `getSignaturesForAddress` (with optional `DeltaCheckpoint`), decodes `emit_mode1_log` (discriminator `153`) self-CPI records from `tx.meta.innerInstructions`, deduplicates and orders events strictly by `seq`, and verifies the exact rolling `fold_log_hash` / `fold_rollback_log_hash` chain.

RPC calls use retries with exponential backoff and support an optional archival fallback URL via `SolanaRpcClient::with_fallback`.

## Incremental Island Caching & 1.4M CU-Safe Chunking

Large books exceed a single Solana transaction's compute or realloc limits. The crate handles this across every phase of a proof cycle:

- **Proof session sizing (`grow_proof_session`, disc `151`):** `compute_grow_proof_session_steps` emits chunked realloc calls (`<= MAX_SINGLE_REALLOC_BYTES` each) before `start_proof_session` whenever `proof_session_len_for_rows(num_rows)` exceeds the existing PDA size or initial single-realloc cap.
- **Leaf-level CU chunking (`LeafGridChunk`):** In `IslandProof::encode_step_chunks_with_cu`, if a single-event leaf (`LeafEventGrid`, `LeafFightGrid`, or `LeafEventStaircase`) would exceed `max_cu_per_tx` (default `1_300_000` CU, keeping margin below the `1.4M` CU limit), the planner automatically splits it into `FinderTreeOp::LeafGridChunk` ops bounded by `MAX_LEAF_CHUNK_CELLS`.
- **Chunked finalize & compact:** `push_finalize_and_compact_ixs` splits `finalize_proof_session` at `16_384` rows per call (`ix_finalize_proof_session_chunked`) and `compact_active_book` at `2_048` rows / `2_500` legs per call (`ix_compact_active_book_chunked`) when dead rows meet the compaction threshold.
- **Atomic vs. staged delta sync:** `push_delta_sync_ixs` uses a single `apply_log_delta` when all events fit in one chunk, or switches to `stage_log_delta` + chunked `commit_staged_deltas` (`32` ops per step) via `DeltaStagePda` for larger catch-ups.
- **Incremental island caching (`154` / `155`):** `runner.rs` exports `ix_carry_clean_islands` (disc `154`) and `ix_cache_last_island` (disc `155`) for carrying unchanged verified islands across proof sessions without re-verifying their proof trees. `run_proof_cycle_rpc` automatically carries clean cached islands and caches new full-weight multi-row islands (skipping caching when compaction immediately follows finalize).
- **Transaction packing:** `pack_tx_batches` packs ordered `(instruction, estimated_cu)` pairs into minimal multi-instruction V1 transactions using exact wire-size estimation (`estimate_tx_wire_bytes`). `RunCycleConfig::v1()` targets V1 4 KB packets (`3_950` B max).

## CLI Usage

### Dry-run a plan (`plan`)

Inspect current vs. projected encumbrance, delta count, island count, and packed transaction batches without sending any transactions:

```bash
./target/release/spamm-prover plan \
  --mm <MM_PROGRAM> \
  --mint <MINT> \
  --rpc http://127.0.0.1:8899

# Machine-readable output with explicit authority
./target/release/spamm-prover plan \
  --mm <MM_PROGRAM> \
  --mint <MINT> \
  --rpc http://127.0.0.1:8899 \
  --authority <AUTHORITY_PUBKEY> \
  --json
```

### Run one proof cycle (`run --once`)

```bash
./target/release/spamm-prover run --once \
  --mm <MM_PROGRAM> \
  --mint <MINT> \
  --keypair ~/.config/solana/spamm-admin.json \
  --rpc http://127.0.0.1:8899 \
  --min-savings 0
```

Common flags for `plan` and `run`: `--program-id <ID>`, `--tolerance-bps <U16>`, `--max-delta-bytes <USIZE>`, `--max-tx-bytes <USIZE>`. `run` also accepts `--priority-fee <MICRO_LAMPORTS>` and `--min-savings <U64>`.

### Run as a multi-vault daemon (`daemon`)

```json
{
  "rpc": "https://api.devnet.solana.com",
  "keypair": "/path/to/mm-admin.json",
  "min_savings": 1000000,
  "priority_fee": 1000,
  "vaults": [
    { "mm": "<MM_PROGRAM>", "mint": "<MINT>", "min_savings": 500000 }
  ]
}
```

```bash
./target/release/spamm-prover daemon --config vaults.json --interval 30s
```

## Rust Library Example

```rust
use portfolio_prover::{
   FinderConfig, RunCycleConfig, SolanaRpcClient, build_proof_plan_rpc, derive_vault_pdas,
   find_portfolio_proof_with_config, runner::parse_address,
};

let program_id = spamm_aggregator::ID;
let mm = parse_address("<MM_PROGRAM>")?;
let mint = parse_address("<MINT>")?;
let authority = parse_address("<AUTHORITY_PUBKEY>")?;

let pdas = derive_vault_pdas(&program_id, &mm, &mint);
let rpc = SolanaRpcClient::new("https://api.devnet.solana.com");
let cfg = RunCycleConfig::v1();

// Build a full offline-serializable plan without sending transactions
let plan = build_proof_plan_rpc(&rpc, &pdas, &authority, &cfg)?;
println!(
   "savings={} islands={} tx_batches={}",
   plan.estimated_savings,
   plan.island_count,
   plan.tx_batches.len()
);
```

To run only the solver in memory against an existing `BookMirror`:

```rust
let proof_plan = find_portfolio_proof_with_config(
   &book_mirror,
   &approved_operators,
   &FinderConfig::production(256).with_session_ts(now_secs),
);
```

## Extension Points for Custom Solvers & Keepers

- **Replace or tune island formation (`src/finder.rs`):** `find_portfolio_proof_with_config` returns a `PortfolioProofPlan { total_c, islands: Vec<IslandProof> }`. Any custom partitioner, LP/MIP solver, or heuristic that produces valid `IslandProof` trees over `BookMirror` plugs directly into `runner.rs`.
- **Wire incremental island caching (`src/runner.rs`):** Track which `island_id`s are untouched by incoming `NV1L` deltas and emit `ix_carry_clean_islands` / `ix_cache_last_island` instead of re-proving those islands.
- **Custom fee / batching strategy:** Replace `RunCycleConfig` defaults (`max_step_cu`, `max_tx_bytes`, `priority_fee_micro_lamports`, `compact_dead_ratio_pct`) or call `build_proof_plan_from_state` and submit `plan.tx_batches` through your own Jito/TPU/RPC sender.
- **Persistent checkpoints:** Persist `DeltaCheckpoint` (`last_synced_sig`, `last_synced_seq`) and `BookMirror` snapshots if running a keeper across restarts on vaults whose `NRB1` ring buffer frequently wraps.

## License

This prover may be modified and used commercially by market makers operating and proving vaults on the SPAMM platform. See [`LICENSE`](../LICENSE).
