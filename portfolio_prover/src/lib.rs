//! Standalone Mode 1 portfolio netting prover, active-book mirror, `NV1L` log indexer,
//! instruction planner, and RPC cycle runner.
//!
//! Shares the exact on-chain verification primitives (`build_split_children`, `eval_leaf_cliques`,
//! `eval_leaf_event_grid`, `eval_mod_row_profit`, `fold_log_hash`, and
//! `compute_book_row_ticket_type_hash`) directly from `spamm_aggregator`.

pub mod finder;
pub mod indexer;
pub mod mirror;
pub mod runner;

pub use finder::{
   FinderConfig, FinderTreeOp, IslandProof, PortfolioProofPlan, find_portfolio_proof,
   find_portfolio_proof_with_config,
};
pub use indexer::{
   Mode1LogEvent, decode_NV1L_bytes, encode_NV1L_event, order_and_verify_log_gap,
   parse_NV1L_from_log_messages,
};
#[cfg(feature = "rpc")]
pub use indexer::{RpcSignatureInfo, SolanaRpcClient};
pub use mirror::{BookMirror, DeltaEvent, MirrorLegInput};
pub use runner::{
   CycleOutcome, ProverAccountMeta, ProverInstruction, ProverTxBatch,
   ProofCyclePlan, RunCycleConfig, VaultPdas, build_proof_plan_from_state,
   decode_approved_operators, derive_vault_pdas, estimate_tx_wire_bytes,
   ix_abort_delta_stage, ix_abort_proof_session, ix_apply_log_delta, ix_commit_staged_deltas,
   ix_compact_active_book, ix_finalize_proof_session, ix_grow_active_book, ix_snapshot_portfolio,
   ix_stage_log_delta, ix_start_island, ix_start_proof_session, ix_step_verify_tree,
   pack_tx_batches, push_delta_sync_ixs,
};
#[cfg(feature = "rpc")]
pub use runner::{build_proof_plan_rpc, run_proof_cycle_rpc};
