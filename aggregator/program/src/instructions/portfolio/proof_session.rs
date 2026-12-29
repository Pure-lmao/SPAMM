//! Mode 1 streaming DFS proof session instructions:
//! - `start_proof_session` (disc `142`)
//! - `start_island` (disc `143`)
//! - `step_verify_tree` (disc `144`)
//! - `finalize_proof_session` (disc `145`)
//! - `abort_proof_session` (disc `146`)
//! - `grow_proof_session` (disc `151`)
//! - `close_proof_session` (disc `152`)
//! - `carry_clean_islands` (disc `154`)
//! - `cache_last_island` (disc `155`)

use pinocchio::{
   AccountView, ProgramResult,
   address::address_eq,
   cpi::{Seed, Signer},
   error::ProgramError,
   hint::unlikely,
};
use pinocchio_log::log;
use pinocchio_system::ID as SYSTEM_ID;
use zeropod::{Layout, ZeroPod};

use crate::{
   ID,
   errors::SpammError,
   helpers::{
      clock_unix_timestamp_u64, close_pda_return_rent, create_pda_account,
      find_proof_session_pda, get_rent, is_netting_operator_approved, pull_mm_liability_shortfall,
      sha256_parts, top_up_and_resize_pda, verify_active_book_legs_pda,
      verify_active_book_rows_pda, verify_authority, verify_clock_sysvar, verify_config_pda,
      verify_mint, verify_mm_admin, verify_mm_encumbrance_pda,
      verify_mm_info_pda, verify_mm_program_executable, verify_mode1_vault_accounts,
      verify_proof_session_pda, verify_rent_sysvar, verify_signer, verify_system_program,
      verify_token_program, verify_vault_liability_ata, verify_vault_mm_token_account,
   },
   readers::read_u16_le_unchecked,
   state::{
      ACTIVE_BOOK_HEADER_LEN, ACTIVE_BOOK_LEGS_HEADER_LEN, ActiveBookHeader, BOOK_LEG_LEN,
      BOOK_ROW_LEN, BookLeg, BookRow, CachedIsland,
      FRAC_WEIGHT_DENOM, ISLAND_FLAG_DIRTY, ISLAND_FLAG_PENDING, ISLAND_FLAG_VALID,
      LEAF_CHUNK_KIND_EVENT_GRID, LEAF_CHUNK_KIND_EVENT_STAIRCASE, LEAF_CHUNK_KIND_FIGHT_GRID,
      MAX_BOOK_OPERATORS, MAX_BOOK_ROWS, MAX_CACHED_ISLANDS, MAX_ISLAND_ROWS,
      MAX_SINGLE_REALLOC_BYTES, MAX_STACK_DEPTH, MmEncumbrancePdaData, NO_ISLAND_ID,
      PROOF_SESSION_BASE_LEN, PROOF_SESSION_SEED, ParsedTreeOp, ProofSessionPdaData, SportFamily,
      StackFrame, StartIslandIxHeader, book_row_is_live_unchecked, build_split_children,
      clear_pending_islands, eval_leaf_cliques, eval_leaf_event_grid, eval_leaf_event_grid_chunk,
      eval_leaf_event_staircase, eval_leaf_event_staircase_chunk, eval_leaf_fight_grid,
      eval_leaf_fight_grid_chunk, eval_leaf_sum, is_mode1_enabled, mark_cached_island_dirty,
      parse_next_tree_op, promote_pending_islands, proof_session_len_for_rows, read_book_leg,
      read_book_leg_unchecked, read_book_operator, read_book_row, read_book_row_unchecked,
      read_cached_island, scale_book_row_ceil, split_market_info, sport_family, write_book_row,
      write_cached_island,
   },
};

pub use crate::state::{
   TREE_OP_LEAF_CLIQUES, TREE_OP_LEAF_EVENT_GRID, TREE_OP_LEAF_EVENT_STAIRCASE,
   TREE_OP_LEAF_FIGHT_GRID, TREE_OP_LEAF_GRID_CHUNK, TREE_OP_LEAF_SUM, TREE_OP_SPLIT_MARKET,
};

pub const START_PROOF_SESSION_IX_DISCRIMINATOR: u8 = 142;
pub const START_ISLAND_IX_DISCRIMINATOR: u8 = 143;
pub const STEP_VERIFY_TREE_IX_DISCRIMINATOR: u8 = 144;
pub const FINALIZE_PROOF_SESSION_IX_DISCRIMINATOR: u8 = 145;
pub const ABORT_PROOF_SESSION_IX_DISCRIMINATOR: u8 = 146;
pub const GROW_PROOF_SESSION_IX_DISCRIMINATOR: u8 = 151;
pub const CLOSE_PROOF_SESSION_IX_DISCRIMINATOR: u8 = 152;
pub const CARRY_CLEAN_ISLANDS_IX_DISCRIMINATOR: u8 = 154;
pub const CACHE_LAST_ISLAND_IX_DISCRIMINATOR: u8 = 155;

#[inline(always)]
unsafe fn read_scaled_island_row_unchecked(
   ps: &[u8],
   book_data: &[u8],
   local_i: usize,
) -> Result<BookRow, ProgramError> {
   let row = unsafe { read_book_row_unchecked(book_data, ProofSessionPdaData::read_island_row(ps, local_i)) };
   let weight_bps = ProofSessionPdaData::read_island_weight(ps, local_i);
   scale_book_row_ceil(row, weight_bps)
}

/// Accounts (11):
/// 0. `payer` (writable signer) — authorized prover; pays `ProofSessionPda` rent
/// 1. `mm_program` (readonly)
/// 2. `mm_config_pda` (readonly)
/// 3. `config_pda` (readonly)
/// 4. `mm_encumbrance_pda` (readonly)
/// 5. `mint` (readonly)
/// 6. `active_book_rows_pda` (writable)
/// 7. `proof_session_pda` (writable)
/// 8. `rent_sysvar` (readonly)
/// 9. `system_program` (readonly)
/// 10. `clock_sysvar` (readonly)
pub fn process_start_session(accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
   let [
      payer,
      mm_program,
      mm_config_pda,
      config_pda,
      mm_encumbrance_pda,
      mint,
      active_book_rows_pda,
      proof_session_pda,
      rent_sysvar,
      system_program,
      clock_sysvar,
   ] = accounts else {
      log!("start_proof_session: accounts mismatch");
      return Err(ProgramError::NotEnoughAccountKeys);
   };

   if unlikely(!data.is_empty()) {
      return Err(ProgramError::InvalidInstructionData);
   }

   verify_rent_sysvar(rent_sysvar)?;
   verify_system_program(system_program)?;
   verify_mode1_vault_accounts(
      payer,
      config_pda,
      mm_program,
      mm_config_pda,
      mm_encumbrance_pda,
      mint,
      clock_sysvar,
   )?;
   verify_active_book_rows_pda(active_book_rows_pda, mm_program, mint.address())?;

   let (snap_seq, snap_hash, snap_ts): (u64, [u8; 32], u64) = {
      let raw = mm_encumbrance_pda.try_borrow()?;
      let v = MmEncumbrancePdaData::view_checked(raw.as_ref())?;
      if unlikely(!is_mode1_enabled(v.portfolio_mode())) {
         return Err(SpammError::PortfolioModeMismatch.into());
      }
      (v.snap_seq(), ZeroPod::own(v.snap_log_hash()), v.snap_ts())
   };
   let num_rows = {
      let mut book_raw = active_book_rows_pda.try_borrow_mut()?;
      let hdr =
         unsafe { ActiveBookHeader::view_unchecked_mut(&mut book_raw[..ACTIVE_BOOK_HEADER_LEN]) };
      if unlikely(hdr.session_locked() != 0) {
         return Err(SpammError::ProofSessionActive.into());
      }
      let book_hash: [u8; 32] = ZeroPod::own(hdr.synced_log_hash());
      if unlikely(hdr.synced_seq() != snap_seq || book_hash != snap_hash) {
         log!("start_proof_session: active book not synced to snapshot");
         return Err(SpammError::ProofLogHashMismatch.into());
      }
      hdr.set_session_locked(1)?;
      hdr.num_rows() as usize
   };

   let needed_len = proof_session_len_for_rows(num_rows);
   let now = clock_unix_timestamp_u64(clock_sysvar)?;

   let bump = if proof_session_pda.data_len() == 0 && proof_session_pda.owned_by(&SYSTEM_ID) {
      if unlikely(needed_len > MAX_SINGLE_REALLOC_BYTES) {
         log!("start_proof_session: call grow_proof_session first for large book");
         return Err(ProgramError::AccountDataTooSmall);
      }
      let (expected, bump) = find_proof_session_pda(mm_program.address(), mint.address());
      if unlikely(!address_eq(proof_session_pda.address(), &expected)) {
         return Err(ProgramError::InvalidSeeds);
      }
      let bump_seed = [bump];
      let seeds = [
         Seed::from(PROOF_SESSION_SEED),
         Seed::from(mm_program.address().as_ref()),
         Seed::from(mint.address().as_ref()),
         Seed::from(&bump_seed),
      ];
      create_pda_account(
         payer,
         proof_session_pda,
         get_rent(rent_sysvar, needed_len as u64)?,
         needed_len as u64,
         &ID,
         &[Signer::from(&seeds)],
      )?;
      bump
   } else {
      let bump = verify_proof_session_pda(proof_session_pda, mm_program, mint.address())?;
      {
         let ps_raw = proof_session_pda.try_borrow()?;
         let view = ProofSessionPdaData::view_checked(ps_raw.as_ref())?;
         if unlikely(view.session_active() != 0) {
            return Err(SpammError::ProofSessionActive.into());
         }
      }
      let cur_len = proof_session_pda.data_len();
      if cur_len < needed_len {
         let delta = needed_len - cur_len;
         if unlikely(delta > MAX_SINGLE_REALLOC_BYTES) {
            log!("start_proof_session: call grow_proof_session first for large book");
            return Err(ProgramError::AccountDataTooSmall);
         }
         top_up_and_resize_pda(proof_session_pda, payer, rent_sysvar, needed_len)?;
      }
      bump
   };

   let mut ps_raw = proof_session_pda.try_borrow_mut()?;
   ProofSessionPdaData::activate_in_place(
      ps_raw.as_mut(),
      bump,
      payer.address(),
      now,
      snap_ts,
      snap_seq,
      num_rows,
   )
}

/// Accounts (9):
/// 0. `authority` (signer)
/// 1. `mm_program` (readonly)
/// 2. `mm_config_pda` (readonly)
/// 3. `config_pda` (readonly)
/// 4. `mm_encumbrance_pda` (readonly)
/// 5. `mint` (readonly)
/// 6. `active_book_rows_pda` (readonly)
/// 7. `proof_session_pda` (writable)
/// 8. `clock_sysvar` (readonly)
///
/// Data: [`StartIslandIxHeader`] + `[row_idx: u16 LE; island_len]`.
pub fn process_start_island(accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
   let [
      authority,
      mm_program,
      mm_config_pda,
      config_pda,
      mm_encumbrance_pda,
      mint,
      active_book_rows_pda,
      proof_session_pda,
      clock_sysvar,
   ] = accounts else {
      log!("start_island: accounts mismatch");
      return Err(ProgramError::NotEnoughAccountKeys);
   };

   let (island_cap_c, island_len, trailing_bytes, has_weights) = StartIslandIxHeader::parse(data)?;

   verify_mode1_vault_accounts(
      authority,
      config_pda,
      mm_program,
      mm_config_pda,
      mm_encumbrance_pda,
      mint,
      clock_sysvar,
   )?;
   verify_active_book_rows_pda(active_book_rows_pda, mm_program, mint.address())?;
   verify_proof_session_pda(proof_session_pda, mm_program, mint.address())?;

   let book_raw = active_book_rows_pda.try_borrow()?;
   let book_data = book_raw.as_ref();
   let num_rows = {
      let hdr = unsafe { ActiveBookHeader::view_unchecked(&book_data[..ACTIVE_BOOK_HEADER_LEN]) };
      if unlikely(hdr.session_locked() != 1) {
         return Err(SpammError::ProofSessionMismatch.into());
      }
      hdr.num_rows() as usize
   };

   let mut ps_raw = proof_session_pda.try_borrow_mut()?;
   let ps = ps_raw.as_mut();
   {
      let view = ProofSessionPdaData::view_checked(ps)?;
      if unlikely(
         view.session_active() != 1
            || view.island_active() != 0
            || view.stack_len() != 0
            || view.verified_row_cursor() != 0,
      ) {
         return Err(SpammError::ProofSessionMismatch.into());
      }
      if unlikely(!address_eq(authority.address(), view.payer())) {
         return Err(ProgramError::IncorrectAuthority);
      }
   }
   if unlikely(ProofSessionPdaData::covered_capacity_rows(ps) < num_rows) {
      return Err(ProgramError::AccountDataTooSmall);
   }
   let rows_needed_len = ACTIVE_BOOK_HEADER_LEN
      .checked_add(
         num_rows
            .checked_mul(BOOK_ROW_LEN)
            .ok_or(ProgramError::ArithmeticOverflow)?,
      )
      .ok_or(ProgramError::ArithmeticOverflow)?;
   if unlikely(book_data.len() < rows_needed_len) {
      return Err(ProgramError::InvalidAccountData);
   }

   let mut root = StackFrame::default();
   let mut is_sorted = true;
   let mut prev_row_idx = 0usize;
   for local_i in 0..island_len {
      let row_idx = StartIslandIxHeader::read_row_idx(trailing_bytes, local_i);
      if unlikely(row_idx >= num_rows || row_idx >= MAX_BOOK_ROWS) {
         return Err(ProgramError::InvalidInstructionData);
      }
      let weight_bps =
         StartIslandIxHeader::read_row_weight(trailing_bytes, island_len, local_i, has_weights);
      if unlikely(weight_bps == 0 || weight_bps > FRAC_WEIGHT_DENOM) {
         return Err(ProgramError::InvalidInstructionData);
      }
      // SAFETY: `rows_needed_len <= book_data.len()` and `row_idx < num_rows`.
      if unlikely(!unsafe { book_row_is_live_unchecked(book_data, row_idx) }) {
         return Err(ProgramError::InvalidInstructionData);
      }
      if local_i > 0 {
         if is_sorted && row_idx > prev_row_idx {
            // Strictly ascending indices guarantee uniqueness in O(1).
         } else {
            is_sorted = false;
            for prev in 0..local_i {
               if unlikely(ProofSessionPdaData::read_island_row(ps, prev) == row_idx) {
                  return Err(ProgramError::InvalidInstructionData);
               }
            }
         }
      }
      prev_row_idx = row_idx;
      ProofSessionPdaData::write_island_row(ps, local_i, row_idx as u16);
      ProofSessionPdaData::write_island_weight(ps, local_i, weight_bps);
      ProofSessionPdaData::add_row_covered_bps(ps, row_idx, weight_bps);
      root.full_mask[local_i >> 6] |= 1u64 << (local_i & 63);
   }

   ProofSessionPdaData::write_stack_frame(ps, 0, &root)?;
   let view = ProofSessionPdaData::view_checked_mut(ps)?;
   view.set_island_active(1)?;
   view.set_island_cap_c(island_cap_c)?;
   view.set_island_len(island_len as u16)?;
   view.set_stack_len(1)?;
   view.set_leaf_eval_active(0)?;
   view.set_leaf_eval_next_cell(0)?;
   view.set_last_island_cacheable(0)?;
   Ok(())
}

fn resolve_approved_target_leg(
   ps: &[u8],
   book_data: &[u8],
   legs_data: &[u8],
   config_pda: &AccountView,
   island_len: usize,
   local_row: usize,
   leg_idx: u32,
) -> Result<(u32, BookLeg), ProgramError> {
   if unlikely(local_row >= island_len) {
      return Err(ProgramError::InvalidInstructionData);
   }
   let global_row_idx = ProofSessionPdaData::read_island_row(ps, local_row);
   let target_row = read_book_row(book_data, global_row_idx)?;
   if unlikely(leg_idx >= target_row.num_legs as u32) {
      return Err(ProgramError::InvalidInstructionData);
   }
   let target_global_leg_idx = target_row.leg_start + leg_idx;
   let target_leg = read_book_leg(legs_data, target_global_leg_idx)?;
   let op_addr = read_book_operator(book_data, target_leg.operator_idx)?;
   if unlikely(!is_netting_operator_approved(config_pda, op_addr)?) {
      log!("step_verify_tree: operator not approved for netting");
      return Err(SpammError::OperatorNotNettingApproved.into());
   }
   Ok((target_global_leg_idx, target_leg))
}

/// Accounts (10):
/// 0. `authority` (signer)
/// 1. `mm_program` (readonly)
/// 2. `mm_config_pda` (readonly)
/// 3. `config_pda` (readonly) — pause-checked + approved-netting-operators list
/// 4. `mm_encumbrance_pda` (readonly)
/// 5. `mint` (readonly)
/// 6. `active_book_rows_pda` (readonly)
/// 7. `active_book_legs_pda` (readonly)
/// 8. `proof_session_pda` (writable)
/// 9. `clock_sysvar` (readonly)
///
/// Data: packed stream of `TreeOp`s parsed by [`parse_next_tree_op`].
#[inline(never)]
fn step_split_market(
   ps: &mut [u8],
   book_data: &[u8],
   legs_data: &[u8],
   config_pda: &AccountView,
   cur: &StackFrame,
   island_len: usize,
   local_row: usize,
   leg_idx: u32,
   session_ts: u64,
   mut stack_len: usize,
) -> Result<usize, ProgramError> {
   let (target_global_leg_idx, target_leg) = resolve_approved_target_leg(
      ps,
      book_data,
      legs_data,
      config_pda,
      island_len,
      local_row,
      leg_idx,
   )?;
   let Some(info) = split_market_info(
      target_leg.event_id.sport,
      target_leg.player,
      target_leg.mkt,
   ) else {
      log!("step_verify_tree: market not cleanly splittable");
      return Err(SpammError::MarketNotSplittable.into());
   };

   let mut children_buf = [StackFrame::default(); 12];
   let num_children = build_split_children(
      cur,
      island_len,
      &target_leg,
      target_global_leg_idx,
      info,
      session_ts,
      |li| unsafe { read_scaled_island_row_unchecked(ps, book_data, li) },
      |leg_i| Ok(unsafe { read_book_leg_unchecked(legs_data, leg_i) }),
      &mut children_buf,
   )?;
   if unlikely(stack_len + num_children > MAX_STACK_DEPTH) {
      return Err(SpammError::ProofStackOverflow.into());
   }
   for c in 0..num_children {
      ProofSessionPdaData::write_stack_frame(ps, stack_len, &children_buf[c])?;
      stack_len += 1;
   }
   Ok(stack_len)
}

#[inline(never)]
pub fn process_step_verify_tree(accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
   let [
      authority,
      mm_program,
      mm_config_pda,
      config_pda,
      mm_encumbrance_pda,
      mint,
      active_book_rows_pda,
      active_book_legs_pda,
      proof_session_pda,
      clock_sysvar,
   ] = accounts else {
      log!("step_verify_tree: accounts mismatch");
      return Err(ProgramError::NotEnoughAccountKeys);
   };

   if unlikely(data.is_empty()) {
      return Err(ProgramError::InvalidInstructionData);
   }

   verify_mode1_vault_accounts(
      authority,
      config_pda,
      mm_program,
      mm_config_pda,
      mm_encumbrance_pda,
      mint,
      clock_sysvar,
   )?;
   verify_active_book_rows_pda(active_book_rows_pda, mm_program, mint.address())?;
   verify_active_book_legs_pda(active_book_legs_pda, mm_program, mint.address())?;
   verify_proof_session_pda(proof_session_pda, mm_program, mint.address())?;

   let book_raw = active_book_rows_pda.try_borrow()?;
   let book_data = book_raw.as_ref();
   let legs_raw = active_book_legs_pda.try_borrow()?;
   let legs_data = legs_raw.as_ref();

   let (num_rows, leg_pool_len, num_ops) = {
      let hdr = unsafe { ActiveBookHeader::view_unchecked(&book_data[..ACTIVE_BOOK_HEADER_LEN]) };
      (
         hdr.num_rows() as usize,
         hdr.leg_pool_len() as usize,
         hdr.num_operators() as usize,
      )
   };
   if unlikely(num_ops > MAX_BOOK_OPERATORS) {
      return Err(ProgramError::InvalidAccountData);
   }
   let mut approved_op_mask = 0u32;
   for op_i in 0..num_ops {
      let op_addr = read_book_operator(book_data, op_i as u8)?;
      if is_netting_operator_approved(config_pda, op_addr)? {
         approved_op_mask |= 1u32 << op_i;
      }
   }
   let rows_needed_len = ACTIVE_BOOK_HEADER_LEN
      .checked_add(
         num_rows
            .checked_mul(BOOK_ROW_LEN)
            .ok_or(ProgramError::ArithmeticOverflow)?,
      )
      .ok_or(ProgramError::ArithmeticOverflow)?;
   let legs_needed_len = ACTIVE_BOOK_LEGS_HEADER_LEN
      .checked_add(
         leg_pool_len
            .checked_mul(BOOK_LEG_LEN)
            .ok_or(ProgramError::ArithmeticOverflow)?,
      )
      .ok_or(ProgramError::ArithmeticOverflow)?;
   if unlikely(book_data.len() < rows_needed_len || legs_data.len() < legs_needed_len) {
      return Err(ProgramError::InvalidAccountData);
   }

   let mut ps_raw = proof_session_pda.try_borrow_mut()?;
   let ps = ps_raw.as_mut();
   let (
      island_cap_c,
      island_len,
      mut stack_len,
      session_ts,
      mut leaf_eval_active,
      mut leaf_eval_next_cell,
      mut leaf_eval_local_row,
      mut leaf_eval_leg_idx,
   ) = {
      let view = ProofSessionPdaData::view_checked(ps)?;
      if unlikely(view.session_active() != 1 || view.island_active() != 1) {
         return Err(SpammError::ProofSessionMismatch.into());
      }
      if unlikely(!address_eq(authority.address(), view.payer())) {
         return Err(ProgramError::IncorrectAuthority);
      }
      (
         view.island_cap_c(),
         view.island_len() as usize,
         view.stack_len() as usize,
         view.snap_ts(),
         view.leaf_eval_active(),
         view.leaf_eval_next_cell(),
         view.leaf_eval_local_row(),
         view.leaf_eval_leg_idx(),
      )
   };

   let mut off = 0usize;

   while off < data.len() {
      if unlikely(stack_len == 0) {
         return Err(SpammError::ProofStackOverflow.into());
      }
      let cur = ProofSessionPdaData::read_stack_frame(ps, stack_len - 1);
      let op = parse_next_tree_op(data, &mut off)?;
      if !matches!(op, ParsedTreeOp::LeafGridChunk { .. }) {
         if unlikely(leaf_eval_active != 0) {
            return Err(SpammError::ProofSessionMismatch.into());
         }
         stack_len -= 1;
      }

      match op {
         ParsedTreeOp::SplitMarket { local_row, leg_idx } => {
            stack_len = step_split_market(
               ps,
               book_data,
               legs_data,
               config_pda,
               &cur,
               island_len,
               local_row,
               leg_idx,
               session_ts,
               stack_len,
            )?;
         }
         ParsedTreeOp::LeafSum => {
            let sum = eval_leaf_sum(
               &cur,
               island_len,
               session_ts,
               |li| unsafe { read_scaled_island_row_unchecked(ps, book_data, li) },
               |leg_i| Ok(unsafe { read_book_leg_unchecked(legs_data, leg_i) }),
            )?;
            if unlikely(sum > island_cap_c) {
               log!("step_verify_tree: LeafSum {} > cap {}", sum, island_cap_c);
               return Err(SpammError::ProofLeafCapExceeded.into());
            }
         }
         ParsedTreeOp::LeafCliques {
            num_groups,
            group_masks,
         } => {
            let total = eval_leaf_cliques(
               &cur,
               island_len,
               num_groups,
               &group_masks,
               session_ts,
               |li| unsafe { read_scaled_island_row_unchecked(ps, book_data, li) },
               |leg_i| Ok(unsafe { read_book_leg_unchecked(legs_data, leg_i) }),
               |op_idx| {
                  if unlikely((op_idx as usize) >= num_ops) {
                     return Err(ProgramError::InvalidAccountData);
                  }
                  Ok(((approved_op_mask >> op_idx) & 1) != 0)
               },
            )?;
            if unlikely(total > island_cap_c) {
               log!("step_verify_tree: LeafCliques {} > cap {}", total, island_cap_c);
               return Err(SpammError::ProofLeafCapExceeded.into());
            }
         }
         ParsedTreeOp::LeafEventGrid { local_row, leg_idx } => {
            let (_, target_leg) = resolve_approved_target_leg(
               ps,
               book_data,
               legs_data,
               config_pda,
               island_len,
               local_row,
               leg_idx,
            )?;
            if unlikely(
               sport_family(target_leg.event_id.sport, target_leg.period)
                  != SportFamily::ScorelineLow,
            ) {
               log!("step_verify_tree: LeafEventGrid requires ScorelineLow sport");
               return Err(SpammError::MarketNotSplittable.into());
            }
            let total = eval_leaf_event_grid(
               &cur,
               island_len,
               target_leg.operator_idx,
               &target_leg.event_id,
               target_leg.period,
               session_ts,
               |li| unsafe { read_scaled_island_row_unchecked(ps, book_data, li) },
               |leg_i| Ok(unsafe { read_book_leg_unchecked(legs_data, leg_i) }),
            )?;
            if unlikely(total > island_cap_c) {
               log!("step_verify_tree: LeafEventGrid {} > cap {}", total, island_cap_c);
               return Err(SpammError::ProofLeafCapExceeded.into());
            }
         }
         ParsedTreeOp::LeafEventStaircase { local_row, leg_idx } => {
            let (_, target_leg) = resolve_approved_target_leg(
               ps,
               book_data,
               legs_data,
               config_pda,
               island_len,
               local_row,
               leg_idx,
            )?;
            if unlikely(!matches!(
               sport_family(target_leg.event_id.sport, target_leg.period),
               SportFamily::ScorelineLow | SportFamily::ScorelineHigh
            )) {
               log!("step_verify_tree: LeafEventStaircase requires Scoreline sport");
               return Err(SpammError::MarketNotSplittable.into());
            }
            let total = eval_leaf_event_staircase(
               &cur,
               island_len,
               target_leg.operator_idx,
               &target_leg.event_id,
               target_leg.period,
               session_ts,
               |li| unsafe { read_scaled_island_row_unchecked(ps, book_data, li) },
               |leg_i| Ok(unsafe { read_book_leg_unchecked(legs_data, leg_i) }),
            )?;
            if unlikely(total > island_cap_c) {
               log!(
                  "step_verify_tree: LeafEventStaircase {} > cap {}",
                  total,
                  island_cap_c
               );
               return Err(SpammError::ProofLeafCapExceeded.into());
            }
         }
         ParsedTreeOp::LeafFightGrid { local_row, leg_idx } => {
            let (_, target_leg) = resolve_approved_target_leg(
               ps,
               book_data,
               legs_data,
               config_pda,
               island_len,
               local_row,
               leg_idx,
            )?;
            if unlikely(
               sport_family(target_leg.event_id.sport, target_leg.period) != SportFamily::Combat,
            ) {
               log!("step_verify_tree: LeafFightGrid requires Combat sport");
               return Err(SpammError::MarketNotSplittable.into());
            }
            let total = eval_leaf_fight_grid(
               &cur,
               island_len,
               target_leg.operator_idx,
               &target_leg.event_id,
               target_leg.period,
               session_ts,
               |li| unsafe { read_scaled_island_row_unchecked(ps, book_data, li) },
               |leg_i| Ok(unsafe { read_book_leg_unchecked(legs_data, leg_i) }),
            )?;
            if unlikely(total > island_cap_c) {
               log!("step_verify_tree: LeafFightGrid {} > cap {}", total, island_cap_c);
               return Err(SpammError::ProofLeafCapExceeded.into());
            }
         }
         ParsedTreeOp::LeafGridChunk {
            kind,
            local_row,
            leg_idx,
            cell_start,
            cell_end,
         } => {
            if leaf_eval_active == 0 {
               if unlikely(cell_start != 0) {
                  return Err(SpammError::ProofSessionMismatch.into());
               }
            } else if unlikely(
               leaf_eval_active != kind
                  || leaf_eval_next_cell != cell_start
                  || (leaf_eval_local_row as usize) != local_row
                  || (leaf_eval_leg_idx as u32) != leg_idx,
            ) {
               return Err(SpammError::ProofSessionMismatch.into());
            }

            let (_, target_leg) = resolve_approved_target_leg(
               ps,
               book_data,
               legs_data,
               config_pda,
               island_len,
               local_row,
               leg_idx,
            )?;
            let (chunk_peak, total_cells) = match kind {
               LEAF_CHUNK_KIND_EVENT_GRID => {
                  if unlikely(
                     sport_family(target_leg.event_id.sport, target_leg.period)
                        != SportFamily::ScorelineLow,
                  ) {
                     return Err(SpammError::MarketNotSplittable.into());
                  }
                  eval_leaf_event_grid_chunk(
                     &cur,
                     island_len,
                     target_leg.operator_idx,
                     &target_leg.event_id,
                     target_leg.period,
                     session_ts,
                     cell_start as usize,
                     cell_end as usize,
                     |li| unsafe { read_scaled_island_row_unchecked(ps, book_data, li) },
                     |leg_i| Ok(unsafe { read_book_leg_unchecked(legs_data, leg_i) }),
                  )?
               }
               LEAF_CHUNK_KIND_EVENT_STAIRCASE => {
                  if unlikely(!matches!(
                     sport_family(target_leg.event_id.sport, target_leg.period),
                     SportFamily::ScorelineLow | SportFamily::ScorelineHigh
                  )) {
                     return Err(SpammError::MarketNotSplittable.into());
                  }
                  eval_leaf_event_staircase_chunk(
                     &cur,
                     island_len,
                     target_leg.operator_idx,
                     &target_leg.event_id,
                     target_leg.period,
                     session_ts,
                     cell_start as usize,
                     cell_end as usize,
                     |li| unsafe { read_scaled_island_row_unchecked(ps, book_data, li) },
                     |leg_i| Ok(unsafe { read_book_leg_unchecked(legs_data, leg_i) }),
                  )?
               }
               LEAF_CHUNK_KIND_FIGHT_GRID => {
                  if unlikely(
                     sport_family(target_leg.event_id.sport, target_leg.period)
                        != SportFamily::Combat,
                  ) {
                     return Err(SpammError::MarketNotSplittable.into());
                  }
                  eval_leaf_fight_grid_chunk(
                     &cur,
                     island_len,
                     target_leg.operator_idx,
                     &target_leg.event_id,
                     target_leg.period,
                     session_ts,
                     cell_start as usize,
                     cell_end as usize,
                     |li| unsafe { read_scaled_island_row_unchecked(ps, book_data, li) },
                     |leg_i| Ok(unsafe { read_book_leg_unchecked(legs_data, leg_i) }),
                  )?
               }
               _ => return Err(ProgramError::InvalidInstructionData),
            };
            if unlikely(chunk_peak > island_cap_c) {
               log!("step_verify_tree: LeafGridChunk {} > cap {}", chunk_peak, island_cap_c);
               return Err(SpammError::ProofLeafCapExceeded.into());
            }
            if cell_end == total_cells {
               stack_len -= 1;
               leaf_eval_active = 0;
               leaf_eval_next_cell = 0;
               leaf_eval_local_row = 0;
               leaf_eval_leg_idx = 0;
            } else {
               leaf_eval_active = kind;
               leaf_eval_next_cell = cell_end;
               leaf_eval_local_row = local_row as u16;
               leaf_eval_leg_idx = leg_idx as u8;
            }
         }
      }
   }

   let cacheable = if stack_len == 0 {
      let mut all_full = true;
      for li in 0..island_len {
         if ProofSessionPdaData::read_island_weight(ps, li) != FRAC_WEIGHT_DENOM {
            all_full = false;
            break;
         }
      }
      u8::from(all_full)
   } else {
      0
   };

   let view = ProofSessionPdaData::view_checked_mut(ps)?;
   view.set_stack_len(stack_len as u8)?;
   view.set_leaf_eval_active(leaf_eval_active)?;
   view.set_leaf_eval_next_cell(leaf_eval_next_cell)?;
   view.set_leaf_eval_local_row(leaf_eval_local_row)?;
   view.set_leaf_eval_leg_idx(leaf_eval_leg_idx)?;
   if stack_len == 0 {
      let next_total = view
         .running_total_c()
         .checked_add(island_cap_c)
         .ok_or(ProgramError::ArithmeticOverflow)?;
      view.set_running_total_c(next_total)?;
      view.set_island_active(0)?;
      view.set_last_island_cacheable(cacheable)?;
   }

   Ok(())
}

/// Accounts (15):
/// 0. `authority` (signer)
/// 1. `payer` (writable) — `session.payer`; receives closed `ProofSessionPda` rent
/// 2. `mm_program` (readonly)
/// 3. `mm_config_pda` (writable)
/// 4. `config_pda` (readonly)
/// 5. `mm_encumbrance_pda` (writable)
/// 6. `mint` (readonly)
/// 7. `active_book_rows_pda` (writable)
/// 8. `proof_session_pda` (writable)
/// 9. `clock_sysvar` (readonly)
/// 10. `system_program` (readonly)
/// 11. `mm_info_pda` (readonly) — aggregator `["mm_info", mm_program]` PDA signer for shortfall pull
/// 12. `mm_token_account` (writable) — MM collateral ATA (owner = `mm_config_pda`, mint = `mint`)
/// 13. `mm_liability_token_account` (writable) — MM liability ATA (owner = `mm_encumbrance_pda`, mint = `mint`)
/// 14. `token_program` (readonly) — SPL Token program
/// Data: empty (verify all remaining rows and finalize) or `max_rows: u16 LE` (`0` = all remaining).
pub fn process_finalize_session(accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
   let [
      authority,
      payer,
      mm_program,
      mm_config_pda,
      config_pda,
      mm_encumbrance_pda,
      mint,
      active_book_rows_pda,
      proof_session_pda,
      clock_sysvar,
      system_program,
      mm_info_pda,
      mm_token_account,
      mm_liability_token_account,
      token_program,
   ] = accounts else {
      log!("finalize_proof_session: accounts mismatch");
      return Err(ProgramError::NotEnoughAccountKeys);
   };

   let max_rows = if data.is_empty() {
      usize::MAX
   } else if data.len() == 2 {
      let n = unsafe { read_u16_le_unchecked(data.as_ptr(), 0) } as usize;
      if n == 0 { usize::MAX } else { n }
   } else {
      return Err(ProgramError::InvalidInstructionData);
   };

   verify_system_program(system_program)?;
   verify_token_program(token_program)?;
   verify_mode1_vault_accounts(
      authority,
      config_pda,
      mm_program,
      mm_config_pda,
      mm_encumbrance_pda,
      mint,
      clock_sysvar,
   )?;
   let mm_info_bump = verify_mm_info_pda(mm_info_pda, mm_program, false)?;
   verify_vault_mm_token_account(
      true,
      mm_token_account,
      mm_config_pda,
      mm_encumbrance_pda,
      mint,
      token_program,
   )?;
   verify_vault_liability_ata(
      true,
      mm_liability_token_account,
      mm_encumbrance_pda,
      mint,
      token_program,
   )?;
   verify_active_book_rows_pda(active_book_rows_pda, mm_program, mint.address())?;
   verify_proof_session_pda(proof_session_pda, mm_program, mint.address())?;

   let now = clock_unix_timestamp_u64(clock_sysvar)?;

   let next_enc_opt = {
      let mut ps_raw = proof_session_pda.try_borrow_mut()?;
      let ps = ps_raw.as_mut();
      let (session_snap_seq, running_total_c, row_cursor) = {
         let ps_view = ProofSessionPdaData::view_checked(ps)?;
         if unlikely(
            ps_view.session_active() != 1
               || ps_view.island_active() != 0
               || ps_view.stack_len() != 0
               || ps_view.leaf_eval_active() != 0,
         ) {
            return Err(SpammError::ProofSessionMismatch.into());
         }
         if unlikely(!address_eq(payer.address(), ps_view.payer())) {
            return Err(ProgramError::InvalidAccountData);
         }
         if unlikely(!address_eq(authority.address(), ps_view.payer())) {
            return Err(ProgramError::IncorrectAuthority);
         }
         (
            ps_view.snap_seq(),
            ps_view.running_total_c(),
            ps_view.verified_row_cursor() as usize,
         )
      };

      let mut enc_raw = mm_encumbrance_pda.try_borrow_mut()?;
      let enc = MmEncumbrancePdaData::view_checked_mut(enc_raw.as_mut())?;
      let snap_seq = enc.snap_seq();
      let snap_hash: [u8; 32] = ZeroPod::own(enc.snap_log_hash());

      let mut book_raw = active_book_rows_pda.try_borrow_mut()?;
      let book_data = book_raw.as_mut();
      let num_rows = {
         let hdr =
            unsafe { ActiveBookHeader::view_unchecked(&book_data[..ACTIVE_BOOK_HEADER_LEN]) };
         let book_hash: [u8; 32] = ZeroPod::own(hdr.synced_log_hash());
         if unlikely(
            hdr.session_locked() != 1
               || hdr.synced_seq() != snap_seq
               || book_hash != snap_hash
               || session_snap_seq != snap_seq,
         ) {
            return Err(SpammError::ProofSessionMismatch.into());
         }
         hdr.num_rows() as usize
      };

      if unlikely(ProofSessionPdaData::covered_capacity_rows(ps) < num_rows) {
         return Err(ProgramError::AccountDataTooSmall);
      }
      let rows_needed_len = ACTIVE_BOOK_HEADER_LEN
         .checked_add(
            num_rows
               .checked_mul(BOOK_ROW_LEN)
               .ok_or(ProgramError::ArithmeticOverflow)?,
         )
         .ok_or(ProgramError::ArithmeticOverflow)?;
      if unlikely(book_data.len() < rows_needed_len) {
         return Err(ProgramError::InvalidAccountData);
      }
      if unlikely(row_cursor > num_rows) {
         return Err(ProgramError::InvalidAccountData);
      }

      let row_end = core::cmp::min(num_rows, row_cursor.saturating_add(max_rows));
      for row_i in row_cursor..row_end {
         // SAFETY: `rows_needed_len <= book_data.len()` and `row_i < num_rows`.
         if !unsafe { book_row_is_live_unchecked(book_data, row_i) } {
            continue;
         }
         if unlikely(ProofSessionPdaData::read_row_covered_bps(ps, row_i) < FRAC_WEIGHT_DENOM) {
            log!("finalize_proof_session: live row {} omitted or under-covered", row_i);
            return Err(SpammError::ProofCoverageIncomplete.into());
         }
      }

      if row_end < num_rows {
         let ps_view = ProofSessionPdaData::view_checked_mut(ps)?;
         ps_view.set_verified_row_cursor(row_end as u16)?;
         None
      } else {
         promote_pending_islands(book_data);
         let hdr = unsafe {
            ActiveBookHeader::view_unchecked_mut(&mut book_data[..ACTIVE_BOOK_HEADER_LEN])
         };
         hdr.set_session_locked(0)?;

         let ps_view = ProofSessionPdaData::view_checked_mut(ps)?;
         ps_view.set_session_active(0)?;
         ps_view.set_running_total_c(0)?;
         ps_view.set_verified_row_cursor(0)?;
         ps_view.set_leaf_eval_active(0)?;
         ps_view.set_leaf_eval_next_cell(0)?;
         ps_view.set_last_island_cacheable(0)?;
         ps_view.set_carried_island_mask(&[0u64; 2])?;

         // Race-free catch-up update on `MmEncumbrancePdaData` (Mode 1 bucket only; #2A tail release).
         let added_since = enc
            .cum_payout_added()
            .wrapping_sub(enc.snap_cum_payout_added());
         let paid_since = enc
            .cum_payouts_paid()
            .wrapping_sub(enc.snap_cum_payouts_paid());
         let unverified_released = enc.post_snap_unverified_loss_released();
         let candidate = running_total_c
            .checked_add(added_since)
            .ok_or(ProgramError::ArithmeticOverflow)?
            .saturating_sub(paid_since)
            .saturating_sub(unverified_released);
         let next_enc_mode1 = core::cmp::min(
            core::cmp::min(enc.encumbrance_mode1(), candidate),
            enc.open_total_payout_mode1(),
         );
         enc.set_encumbrance_mode1(next_enc_mode1)?;
         enc.set_post_snap_unverified_loss_released(0)?;
         if snap_seq > enc.verified_seq() {
            enc.set_verified_seq(snap_seq)?;
            enc.set_verified_log_hash(&snap_hash)?;
         }
         enc.set_last_verified_ts(now)?;
         Some(
            enc.encumbrance_mode0()
               .checked_add(next_enc_mode1)
               .ok_or(ProgramError::ArithmeticOverflow)?,
         )
      }
   };

   let Some(next_enc) = next_enc_opt else {
      return Ok(());
   };

   // Pull any post-rollback collateral shortfall from MM collateral ATA into liability ATA.
   pull_mm_liability_shortfall(
      next_enc,
      mm_program,
      mm_info_pda,
      mm_info_bump,
      mm_config_pda,
      mm_token_account,
      mm_liability_token_account,
      mint,
      token_program,
      system_program,
   )?;

   Ok(())
}

/// Accounts (11):
/// 0. `authority` (signer) — `session.payer`, `config.authority`, or `mm_admin`
/// 1. `payer` (writable) — `session.payer`; receives closed `ProofSessionPda` rent
/// 2. `mm_program` (readonly)
/// 3. `mm_config_pda` (writable)
/// 4. `config_pda` (readonly)
/// 5. `mm_encumbrance_pda` (readonly)
/// 6. `mint` (readonly)
/// 7. `active_book_rows_pda` (writable)
/// 8. `proof_session_pda` (writable)
/// 9. `clock_sysvar` (readonly)
/// 10. `system_program` (readonly)
pub fn process_abort_session(accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
   let [
      authority,
      payer,
      mm_program,
      mm_config_pda,
      config_pda,
      mm_encumbrance_pda,
      mint,
      active_book_rows_pda,
      proof_session_pda,
      clock_sysvar,
      system_program,
   ] = accounts else {
      log!("abort_proof_session: accounts mismatch");
      return Err(ProgramError::NotEnoughAccountKeys);
   };

   if unlikely(!data.is_empty()) {
      return Err(ProgramError::InvalidInstructionData);
   }

   verify_signer(authority)?;
   verify_config_pda(config_pda, false)?;
   verify_mm_program_executable(mm_program)?;
   verify_mint(mint, mint.address())?;
   verify_clock_sysvar(clock_sysvar)?;
   verify_system_program(system_program)?;
   if verify_mm_encumbrance_pda(mm_encumbrance_pda, mm_program, mint.address()).is_none() {
      return Err(ProgramError::InvalidAccountOwner);
   }
   verify_active_book_rows_pda(active_book_rows_pda, mm_program, mint.address())?;
   verify_proof_session_pda(proof_session_pda, mm_program, mint.address())?;

   let is_payer = {
      let ps_raw = proof_session_pda.try_borrow()?;
      let ps_view = ProofSessionPdaData::view_checked(ps_raw.as_ref())?;
      if unlikely(ps_view.session_active() != 1) {
         return Err(SpammError::ProofSessionMismatch.into());
      }
      let session_payer = ps_view.payer();
      if unlikely(!address_eq(payer.address(), session_payer)) {
         return Err(ProgramError::InvalidAccountData);
      }
      address_eq(authority.address(), session_payer)
   };

   let is_config_auth = verify_authority(authority, config_pda).is_ok();
   let is_mm_admin = verify_mm_admin(authority, mm_program, mm_config_pda).is_ok();
   if unlikely(!is_payer && !is_config_auth && !is_mm_admin) {
      return Err(ProgramError::IncorrectAuthority);
   }

   {
      let mut book_raw = active_book_rows_pda.try_borrow_mut()?;
      clear_pending_islands(book_raw.as_mut());
      let hdr =
         unsafe { ActiveBookHeader::view_unchecked_mut(&mut book_raw[..ACTIVE_BOOK_HEADER_LEN]) };
      hdr.set_session_locked(0)?;
   }
   {
      let mut ps_raw = proof_session_pda.try_borrow_mut()?;
      let ps_view = ProofSessionPdaData::view_checked_mut(ps_raw.as_mut())?;
      ps_view.set_session_active(0)?;
      ps_view.set_island_active(0)?;
      ps_view.set_stack_len(0)?;
      ps_view.set_running_total_c(0)?;
      ps_view.set_verified_row_cursor(0)?;
      ps_view.set_leaf_eval_active(0)?;
      ps_view.set_leaf_eval_next_cell(0)?;
      ps_view.set_last_island_cacheable(0)?;
      ps_view.set_carried_island_mask(&[0u64; 2])?;
   }

   Ok(())
}

/// Accounts (11):
/// 0. `payer` (writable signer) — authorized prover; pays `ProofSessionPda` rent
/// 1. `mm_program` (readonly)
/// 2. `mm_config_pda` (readonly)
/// 3. `config_pda` (readonly)
/// 4. `mm_encumbrance_pda` (readonly)
/// 5. `mint` (readonly)
/// 6. `active_book_rows_pda` (readonly)
/// 7. `proof_session_pda` (writable)
/// 8. `rent_sysvar` (readonly)
/// 9. `system_program` (readonly)
/// 10. `clock_sysvar` (readonly)
///
/// Data (4 bytes): `add_bytes: u32 LE` (`<= MAX_SINGLE_REALLOC_BYTES`).
pub fn process_grow_session(accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
   let [
      payer,
      mm_program,
      mm_config_pda,
      config_pda,
      mm_encumbrance_pda,
      mint,
      active_book_rows_pda,
      proof_session_pda,
      rent_sysvar,
      system_program,
      clock_sysvar,
   ] = accounts else {
      log!("grow_proof_session: accounts mismatch");
      return Err(ProgramError::NotEnoughAccountKeys);
   };

   if unlikely(data.len() != 4) {
      return Err(ProgramError::InvalidInstructionData);
   }
   let add_bytes = u32::from_le_bytes([data[0], data[1], data[2], data[3]]) as usize;
   if unlikely(add_bytes > MAX_SINGLE_REALLOC_BYTES) {
      return Err(ProgramError::InvalidInstructionData);
   }

   verify_rent_sysvar(rent_sysvar)?;
   verify_system_program(system_program)?;
   verify_mode1_vault_accounts(
      payer,
      config_pda,
      mm_program,
      mm_config_pda,
      mm_encumbrance_pda,
      mint,
      clock_sysvar,
   )?;
   verify_active_book_rows_pda(active_book_rows_pda, mm_program, mint.address())?;

   let max_len = proof_session_len_for_rows(MAX_BOOK_ROWS);

   if proof_session_pda.data_len() == 0 && proof_session_pda.owned_by(&SYSTEM_ID) {
      let init_len = PROOF_SESSION_BASE_LEN
         .checked_add(add_bytes)
         .ok_or(ProgramError::ArithmeticOverflow)?;
      if unlikely(init_len > MAX_SINGLE_REALLOC_BYTES || init_len > max_len) {
         return Err(ProgramError::InvalidInstructionData);
      }
      let (expected, bump) = find_proof_session_pda(mm_program.address(), mint.address());
      if unlikely(!address_eq(proof_session_pda.address(), &expected)) {
         return Err(ProgramError::InvalidSeeds);
      }
      let bump_seed = [bump];
      let seeds = [
         Seed::from(PROOF_SESSION_SEED),
         Seed::from(mm_program.address().as_ref()),
         Seed::from(mint.address().as_ref()),
         Seed::from(&bump_seed),
      ];
      create_pda_account(
         payer,
         proof_session_pda,
         get_rent(rent_sysvar, init_len as u64)?,
         init_len as u64,
         &ID,
         &[Signer::from(&seeds)],
      )?;
      let mut ps_raw = proof_session_pda.try_borrow_mut()?;
      ProofSessionPdaData::init_idle_in_place(ps_raw.as_mut(), bump, payer.address())
   } else {
      verify_proof_session_pda(proof_session_pda, mm_program, mint.address())?;
      {
         let ps_raw = proof_session_pda.try_borrow()?;
         let view = ProofSessionPdaData::view_checked(ps_raw.as_ref())?;
         if unlikely(view.session_active() != 0) {
            return Err(SpammError::ProofSessionActive.into());
         }
      }
      if add_bytes == 0 {
         return Ok(());
      }
      let new_len = proof_session_pda
         .data_len()
         .checked_add(add_bytes)
         .ok_or(ProgramError::ArithmeticOverflow)?;
      if unlikely(new_len > max_len) {
         return Err(ProgramError::InvalidInstructionData);
      }
      top_up_and_resize_pda(proof_session_pda, payer, rent_sysvar, new_len)
   }
}

/// Accounts (9):
/// 0. `authority` (signer) — `config.authority` or `mm_admin`
/// 1. `rent_recipient` (writable)
/// 2. `mm_program` (readonly)
/// 3. `mm_config_pda` (readonly)
/// 4. `config_pda` (readonly)
/// 5. `mm_encumbrance_pda` (readonly)
/// 6. `mint` (readonly)
/// 7. `proof_session_pda` (writable)
/// 8. `system_program` (readonly)
pub fn process_close_session(accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
   let [
      authority,
      rent_recipient,
      mm_program,
      mm_config_pda,
      config_pda,
      mm_encumbrance_pda,
      mint,
      proof_session_pda,
      system_program,
   ] = accounts else {
      log!("close_proof_session: accounts mismatch");
      return Err(ProgramError::NotEnoughAccountKeys);
   };

   if unlikely(!data.is_empty()) {
      return Err(ProgramError::InvalidInstructionData);
   }

   verify_signer(authority)?;
   verify_config_pda(config_pda, false)?;
   verify_mm_program_executable(mm_program)?;
   verify_mint(mint, mint.address())?;
   verify_system_program(system_program)?;
   if verify_mm_encumbrance_pda(mm_encumbrance_pda, mm_program, mint.address()).is_none() {
      return Err(ProgramError::InvalidAccountOwner);
   }
   if verify_mm_admin(authority, mm_program, mm_config_pda).is_err() {
      verify_authority(authority, config_pda)?;
   }
   verify_proof_session_pda(proof_session_pda, mm_program, mint.address())?;

   {
      let ps_raw = proof_session_pda.try_borrow()?;
      let view = ProofSessionPdaData::view_checked(ps_raw.as_ref())?;
      if unlikely(view.session_active() != 0) {
         return Err(SpammError::ProofSessionActive.into());
      }
      if unlikely(!address_eq(rent_recipient.address(), view.payer())) {
         return Err(ProgramError::IncorrectAuthority);
      }
   }

   close_pda_return_rent(proof_session_pda, rent_recipient)
}

/// Carry forward a previously proved, untouched clean island without re-running `step_verify_tree`.
///
/// Accounts (9 — identical to `start_island`):
/// 0. `authority` (signer)
/// 1. `mm_program` (readonly)
/// 2. `mm_config_pda` (readonly)
/// 3. `config_pda` (readonly)
/// 4. `mm_encumbrance_pda` (readonly)
/// 5. `mint` (readonly)
/// 6. `active_book_rows_pda` (readonly)
/// 7. `proof_session_pda` (writable)
/// 8. `clock_sysvar` (readonly)
///
/// Data: `island_id: u16 LE` + strictly ascending `row_indices: [u16 LE; live_rows]`.
#[inline(never)]
pub fn process_carry_clean_islands(accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
   let [
      authority,
      mm_program,
      mm_config_pda,
      config_pda,
      mm_encumbrance_pda,
      mint,
      active_book_rows_pda,
      proof_session_pda,
      clock_sysvar,
   ] = accounts else {
      log!("carry_clean_islands: accounts mismatch");
      return Err(ProgramError::NotEnoughAccountKeys);
   };

   if unlikely(data.len() < 4 || (data.len() & 1) != 0) {
      return Err(ProgramError::InvalidInstructionData);
   }
   let island_id = unsafe { read_u16_le_unchecked(data.as_ptr(), 0) };
   let slot = island_id as usize;
   if unlikely(slot >= MAX_CACHED_ISLANDS) {
      return Err(ProgramError::InvalidInstructionData);
   }
   let row_count = (data.len() - 2) / 2;

   verify_mode1_vault_accounts(
      authority,
      config_pda,
      mm_program,
      mm_config_pda,
      mm_encumbrance_pda,
      mint,
      clock_sysvar,
   )?;
   verify_active_book_rows_pda(active_book_rows_pda, mm_program, mint.address())?;
   verify_proof_session_pda(proof_session_pda, mm_program, mint.address())?;

   let book_raw = active_book_rows_pda.try_borrow()?;
   let book_data = book_raw.as_ref();
   let (num_rows, num_ops) = {
      let hdr = unsafe { ActiveBookHeader::view_unchecked(&book_data[..ACTIVE_BOOK_HEADER_LEN]) };
      if unlikely(hdr.session_locked() != 1) {
         return Err(SpammError::ProofSessionMismatch.into());
      }
      (hdr.num_rows() as usize, hdr.num_operators() as usize)
   };
   let cached = read_cached_island(book_data, slot)?;
   if unlikely(cached.flags != ISLAND_FLAG_VALID || cached.live_rows as usize != row_count) {
      return Err(SpammError::ProofSessionMismatch.into());
   }
   if unlikely(num_ops > MAX_BOOK_OPERATORS) {
      return Err(ProgramError::InvalidAccountData);
   }
   // Re-verify that every operator used by this cached island is still approved for netting.
   for op_idx in 0..num_ops {
      if (cached.op_mask & (1u32 << op_idx)) != 0 {
         let op_addr = read_book_operator(book_data, op_idx as u8)?;
         if unlikely(!is_netting_operator_approved(config_pda, op_addr)?) {
            return Err(SpammError::OperatorNotNettingApproved.into());
         }
      }
   }

   let rows_needed_len = ACTIVE_BOOK_HEADER_LEN
      .checked_add(
         num_rows
            .checked_mul(BOOK_ROW_LEN)
            .ok_or(ProgramError::ArithmeticOverflow)?,
      )
      .ok_or(ProgramError::ArithmeticOverflow)?;
   if unlikely(book_data.len() < rows_needed_len) {
      return Err(ProgramError::InvalidAccountData);
   }

   let mut ps_raw = proof_session_pda.try_borrow_mut()?;
   let ps = ps_raw.as_mut();
   let mut carried_mask: [u64; 2] = {
      let view = ProofSessionPdaData::view_checked(ps)?;
      if unlikely(
         view.session_active() != 1
            || view.island_active() != 0
            || view.stack_len() != 0
            || view.verified_row_cursor() != 0,
      ) {
         return Err(SpammError::ProofSessionMismatch.into());
      }
      if unlikely(!address_eq(authority.address(), view.payer())) {
         return Err(ProgramError::IncorrectAuthority);
      }
      ZeroPod::own(view.carried_island_mask())
   };
   let word = slot >> 6;
   let bit = 1u64 << (slot & 63);
   if unlikely((carried_mask[word] & bit) != 0) {
      return Err(SpammError::ProofSessionMismatch.into());
   }
   if unlikely(ProofSessionPdaData::covered_capacity_rows(ps) < num_rows) {
      return Err(ProgramError::AccountDataTooSmall);
   }

   let actual_rows_hash = sha256_parts(&[&data[2..]]);
   if unlikely(actual_rows_hash != cached.rows_hash) {
      log!("carry_clean_islands: row_indices hash mismatch");
      return Err(SpammError::ProofSessionMismatch.into());
   }

   let mut prev_row_idx = 0usize;
   for i in 0..row_count {
      let row_idx = unsafe { read_u16_le_unchecked(data.as_ptr(), 2 + i * 2) as usize };
      if unlikely(row_idx >= num_rows || (i > 0 && row_idx <= prev_row_idx)) {
         return Err(ProgramError::InvalidInstructionData);
      }
      prev_row_idx = row_idx;
      let row = unsafe { read_book_row_unchecked(book_data, row_idx) };
      if unlikely((row.stake | row.reserved_profit) == 0 || row.island_id != island_id) {
         return Err(SpammError::ProofSessionMismatch.into());
      }
      ProofSessionPdaData::add_row_covered_bps(ps, row_idx, FRAC_WEIGHT_DENOM);
   }

   carried_mask[word] |= bit;
   let view = ProofSessionPdaData::view_checked_mut(ps)?;
   let next_total = view
      .running_total_c()
      .checked_add(cached.cap_c)
      .ok_or(ProgramError::ArithmeticOverflow)?;
   view.set_running_total_c(next_total)?;
   view.set_carried_island_mask(&carried_mask)?;
   view.set_last_island_cacheable(0)?;
   Ok(())
}

/// Cache the just-completed full-weight island into `ActiveBookHeader.cached_islands` as `PENDING`
/// (promoted to `VALID` on `finalize_proof_session`, cleared on `abort_proof_session`).
///
/// Accounts (10 — same as `step_verify_tree`, with `active_book_rows_pda` writable):
/// 0. `authority` (signer)
/// 1. `mm_program` (readonly)
/// 2. `mm_config_pda` (readonly)
/// 3. `config_pda` (readonly)
/// 4. `mm_encumbrance_pda` (readonly)
/// 5. `mint` (readonly)
/// 6. `active_book_rows_pda` (writable)
/// 7. `active_book_legs_pda` (readonly)
/// 8. `proof_session_pda` (writable)
/// 9. `clock_sysvar` (readonly)
///
/// Data: empty (auto-pick first free `!VALID || DIRTY` slot) or `slot: u16 LE`.
#[inline(never)]
pub fn process_cache_last_island(accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
   let [
      authority,
      mm_program,
      mm_config_pda,
      config_pda,
      mm_encumbrance_pda,
      mint,
      active_book_rows_pda,
      active_book_legs_pda,
      proof_session_pda,
      clock_sysvar,
   ] = accounts else {
      log!("cache_last_island: accounts mismatch");
      return Err(ProgramError::NotEnoughAccountKeys);
   };

   let requested_slot = if data.is_empty() {
      None
   } else if data.len() == 2 {
      let s = unsafe { read_u16_le_unchecked(data.as_ptr(), 0) } as usize;
      if unlikely(s >= MAX_CACHED_ISLANDS) {
         return Err(ProgramError::InvalidInstructionData);
      }
      Some(s)
   } else {
      return Err(ProgramError::InvalidInstructionData);
   };

   verify_mode1_vault_accounts(
      authority,
      config_pda,
      mm_program,
      mm_config_pda,
      mm_encumbrance_pda,
      mint,
      clock_sysvar,
   )?;
   verify_active_book_rows_pda(active_book_rows_pda, mm_program, mint.address())?;
   verify_active_book_legs_pda(active_book_legs_pda, mm_program, mint.address())?;
   verify_proof_session_pda(proof_session_pda, mm_program, mint.address())?;

   let mut ps_raw = proof_session_pda.try_borrow_mut()?;
   let ps = ps_raw.as_mut();
   let (island_cap_c, island_len) = {
      let view = ProofSessionPdaData::view_checked(ps)?;
      if unlikely(
         view.session_active() != 1
            || view.island_active() != 0
            || view.stack_len() != 0
            || view.verified_row_cursor() != 0
            || view.last_island_cacheable() != 1,
      ) {
         return Err(SpammError::ProofSessionMismatch.into());
      }
      if unlikely(!address_eq(authority.address(), view.payer())) {
         return Err(ProgramError::IncorrectAuthority);
      }
      (view.island_cap_c(), view.island_len() as usize)
   };

   let mut book_raw = active_book_rows_pda.try_borrow_mut()?;
   let book_data = book_raw.as_mut();
   let legs_raw = active_book_legs_pda.try_borrow()?;
   let legs_data = legs_raw.as_ref();

   let num_rows = {
      let hdr = unsafe { ActiveBookHeader::view_unchecked(&book_data[..ACTIVE_BOOK_HEADER_LEN]) };
      if unlikely(hdr.session_locked() != 1) {
         return Err(SpammError::ProofSessionMismatch.into());
      }
      hdr.num_rows() as usize
   };

   let slot = match requested_slot {
      Some(s) => {
         let cur = read_cached_island(book_data, s)?;
         let is_protected = (cur.flags == ISLAND_FLAG_VALID) || (cur.flags & ISLAND_FLAG_PENDING) != 0;
         if unlikely(is_protected) {
            return Err(SpammError::ProofSessionActive.into());
         }
         s
      }
      None => {
         let mut found = None;
         for s in 0..MAX_CACHED_ISLANDS {
            let cur = read_cached_island(book_data, s)?;
            if (cur.flags == 0 || (cur.flags & ISLAND_FLAG_DIRTY) != 0)
               && (cur.flags & ISLAND_FLAG_PENDING) == 0
            {
               found = Some(s);
               break;
            }
         }
         found.ok_or(ProgramError::AccountDataTooSmall)?
      }
   };

   if unlikely(island_len == 0 || island_len > MAX_ISLAND_ROWS) {
      return Err(ProgramError::InvalidAccountData);
   }
   let mut sorted_rows = [0u16; MAX_ISLAND_ROWS];
   let mut is_sorted = true;
   let mut op_mask = 0u32;
   for li in 0..island_len {
      let row_idx = ProofSessionPdaData::read_island_row(ps, li);
      if unlikely(row_idx >= num_rows) {
         return Err(ProgramError::InvalidAccountData);
      }
      let row_u16 = row_idx as u16;
      if li > 0 && row_u16 <= sorted_rows[li - 1] {
         is_sorted = false;
      }
      sorted_rows[li] = row_u16;
      let mut row = read_book_row(book_data, row_idx)?;
      if row.island_id != NO_ISLAND_ID && row.island_id != slot as u16 {
         mark_cached_island_dirty(book_data, row.island_id);
      }
      for l in 0..(row.num_legs as u32) {
         let leg = read_book_leg(legs_data, row.leg_start + l)?;
         if (leg.operator_idx as usize) < MAX_BOOK_OPERATORS {
            op_mask |= 1u32 << (leg.operator_idx as u32);
         }
      }
      row.island_id = slot as u16;
      write_book_row(book_data, row_idx, &row)?;
   }
   if !is_sorted {
      for i in 1..island_len {
         let key = sorted_rows[i];
         let mut j = i;
         while j > 0 && sorted_rows[j - 1] > key {
            sorted_rows[j] = sorted_rows[j - 1];
            j -= 1;
         }
         sorted_rows[j] = key;
      }
   }
   let mut rows_le = [0u8; MAX_ISLAND_ROWS * 2];
   for i in 0..island_len {
      let b = sorted_rows[i].to_le_bytes();
      rows_le[i * 2] = b[0];
      rows_le[i * 2 + 1] = b[1];
   }
   let rows_hash = sha256_parts(&[&rows_le[..island_len * 2]]);

   let entry = CachedIsland {
      cap_c: island_cap_c,
      op_mask,
      live_rows: island_len as u16,
      flags: ISLAND_FLAG_PENDING,
      _pad: 0,
      rows_hash,
   };
   write_cached_island(book_data, slot, &entry)?;

   let view = ProofSessionPdaData::view_checked_mut(ps)?;
   view.set_last_island_cacheable(0)?;
   Ok(())
}
