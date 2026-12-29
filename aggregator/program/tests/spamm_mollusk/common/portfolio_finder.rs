//! Thin re-export of the standalone `portfolio_prover` crate so Mollusk tests and the
//! production CLI/daemon share a single solver and `BookMirror` implementation.

pub use portfolio_prover::{
   BookMirror, DeltaEvent, FinderTreeOp, InnerInstructionEvent, IslandProof, MirrorLegInput,
   PortfolioProofPlan, ProverInstruction, RunCycleConfig, derive_vault_pdas, find_portfolio_proof,
   ix_finalize_proof_session, ix_snapshot_portfolio, ix_start_island, ix_start_proof_session,
   ix_step_verify_tree, order_and_verify_log_gap, pack_tx_batches,
   parse_NV1L_from_inner_instructions, push_delta_sync_ixs, runner::parse_address,
};
