//! Mode 1 proof-cycle planner, instruction builders, and end-to-end RPC cycle runner.

use std::collections::HashSet;

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64_STD;
use pinocchio::Address;
use serde::{Deserialize, Serialize};
use spamm_aggregator::{
   constants::{CONFIG_PDA_SEED, MAX_APPROVED_NETTING_OPERATORS},
   instructions::portfolio::{
      active_book::{COMPACT_ACTIVE_BOOK_IX_DISCRIMINATOR, GROW_ACTIVE_BOOK_IX_DISCRIMINATOR},
      delta_stage::{
         ABORT_DELTA_STAGE_IX_DISCRIMINATOR, COMMIT_STAGED_DELTAS_IX_DISCRIMINATOR,
         STAGE_LOG_DELTA_IX_DISCRIMINATOR,
      },
      proof_session::{
         ABORT_PROOF_SESSION_IX_DISCRIMINATOR, CLOSE_PROOF_SESSION_IX_DISCRIMINATOR,
         FINALIZE_PROOF_SESSION_IX_DISCRIMINATOR, GROW_PROOF_SESSION_IX_DISCRIMINATOR,
         START_ISLAND_IX_DISCRIMINATOR, START_PROOF_SESSION_IX_DISCRIMINATOR,
         STEP_VERIFY_TREE_IX_DISCRIMINATOR,
      },
      snapshot_and_delta::{
         APPLY_LOG_DELTA_IX_DISCRIMINATOR, SNAPSHOT_PORTFOLIO_IX_DISCRIMINATOR,
      },
   },
   state::{
      ACTIVE_BOOK_HEADER_LEN, ACTIVE_BOOK_LEGS_HEADER_LEN, ACTIVE_BOOK_LEGS_SEED,
      ACTIVE_BOOK_ROWS_SEED, ConfigPdaData, DELTA_STAGE_SEED, MAX_SINGLE_REALLOC_BYTES,
      MM_ACCOUNT_CONFIG_SEED, MM_ENCUMBRANCE_PDA_SEED, MM_INFO_SEED, MmEncumbrancePdaData,
      PORTFOLIO_MODE_STREAMING, PROOF_SESSION_SEED,
   },
};
use zeropod::ZeroPod;

use crate::finder::{FinderConfig, PortfolioProofPlan, find_portfolio_proof_with_config};
use crate::indexer::Mode1LogEvent;
use crate::mirror::{BookMirror, DeltaEvent};

pub const V1_PACKET_DATA_SIZE: usize = 4_096;
pub const V1_MAX_TX_BYTES: usize = 3_950;
pub const LEGACY_MAX_TX_BYTES: usize = 1_180;
pub const DEFAULT_MAX_DELTA_CHUNK_BYTES: usize = 3_200;
pub const DEFAULT_MAX_STEP_CU: u64 = 1_300_000;
pub const DEFAULT_MAX_STEP_BYTES: usize = 3_200;
pub const DEFAULT_CU_LIMIT: u32 = 1_400_000;

const SYSTEM_PROGRAM_BYTES: [u8; 32] = [0u8; 32];
const RENT_SYSVAR_B58: &str = "SysvarRent111111111111111111111111111111111";
const CLOCK_SYSVAR_B58: &str = "SysvarC1ock11111111111111111111111111111111";
const COMPUTE_BUDGET_B58: &str = "ComputeBudget111111111111111111111111111111";
const TOKEN_PROGRAM_B58: &str = "TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA";
const ATA_PROGRAM_B58: &str = "ATokenGPvbdGVxr1b2hvZbsiqW5xWH25efTNsLJA8knL";

pub fn parse_address(b58: &str) -> Result<Address, String> {
   let bytes = bs58::decode(b58)
      .into_vec()
      .map_err(|e| format!("invalid base58 pubkey {b58:?}: {e}"))?;
   if bytes.len() != 32 {
      return Err(format!("pubkey {b58:?} has {} bytes, expected 32", bytes.len()));
   }
   let mut arr = [0u8; 32];
   arr.copy_from_slice(&bytes);
   Ok(Address::new_from_array(arr))
}

pub fn format_address(addr: &Address) -> String {
   bs58::encode(addr.as_ref()).into_string()
}

fn system_program_id() -> Address {
   Address::new_from_array(SYSTEM_PROGRAM_BYTES)
}

fn rent_sysvar_id() -> Address {
   parse_address(RENT_SYSVAR_B58).expect("valid rent sysvar")
}

fn clock_sysvar_id() -> Address {
   parse_address(CLOCK_SYSVAR_B58).expect("valid clock sysvar")
}

fn compute_budget_program_id() -> Address {
   parse_address(COMPUTE_BUDGET_B58).expect("valid compute budget id")
}

fn token_program_id() -> Address {
   parse_address(TOKEN_PROGRAM_B58).expect("valid token program id")
}

fn ata_program_id() -> Address {
   parse_address(ATA_PROGRAM_B58).expect("valid ata program id")
}

fn derive_ata(owner: &Address, mint: &Address) -> Address {
   let token_prog = token_program_id();
   let ata_prog = ata_program_id();
   Address::find_program_address(
      &[owner.as_ref(), token_prog.as_ref(), mint.as_ref()],
      &ata_prog,
   )
   .0
}

/// All derived PDAs for one Mode 1 `(mm_program, mint)` vault.
#[derive(Clone, Debug)]
pub struct VaultPdas {
   pub program_id: Address,
   pub mm_program: Address,
   pub mm_config_pda: Address,
   pub config_pda: Address,
   pub mm_info_pda: Address,
   pub mm_encumbrance_pda: Address,
   pub mm_token_account: Address,
   pub mm_liability_token_account: Address,
   pub mint: Address,
   pub active_book_rows_pda: Address,
   pub active_book_legs_pda: Address,
   pub proof_session_pda: Address,
   pub delta_stage_pda: Address,
}

pub fn derive_vault_pdas(
   program_id: &Address,
   mm_program: &Address,
   mint: &Address,
) -> VaultPdas {
   let (config_pda, _) = Address::find_program_address(&[CONFIG_PDA_SEED], program_id);
   let (mm_config_pda, _) = Address::find_program_address(&[MM_ACCOUNT_CONFIG_SEED], mm_program);
   let (mm_info_pda, _) =
      Address::find_program_address(&[MM_INFO_SEED, mm_program.as_ref()], program_id);
   let (mm_encumbrance_pda, _) = Address::find_program_address(
      &[MM_ENCUMBRANCE_PDA_SEED, mm_program.as_ref(), mint.as_ref()],
      program_id,
   );
   let mm_token_account = derive_ata(&mm_config_pda, mint);
   let mm_liability_token_account = derive_ata(&mm_encumbrance_pda, mint);
   let (active_book_rows_pda, _) = Address::find_program_address(
      &[ACTIVE_BOOK_ROWS_SEED, mm_program.as_ref(), mint.as_ref()],
      program_id,
   );
   let (active_book_legs_pda, _) = Address::find_program_address(
      &[ACTIVE_BOOK_LEGS_SEED, mm_program.as_ref(), mint.as_ref()],
      program_id,
   );
   let (proof_session_pda, _) = Address::find_program_address(
      &[PROOF_SESSION_SEED, mm_program.as_ref(), mint.as_ref()],
      program_id,
   );
   let (delta_stage_pda, _) = Address::find_program_address(
      &[DELTA_STAGE_SEED, mm_program.as_ref(), mint.as_ref()],
      program_id,
   );
   VaultPdas {
      program_id: *program_id,
      mm_program: *mm_program,
      mm_config_pda,
      config_pda,
      mm_info_pda,
      mm_encumbrance_pda,
      mm_token_account,
      mm_liability_token_account,
      mint: *mint,
      active_book_rows_pda,
      active_book_legs_pda,
      proof_session_pda,
      delta_stage_pda,
   }
}

/// Decode the approved netting operators set from raw `ConfigPda` account bytes.
pub fn decode_approved_operators(config_data: &[u8]) -> Result<HashSet<Address>, String> {
   let view = ConfigPdaData::view_checked(config_data)
      .map_err(|e| format!("ConfigPdaData::view_checked: {e:?}"))?;
   let count = (view.num_netting_operators() as usize).min(MAX_APPROVED_NETTING_OPERATORS);
   let mut set = HashSet::with_capacity(count);
   let ops = view.netting_operators();
   for op in ops.iter().take(count) {
      set.insert(*op);
   }
   Ok(set)
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ProverAccountMeta {
   pub pubkey: String,
   pub is_signer: bool,
   pub is_writable: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ProverInstruction {
   pub label: String,
   pub program_id: String,
   pub accounts: Vec<ProverAccountMeta>,
   pub data_base64: String,
   pub data_hex: String,
}

impl ProverInstruction {
   pub fn new(
      label: impl Into<String>,
      program_id: &Address,
      accounts: Vec<(Address, bool, bool)>,
      data: &[u8],
   ) -> Self {
      let mut data_hex = String::with_capacity(data.len() * 2);
      for b in data {
         use std::fmt::Write;
         let _ = write!(&mut data_hex, "{b:02x}");
      }
      Self {
         label: label.into(),
         program_id: format_address(program_id),
         accounts: accounts
            .into_iter()
            .map(|(pk, is_signer, is_writable)| ProverAccountMeta {
               pubkey: format_address(&pk),
               is_signer,
               is_writable,
            })
            .collect(),
         data_base64: BASE64_STD.encode(data),
         data_hex,
      }
   }

   pub fn data_bytes(&self) -> Result<Vec<u8>, String> {
      BASE64_STD
         .decode(&self.data_base64)
         .map_err(|e| format!("instruction data base64 decode: {e}"))
   }

   #[cfg(feature = "rpc")]
   pub fn to_solana_instruction(&self) -> Result<solana_instruction::Instruction, String> {
      let program_id = solana_pubkey::Pubkey::new_from_array(parse_address(&self.program_id)?.to_bytes());
      let accounts = self
         .accounts
         .iter()
         .map(|meta| {
            let pk = solana_pubkey::Pubkey::new_from_array(parse_address(&meta.pubkey)?.to_bytes());
            Ok(if meta.is_writable {
               solana_instruction::AccountMeta::new(pk, meta.is_signer)
            } else {
               solana_instruction::AccountMeta::new_readonly(pk, meta.is_signer)
            })
         })
         .collect::<Result<Vec<_>, String>>()?;
      let data = self.data_bytes()?;
      Ok(solana_instruction::Instruction {
         program_id,
         accounts,
         data,
      })
   }
}

fn meta_ro(pk: Address) -> (Address, bool, bool) {
   (pk, false, false)
}

fn meta_rw(pk: Address) -> (Address, bool, bool) {
   (pk, false, true)
}

fn meta_signer_ro(pk: Address) -> (Address, bool, bool) {
   (pk, true, false)
}

fn meta_signer_rw(pk: Address) -> (Address, bool, bool) {
   (pk, true, true)
}

pub fn ix_set_compute_unit_limit(units: u32) -> ProverInstruction {
   let mut data = [0u8; 5];
   data[0] = 2;
   data[1..5].copy_from_slice(&units.to_le_bytes());
   ProverInstruction::new(
      "set_compute_unit_limit",
      &compute_budget_program_id(),
      Vec::new(),
      &data,
   )
}

pub fn ix_set_compute_unit_price(micro_lamports: u64) -> ProverInstruction {
   let mut data = [0u8; 9];
   data[0] = 3;
   data[1..9].copy_from_slice(&micro_lamports.to_le_bytes());
   ProverInstruction::new(
      "set_compute_unit_price",
      &compute_budget_program_id(),
      Vec::new(),
      &data,
   )
}

pub fn ix_grow_active_book(
   pdas: &VaultPdas,
   payer: &Address,
   add_rows_bytes: u32,
   add_legs_bytes: u32,
) -> ProverInstruction {
   let mut data = [0u8; 9];
   data[0] = GROW_ACTIVE_BOOK_IX_DISCRIMINATOR;
   data[1..5].copy_from_slice(&add_rows_bytes.to_le_bytes());
   data[5..9].copy_from_slice(&add_legs_bytes.to_le_bytes());
   ProverInstruction::new(
      "grow_active_book",
      &pdas.program_id,
      vec![
         meta_signer_rw(*payer),
         meta_ro(pdas.mm_program),
         meta_ro(pdas.mm_config_pda),
         meta_ro(pdas.config_pda),
         meta_ro(pdas.mm_encumbrance_pda),
         meta_ro(pdas.mint),
         meta_rw(pdas.active_book_rows_pda),
         meta_rw(pdas.active_book_legs_pda),
         meta_ro(rent_sysvar_id()),
         meta_ro(system_program_id()),
         meta_ro(clock_sysvar_id()),
      ],
      &data,
   )
}

pub fn ix_compact_active_book(pdas: &VaultPdas, authority: &Address) -> ProverInstruction {
   ProverInstruction::new(
      "compact_active_book",
      &pdas.program_id,
      vec![
         meta_signer_ro(*authority),
         meta_ro(pdas.mm_program),
         meta_ro(pdas.mm_config_pda),
         meta_ro(pdas.config_pda),
         meta_ro(pdas.mm_encumbrance_pda),
         meta_ro(pdas.mint),
         meta_rw(pdas.active_book_rows_pda),
         meta_rw(pdas.active_book_legs_pda),
         meta_ro(clock_sysvar_id()),
      ],
      &[COMPACT_ACTIVE_BOOK_IX_DISCRIMINATOR],
   )
}

pub fn ix_snapshot_portfolio(pdas: &VaultPdas, authority: &Address) -> ProverInstruction {
   ProverInstruction::new(
      "snapshot_portfolio",
      &pdas.program_id,
      vec![
         meta_signer_ro(*authority),
         meta_ro(pdas.mm_program),
         meta_ro(pdas.mm_config_pda),
         meta_ro(pdas.config_pda),
         meta_rw(pdas.mm_encumbrance_pda),
         meta_ro(pdas.mint),
         meta_ro(pdas.active_book_rows_pda),
         meta_ro(clock_sysvar_id()),
      ],
      &[SNAPSHOT_PORTFOLIO_IX_DISCRIMINATOR],
   )
}

pub fn ix_apply_log_delta(
   pdas: &VaultPdas,
   authority: &Address,
   delta_payload: &[u8],
) -> ProverInstruction {
   let mut data = Vec::with_capacity(1 + delta_payload.len());
   data.push(APPLY_LOG_DELTA_IX_DISCRIMINATOR);
   data.extend_from_slice(delta_payload);
   ProverInstruction::new(
      "apply_log_delta",
      &pdas.program_id,
      vec![
         meta_signer_ro(*authority),
         meta_ro(pdas.mm_program),
         meta_ro(pdas.mm_config_pda),
         meta_ro(pdas.config_pda),
         meta_ro(pdas.mm_encumbrance_pda),
         meta_ro(pdas.mint),
         meta_rw(pdas.active_book_rows_pda),
         meta_rw(pdas.active_book_legs_pda),
         meta_ro(clock_sysvar_id()),
      ],
      &data,
   )
}

pub fn ix_stage_log_delta(
   pdas: &VaultPdas,
   payer: &Address,
   delta_payload: &[u8],
) -> ProverInstruction {
   let mut data = Vec::with_capacity(1 + delta_payload.len());
   data.push(STAGE_LOG_DELTA_IX_DISCRIMINATOR);
   data.extend_from_slice(delta_payload);
   ProverInstruction::new(
      "stage_log_delta",
      &pdas.program_id,
      vec![
         meta_signer_rw(*payer),
         meta_ro(pdas.mm_program),
         meta_ro(pdas.mm_config_pda),
         meta_ro(pdas.config_pda),
         meta_ro(pdas.mm_encumbrance_pda),
         meta_ro(pdas.mint),
         meta_ro(pdas.active_book_rows_pda),
         meta_rw(pdas.delta_stage_pda),
         meta_ro(rent_sysvar_id()),
         meta_ro(system_program_id()),
         meta_ro(clock_sysvar_id()),
      ],
      &data,
   )
}

pub fn ix_commit_staged_deltas(
   pdas: &VaultPdas,
   authority: &Address,
   payer: &Address,
   max_ops: u16,
) -> ProverInstruction {
   let mut data = Vec::with_capacity(3);
   data.push(COMMIT_STAGED_DELTAS_IX_DISCRIMINATOR);
   if max_ops > 0 {
      data.extend_from_slice(&max_ops.to_le_bytes());
   }
   ProverInstruction::new(
      "commit_staged_deltas",
      &pdas.program_id,
      vec![
         meta_signer_ro(*authority),
         meta_rw(*payer),
         meta_ro(pdas.mm_program),
         meta_ro(pdas.mm_config_pda),
         meta_ro(pdas.config_pda),
         meta_ro(pdas.mm_encumbrance_pda),
         meta_ro(pdas.mint),
         meta_rw(pdas.active_book_rows_pda),
         meta_rw(pdas.active_book_legs_pda),
         meta_rw(pdas.delta_stage_pda),
         meta_ro(clock_sysvar_id()),
      ],
      &data,
   )
}

pub fn ix_abort_delta_stage(
   pdas: &VaultPdas,
   authority: &Address,
   payer: &Address,
) -> ProverInstruction {
   ProverInstruction::new(
      "abort_delta_stage",
      &pdas.program_id,
      vec![
         meta_signer_ro(*authority),
         meta_rw(*payer),
         meta_ro(pdas.mm_program),
         meta_ro(pdas.mm_config_pda),
         meta_ro(pdas.config_pda),
         meta_ro(pdas.mm_encumbrance_pda),
         meta_ro(pdas.mint),
         meta_rw(pdas.delta_stage_pda),
         meta_ro(clock_sysvar_id()),
      ],
      &[ABORT_DELTA_STAGE_IX_DISCRIMINATOR],
   )
}

/// Emit either a single atomic `apply_log_delta` (1 chunk) or atomic multi-tx
/// `stage_log_delta` + `commit_staged_deltas` (> 1 chunks).
pub fn push_delta_sync_ixs(
   out: &mut Vec<(ProverInstruction, u64)>,
   pdas: &VaultPdas,
   authority: &Address,
   delta_chunks: &[Vec<u8>],
   total_events: usize,
) {
   if delta_chunks.is_empty() {
      return;
   }
   if delta_chunks.len() == 1 {
      let chunk = &delta_chunks[0];
      let delta_cu = 10_000 + (chunk.len() as u64) * 55;
      out.push((ix_apply_log_delta(pdas, authority, chunk), delta_cu));
      return;
   }
   for chunk in delta_chunks {
      let stage_cu = 15_000 + (chunk.len() as u64) * 60;
      out.push((ix_stage_log_delta(pdas, authority, chunk), stage_cu));
   }
   let ops_per_commit: u16 = 32;
   let commit_steps = total_events.max(1).div_ceil(ops_per_commit as usize);
   for i in 0..commit_steps {
      let limit = if i + 1 == commit_steps { 0 } else { ops_per_commit };
      let commit_cu = 15_000 + (ops_per_commit as u64) * 8_000;
      out.push((ix_commit_staged_deltas(pdas, authority, authority, limit), commit_cu));
   }
}

pub fn ix_grow_proof_session(
   pdas: &VaultPdas,
   payer: &Address,
   add_bytes: u32,
) -> ProverInstruction {
   let mut data = Vec::with_capacity(5);
   data.push(GROW_PROOF_SESSION_IX_DISCRIMINATOR);
   data.extend_from_slice(&add_bytes.to_le_bytes());
   ProverInstruction::new(
      "grow_proof_session",
      &pdas.program_id,
      vec![
         meta_signer_rw(*payer),
         meta_ro(pdas.mm_program),
         meta_ro(pdas.mm_config_pda),
         meta_ro(pdas.config_pda),
         meta_ro(pdas.mm_encumbrance_pda),
         meta_ro(pdas.mint),
         meta_ro(pdas.active_book_rows_pda),
         meta_rw(pdas.proof_session_pda),
         meta_ro(rent_sysvar_id()),
         meta_ro(system_program_id()),
         meta_ro(clock_sysvar_id()),
      ],
      &data,
   )
}

pub fn ix_close_proof_session(
   pdas: &VaultPdas,
   authority: &Address,
   rent_recipient: &Address,
) -> ProverInstruction {
   ProverInstruction::new(
      "close_proof_session",
      &pdas.program_id,
      vec![
         meta_signer_ro(*authority),
         meta_rw(*rent_recipient),
         meta_ro(pdas.mm_program),
         meta_ro(pdas.mm_config_pda),
         meta_ro(pdas.config_pda),
         meta_ro(pdas.mm_encumbrance_pda),
         meta_ro(pdas.mint),
         meta_rw(pdas.proof_session_pda),
         meta_ro(system_program_id()),
      ],
      &[CLOSE_PROOF_SESSION_IX_DISCRIMINATOR],
   )
}

pub fn ix_start_proof_session(pdas: &VaultPdas, payer: &Address) -> ProverInstruction {
   ProverInstruction::new(
      "start_proof_session",
      &pdas.program_id,
      vec![
         meta_signer_rw(*payer),
         meta_ro(pdas.mm_program),
         meta_ro(pdas.mm_config_pda),
         meta_ro(pdas.config_pda),
         meta_ro(pdas.mm_encumbrance_pda),
         meta_ro(pdas.mint),
         meta_rw(pdas.active_book_rows_pda),
         meta_rw(pdas.proof_session_pda),
         meta_ro(rent_sysvar_id()),
         meta_ro(system_program_id()),
         meta_ro(clock_sysvar_id()),
      ],
      &[START_PROOF_SESSION_IX_DISCRIMINATOR],
   )
}

pub fn ix_start_island(
   pdas: &VaultPdas,
   authority: &Address,
   island_payload: &[u8],
) -> ProverInstruction {
   let mut data = Vec::with_capacity(1 + island_payload.len());
   data.push(START_ISLAND_IX_DISCRIMINATOR);
   data.extend_from_slice(island_payload);
   ProverInstruction::new(
      "start_island",
      &pdas.program_id,
      vec![
         meta_signer_ro(*authority),
         meta_ro(pdas.mm_program),
         meta_ro(pdas.mm_config_pda),
         meta_ro(pdas.config_pda),
         meta_ro(pdas.mm_encumbrance_pda),
         meta_ro(pdas.mint),
         meta_ro(pdas.active_book_rows_pda),
         meta_rw(pdas.proof_session_pda),
         meta_ro(clock_sysvar_id()),
      ],
      &data,
   )
}

pub fn ix_step_verify_tree(
   pdas: &VaultPdas,
   authority: &Address,
   ops_payload: &[u8],
) -> ProverInstruction {
   let mut data = Vec::with_capacity(1 + ops_payload.len());
   data.push(STEP_VERIFY_TREE_IX_DISCRIMINATOR);
   data.extend_from_slice(ops_payload);
   ProverInstruction::new(
      "step_verify_tree",
      &pdas.program_id,
      vec![
         meta_signer_ro(*authority),
         meta_ro(pdas.mm_program),
         meta_ro(pdas.mm_config_pda),
         meta_ro(pdas.config_pda),
         meta_ro(pdas.mm_encumbrance_pda),
         meta_ro(pdas.mint),
         meta_ro(pdas.active_book_rows_pda),
         meta_ro(pdas.active_book_legs_pda),
         meta_rw(pdas.proof_session_pda),
         meta_ro(clock_sysvar_id()),
      ],
      &data,
   )
}

pub fn ix_finalize_proof_session(
   pdas: &VaultPdas,
   authority: &Address,
   session_payer: &Address,
) -> ProverInstruction {
   ProverInstruction::new(
      "finalize_proof_session",
      &pdas.program_id,
      vec![
         meta_signer_ro(*authority),
         meta_rw(*session_payer),
         meta_ro(pdas.mm_program),
         meta_rw(pdas.mm_config_pda),
         meta_ro(pdas.config_pda),
         meta_rw(pdas.mm_encumbrance_pda),
         meta_ro(pdas.mint),
         meta_rw(pdas.active_book_rows_pda),
         meta_rw(pdas.proof_session_pda),
         meta_ro(clock_sysvar_id()),
         meta_ro(system_program_id()),
         meta_ro(pdas.mm_info_pda),
         meta_rw(pdas.mm_token_account),
         meta_rw(pdas.mm_liability_token_account),
         meta_ro(token_program_id()),
      ],
      &[FINALIZE_PROOF_SESSION_IX_DISCRIMINATOR],
   )
}

pub fn ix_abort_proof_session(
   pdas: &VaultPdas,
   authority: &Address,
   session_payer: &Address,
) -> ProverInstruction {
   ProverInstruction::new(
      "abort_proof_session",
      &pdas.program_id,
      vec![
         meta_signer_ro(*authority),
         meta_rw(*session_payer),
         meta_ro(pdas.mm_program),
         meta_ro(pdas.mm_config_pda),
         meta_ro(pdas.config_pda),
         meta_ro(pdas.mm_encumbrance_pda),
         meta_ro(pdas.mint),
         meta_rw(pdas.active_book_rows_pda),
         meta_rw(pdas.proof_session_pda),
         meta_ro(clock_sysvar_id()),
         meta_ro(system_program_id()),
      ],
      &[ABORT_PROOF_SESSION_IX_DISCRIMINATOR],
   )
}

fn compact_u16_len(val: usize) -> usize {
   if val < 0x80 {
      1
   } else if val < 0x4000 {
      2
   } else {
      3
   }
}

/// Exact serialized single-signer wire size for `instructions` (including 2 ComputeBudget prefix
/// instructions and 1 Ed25519 signature).
pub fn estimate_tx_wire_bytes(
   instructions: &[ProverInstruction],
   fee_payer: &Address,
) -> Result<usize, String> {
   let mut unique_keys: HashSet<[u8; 32]> = HashSet::new();
   unique_keys.insert(fee_payer.to_bytes());
   unique_keys.insert(compute_budget_program_id().to_bytes());

   // Overhead for 2 ComputeBudget instructions (`SetComputeUnitLimit` + `SetComputeUnitPrice`).
   let mut ix_section_bytes = (1 + 1 + 1 + 5) + (1 + 1 + 1 + 9);
   for ix in instructions {
      unique_keys.insert(parse_address(&ix.program_id)?.to_bytes());
      for meta in &ix.accounts {
         unique_keys.insert(parse_address(&meta.pubkey)?.to_bytes());
      }
      let data_len = ix.data_bytes()?.len();
      ix_section_bytes +=
         1 + compact_u16_len(ix.accounts.len()) + ix.accounts.len() + compact_u16_len(data_len) + data_len;
   }

   let total_ixs = instructions.len() + 2;
   // 1 (sig count) + 64 (sig) + 3 (header) + compact(keys) + 32*keys + 32 (blockhash) + compact(ixs) + ixs
   let total = 1
      + 64
      + 3
      + compact_u16_len(unique_keys.len())
      + unique_keys.len() * 32
      + 32
      + compact_u16_len(total_ixs)
      + ix_section_bytes;
   Ok(total)
}

/// A single multi-instruction Solana transaction batch packed within CU and wire-size limits.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ProverTxBatch {
   pub label: String,
   pub estimated_cu: u64,
   pub estimated_wire_bytes: usize,
   pub instructions: Vec<ProverInstruction>,
}

/// Pack ordered `(instruction, estimated_cu)` items into minimal multi-instruction transactions
/// staying strictly within `max_tx_cu` and `max_tx_bytes`.
pub fn pack_tx_batches(
   items: Vec<(ProverInstruction, u64)>,
   fee_payer: &Address,
   max_tx_cu: u64,
   max_tx_bytes: usize,
) -> Result<Vec<ProverTxBatch>, String> {
   let mut batches = Vec::new();
   let mut cur_ixs: Vec<ProverInstruction> = Vec::new();
   let mut cur_cu: u64 = 0;

   for (ix, ix_cu) in items {
      if !cur_ixs.is_empty() {
         let mut trial = cur_ixs.clone();
         trial.push(ix.clone());
         let trial_bytes = estimate_tx_wire_bytes(&trial, fee_payer)?;
         if cur_cu.saturating_add(ix_cu) > max_tx_cu || trial_bytes > max_tx_bytes {
            let wire_bytes = estimate_tx_wire_bytes(&cur_ixs, fee_payer)?;
            let label = format_batch_label(&cur_ixs);
            batches.push(ProverTxBatch {
               label,
               estimated_cu: cur_cu,
               estimated_wire_bytes: wire_bytes,
               instructions: std::mem::take(&mut cur_ixs),
            });
            cur_cu = 0;
         }
      }
      cur_ixs.push(ix);
      cur_cu = cur_cu.saturating_add(ix_cu);
   }

   if !cur_ixs.is_empty() {
      let wire_bytes = estimate_tx_wire_bytes(&cur_ixs, fee_payer)?;
      let label = format_batch_label(&cur_ixs);
      batches.push(ProverTxBatch {
         label,
         estimated_cu: cur_cu,
         estimated_wire_bytes: wire_bytes,
         instructions: cur_ixs,
      });
   }

   Ok(batches)
}

fn format_batch_label(ixs: &[ProverInstruction]) -> String {
   if ixs.len() == 1 {
      return ixs[0].label.clone();
   }
   format!(
      "{}..{} ({} ixs)",
      ixs.first().map(|x| x.label.as_str()).unwrap_or(""),
      ixs.last().map(|x| x.label.as_str()).unwrap_or(""),
      ixs.len()
   )
}

/// Configuration for `plan` and `run` cycles.
#[derive(Clone, Debug)]
pub struct RunCycleConfig {
   pub min_savings: u64,
   pub finder: FinderConfig,
   pub max_tx_bytes: usize,
   pub max_delta_chunk_bytes: usize,
   pub max_step_cu: u64,
   pub max_step_bytes: usize,
   pub priority_fee_micro_lamports: u64,
   pub cu_limit: u32,
   pub compact_dead_ratio_pct: usize,
   pub compact_min_rows: usize,
}

impl RunCycleConfig {
   /// Solana V1 (4 KB packet) + CU-aware multi-instruction batching profile.
   pub fn v1() -> Self {
      Self {
         min_savings: 0,
         finder: FinderConfig::production(256),
         max_tx_bytes: V1_MAX_TX_BYTES,
         max_delta_chunk_bytes: DEFAULT_MAX_DELTA_CHUNK_BYTES,
         max_step_cu: DEFAULT_MAX_STEP_CU,
         max_step_bytes: DEFAULT_MAX_STEP_BYTES,
         priority_fee_micro_lamports: 1_000,
         cu_limit: DEFAULT_CU_LIMIT,
         compact_dead_ratio_pct: 30,
         compact_min_rows: 2048,
      }
   }

   /// Solana legacy (1,232 B packet) + CU-aware multi-instruction batching profile.
   pub fn legacy() -> Self {
      Self {
         max_tx_bytes: LEGACY_MAX_TX_BYTES,
         max_delta_chunk_bytes: 680,
         max_step_bytes: 680,
         ..Self::v1()
      }
   }
}

impl Default for RunCycleConfig {
   fn default() -> Self {
      Self::v1()
   }
}

/// Serializable full proof-cycle plan emitted by `spamm-prover plan --json`.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ProofCyclePlan {
   pub program_id: String,
   pub mm_program: String,
   pub mint: String,
   pub encumbrance_pda: String,
   pub current_encumbrance: u64,
   pub open_total_payout: u64,
   pub projected_encumbrance: u64,
   pub estimated_savings: u64,
   pub synced_seq: u64,
   pub target_seq: u64,
   pub delta_event_count: usize,
   pub island_count: usize,
   pub total_tree_ops: usize,
   pub stale_session_abort_needed: bool,
   pub compact_recommended: bool,
   pub tx_batches: Vec<ProverTxBatch>,
   pub instructions: Vec<ProverInstruction>,
}

/// Outcome returned by `run_proof_cycle_rpc`.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CycleOutcome {
   pub executed: bool,
   pub reason: String,
   pub previous_encumbrance: u64,
   pub projected_encumbrance: u64,
   pub estimated_savings: u64,
   pub transactions_sent: usize,
   pub compacted: bool,
}

/// Compute `grow_active_book` chunk steps (`<= MAX_SINGLE_REALLOC_BYTES` each).
fn compute_grow_steps(
   book_exists: bool,
   need_rows_bytes: usize,
   need_legs_bytes: usize,
) -> Vec<(u32, u32)> {
   let mut steps = Vec::new();
   if !book_exists {
      let mut rem_r = need_rows_bytes.saturating_sub(ACTIVE_BOOK_HEADER_LEN);
      let mut rem_l = need_legs_bytes.saturating_sub(ACTIVE_BOOK_LEGS_HEADER_LEN);
      let first_r = rem_r.min(MAX_SINGLE_REALLOC_BYTES - ACTIVE_BOOK_HEADER_LEN);
      let first_l = rem_l.min(MAX_SINGLE_REALLOC_BYTES - ACTIVE_BOOK_LEGS_HEADER_LEN);
      steps.push((first_r as u32, first_l as u32));
      rem_r -= first_r;
      rem_l -= first_l;
      while rem_r > 0 || rem_l > 0 {
         let r = rem_r.min(MAX_SINGLE_REALLOC_BYTES);
         let l = rem_l.min(MAX_SINGLE_REALLOC_BYTES);
         steps.push((r as u32, l as u32));
         rem_r -= r;
         rem_l -= l;
      }
   } else {
      let mut rem_r = need_rows_bytes;
      let mut rem_l = need_legs_bytes;
      while rem_r > 0 || rem_l > 0 {
         let r = rem_r.min(MAX_SINGLE_REALLOC_BYTES);
         let l = rem_l.min(MAX_SINGLE_REALLOC_BYTES);
         steps.push((r as u32, l as u32));
         rem_r -= r;
         rem_l -= l;
      }
   }
   steps
}

fn should_compact(book: &BookMirror, cfg: &RunCycleConfig) -> bool {
   let total = book.rows.len();
   let dead = book.dead_row_count();
   if dead == 0 {
      return false;
   }
   if total >= cfg.compact_min_rows {
      return true;
   }
   dead * 100 >= total * cfg.compact_dead_ratio_pct && total >= 16
}

/// Pure offline planner: builds an exact ordered `ProofCyclePlan` from hydrated state + `NV1L`
/// deltas (shared by `plan --json` and offline unit tests).
pub fn build_proof_plan_from_state(
   pdas: &VaultPdas,
   authority: &Address,
   approved_operators: &HashSet<Address>,
   enc_data: &[u8],
   book_accounts: Option<(&[u8], &[u8])>,
   stale_session_payer: Option<Address>,
   NV1L_deltas: &[Mode1LogEvent],
   cfg: &RunCycleConfig,
) -> Result<(ProofCyclePlan, PortfolioProofPlan), String> {
   let enc_view = MmEncumbrancePdaData::view_checked(enc_data)
      .map_err(|e| format!("MmEncumbrancePdaData::view_checked: {e:?}"))?;
   if enc_view.portfolio_mode() != PORTFOLIO_MODE_STREAMING {
      return Err(format!(
         "vault is not in Mode 1 (portfolio_mode = {})",
         enc_view.portfolio_mode()
      ));
   }

   let current_encumbrance = enc_view.encumbrance();
   let open_total_payout = enc_view.open_total_payout();
   let target_seq = enc_view.seq();

   let book_exists = book_accounts.is_some();
   let mut book = match book_accounts {
      Some((rows_bytes, legs_bytes)) => BookMirror::from_onchain_accounts(rows_bytes, legs_bytes)?,
      None => {
         let mut b = BookMirror::new();
         b.synced_seq = enc_view.verified_seq();
         b.synced_log_hash = ZeroPod::own(enc_view.verified_log_hash());
         b
      }
   };
   let synced_seq = book.synced_seq;

   let delta_events: Vec<DeltaEvent> = NV1L_deltas
      .iter()
      .map(DeltaEvent::from_NV1L)
      .collect::<Result<Vec<_>, _>>()?;

   let (need_r, need_l) = book.needed_growth_for_events(&delta_events);
   let grow_steps = compute_grow_steps(book_exists, need_r, need_l);
   let delta_chunks = book.apply_events_and_encode_deltas(&delta_events, cfg.max_delta_chunk_bytes);

   let mut weighted_ixs: Vec<(ProverInstruction, u64)> = Vec::new();
   if let Some(session_payer) = stale_session_payer {
      weighted_ixs.push((ix_abort_proof_session(pdas, authority, &session_payer), 15_000));
   }

   if open_total_payout == 0 {
      let compact_rec = book_exists && book.dead_row_count() > 0;
      if compact_rec {
         weighted_ixs.push((ix_compact_active_book(pdas, authority), 60_000));
      }
      let instructions: Vec<ProverInstruction> =
         weighted_ixs.iter().map(|(ix, _)| ix.clone()).collect();
      let tx_batches = pack_tx_batches(
         weighted_ixs,
         authority,
         cfg.max_step_cu,
         cfg.max_tx_bytes,
      )?;
      let empty_plan = PortfolioProofPlan {
         total_c: 0,
         islands: Vec::new(),
      };
      let cycle_plan = ProofCyclePlan {
         program_id: format_address(&pdas.program_id),
         mm_program: format_address(&pdas.mm_program),
         mint: format_address(&pdas.mint),
         encumbrance_pda: format_address(&pdas.mm_encumbrance_pda),
         current_encumbrance,
         open_total_payout,
         projected_encumbrance: 0,
         estimated_savings: current_encumbrance,
         synced_seq,
         target_seq,
         delta_event_count: NV1L_deltas.len(),
         island_count: 0,
         total_tree_ops: 0,
         stale_session_abort_needed: stale_session_payer.is_some(),
         compact_recommended: compact_rec,
         tx_batches,
         instructions,
      };
      return Ok((cycle_plan, empty_plan));
   }

   let proof_plan = find_portfolio_proof_with_config(&book, approved_operators, &cfg.finder);
   let projected = proof_plan.total_c.min(current_encumbrance);
   let savings = current_encumbrance.saturating_sub(projected);

   for (add_r, add_l) in grow_steps {
      weighted_ixs.push((ix_grow_active_book(pdas, authority, add_r, add_l), 25_000));
   }
   weighted_ixs.push((ix_snapshot_portfolio(pdas, authority), 10_000));
   push_delta_sync_ixs(&mut weighted_ixs, pdas, authority, &delta_chunks, delta_events.len());
   weighted_ixs.push((ix_start_proof_session(pdas, authority), 15_000));

   let mut total_tree_ops = 0usize;
   for island in &proof_plan.islands {
      total_tree_ops += island.ops.len();
      let start_island_cu = 8_000 + (island.global_rows.len() as u64) * 40;
      weighted_ixs.push((
         ix_start_island(pdas, authority, &island.encode_start_island()),
         start_island_cu,
      ));
      for (step_chunk, step_cu) in
         island.encode_step_chunks_with_cu(&book, cfg.max_step_cu, cfg.max_step_bytes)
      {
         weighted_ixs.push((ix_step_verify_tree(pdas, authority, &step_chunk), step_cu));
      }
   }
   weighted_ixs.push((ix_finalize_proof_session(pdas, authority, authority), 50_000));

   let compact_rec = should_compact(&book, cfg);
   if compact_rec {
      weighted_ixs.push((ix_compact_active_book(pdas, authority), 80_000));
   }

   let instructions: Vec<ProverInstruction> =
      weighted_ixs.iter().map(|(ix, _)| ix.clone()).collect();
   let tx_batches = pack_tx_batches(
      weighted_ixs,
      authority,
      cfg.max_step_cu,
      cfg.max_tx_bytes,
   )?;

   let cycle_plan = ProofCyclePlan {
      program_id: format_address(&pdas.program_id),
      mm_program: format_address(&pdas.mm_program),
      mint: format_address(&pdas.mint),
      encumbrance_pda: format_address(&pdas.mm_encumbrance_pda),
      current_encumbrance,
      open_total_payout,
      projected_encumbrance: projected,
      estimated_savings: savings,
      synced_seq,
      target_seq,
      delta_event_count: NV1L_deltas.len(),
      island_count: proof_plan.islands.len(),
      total_tree_ops,
      stale_session_abort_needed: stale_session_payer.is_some(),
      compact_recommended: compact_rec,
      tx_batches,
      instructions,
   };

   Ok((cycle_plan, proof_plan))
}

#[cfg(feature = "rpc")]
mod rpc_runner {
   use std::time::{SystemTime, UNIX_EPOCH};

   use pinocchio::Address;
   use solana_keypair::Keypair;
   use solana_message::{VersionedMessage, v1};
   use solana_signer::Signer;
   use solana_transaction::{Transaction, versioned::VersionedTransaction};
   use spamm_aggregator::state::{
      MmEncumbrancePdaData, PORTFOLIO_MODE_STREAMING, ProofSessionPdaData,
   };
   use zeropod::ZeroPod;

   use super::{
      CycleOutcome, LEGACY_MAX_TX_BYTES, ProofCyclePlan, ProverInstruction, ProverTxBatch,
      RunCycleConfig, VaultPdas, build_proof_plan_from_state, compute_grow_steps,
      decode_approved_operators, ix_abort_proof_session, ix_compact_active_book,
      ix_finalize_proof_session, ix_grow_active_book, ix_set_compute_unit_limit,
      ix_set_compute_unit_price, ix_snapshot_portfolio, ix_start_island,
      ix_start_proof_session, ix_step_verify_tree, pack_tx_batches, push_delta_sync_ixs,
      should_compact,
   };
   use crate::finder::find_portfolio_proof_with_config;
   use crate::indexer::SolanaRpcClient;
   use crate::mirror::{BookMirror, DeltaEvent};

   fn send_and_confirm_batch(
      rpc: &SolanaRpcClient,
      payer: &Keypair,
      batch: &ProverTxBatch,
      cfg: &RunCycleConfig,
   ) -> Result<String, String> {
      let mut last_err = String::new();
      let use_v1 = cfg.max_tx_bytes > LEGACY_MAX_TX_BYTES;
      let cu_limit = ((batch.estimated_cu * 5) / 4)
         .clamp(200_000, cfg.cu_limit as u64) as u32;
      let mut ixs = Vec::with_capacity(2 + batch.instructions.len());
      if !use_v1 {
         ixs.push(ix_set_compute_unit_limit(cu_limit));
         if cfg.priority_fee_micro_lamports > 0 {
            ixs.push(ix_set_compute_unit_price(cfg.priority_fee_micro_lamports));
         }
      }
      ixs.extend_from_slice(&batch.instructions);
      let solana_ixs = ixs
         .iter()
         .map(ProverInstruction::to_solana_instruction)
         .collect::<Result<Vec<_>, String>>()?;
      let payer_pubkey = payer.pubkey();

      for _attempt in 0..3 {
         let bh = rpc
            .inner()
            .get_latest_blockhash()
            .map_err(|e| format!("getLatestBlockhash: {e}"))?;
         let sig_res = if use_v1 {
            let mut tx_cfg = v1::TransactionConfig::empty()
               .with_compute_unit_limit(cu_limit)
               .with_loaded_accounts_data_size_limit(64 * 1024 * 1024);
            if cfg.priority_fee_micro_lamports > 0 {
               let fee_lamports =
                  ((cfg.priority_fee_micro_lamports as u128 * cu_limit as u128) / 1_000_000) as u64;
               if fee_lamports > 0 {
                  tx_cfg = tx_cfg.with_priority_fee(fee_lamports);
               }
            }
            let msg = v1::Message::try_compile_with_config(
               &payer_pubkey,
               &solana_ixs,
               bh,
               tx_cfg,
            )
            .map_err(|e| format!("v1 compile {}: {e}", batch.label))?;
            let tx = VersionedTransaction::try_new(VersionedMessage::V1(msg), &[payer])
               .map_err(|e| format!("v1 sign {}: {e}", batch.label))?;
            rpc.inner().send_and_confirm_transaction(&tx)
         } else {
            let tx =
               Transaction::new_signed_with_payer(&solana_ixs, Some(&payer_pubkey), &[payer], bh);
            rpc.inner().send_and_confirm_transaction(&tx)
         };
         match sig_res {
            Ok(sig) => return Ok(sig.to_string()),
            Err(e) => {
               last_err = e.to_string();
            }
         }
      }
      Err(format!("failed sending {}: {last_err}", batch.label))
   }

   fn send_and_confirm_ix(
      rpc: &SolanaRpcClient,
      payer: &Keypair,
      ix: ProverInstruction,
      est_cu: u64,
      cfg: &RunCycleConfig,
   ) -> Result<String, String> {
      let batch = ProverTxBatch {
         label: ix.label.clone(),
         estimated_cu: est_cu,
         estimated_wire_bytes: 0,
         instructions: vec![ix],
      };
      send_and_confirm_batch(rpc, payer, &batch, cfg)
   }

   fn effective_rpc_finder_config(cfg: &RunCycleConfig) -> crate::finder::FinderConfig {
      let mut finder = cfg.finder.clone();
      if finder.session_ts == 0 {
         let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
         // Conservative 30s cushion behind wall clock so on-chain `started_at > rollback_deadline`.
         finder.session_ts = now.saturating_sub(30);
      }
      finder
   }

   /// Fetch live chain state + `NV1L` deltas and build an exact `ProofCyclePlan` without sending
   /// any transaction (used by `spamm-prover plan --json`).
   pub fn build_proof_plan_rpc(
      rpc: &SolanaRpcClient,
      pdas: &VaultPdas,
      authority: &Address,
      cfg: &RunCycleConfig,
   ) -> Result<ProofCyclePlan, String> {
      let mut effective_cfg = cfg.clone();
      effective_cfg.finder = effective_rpc_finder_config(cfg);
      let cfg = &effective_cfg;
      let config_data = rpc
         .get_account_data(&pdas.config_pda)?
         .ok_or_else(|| "ConfigPda not found on-chain".to_string())?;
      let approved_ops = decode_approved_operators(&config_data)?;

      let enc_data = rpc
         .get_account_data(&pdas.mm_encumbrance_pda)?
         .ok_or_else(|| "MmEncumbrancePda not found on-chain".to_string())?;
      let enc_view = MmEncumbrancePdaData::view_checked(&enc_data)
         .map_err(|e| format!("MmEncumbrancePdaData: {e:?}"))?;
      if enc_view.portfolio_mode() != PORTFOLIO_MODE_STREAMING {
         return Err(format!(
            "vault portfolio_mode is {}, expected 1",
            enc_view.portfolio_mode()
         ));
      }

      let rows_opt = rpc.get_account_data(&pdas.active_book_rows_pda)?;
      let legs_opt = rpc.get_account_data(&pdas.active_book_legs_pda)?;
      let book_pair = match (&rows_opt, &legs_opt) {
         (Some(r), Some(l)) => Some((r.as_slice(), l.as_slice())),
         _ => None,
      };

      let (synced_seq, synced_hash): (u64, [u8; 32]) = match book_pair {
         Some((r, l)) => {
            let m = BookMirror::from_onchain_accounts(r, l)?;
            (m.synced_seq, m.synced_log_hash)
         }
         None => (
            enc_view.verified_seq(),
            ZeroPod::own(enc_view.verified_log_hash()),
         ),
      };

      let session_opt = rpc.get_account_data(&pdas.proof_session_pda)?;
      let stale_payer = match session_opt {
         Some(ref sdata) if !sdata.is_empty() => {
            let sv = ProofSessionPdaData::view_checked(sdata)
               .map_err(|e| format!("ProofSessionPdaData: {e:?}"))?;
            if sv.session_active() != 0 {
               Some(*sv.payer())
            } else {
               None
            }
         }
         _ => None,
      };

      let deltas = if enc_view.open_total_payout() == 0 {
         Vec::new()
      } else {
         rpc.fetch_NV1L_delta_gap(
            &pdas.mm_encumbrance_pda,
            synced_seq,
            synced_hash,
            enc_view.seq(),
            ZeroPod::own(enc_view.log_hash()),
         )?
      };

      let (plan, _) = build_proof_plan_from_state(
         pdas,
         authority,
         &approved_ops,
         &enc_data,
         book_pair,
         stale_payer,
         &deltas,
         cfg,
      )?;
      Ok(plan)
   }

   /// Execute a full live Mode 1 proof cycle against Solana RPC.
   pub fn run_proof_cycle_rpc(
      rpc: &SolanaRpcClient,
      pdas: &VaultPdas,
      payer: &Keypair,
      cfg: &RunCycleConfig,
   ) -> Result<CycleOutcome, String> {
      let mut effective_cfg = cfg.clone();
      effective_cfg.finder = effective_rpc_finder_config(cfg);
      let cfg = &effective_cfg;
      let authority = Address::new_from_array(payer.pubkey().to_bytes());
      let mut txs_sent = 0usize;

      // 1. Fetch ConfigPda, MmEncumbrancePda, ActiveBook PDAs, and ProofSessionPda.
      let config_data = rpc
         .get_account_data(&pdas.config_pda)?
         .ok_or_else(|| "ConfigPda not found on-chain".to_string())?;
      let approved_ops = decode_approved_operators(&config_data)?;

      let enc_data = rpc
         .get_account_data(&pdas.mm_encumbrance_pda)?
         .ok_or_else(|| "MmEncumbrancePda not found on-chain".to_string())?;
      let enc_view = MmEncumbrancePdaData::view_checked(&enc_data)
         .map_err(|e| format!("MmEncumbrancePdaData: {e:?}"))?;
      if enc_view.portfolio_mode() != PORTFOLIO_MODE_STREAMING {
         return Err(format!(
            "vault portfolio_mode is {}, expected 1",
            enc_view.portfolio_mode()
         ));
      }

      let cur_enc = enc_view.encumbrance();
      let open_payout = enc_view.open_total_payout();
      let pre_seq = enc_view.seq();
      let pre_hash: [u8; 32] = ZeroPod::own(enc_view.log_hash());

      // 2. Abort any stale active ProofSessionPda first.
      if let Some(sdata) = rpc.get_account_data(&pdas.proof_session_pda)? {
         if !sdata.is_empty() {
            let sv = ProofSessionPdaData::view_checked(&sdata)
               .map_err(|e| format!("ProofSessionPdaData: {e:?}"))?;
            if sv.session_active() != 0 {
               let session_payer = *sv.payer();
               send_and_confirm_ix(
                  rpc,
                  payer,
                  ix_abort_proof_session(pdas, &authority, &session_payer),
                  15_000,
                  cfg,
               )?;
               txs_sent += 1;
            }
         }
      }

      let rows_opt = rpc.get_account_data(&pdas.active_book_rows_pda)?;
      let legs_opt = rpc.get_account_data(&pdas.active_book_legs_pda)?;
      let book_exists = rows_opt.is_some() && legs_opt.is_some();

      let mut book = match (&rows_opt, &legs_opt) {
         (Some(r), Some(l)) => BookMirror::from_onchain_accounts(r, l)?,
         _ => {
            let mut b = BookMirror::new();
            b.synced_seq = enc_view.verified_seq();
            b.synced_log_hash = ZeroPod::own(enc_view.verified_log_hash());
            b
         }
      };

      // 3. Empty-book fast path (already zeroed on-chain by last settle).
      if open_payout == 0 {
         let mut compacted = false;
         if book_exists && book.dead_row_count() > 0 {
            send_and_confirm_ix(
               rpc,
               payer,
               ix_compact_active_book(pdas, &authority),
               80_000,
               cfg,
            )?;
            txs_sent += 1;
            compacted = true;
         }
         return Ok(CycleOutcome {
            executed: false,
            reason: "open_total_payout == 0 (book empty)".to_string(),
            previous_encumbrance: cur_enc,
            projected_encumbrance: 0,
            estimated_savings: 0,
            transactions_sent: txs_sent,
            compacted,
         });
      }

      // 4. Local preview before spending any tx fees.
      let preview_NV1L = rpc.fetch_NV1L_delta_gap(
         &pdas.mm_encumbrance_pda,
         book.synced_seq,
         book.synced_log_hash,
         pre_seq,
         pre_hash,
      )?;
      let preview_events: Vec<DeltaEvent> = preview_NV1L
         .iter()
         .map(DeltaEvent::from_NV1L)
         .collect::<Result<Vec<_>, _>>()?;

      let mut preview_book = book.clone();
      preview_book.apply_events_and_encode_deltas(&preview_events, cfg.max_delta_chunk_bytes);
      let preview_plan =
         find_portfolio_proof_with_config(&preview_book, &approved_ops, &cfg.finder);
      let preview_projected = preview_plan.total_c.min(cur_enc);
      let preview_savings = cur_enc.saturating_sub(preview_projected);

      // 5. Threshold gate (`--min-savings`).
      if preview_savings < cfg.min_savings {
         return Ok(CycleOutcome {
            executed: false,
            reason: format!(
               "estimated savings {preview_savings} below min_savings {}",
               cfg.min_savings
            ),
            previous_encumbrance: cur_enc,
            projected_encumbrance: preview_projected,
            estimated_savings: preview_savings,
            transactions_sent: txs_sent,
            compacted: false,
         });
      }

      // 6 & 7. Pack grow_active_book steps + snapshot_portfolio into minimal multi-ix tx(s).
      let (need_r, need_l) = book.needed_growth_for_events(&preview_events);
      let mut prep_items: Vec<(ProverInstruction, u64)> = compute_grow_steps(book_exists, need_r, need_l)
         .into_iter()
         .map(|(add_r, add_l)| (ix_grow_active_book(pdas, &authority, add_r, add_l), 25_000))
         .collect();
      prep_items.push((ix_snapshot_portfolio(pdas, &authority), 10_000));
      for batch in pack_tx_batches(prep_items, &authority, cfg.max_step_cu, cfg.max_tx_bytes)? {
         send_and_confirm_batch(rpc, payer, &batch, cfg)?;
         txs_sent += 1;
      }

      let snap_enc_data = rpc
         .get_account_data(&pdas.mm_encumbrance_pda)?
         .ok_or_else(|| "MmEncumbrancePda disappeared after snapshot".to_string())?;
      let snap_view = MmEncumbrancePdaData::view_checked(&snap_enc_data)
         .map_err(|e| format!("MmEncumbrancePdaData post-snapshot: {e:?}"))?;
      let snap_seq = snap_view.snap_seq();
      let snap_hash: [u8; 32] = ZeroPod::own(snap_view.snap_log_hash());

      // Re-hydrate book after grow so allocated sizes are exact.
      let post_rows = rpc
         .get_account_data(&pdas.active_book_rows_pda)?
         .ok_or_else(|| "ActiveBookRowsPda missing after grow".to_string())?;
      let post_legs = rpc
         .get_account_data(&pdas.active_book_legs_pda)?
         .ok_or_else(|| "ActiveBookLegsPda missing after grow".to_string())?;
      book = BookMirror::from_onchain_accounts(&post_rows, &post_legs)?;

      let snap_NV1L = rpc.fetch_NV1L_delta_gap(
         &pdas.mm_encumbrance_pda,
         book.synced_seq,
         book.synced_log_hash,
         snap_seq,
         snap_hash,
      )?;
      let snap_events: Vec<DeltaEvent> = snap_NV1L
         .iter()
         .map(DeltaEvent::from_NV1L)
         .collect::<Result<Vec<_>, _>>()?;

      // Top up growth (if extra bets arrived before snapshot) + pack all delta chunks.
      let (extra_r, extra_l) = book.needed_growth_for_events(&snap_events);
      let mut sync_items: Vec<(ProverInstruction, u64)> = compute_grow_steps(true, extra_r, extra_l)
         .into_iter()
         .map(|(add_r, add_l)| (ix_grow_active_book(pdas, &authority, add_r, add_l), 25_000))
         .collect();
      let delta_chunks =
         book.apply_events_and_encode_deltas(&snap_events, cfg.max_delta_chunk_bytes);
      push_delta_sync_ixs(&mut sync_items, pdas, &authority, &delta_chunks, snap_events.len());

      // 8 & 9. Re-solve at exact `snap_seq`, then pack proof session (+ optional compact) into
      // minimal CU/V1 multi-instruction txs!
      let proof_plan = find_portfolio_proof_with_config(&book, &approved_ops, &cfg.finder);
      let mut proof_items = sync_items;
      proof_items.push((ix_start_proof_session(pdas, &authority), 15_000));
      for island in &proof_plan.islands {
         let start_island_cu = 8_000 + (island.global_rows.len() as u64) * 40;
         proof_items.push((
            ix_start_island(pdas, &authority, &island.encode_start_island()),
            start_island_cu,
         ));
         for (step_chunk, step_cu) in
            island.encode_step_chunks_with_cu(&book, cfg.max_step_cu, cfg.max_step_bytes)
         {
            proof_items.push((ix_step_verify_tree(pdas, &authority, &step_chunk), step_cu));
         }
      }
      proof_items.push((ix_finalize_proof_session(pdas, &authority, &authority), 50_000));

      let compacted = should_compact(&book, cfg);
      if compacted {
         proof_items.push((ix_compact_active_book(pdas, &authority), 80_000));
      }

      for batch in pack_tx_batches(proof_items, &authority, cfg.max_step_cu, cfg.max_tx_bytes)? {
         send_and_confirm_batch(rpc, payer, &batch, cfg)?;
         txs_sent += 1;
      }

      let final_projected = proof_plan.total_c.min(cur_enc);
      Ok(CycleOutcome {
         executed: true,
         reason: "proof finalized".to_string(),
         previous_encumbrance: cur_enc,
         projected_encumbrance: final_projected,
         estimated_savings: cur_enc.saturating_sub(final_projected),
         transactions_sent: txs_sent,
         compacted,
      })
   }
}

#[cfg(feature = "rpc")]
pub use rpc_runner::{build_proof_plan_rpc, run_proof_cycle_rpc};
