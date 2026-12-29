//! Mode 1 whole-portfolio netting account layouts, ZeroPod views, and rolling log commitments.
//!
//! Accounts:
//! - `ActiveBookRowsPda` (`["active_book_rows", mm, mint]`, disc `17`)
//! - `ActiveBookLegsPda` (`["active_book_legs", mm, mint]`, disc `18`)
//! - `ProofSessionPda` (`["proof_session", mm, mint]`, disc `19`)

use pinocchio::{
   AccountView, Address, ProgramResult,
   address::address_eq,
   cpi::{Signer, invoke_signed},
   error::ProgramError,
   hint::unlikely,
   instruction::{InstructionAccount, InstructionView},
};
use zeropod::{Layout, ZeroPod};

use crate::{
   ID,
   assert_wire_fields,
   constants::{ADDRESS_LEN, MAX_RFQ_PARLAY_LEGS},
   helpers::sha256_parts,
   instructions::portfolio::emit_mode1_log::EMIT_MODE1_LOG_IX_DISCRIMINATOR,
   readers::{read_address_ref_unchecked, read_u16_le_unchecked, read_u64_le_unchecked},
   state::{
      core::account_config::config_signer_seeds,
      core::account_encumbrance::{
         MmEncumbrancePdaData, is_mode1_enabled, try_append_mode1_ring_record,
      },
      ids::{EventId, MarketId},
   },
   writers::write_u16_le_unchecked,
};

pub const ACTIVE_BOOK_ROWS_SEED: &[u8] = b"active_book_rows";
pub const ACTIVE_BOOK_LEGS_SEED: &[u8] = b"active_book_legs";
pub const PROOF_SESSION_SEED: &[u8] = b"proof_session";
pub const DELTA_STAGE_SEED: &[u8] = b"delta_stage";

pub const ACTIVE_BOOK_ROWS_DISCRIMINATOR: u8 = 17;
pub const ACTIVE_BOOK_LEGS_DISCRIMINATOR: u8 = 18;
pub const PROOF_SESSION_DISCRIMINATOR: u8 = 19;
pub const DELTA_STAGE_DISCRIMINATOR: u8 = 20;

pub const BOOK_LOCK_UNLOCKED: u8 = 0;
pub const BOOK_LOCK_PROOF_SESSION: u8 = 1;
pub const BOOK_LOCK_DELTA_COMMIT: u8 = 2;
pub const BOOK_LOCK_COMPACT: u8 = 3;

pub const MAX_BOOK_OPERATORS: usize = 32;
pub const MAX_BOOK_ROWS: usize = 65_535;
pub const MAX_CACHED_ISLANDS: usize = 128;
pub const NO_ISLAND_ID: u16 = u16::MAX;
pub const ISLAND_FLAG_VALID: u8 = 1 << 0;
pub const ISLAND_FLAG_DIRTY: u8 = 1 << 1;
pub const ISLAND_FLAG_PENDING: u8 = 1 << 2;
pub const FRAC_WEIGHT_DENOM: u16 = 10_000;
pub const MAX_ISLAND_ROWS: usize = 256;
pub const ISLAND_MASK_WORDS: usize = MAX_ISLAND_ROWS / 64;
pub const ISLAND_MASK_BYTES: usize = ISLAND_MASK_WORDS * 8;
pub const MAX_STACK_DEPTH: usize = 48;
pub const MAX_CLIQUE_GROUPS: usize = 16;
pub const MAX_SINGLE_REALLOC_BYTES: usize = 10_240;

pub const LOG_OP_ADD: u8 = 1;
pub const LOG_OP_REMOVE: u8 = 2;
pub const LOG_OP_ROLLBACK: u8 = 3;

pub const MODE1_LOG_MAGIC: [u8; 4] = *b"NV1L";
pub const MODE1_LOG_VERSION: u8 = 2;
pub const MODE1_LOG_HEADER_LEN: usize = 94;
pub const MODE1_LOG_ADD_PREFIX_LEN: usize = 96;
pub const MODE1_LOG_ROLLBACK_PREFIX_LEN: usize = MODE1_LOG_HEADER_LEN + 32 + 2;

pub const TICKET_KIND_SINGLE: u8 = 0;
pub const TICKET_KIND_PARLAY: u8 = 1;
pub const TICKET_KIND_NEGATED_PARLAY: u8 = 2;

pub const BOOK_ROW_FLAG_IS_PARLAY: u8 = 1 << 0;
pub const BOOK_ROW_FLAG_IS_MULTI_EVENT: u8 = 1 << 1;
pub const BOOK_ROW_FLAG_IS_NEGATED: u8 = 1 << 2;

/// Canonical per-leg wire size inside `ticket_type_hash`:
/// `event_id (11) + player (8) + mkt (2) + period (1) + operator (32) + side (1) + rollback_deadline (8) + odds_scaled (4)`.
pub const CANONICAL_LEG_HASH_LEN: usize = 67;

#[derive(Copy, Clone, ZeroPod, Default, Eq, PartialEq, Debug)]
#[repr(C)]
pub struct CachedIsland {
   pub cap_c: u64,
   pub op_mask: u32,
   pub live_rows: u16,
   pub flags: u8,
   pub _pad: u8,
   pub rows_hash: [u8; 32],
}

assert_wire_fields!(CachedIsland;
   cap_c: 8,
   op_mask: 4,
   live_rows: 2,
   flags: 1,
   _pad: 1,
   rows_hash: 32,
);

pub const CACHED_ISLAND_LEN: usize = match CachedIsland::SIZE {
   Some(n) => n,
   None => panic!("CachedIsland must be fixed-size"),
};

/// Fixed prefix of `ActiveBookRowsPda` before the `MAX_CACHED_ISLANDS` `CachedIsland` table
/// (kept separate from `ActiveBookHeader` so `ZeroPod::own` stays well under Solana's 4 KB SBF stack).
/// Layout:
/// - `[0 .. ACTIVE_BOOK_PREFIX_LEN]`: `ActiveBookHeader`
/// - `[BOOK_CACHED_ISLANDS_OFFSET .. ACTIVE_BOOK_HEADER_LEN]`: `[CachedIsland; MAX_CACHED_ISLANDS]`
/// - `[ACTIVE_BOOK_HEADER_LEN ..]`: `[BookRow; capacity]`
#[derive(Copy, Clone, ZeroPod)]
#[repr(C)]
pub struct ActiveBookHeader {
   pub discriminator: u8,
   pub bump: u8,
   pub synced_seq: u64,
   pub synced_log_hash: [u8; 32],
   pub session_locked: u8,
   pub num_operators: u8,
   pub operators: [Address; MAX_BOOK_OPERATORS],
   pub num_rows: u16,
   pub live_rows: u16,
   pub leg_pool_len: u32,
   pub compact_read_row: u16,
   pub compact_write_row: u16,
   pub compact_write_leg: u32,
   pub compact_new_num_ops: u8,
   pub compact_op_remap: [u8; MAX_BOOK_OPERATORS],
}

assert_wire_fields!(ActiveBookHeader;
   discriminator: 1,
   bump: 1,
   synced_seq: 8,
   synced_log_hash: 32,
   session_locked: 1,
   num_operators: 1,
   operators: MAX_BOOK_OPERATORS * ADDRESS_LEN,
   num_rows: 2,
   live_rows: 2,
   leg_pool_len: 4,
   compact_read_row: 2,
   compact_write_row: 2,
   compact_write_leg: 4,
   compact_new_num_ops: 1,
   compact_op_remap: MAX_BOOK_OPERATORS,
);

pub const ACTIVE_BOOK_PREFIX_LEN: usize = match ActiveBookHeader::SIZE {
   Some(n) => n,
   None => panic!("ActiveBookHeader must be fixed-size"),
};

pub const BOOK_CACHED_ISLANDS_OFFSET: usize = ACTIVE_BOOK_PREFIX_LEN;

pub const ACTIVE_BOOK_HEADER_LEN: usize =
   ACTIVE_BOOK_PREFIX_LEN + MAX_CACHED_ISLANDS * CACHED_ISLAND_LEN;

const BOOK_NUM_OPERATORS_OFFSET: usize = 1 + 1 + 8 + 32 + 1;
const BOOK_OPERATORS_OFFSET: usize = BOOK_NUM_OPERATORS_OFFSET + 1;

#[derive(Copy, Clone, ZeroPod)]
#[repr(C)]
pub struct ActiveBookLegsHeader {
   pub discriminator: u8,
   pub bump: u8,
}

assert_wire_fields!(ActiveBookLegsHeader;
   discriminator: 1,
   bump: 1,
);

pub const ACTIVE_BOOK_LEGS_HEADER_LEN: usize = match ActiveBookLegsHeader::SIZE {
   Some(n) => n,
   None => panic!("ActiveBookLegsHeader must be fixed-size"),
};

#[derive(Copy, Clone, ZeroPod)]
#[repr(C)]
pub struct BookRow {
   pub ticket_type_hash: [u8; 32],
   pub stake: u64,
   pub reserved_profit: u64,
   pub modified_win_max_profit: u64,
   pub leg_start: u32,
   pub num_legs: u8,
   pub flags: u8,
   pub island_id: u16,
}

assert_wire_fields!(BookRow;
   ticket_type_hash: 32,
   stake: 8,
   reserved_profit: 8,
   modified_win_max_profit: 8,
   leg_start: 4,
   num_legs: 1,
   flags: 1,
   island_id: 2,
);

pub const BOOK_ROW_LEN: usize = match BookRow::SIZE {
   Some(n) => n,
   None => panic!("BookRow must be fixed-size"),
};

#[derive(Copy, Clone, ZeroPod)]
#[repr(C)]
pub struct BookLeg {
   pub event_id: EventId,
   pub player: u64,
   pub mkt: u16,
   pub period: u8,
   pub operator_idx: u8,
   pub side: u8,
   /// `0` for pregame, bucketed deadline for live legs, `u64::MAX` after late rollback.
   pub rollback_deadline: u64,
   pub odds_scaled: u32,
}

assert_wire_fields!(BookLeg;
   event_id: EventId::WIRE_SIZE,
   player: 8,
   mkt: 2,
   period: 1,
   operator_idx: 1,
   side: 1,
   rollback_deadline: 8,
   odds_scaled: 4,
);

/// True if `leg` may still be rolled back at `session_ts`.
#[inline(always)]
pub const fn leg_is_rollbackable(leg: &BookLeg, session_ts: u64) -> bool {
   leg.rollback_deadline != 0 && session_ts <= leg.rollback_deadline
}

pub const BOOK_LEG_LEN: usize = match BookLeg::SIZE {
   Some(n) => n,
   None => panic!("BookLeg must be fixed-size"),
};

impl BookLeg {
   pub const ZERO: Self = Self {
      event_id: EventId {
         event: 0,
         league: 0,
         sport: 0,
      },
      player: 0,
      mkt: 0,
      period: 0,
      operator_idx: 0,
      side: 0,
      rollback_deadline: 0,
      odds_scaled: 0,
   };
}

pub const MAX_FRAME_DROPS: usize = 16;

pub const DROP_KIND_EVENT_CANCEL: u8 = 1;
pub const DROP_KIND_MARKET_PUSH: u8 = 2;
pub const DROP_KIND_MARKET_HALF_LOST: u8 = 3;
pub const DROP_KIND_LIVE_ROLLBACK: u8 = 4;
pub const DROP_KIND_MARKET_WIN: u8 = 5;

#[inline(always)]
pub const fn pack_drop_meta(kind: u8, win_side: u8) -> u8 {
   (kind << 5) | (win_side & 0x1F)
}

#[inline(always)]
pub const fn unpack_drop_kind(meta: u8) -> u8 {
   meta >> 5
}

#[inline(always)]
pub const fn unpack_drop_win_side(meta: u8) -> u8 {
   meta & 0x1F
}

#[derive(Copy, Clone, ZeroPod, Default, Eq, PartialEq, Debug)]
#[repr(C)]
pub struct StackFrame {
   pub full_mask: [u64; ISLAND_MASK_WORDS],
   pub mod_mask: [u64; ISLAND_MASK_WORDS],
   /// Rows guaranteed not to win profit, only returning `stake` (pushed/cancelled/rollbackable-live singles).
   pub stake_only_mask: [u64; ISLAND_MASK_WORDS],
   pub drop_legs: [u32; MAX_FRAME_DROPS],
   pub drop_meta: [u8; MAX_FRAME_DROPS],
   pub num_drops: u8,
   pub _pad: [u8; 7],
}

assert_wire_fields!(StackFrame;
   full_mask: ISLAND_MASK_BYTES,
   mod_mask: ISLAND_MASK_BYTES,
   stake_only_mask: ISLAND_MASK_BYTES,
   drop_legs: MAX_FRAME_DROPS * 4,
   drop_meta: MAX_FRAME_DROPS,
   num_drops: 1,
   _pad: 7,
);

pub const STACK_FRAME_LEN: usize = match StackFrame::SIZE {
   Some(n) => n,
   None => panic!("StackFrame must be fixed-size"),
};

/// Fixed prefix of a persistent `ProofSessionPda`.
/// Layout:
/// - `[0 .. PROOF_SESSION_PREFIX_LEN]`: `ProofSessionPdaData`
/// - `[PS_STACK_OFF .. PROOF_SESSION_BASE_LEN]`: DFS stack (`MAX_STACK_DEPTH` `StackFrame`s)
/// - `[PS_COVERED_BPS_OFF .. data.len()]`: variable-length `covered_bps: [u16; capacity_rows]`
#[derive(Copy, Clone, ZeroPod)]
#[repr(C)]
pub struct ProofSessionPdaData {
   pub discriminator: u8,
   pub bump: u8,
   pub session_active: u8,
   pub payer: Address,
   pub started_at: u64,
   pub snap_ts: u64,
   pub snap_seq: u64,
   pub running_total_c: u64,
   pub island_active: u8,
   pub island_cap_c: u64,
   pub island_len: u16,
   pub island_rows: [u16; MAX_ISLAND_ROWS],
   pub island_weights: [u16; MAX_ISLAND_ROWS],
   pub stack_len: u8,
   pub verified_row_cursor: u16,
   pub leaf_eval_active: u8,
   pub leaf_eval_next_cell: u16,
   pub leaf_eval_local_row: u16,
   pub leaf_eval_leg_idx: u8,
   pub last_island_cacheable: u8,
   pub carried_island_mask: [u64; 2],
}

assert_wire_fields!(ProofSessionPdaData;
   discriminator: 1,
   bump: 1,
   session_active: 1,
   payer: ADDRESS_LEN,
   started_at: 8,
   snap_ts: 8,
   snap_seq: 8,
   running_total_c: 8,
   island_active: 1,
   island_cap_c: 8,
   island_len: 2,
   island_rows: MAX_ISLAND_ROWS * 2,
   island_weights: MAX_ISLAND_ROWS * 2,
   stack_len: 1,
   verified_row_cursor: 2,
   leaf_eval_active: 1,
   leaf_eval_next_cell: 2,
   leaf_eval_local_row: 2,
   leaf_eval_leg_idx: 1,
   last_island_cacheable: 1,
   carried_island_mask: 16,
);

/// Length of the fixed `ProofSessionPdaData` prefix (before the DFS stack).
pub const PROOF_SESSION_PREFIX_LEN: usize = match ProofSessionPdaData::SIZE {
   Some(n) => n,
   None => panic!("ProofSessionPdaData must be fixed-size"),
};

/// Base length of `ProofSessionPda` before the variable-length `covered_bps` tail.
pub const PROOF_SESSION_BASE_LEN: usize =
   PROOF_SESSION_PREFIX_LEN + MAX_STACK_DEPTH * STACK_FRAME_LEN;
const _: () = assert!(PROOF_SESSION_BASE_LEN <= MAX_SINGLE_REALLOC_BYTES);

/// Minimum `ProofSessionPda` byte length required to track `num_rows` book rows (`u16` bps each).
#[inline(always)]
pub const fn proof_session_len_for_rows(num_rows: usize) -> usize {
   PROOF_SESSION_BASE_LEN + num_rows * 2
}

const PS_ISLAND_ROWS_OFF: usize = 1 + 1 + 1 + ADDRESS_LEN + 8 + 8 + 8 + 8 + 1 + 8 + 2;
const PS_ISLAND_WEIGHTS_OFF: usize = PS_ISLAND_ROWS_OFF + MAX_ISLAND_ROWS * 2;
const PS_STACK_OFF: usize = PS_ISLAND_WEIGHTS_OFF + MAX_ISLAND_ROWS * 2 + 1 + 2 + 1 + 2 + 2 + 1 + 1 + 16;
const PS_COVERED_BPS_OFF: usize = PROOF_SESSION_BASE_LEN;
const _: () = assert!(PS_STACK_OFF == PROOF_SESSION_PREFIX_LEN);

impl ProofSessionPdaData {
   #[inline(always)]
   pub fn view_checked(data: &[u8]) -> Result<&ProofSessionPdaDataView, ProgramError> {
      if unlikely(data.len() < PROOF_SESSION_BASE_LEN) {
         return Err(ProgramError::InvalidAccountData);
      }
      // SAFETY: length checked; zero-copy borrow with zero stack allocation.
      Ok(unsafe { Self::view_unchecked(&data[..PROOF_SESSION_PREFIX_LEN]) })
   }

   #[inline(always)]
   pub fn view_checked_mut(data: &mut [u8]) -> Result<&mut ProofSessionPdaDataView, ProgramError> {
      if unlikely(data.len() < PROOF_SESSION_BASE_LEN) {
         return Err(ProgramError::InvalidAccountData);
      }
      // SAFETY: length checked; zero-copy borrow with zero stack allocation.
      Ok(unsafe { Self::view_unchecked_mut(&mut data[..PROOF_SESSION_PREFIX_LEN]) })
   }

   /// Initialize header fields of a freshly created `ProofSessionPda` in idle state (`session_active = 0`).
   #[inline(always)]
   pub fn init_idle_in_place(data: &mut [u8], bump: u8, payer: &Address) -> ProgramResult {
      let view = Self::view_checked_mut(data)?;
      view.set_discriminator(PROOF_SESSION_DISCRIMINATOR)?;
      view.set_bump(bump)?;
      view.set_session_active(0)?;
      view.set_payer(*payer)?;
      view.set_running_total_c(0)?;
      view.set_island_active(0)?;
      view.set_stack_len(0)?;
      view.set_verified_row_cursor(0)?;
      view.set_leaf_eval_active(0)?;
      view.set_leaf_eval_next_cell(0)?;
      view.set_leaf_eval_local_row(0)?;
      view.set_leaf_eval_leg_idx(0)?;
      view.set_last_island_cacheable(0)?;
      view.set_carried_island_mask(&[0u64; 2])?;
      Ok(())
   }

   /// Activate a proof session in place and zero `covered_bps[0..num_rows]`.
   #[inline(always)]
   pub fn activate_in_place(
      data: &mut [u8],
      bump: u8,
      payer: &Address,
      started_at: u64,
      snap_ts: u64,
      snap_seq: u64,
      num_rows: usize,
   ) -> ProgramResult {
      let needed = proof_session_len_for_rows(num_rows);
      if unlikely(data.len() < needed) {
         return Err(ProgramError::AccountDataTooSmall);
      }
      data[PS_COVERED_BPS_OFF..needed].fill(0);
      let view = Self::view_checked_mut(data)?;
      view.set_discriminator(PROOF_SESSION_DISCRIMINATOR)?;
      view.set_bump(bump)?;
      view.set_session_active(1)?;
      view.set_payer(*payer)?;
      view.set_started_at(started_at)?;
      view.set_snap_ts(snap_ts)?;
      view.set_snap_seq(snap_seq)?;
      view.set_running_total_c(0)?;
      view.set_island_active(0)?;
      view.set_island_cap_c(0)?;
      view.set_island_len(0)?;
      view.set_stack_len(0)?;
      view.set_verified_row_cursor(0)?;
      view.set_leaf_eval_active(0)?;
      view.set_leaf_eval_next_cell(0)?;
      view.set_leaf_eval_local_row(0)?;
      view.set_leaf_eval_leg_idx(0)?;
      view.set_last_island_cacheable(0)?;
      view.set_carried_island_mask(&[0u64; 2])?;
      Ok(())
   }

   /// Number of book rows currently backed by `covered_bps` in `data`.
   #[inline(always)]
   pub fn covered_capacity_rows(data: &[u8]) -> usize {
      data.len().saturating_sub(PS_COVERED_BPS_OFF) / 2
   }

   /// Read accumulated `covered_bps` for global row `row_i`.
   #[inline(always)]
   pub fn read_row_covered_bps(data: &[u8], row_i: usize) -> u16 {
      let off = PS_COVERED_BPS_OFF + row_i * 2;
      // SAFETY: caller validated `data.len() >= proof_session_len_for_rows(num_rows)` and `row_i < num_rows`.
      unsafe { read_u16_le_unchecked(data.as_ptr(), off) }
   }

   /// Saturating-add `weight_bps` to global row `row_i`'s accumulated `covered_bps`.
   #[inline(always)]
   pub fn add_row_covered_bps(data: &mut [u8], row_i: usize, weight_bps: u16) {
      let off = PS_COVERED_BPS_OFF + row_i * 2;
      // SAFETY: caller validated `data.len() >= proof_session_len_for_rows(num_rows)` and `row_i < num_rows`.
      let cur = unsafe { read_u16_le_unchecked(data.as_ptr(), off) };
      let next = cur.saturating_add(weight_bps);
      unsafe { write_u16_le_unchecked(data.as_mut_ptr(), off, next) };
   }

   /// Read `island_rows[local_i]` as a global book row index.
   #[inline(always)]
   pub fn read_island_row(data: &[u8], local_i: usize) -> usize {
      // SAFETY: caller validated `data.len() >= PROOF_SESSION_BASE_LEN` and `local_i < MAX_ISLAND_ROWS`.
      unsafe { read_u16_le_unchecked(data.as_ptr(), PS_ISLAND_ROWS_OFF + local_i * 2) as usize }
   }

   /// Write `island_rows[local_i] = global_row_idx`.
   #[inline(always)]
   pub fn write_island_row(data: &mut [u8], local_i: usize, global_row_idx: u16) {
      // SAFETY: caller validated `data.len() >= PROOF_SESSION_BASE_LEN` and `local_i < MAX_ISLAND_ROWS`.
      unsafe {
         write_u16_le_unchecked(data.as_mut_ptr(), PS_ISLAND_ROWS_OFF + local_i * 2, global_row_idx);
      }
   }

   /// Read `island_weights[local_i]` (`1..=FRAC_WEIGHT_DENOM` bps).
   #[inline(always)]
   pub fn read_island_weight(data: &[u8], local_i: usize) -> u16 {
      // SAFETY: caller validated `data.len() >= PROOF_SESSION_BASE_LEN` and `local_i < MAX_ISLAND_ROWS`.
      unsafe { read_u16_le_unchecked(data.as_ptr(), PS_ISLAND_WEIGHTS_OFF + local_i * 2) }
   }

   /// Write `island_weights[local_i] = weight_bps`.
   #[inline(always)]
   pub fn write_island_weight(data: &mut [u8], local_i: usize, weight_bps: u16) {
      // SAFETY: caller validated `data.len() >= PROOF_SESSION_BASE_LEN` and `local_i < MAX_ISLAND_ROWS`.
      unsafe {
         write_u16_le_unchecked(
            data.as_mut_ptr(),
            PS_ISLAND_WEIGHTS_OFF + local_i * 2,
            weight_bps,
         );
      }
   }

   /// Read `stack[idx]` using ZeroPod without manual per-field copying.
   #[inline(always)]
   pub fn read_stack_frame(data: &[u8], idx: usize) -> StackFrame {
      let off = PS_STACK_OFF + idx * STACK_FRAME_LEN;
      // SAFETY: caller validated `data.len() >= PROOF_SESSION_BASE_LEN` and `idx < MAX_STACK_DEPTH`.
      StackFrame::own(unsafe { StackFrame::view_unchecked(&data[off..off + STACK_FRAME_LEN]) })
   }

   /// Write `stack[idx]` using ZeroPod in place.
   #[inline(always)]
   pub fn write_stack_frame(data: &mut [u8], idx: usize, frame: &StackFrame) -> ProgramResult {
      let off = PS_STACK_OFF + idx * STACK_FRAME_LEN;
      zeropod::write(frame, &mut data[off..off + STACK_FRAME_LEN])?;
      Ok(())
   }
}

/// Fixed header of `DeltaStagePda` (`["delta_stage", mm, mint]`, disc `20`), followed by
/// `ops_len` bytes of packed `DeltaOp`s.
#[derive(Copy, Clone, ZeroPod)]
#[repr(C)]
pub struct DeltaStageHeader {
   pub discriminator: u8,
   pub bump: u8,
   pub payer: Address,
   pub base_seq: u64,
   pub base_log_hash: [u8; 32],
   pub base_num_rows: u16,
   pub staged_seq: u64,
   pub staged_log_hash: [u8; 32],
   pub staged_num_rows: u16,
   pub committed: u8,
   pub apply_off: u32,
   pub ops_len: u32,
   pub staged_num_operators: u8,
   pub staged_operators: [Address; MAX_BOOK_OPERATORS],
}

assert_wire_fields!(DeltaStageHeader;
   discriminator: 1,
   bump: 1,
   payer: ADDRESS_LEN,
   base_seq: 8,
   base_log_hash: 32,
   base_num_rows: 2,
   staged_seq: 8,
   staged_log_hash: 32,
   staged_num_rows: 2,
   committed: 1,
   apply_off: 4,
   ops_len: 4,
   staged_num_operators: 1,
   staged_operators: MAX_BOOK_OPERATORS * ADDRESS_LEN,
);

pub const DELTA_STAGE_HEADER_LEN: usize = match DeltaStageHeader::SIZE {
   Some(n) => n,
   None => panic!("DeltaStageHeader must be fixed-size"),
};

impl DeltaStageHeader {
   #[inline(always)]
   pub fn view_checked(data: &[u8]) -> Result<&DeltaStageHeaderView, ProgramError> {
      if unlikely(data.len() < DELTA_STAGE_HEADER_LEN) {
         return Err(ProgramError::InvalidAccountData);
      }
      // SAFETY: length checked.
      Ok(unsafe { Self::view_unchecked(&data[..DELTA_STAGE_HEADER_LEN]) })
   }

   #[inline(always)]
   pub fn view_checked_mut(data: &mut [u8]) -> Result<&mut DeltaStageHeaderView, ProgramError> {
      if unlikely(data.len() < DELTA_STAGE_HEADER_LEN) {
         return Err(ProgramError::InvalidAccountData);
      }
      // SAFETY: length checked.
      Ok(unsafe { Self::view_unchecked_mut(&mut data[..DELTA_STAGE_HEADER_LEN]) })
   }
}

// ============================================================================
// Canonical Ticket Type Hash & Rolling Log Hash
// ============================================================================

/// Encode one leg into 67 canonical hash bytes.
#[inline(always)]
pub fn write_canonical_leg_hash_bytes(
   out: &mut [u8; CANONICAL_LEG_HASH_LEN],
   event_id: &EventId,
   player: u64,
   mkt: u16,
   period: u8,
   operator: &Address,
   side: u8,
   rollback_deadline: u64,
   odds_scaled: u32,
) {
   out[0..11].copy_from_slice(&event_id.as_wire_bytes());
   out[11..19].copy_from_slice(&player.to_le_bytes());
   out[19..21].copy_from_slice(&mkt.to_le_bytes());
   out[21] = period;
   out[22..54].copy_from_slice(operator.as_ref());
   out[54] = side;
   out[55..63].copy_from_slice(&rollback_deadline.to_le_bytes());
   out[63..67].copy_from_slice(&odds_scaled.to_le_bytes());
}

/// Compute canonical `ticket_type_hash` for a single bet.
/// `odds_scaled` is canonicalized to `0` so singles on the same `(market, side, rollback_deadline)`
/// collapse into one `BookRow` regardless of odds drift.
#[inline(never)]
pub fn compute_single_ticket_type_hash(
   market_id: &MarketId,
   side: u8,
   rollback_deadline: u64,
) -> [u8; 32] {
   let prefix = [TICKET_KIND_SINGLE, 1u8];
   let mut leg_buf = [0u8; CANONICAL_LEG_HASH_LEN];
   write_canonical_leg_hash_bytes(
      &mut leg_buf,
      &market_id.event_id,
      market_id.player,
      market_id.mkt,
      market_id.period,
      &market_id.operator,
      side,
      rollback_deadline,
      0,
   );
   sha256_parts(&[&prefix, &leg_buf])
}

/// Canonical per-leg `odds_scaled` stored and hashed in Mode 1 `ActiveBook`:
/// singles and negated parlays collapse across odds (`0`), while normal parlays retain leg odds.
#[inline(always)]
pub const fn canonical_book_leg_odds(kind: u8, odds_scaled: u32) -> u32 {
   if kind == TICKET_KIND_SINGLE || kind == TICKET_KIND_NEGATED_PARLAY {
      0
   } else {
      odds_scaled
   }
}

/// Unified canonical `ticket_type_hash` computation over any closure yielding
/// `(event_id, player, mkt, period, operator, side, rollback_deadline, odds_scaled)`.
/// Dedicated `#[inline(never)]` frame keeps the ~2.7 KB scratch buffer off callers' SBF stacks.
#[inline(never)]
pub fn compute_ticket_type_hash_from_legs_with<'a, F>(
   kind: u8,
   num_legs: usize,
   mut leg_at: F,
) -> Result<[u8; 32], ProgramError>
where
   F: FnMut(usize) -> Result<(EventId, u64, u16, u8, &'a Address, u8, u64, u32), ProgramError>,
{
   if unlikely(num_legs == 0 || num_legs > MAX_RFQ_PARLAY_LEGS) {
      return Err(ProgramError::InvalidInstructionData);
   }
   let mut buf = [0u8; 2 + MAX_RFQ_PARLAY_LEGS * CANONICAL_LEG_HASH_LEN];
   buf[0] = kind;
   buf[1] = num_legs as u8;
   for i in 0..num_legs {
      let (event_id, player, mkt, period, operator, side, rollback_deadline, odds) = leg_at(i)?;
      let canonical_odds = canonical_book_leg_odds(kind, odds);
      let off = 2 + i * CANONICAL_LEG_HASH_LEN;
      let mut leg_bytes = [0u8; CANONICAL_LEG_HASH_LEN];
      write_canonical_leg_hash_bytes(
         &mut leg_bytes,
         &event_id,
         player,
         mkt,
         period,
         operator,
         side,
         rollback_deadline,
         canonical_odds,
      );
      buf[off..off + CANONICAL_LEG_HASH_LEN].copy_from_slice(&leg_bytes);
   }
   let total_len = 2 + num_legs * CANONICAL_LEG_HASH_LEN;
   Ok(sha256_parts(&[&buf[..total_len]]))
}

/// Compute canonical `ticket_type_hash` for a parlay (2..=40 legs).
/// Dedicated `#[inline(never)]` frame keeps the ~2.7 KB scratch buffer off callers' SBF stacks.
#[inline(never)]
pub fn compute_parlay_ticket_type_hash_with<F>(
   num_legs: usize,
   is_negated: bool,
   mut leg_at: F,
) -> Result<[u8; 32], ProgramError>
where
   F: FnMut(usize) -> Result<(MarketId, u8, u64, u32), ProgramError>,
{
   if unlikely(num_legs < 2 || num_legs > MAX_RFQ_PARLAY_LEGS) {
      return Err(ProgramError::InvalidInstructionData);
   }
   let kind = if is_negated {
      TICKET_KIND_NEGATED_PARLAY
   } else {
      TICKET_KIND_PARLAY
   };
   let mut buf = [0u8; 2 + MAX_RFQ_PARLAY_LEGS * CANONICAL_LEG_HASH_LEN];
   buf[0] = kind;
   buf[1] = num_legs as u8;
   for i in 0..num_legs {
      let (mid, side, rollback_deadline, odds) = leg_at(i)?;
      let canonical_odds = canonical_book_leg_odds(kind, odds);
      let off = 2 + i * CANONICAL_LEG_HASH_LEN;
      let mut leg_bytes = [0u8; CANONICAL_LEG_HASH_LEN];
      write_canonical_leg_hash_bytes(
         &mut leg_bytes,
         &mid.event_id,
         mid.player,
         mid.mkt,
         mid.period,
         &mid.operator,
         side,
         rollback_deadline,
         canonical_odds,
      );
      buf[off..off + CANONICAL_LEG_HASH_LEN].copy_from_slice(&leg_bytes);
   }
   let total_len = 2 + num_legs * CANONICAL_LEG_HASH_LEN;
   Ok(sha256_parts(&[&buf[..total_len]]))
}

/// Compute `ticket_type_hash` from stored `BookLeg`s using a zero-copy operator lookup closure.
#[inline(always)]
pub fn compute_book_row_ticket_type_hash_with<'a, F>(
   kind: u8,
   legs: &[BookLeg],
   mut get_op: F,
) -> Result<[u8; 32], ProgramError>
where
   F: FnMut(u8) -> Result<&'a Address, ProgramError>,
{
   compute_ticket_type_hash_from_legs_with(kind, legs.len(), |i| {
      let leg = &legs[i];
      let op = get_op(leg.operator_idx)?;
      Ok((
         leg.event_id,
         leg.player,
         leg.mkt,
         leg.period,
         op,
         leg.side,
         leg.rollback_deadline,
         leg.odds_scaled,
      ))
   })
}

/// Compute `ticket_type_hash` from stored `BookLeg`s and an operator slice.
#[inline(always)]
pub fn compute_book_row_ticket_type_hash(
   kind: u8,
   legs: &[BookLeg],
   operators: &[Address],
) -> Result<[u8; 32], ProgramError> {
   compute_book_row_ticket_type_hash_with(kind, legs, |idx| {
      operators
         .get(idx as usize)
         .ok_or(ProgramError::InvalidAccountData)
   })
}

/// Fold one `ADD` or `REMOVE` event into the rolling `log_hash`.
#[inline(always)]
pub fn fold_log_hash(
   prev_hash: &[u8; 32],
   op_byte: u8,
   ticket_type_hash: &[u8; 32],
   stake: u64,
   reserved_profit: u64,
) -> [u8; 32] {
   let op = [op_byte];
   let stake_le = stake.to_le_bytes();
   let profit_le = reserved_profit.to_le_bytes();
   sha256_parts(&[prev_hash, &op, ticket_type_hash, &stake_le, &profit_le])
}

/// Fold one atomic `ROLLBACK` (`from_tth -> to_tth`) event into the rolling `log_hash`.
#[inline(always)]
pub fn fold_rollback_log_hash(
   prev_hash: &[u8; 32],
   from_ticket_type_hash: &[u8; 32],
   to_ticket_type_hash: &[u8; 32],
   stake: u64,
   reserved_profit: u64,
) -> [u8; 32] {
   let op = [LOG_OP_ROLLBACK];
   let stake_le = stake.to_le_bytes();
   let profit_le = reserved_profit.to_le_bytes();
   sha256_parts(&[
      prev_hash,
      &op,
      from_ticket_type_hash,
      to_ticket_type_hash,
      &stake_le,
      &profit_le,
   ])
}

#[inline(never)]
fn emit_mode1_log_cpi(config_pda: &AccountView, ix_data: &[u8]) -> ProgramResult {
   let ix_accounts = [InstructionAccount::readonly_signer(config_pda.address())];
   let ix = InstructionView {
      program_id: &ID,
      accounts: &ix_accounts,
      data: ix_data,
   };
   let seeds = config_signer_seeds();
   invoke_signed(&ix, &[config_pda], &[Signer::from(&seeds)])
}

/// Write the 94-byte `NV1L` common header shared by `ADD` and `REMOVE` records.
#[inline(always)]
pub fn write_mode1_log_header(
   out: &mut [u8],
   op: u8,
   encumbrance_pda: &Address,
   seq: u64,
   stake: u64,
   reserved_profit: u64,
   ticket_type_hash: &[u8; 32],
) {
   out[0..4].copy_from_slice(&MODE1_LOG_MAGIC);
   out[4] = MODE1_LOG_VERSION;
   out[5] = op;
   out[6..38].copy_from_slice(encumbrance_pda.as_ref());
   out[38..46].copy_from_slice(&seq.to_le_bytes());
   out[46..54].copy_from_slice(&stake.to_le_bytes());
   out[54..62].copy_from_slice(&reserved_profit.to_le_bytes());
   out[62..94].copy_from_slice(ticket_type_hash);
}

fn apply_mode1_fill_state(
   mm_encumbrance_pda: &mut AccountView,
   new_encumbrance_mode1: u64,
   ticket_type_hash: &[u8; 32],
   stake: u64,
   reserved_profit: u64,
) -> Result<Option<u64>, ProgramError> {
   let mut raw = mm_encumbrance_pda.try_borrow_mut()?;
   let view = MmEncumbrancePdaData::view_checked_mut(raw.as_mut())?;
   if !is_mode1_enabled(view.portfolio_mode()) {
      return Ok(None);
   }
   view.set_encumbrance_mode1(new_encumbrance_mode1)?;
   let total_payout = stake
      .checked_add(reserved_profit)
      .ok_or(ProgramError::ArithmeticOverflow)?;
   let next_open = view
      .open_total_payout_mode1()
      .checked_add(total_payout)
      .ok_or(ProgramError::ArithmeticOverflow)?;
   let next_added = view.cum_payout_added().wrapping_add(total_payout);
   let next_seq = view
      .seq()
      .checked_add(1)
      .ok_or(ProgramError::ArithmeticOverflow)?;
   let prev_hash: [u8; 32] = ZeroPod::own(view.log_hash());
   let next_hash = fold_log_hash(
      &prev_hash,
      LOG_OP_ADD,
      ticket_type_hash,
      stake,
      reserved_profit,
   );
   view.set_open_total_payout_mode1(next_open)?;
   view.set_cum_payout_added(next_added)?;
   view.set_seq(next_seq)?;
   view.set_log_hash(&next_hash)?;
   Ok(Some(next_seq))
}

/// Update `mm_encumbrance_pda`, append best-effort compact `NRB1` ring record, and emit an
/// unconditional `NV1L` `ADD` self-CPI record for a Mode 1 single bet fill. Returns assigned `seq`.
#[inline(never)]
pub fn record_mode1_fill_single(
   config_pda: &AccountView,
   mm_encumbrance_pda: &mut AccountView,
   new_encumbrance_mode1: u64,
   market_id: &MarketId,
   side: u8,
   rollback_deadline: u64,
   stake: u64,
   reserved_profit: u64,
) -> Result<u64, ProgramError> {
   let mut buf = [0u8; 1 + MODE1_LOG_ADD_PREFIX_LEN + CANONICAL_LEG_HASH_LEN];
   buf[0] = EMIT_MODE1_LOG_IX_DISCRIMINATOR;
   let payload = &mut buf[1..];
   payload[MODE1_LOG_HEADER_LEN] = TICKET_KIND_SINGLE;
   payload[MODE1_LOG_HEADER_LEN + 1] = 1;
   // SAFETY: `MODE1_LOG_ADD_PREFIX_LEN + CANONICAL_LEG_HASH_LEN == payload.len()`.
   let leg_out = unsafe {
      &mut *(payload.as_mut_ptr().add(MODE1_LOG_ADD_PREFIX_LEN) as *mut [u8; CANONICAL_LEG_HASH_LEN])
   };
   write_canonical_leg_hash_bytes(
      leg_out,
      &market_id.event_id,
      market_id.player,
      market_id.mkt,
      market_id.period,
      &market_id.operator,
      side,
      rollback_deadline,
      0,
   );
   let tth = sha256_parts(&[&payload[MODE1_LOG_HEADER_LEN..]]);
   let enc_addr = *mm_encumbrance_pda.address();
   if let Some(next_seq) = apply_mode1_fill_state(
      mm_encumbrance_pda,
      new_encumbrance_mode1,
      &tth,
      stake,
      reserved_profit,
   )? {
      write_mode1_log_header(
         payload,
         LOG_OP_ADD,
         &enc_addr,
         next_seq,
         stake,
         reserved_profit,
         &tth,
      );
      {
         let mut raw = mm_encumbrance_pda.try_borrow_mut()?;
         try_append_mode1_ring_record(raw.as_mut(), payload, next_seq);
      }
      emit_mode1_log_cpi(config_pda, &buf)?;
      return Ok(next_seq);
   }
   Ok(0)
}

/// Update `mm_encumbrance_pda`, append best-effort compact `NRB1` ring record, and emit an
/// unconditional `NV1L` `ADD` self-CPI record for a Mode 1 parlay fill (`2..=40` legs).
/// Dedicated `#[inline(never)]` frame keeps the ~2.8 KB log buffer off caller SBF stacks.
/// Returns assigned `seq`.
#[inline(never)]
pub fn record_mode1_fill_parlay_with<F>(
   config_pda: &AccountView,
   mm_encumbrance_pda: &mut AccountView,
   new_encumbrance_mode1: u64,
   stake: u64,
   reserved_profit: u64,
   is_negated: bool,
   num_legs: usize,
   mut leg_at: F,
) -> Result<u64, ProgramError>
where
   F: FnMut(usize) -> Result<(MarketId, u8, u64, u32), ProgramError>,
{
   if unlikely(num_legs < 2 || num_legs > MAX_RFQ_PARLAY_LEGS) {
      return Err(ProgramError::InvalidInstructionData);
   }
   let mut buf = [0u8; 1 + MODE1_LOG_ADD_PREFIX_LEN + MAX_RFQ_PARLAY_LEGS * CANONICAL_LEG_HASH_LEN];
   buf[0] = EMIT_MODE1_LOG_IX_DISCRIMINATOR;
   let payload = &mut buf[1..];
   payload[MODE1_LOG_HEADER_LEN] = if is_negated {
      TICKET_KIND_NEGATED_PARLAY
   } else {
      TICKET_KIND_PARLAY
   };
   payload[MODE1_LOG_HEADER_LEN + 1] = num_legs as u8;
   for i in 0..num_legs {
      let (mid, side, rollback_deadline, odds) = leg_at(i)?;
      let canonical_odds = if is_negated { 0 } else { odds };
      let off = MODE1_LOG_ADD_PREFIX_LEN + i * CANONICAL_LEG_HASH_LEN;
      // SAFETY: `i < num_legs <= MAX_RFQ_PARLAY_LEGS`, so `off + 67 <= payload.len()`.
      let leg_out =
         unsafe { &mut *(payload.as_mut_ptr().add(off) as *mut [u8; CANONICAL_LEG_HASH_LEN]) };
      write_canonical_leg_hash_bytes(
         leg_out,
         &mid.event_id,
         mid.player,
         mid.mkt,
         mid.period,
         &mid.operator,
         side,
         rollback_deadline,
         canonical_odds,
      );
   }
   let total_len = MODE1_LOG_ADD_PREFIX_LEN + num_legs * CANONICAL_LEG_HASH_LEN;
   let tth = sha256_parts(&[&payload[MODE1_LOG_HEADER_LEN..total_len]]);
   let enc_addr = *mm_encumbrance_pda.address();
   if let Some(next_seq) = apply_mode1_fill_state(
      mm_encumbrance_pda,
      new_encumbrance_mode1,
      &tth,
      stake,
      reserved_profit,
   )? {
      write_mode1_log_header(
         payload,
         LOG_OP_ADD,
         &enc_addr,
         next_seq,
         stake,
         reserved_profit,
         &tth,
      );
      {
         let mut raw = mm_encumbrance_pda.try_borrow_mut()?;
         try_append_mode1_ring_record(raw.as_mut(), &payload[..total_len], next_seq);
      }
      emit_mode1_log_cpi(config_pda, &buf[..1 + total_len])?;
      return Ok(next_seq);
   }
   Ok(0)
}

/// Read-only preview of the `encumbrance_mode1` drop from a Mode 1 self-fill burn (`actual_payout_paid_out = 0`).
pub fn preview_mode1_self_fill_drop(
   mm_encumbrance_pda: &AccountView,
   stake: u64,
   reserved_profit: u64,
   fill_seq: u64,
) -> Result<u64, ProgramError> {
   let total_payout = stake
      .checked_add(reserved_profit)
      .ok_or(ProgramError::ArithmeticOverflow)?;
   let raw = mm_encumbrance_pda.try_borrow()?;
   let view = MmEncumbrancePdaData::view_checked(raw.as_ref())?;
   let cur_enc = view.encumbrance_mode1();
   let next_open = view
      .open_total_payout_mode1()
      .checked_sub(total_payout)
      .ok_or(ProgramError::ArithmeticOverflow)?;
   let drop = if fill_seq != 0 && fill_seq > view.verified_seq() {
      total_payout
   } else {
      0
   };
   let next_enc = core::cmp::min(cur_enc.saturating_sub(drop), next_open);
   Ok(cur_enc.saturating_sub(next_enc))
}

/// Update `mm_encumbrance_pda` on a Mode 1 settle, append best-effort compact `NRB1` ring record,
/// and emit an unconditional `NV1L` `REMOVE` self-CPI record:
/// - Unverified-tail release (#2A): if `fill_seq != 0 && fill_seq > verified_seq`, drops full
///   `total_payout` from `encumbrance_mode1` immediately; otherwise drops only `actual_payout_paid_out`.
/// - Snapshot guard: increments `post_snap_unverified_loss_released` ONLY when
///   `fill_seq != 0 && fill_seq > snap_seq`.
/// - Empty-book fast path: if `open_total_payout_mode1 == 0`, resets `encumbrance_mode1 = 0`,
///   `post_snap_unverified_loss_released = 0`, and advances `verified_seq` / `verified_log_hash`.
#[inline(never)]
pub fn record_mode1_settle(
   config_pda: &AccountView,
   mm_encumbrance_pda: &mut AccountView,
   ticket_type_hash: &[u8; 32],
   stake: u64,
   reserved_profit: u64,
   actual_payout_paid_out: u64,
   fill_seq: u64,
) -> ProgramResult {
   let enc_addr = *mm_encumbrance_pda.address();
   let total_payout = stake
      .checked_add(reserved_profit)
      .ok_or(ProgramError::ArithmeticOverflow)?;
   let loss_portion = total_payout.saturating_sub(actual_payout_paid_out);
   let next_seq = {
      let mut raw = mm_encumbrance_pda.try_borrow_mut()?;
      let view = MmEncumbrancePdaData::view_checked_mut(raw.as_mut())?;
      let cur_enc = view.encumbrance_mode1();
      let next_paid = view.cum_payouts_paid().wrapping_add(actual_payout_paid_out);
      let next_open = view
         .open_total_payout_mode1()
         .checked_sub(total_payout)
         .ok_or(ProgramError::ArithmeticOverflow)?;
      let drop = if fill_seq != 0 && fill_seq > view.verified_seq() {
         total_payout
      } else {
         actual_payout_paid_out
      };
      let next_enc = core::cmp::min(cur_enc.saturating_sub(drop), next_open);
      if fill_seq != 0 && fill_seq > view.snap_seq() && loss_portion > 0 {
         let next_rel = view
            .post_snap_unverified_loss_released()
            .checked_add(loss_portion)
            .ok_or(ProgramError::ArithmeticOverflow)?;
         view.set_post_snap_unverified_loss_released(next_rel)?;
      }
      let next_seq = view
         .seq()
         .checked_add(1)
         .ok_or(ProgramError::ArithmeticOverflow)?;
      let prev_hash: [u8; 32] = ZeroPod::own(view.log_hash());
      let next_hash = fold_log_hash(
         &prev_hash,
         LOG_OP_REMOVE,
         ticket_type_hash,
         stake,
         reserved_profit,
      );

      view.set_cum_payouts_paid(next_paid)?;
      view.set_open_total_payout_mode1(next_open)?;
      view.set_seq(next_seq)?;
      view.set_log_hash(&next_hash)?;
      if next_open == 0 {
         view.set_encumbrance_mode1(0)?;
         view.set_post_snap_unverified_loss_released(0)?;
         view.set_verified_seq(next_seq)?;
         view.set_verified_log_hash(&next_hash)?;
      } else {
         view.set_encumbrance_mode1(next_enc)?;
      }
      next_seq
   };
   let mut buf = [0u8; 1 + MODE1_LOG_HEADER_LEN];
   buf[0] = EMIT_MODE1_LOG_IX_DISCRIMINATOR;
   write_mode1_log_header(
      &mut buf[1..],
      LOG_OP_REMOVE,
      &enc_addr,
      next_seq,
      stake,
      reserved_profit,
      ticket_type_hash,
   );
   {
      let mut raw = mm_encumbrance_pda.try_borrow_mut()?;
      try_append_mode1_ring_record(raw.as_mut(), &buf[1..], next_seq);
   }
   emit_mode1_log_cpi(config_pda, &buf)
}

/// Apply a Mode 1 rollback bump + atomic `LOG_OP_ROLLBACK(from_tth -> to_tth)` state update.
/// Returns `Some((next_seq, new_encumbrance_mode1))` if the vault has Mode 1 enabled.
fn apply_mode1_late_rollback_state(
   mm_encumbrance_pda: &mut AccountView,
   from_tth: &[u8; 32],
   to_tth: &[u8; 32],
   stake: u64,
   reserved_profit: u64,
   encumbrance_bump: u64,
) -> Result<Option<(u64, u64)>, ProgramError> {
   let mut raw = mm_encumbrance_pda.try_borrow_mut()?;
   let view = MmEncumbrancePdaData::view_checked_mut(raw.as_mut())?;
   if !is_mode1_enabled(view.portfolio_mode()) {
      return Ok(None);
   }
   let open_cap = view.open_total_payout_mode1();
   let bumped = view
      .encumbrance_mode1()
      .checked_add(encumbrance_bump)
      .ok_or(ProgramError::ArithmeticOverflow)?;
   let next_enc = core::cmp::min(open_cap, bumped);
   let next_added = view.cum_payout_added().wrapping_add(encumbrance_bump);
   let next_seq = view
      .seq()
      .checked_add(1)
      .ok_or(ProgramError::ArithmeticOverflow)?;
   let prev_hash: [u8; 32] = ZeroPod::own(view.log_hash());
   let next_hash = fold_rollback_log_hash(&prev_hash, from_tth, to_tth, stake, reserved_profit);

   view.set_encumbrance_mode1(next_enc)?;
   view.set_cum_payout_added(next_added)?;
   view.set_seq(next_seq)?;
   view.set_log_hash(&next_hash)?;
   Ok(Some((next_seq, next_enc)))
}

/// Re-key a Mode 1 single bet from `from_rollback_deadline` -> `u64::MAX` via `LOG_OP_ROLLBACK`,
/// bumping `encumbrance_mode1` by `encumbrance_bump`. Returns `Some(new_encumbrance_mode1)` for Mode 1/2 vaults.
#[inline(never)]
pub fn record_mode1_late_rollback_single(
   config_pda: &AccountView,
   mm_encumbrance_pda: &mut AccountView,
   market_id: &MarketId,
   side: u8,
   from_rollback_deadline: u64,
   stake: u64,
   reserved_profit: u64,
   encumbrance_bump: u64,
) -> Result<Option<u64>, ProgramError> {
   let from_tth = compute_single_ticket_type_hash(market_id, side, from_rollback_deadline);
   let mut buf = [0u8; 1 + MODE1_LOG_ROLLBACK_PREFIX_LEN + CANONICAL_LEG_HASH_LEN];
   buf[0] = EMIT_MODE1_LOG_IX_DISCRIMINATOR;
   let payload = &mut buf[1..];
   let body_start = MODE1_LOG_HEADER_LEN + 32;
   payload[body_start] = TICKET_KIND_SINGLE;
   payload[body_start + 1] = 1;
   let leg_out = unsafe {
      &mut *(payload.as_mut_ptr().add(MODE1_LOG_ROLLBACK_PREFIX_LEN)
         as *mut [u8; CANONICAL_LEG_HASH_LEN])
   };
   write_canonical_leg_hash_bytes(
      leg_out,
      &market_id.event_id,
      market_id.player,
      market_id.mkt,
      market_id.period,
      &market_id.operator,
      side,
      u64::MAX,
      0,
   );
   let to_tth = sha256_parts(&[&payload[body_start..]]);
   let enc_addr = *mm_encumbrance_pda.address();
   if let Some((next_seq, next_enc)) = apply_mode1_late_rollback_state(
      mm_encumbrance_pda,
      &from_tth,
      &to_tth,
      stake,
      reserved_profit,
      encumbrance_bump,
   )? {
      write_mode1_log_header(
         payload,
         LOG_OP_ROLLBACK,
         &enc_addr,
         next_seq,
         stake,
         reserved_profit,
         &from_tth,
      );
      payload[MODE1_LOG_HEADER_LEN..body_start].copy_from_slice(&to_tth);
      {
         let mut raw = mm_encumbrance_pda.try_borrow_mut()?;
         try_append_mode1_ring_record(raw.as_mut(), payload, next_seq);
      }
      emit_mode1_log_cpi(config_pda, &buf)?;
      return Ok(Some(next_enc));
   }
   Ok(None)
}

/// Re-key a Mode 1 parlay from `from_tth` to updated legs (with rolled-back deadlines set to
/// `u64::MAX`) via `LOG_OP_ROLLBACK`, bumping `encumbrance_mode1` by `encumbrance_bump`.
/// Returns `Some(new_encumbrance_mode1)` for Mode 1/2 vaults.
#[inline(never)]
pub fn record_mode1_late_rollback_parlay_with<F>(
   config_pda: &AccountView,
   mm_encumbrance_pda: &mut AccountView,
   from_tth: &[u8; 32],
   stake: u64,
   reserved_profit: u64,
   encumbrance_bump: u64,
   is_negated: bool,
   num_legs: usize,
   mut to_leg_at: F,
) -> Result<Option<u64>, ProgramError>
where
   F: FnMut(usize) -> Result<(MarketId, u8, u64, u32), ProgramError>,
{
   if unlikely(num_legs < 2 || num_legs > MAX_RFQ_PARLAY_LEGS) {
      return Err(ProgramError::InvalidInstructionData);
   }
   let mut buf =
      [0u8; 1 + MODE1_LOG_ROLLBACK_PREFIX_LEN + MAX_RFQ_PARLAY_LEGS * CANONICAL_LEG_HASH_LEN];
   buf[0] = EMIT_MODE1_LOG_IX_DISCRIMINATOR;
   let payload = &mut buf[1..];
   let body_start = MODE1_LOG_HEADER_LEN + 32;
   payload[body_start] = if is_negated {
      TICKET_KIND_NEGATED_PARLAY
   } else {
      TICKET_KIND_PARLAY
   };
   payload[body_start + 1] = num_legs as u8;
   for i in 0..num_legs {
      let (mid, side, rollback_deadline, odds) = to_leg_at(i)?;
      let canonical_odds = if is_negated { 0 } else { odds };
      let off = MODE1_LOG_ROLLBACK_PREFIX_LEN + i * CANONICAL_LEG_HASH_LEN;
      let leg_out =
         unsafe { &mut *(payload.as_mut_ptr().add(off) as *mut [u8; CANONICAL_LEG_HASH_LEN]) };
      write_canonical_leg_hash_bytes(
         leg_out,
         &mid.event_id,
         mid.player,
         mid.mkt,
         mid.period,
         &mid.operator,
         side,
         rollback_deadline,
         canonical_odds,
      );
   }
   let total_len = MODE1_LOG_ROLLBACK_PREFIX_LEN + num_legs * CANONICAL_LEG_HASH_LEN;
   let to_tth = sha256_parts(&[&payload[body_start..total_len]]);
   let enc_addr = *mm_encumbrance_pda.address();
   if let Some((next_seq, next_enc)) = apply_mode1_late_rollback_state(
      mm_encumbrance_pda,
      from_tth,
      &to_tth,
      stake,
      reserved_profit,
      encumbrance_bump,
   )? {
      write_mode1_log_header(
         payload,
         LOG_OP_ROLLBACK,
         &enc_addr,
         next_seq,
         stake,
         reserved_profit,
         from_tth,
      );
      payload[MODE1_LOG_HEADER_LEN..body_start].copy_from_slice(&to_tth);
      {
         let mut raw = mm_encumbrance_pda.try_borrow_mut()?;
         try_append_mode1_ring_record(raw.as_mut(), &payload[..total_len], next_seq);
      }
      emit_mode1_log_cpi(config_pda, &buf[..1 + total_len])?;
      return Ok(Some(next_enc));
   }
   Ok(None)
}

// ============================================================================
// Active Book Row / Leg / Operator Accessors
// ============================================================================

/// Find or register `operator` in `ActiveBookHeader.operators[..num_operators]`.
pub fn get_or_add_book_operator(
   book_data: &mut [u8],
   operator: &Address,
) -> Result<u8, ProgramError> {
   if unlikely(book_data.len() < ACTIVE_BOOK_HEADER_LEN) {
      return Err(ProgramError::InvalidAccountData);
   }
   let count = book_data[BOOK_NUM_OPERATORS_OFFSET] as usize;
   if unlikely(count > MAX_BOOK_OPERATORS) {
      return Err(ProgramError::InvalidAccountData);
   }
   for i in 0..count {
      let off = BOOK_OPERATORS_OFFSET + i * ADDRESS_LEN;
      // SAFETY: `count <= MAX_BOOK_OPERATORS` and header length checked.
      let stored = unsafe { read_address_ref_unchecked(book_data.as_ptr(), off) };
      if address_eq(stored, operator) {
         return Ok(i as u8);
      }
   }
   if unlikely(count >= MAX_BOOK_OPERATORS) {
      return Err(ProgramError::AccountDataTooSmall);
   }
   let off = BOOK_OPERATORS_OFFSET + count * ADDRESS_LEN;
   book_data[off..off + ADDRESS_LEN].copy_from_slice(operator.as_ref());
   book_data[BOOK_NUM_OPERATORS_OFFSET] = (count + 1) as u8;
   Ok(count as u8)
}

/// Borrow operator address at `op_idx` from `ActiveBookRowsPda` bytes (zero copy).
#[inline(always)]
pub fn read_book_operator(book_data: &[u8], op_idx: u8) -> Result<&Address, ProgramError> {
   let count = book_data[BOOK_NUM_OPERATORS_OFFSET] as usize;
   if unlikely((op_idx as usize) >= count || count > MAX_BOOK_OPERATORS) {
      return Err(ProgramError::InvalidAccountData);
   }
   let off = BOOK_OPERATORS_OFFSET + (op_idx as usize) * ADDRESS_LEN;
   // SAFETY: `op_idx < count <= MAX_BOOK_OPERATORS` and caller validated header length.
   Ok(unsafe { read_address_ref_unchecked(book_data.as_ptr(), off) })
}

/// Fast check whether `BookRow` at `row_idx` is live (`stake != 0 || reserved_profit != 0`)
/// without copying the full 64-byte row struct.
#[inline(always)]
pub fn book_row_is_live(book_data: &[u8], row_idx: usize) -> Result<bool, ProgramError> {
   let off = ACTIVE_BOOK_HEADER_LEN + row_idx * BOOK_ROW_LEN;
   let end = off + BOOK_ROW_LEN;
   if unlikely(end > book_data.len()) {
      return Err(ProgramError::InvalidAccountData);
   }
   // SAFETY: bounds checked above.
   Ok(unsafe { book_row_is_live_unchecked(book_data, row_idx) })
}

/// Unchecked variant of [`book_row_is_live`] for hot loops where the caller hoisted
/// `book_data.len() >= ACTIVE_BOOK_HEADER_LEN + num_rows * BOOK_ROW_LEN`.
///
/// # Safety
/// Caller must ensure `ACTIVE_BOOK_HEADER_LEN + (row_idx + 1) * BOOK_ROW_LEN <= book_data.len()`.
#[inline(always)]
pub unsafe fn book_row_is_live_unchecked(book_data: &[u8], row_idx: usize) -> bool {
   let off = ACTIVE_BOOK_HEADER_LEN + row_idx * BOOK_ROW_LEN;
   let stake = unsafe { read_u64_le_unchecked(book_data.as_ptr(), off + 32) };
   let reserved = unsafe { read_u64_le_unchecked(book_data.as_ptr(), off + 40) };
   (stake | reserved) != 0
}

/// Ceiling-scale a `u64` amount by `weight_bps / FRAC_WEIGHT_DENOM` (`1..=10_000`).
#[inline(always)]
pub fn ceil_scale_bps(val: u64, weight_bps: u16) -> Result<u64, ProgramError> {
   if val == 0 || weight_bps == FRAC_WEIGHT_DENOM {
      return Ok(val);
   }
   let denom = FRAC_WEIGHT_DENOM as u128;
   let scaled = (val as u128)
      .checked_mul(weight_bps as u128)
      .ok_or(ProgramError::ArithmeticOverflow)?
      .checked_add(denom - 1)
      .ok_or(ProgramError::ArithmeticOverflow)?
      / denom;
   u64::try_from(scaled).map_err(|_| ProgramError::ArithmeticOverflow)
}

/// Scale a `BookRow`'s payout fields upward by `weight_bps / FRAC_WEIGHT_DENOM` for sound
/// fractional island verification. No-op when `weight_bps == FRAC_WEIGHT_DENOM`.
#[inline(always)]
pub fn scale_book_row_ceil(mut row: BookRow, weight_bps: u16) -> Result<BookRow, ProgramError> {
   if weight_bps == FRAC_WEIGHT_DENOM {
      return Ok(row);
   }
   row.stake = ceil_scale_bps(row.stake, weight_bps)?;
   row.reserved_profit = ceil_scale_bps(row.reserved_profit, weight_bps)?;
   row.modified_win_max_profit = ceil_scale_bps(row.modified_win_max_profit, weight_bps)?;
   Ok(row)
}

/// Read `BookRow` at `row_idx` from `ActiveBookRowsPda` bytes.
#[inline(always)]
pub fn read_book_row(book_data: &[u8], row_idx: usize) -> Result<BookRow, ProgramError> {
   let off = ACTIVE_BOOK_HEADER_LEN + row_idx * BOOK_ROW_LEN;
   let end = off + BOOK_ROW_LEN;
   if unlikely(end > book_data.len()) {
      return Err(ProgramError::InvalidAccountData);
   }
   // SAFETY: bounds checked.
   Ok(unsafe { read_book_row_unchecked(book_data, row_idx) })
}

/// Unchecked variant of [`read_book_row`] for hot loops with hoisted bounds checks.
///
/// # Safety
/// Caller must ensure `ACTIVE_BOOK_HEADER_LEN + (row_idx + 1) * BOOK_ROW_LEN <= book_data.len()`.
#[inline(always)]
pub unsafe fn read_book_row_unchecked(book_data: &[u8], row_idx: usize) -> BookRow {
   let off = ACTIVE_BOOK_HEADER_LEN.wrapping_add(row_idx.wrapping_mul(BOOK_ROW_LEN));
   BookRow::own(unsafe {
      BookRow::view_unchecked(book_data.get_unchecked(off..off.wrapping_add(BOOK_ROW_LEN)))
   })
}

/// Write `BookRow` at `row_idx` into `ActiveBookRowsPda` bytes.
#[inline(always)]
pub fn write_book_row(book_data: &mut [u8], row_idx: usize, row: &BookRow) -> ProgramResult {
   let off = ACTIVE_BOOK_HEADER_LEN + row_idx * BOOK_ROW_LEN;
   let end = off + BOOK_ROW_LEN;
   if unlikely(end > book_data.len()) {
      return Err(ProgramError::AccountDataTooSmall);
   }
   zeropod::write(row, &mut book_data[off..end])?;
   Ok(())
}

/// Read `BookLeg` at `leg_idx` from `ActiveBookLegsPda` bytes.
#[inline(always)]
pub fn read_book_leg(legs_data: &[u8], leg_idx: u32) -> Result<BookLeg, ProgramError> {
   let off = ACTIVE_BOOK_LEGS_HEADER_LEN + (leg_idx as usize) * BOOK_LEG_LEN;
   let end = off + BOOK_LEG_LEN;
   if unlikely(end > legs_data.len()) {
      return Err(ProgramError::InvalidAccountData);
   }
   // SAFETY: bounds checked.
   Ok(unsafe { read_book_leg_unchecked(legs_data, leg_idx) })
}

/// Unchecked variant of [`read_book_leg`] for hot loops with hoisted bounds checks.
///
/// # Safety
/// Caller must ensure `ACTIVE_BOOK_LEGS_HEADER_LEN + (leg_idx + 1) * BOOK_LEG_LEN <= legs_data.len()`.
#[inline(always)]
pub unsafe fn read_book_leg_unchecked(legs_data: &[u8], leg_idx: u32) -> BookLeg {
   let off = ACTIVE_BOOK_LEGS_HEADER_LEN.wrapping_add((leg_idx as usize).wrapping_mul(BOOK_LEG_LEN));
   BookLeg::own(unsafe {
      BookLeg::view_unchecked(legs_data.get_unchecked(off..off.wrapping_add(BOOK_LEG_LEN)))
   })
}

/// Write `BookLeg` at `leg_idx` into `ActiveBookLegsPda` bytes.
#[inline(always)]
pub fn write_book_leg(legs_data: &mut [u8], leg_idx: u32, leg: &BookLeg) -> ProgramResult {
   let off = ACTIVE_BOOK_LEGS_HEADER_LEN + (leg_idx as usize) * BOOK_LEG_LEN;
   let end = off + BOOK_LEG_LEN;
   if unlikely(end > legs_data.len()) {
      return Err(ProgramError::AccountDataTooSmall);
   }
   zeropod::write(leg, &mut legs_data[off..end])?;
   Ok(())
}

/// Read `CachedIsland` at `slot` (`0..MAX_CACHED_ISLANDS`) from `ActiveBookRowsPda` bytes.
#[inline(always)]
pub fn read_cached_island(book_data: &[u8], slot: usize) -> Result<CachedIsland, ProgramError> {
   if unlikely(slot >= MAX_CACHED_ISLANDS || book_data.len() < ACTIVE_BOOK_HEADER_LEN) {
      return Err(ProgramError::InvalidAccountData);
   }
   let off = BOOK_CACHED_ISLANDS_OFFSET + slot * CACHED_ISLAND_LEN;
   Ok(CachedIsland::own(unsafe {
      CachedIsland::view_unchecked(&book_data[off..off + CACHED_ISLAND_LEN])
   }))
}

/// Write `CachedIsland` at `slot` (`0..MAX_CACHED_ISLANDS`) into `ActiveBookRowsPda` bytes.
#[inline(always)]
pub fn write_cached_island(
   book_data: &mut [u8],
   slot: usize,
   entry: &CachedIsland,
) -> ProgramResult {
   if unlikely(slot >= MAX_CACHED_ISLANDS || book_data.len() < ACTIVE_BOOK_HEADER_LEN) {
      return Err(ProgramError::InvalidAccountData);
   }
   let off = BOOK_CACHED_ISLANDS_OFFSET + slot * CACHED_ISLAND_LEN;
   zeropod::write(entry, &mut book_data[off..off + CACHED_ISLAND_LEN])?;
   Ok(())
}

/// Mark `cached_islands[island_id]` dirty if `island_id < MAX_CACHED_ISLANDS`.
#[inline(always)]
pub fn mark_cached_island_dirty(book_data: &mut [u8], island_id: u16) {
   let slot = island_id as usize;
   if slot < MAX_CACHED_ISLANDS && book_data.len() >= ACTIVE_BOOK_HEADER_LEN {
      let flags_off = BOOK_CACHED_ISLANDS_OFFSET + slot * CACHED_ISLAND_LEN + 14;
      book_data[flags_off] |= ISLAND_FLAG_DIRTY;
   }
}

/// Promote all clean `ISLAND_FLAG_PENDING` cached islands to `ISLAND_FLAG_VALID` (called on finalize).
/// Slots marked `ISLAND_FLAG_PENDING | ISLAND_FLAG_DIRTY` drop the pending bit and remain dirty so
/// they can be reused instead of becoming zombie `VALID` entries.
pub fn promote_pending_islands(book_data: &mut [u8]) {
   if book_data.len() < ACTIVE_BOOK_HEADER_LEN {
      return;
   }
   for slot in 0..MAX_CACHED_ISLANDS {
      let flags_off = BOOK_CACHED_ISLANDS_OFFSET + slot * CACHED_ISLAND_LEN + 14;
      let flags = book_data[flags_off];
      if flags == ISLAND_FLAG_PENDING {
         book_data[flags_off] = ISLAND_FLAG_VALID;
      } else if (flags & ISLAND_FLAG_PENDING) != 0 {
         book_data[flags_off] = flags & !ISLAND_FLAG_PENDING;
      }
   }
}

/// Clear all `ISLAND_FLAG_PENDING` cached islands (called on abort).
pub fn clear_pending_islands(book_data: &mut [u8]) {
   if book_data.len() < ACTIVE_BOOK_HEADER_LEN {
      return;
   }
   for slot in 0..MAX_CACHED_ISLANDS {
      let flags_off = BOOK_CACHED_ISLANDS_OFFSET + slot * CACHED_ISLAND_LEN + 14;
      if (book_data[flags_off] & ISLAND_FLAG_PENDING) != 0 {
         book_data[flags_off] = 0;
      }
   }
}

/// Zero all `cached_islands` entries (called on compaction completion).
pub fn clear_all_cached_islands(book_data: &mut [u8]) {
   if book_data.len() < ACTIVE_BOOK_HEADER_LEN {
      return;
   }
   let start = BOOK_CACHED_ISLANDS_OFFSET;
   let end = start + MAX_CACHED_ISLANDS * CACHED_ISLAND_LEN;
   book_data[start..end].fill(0);
}
