//! Atomic multi-tx Mode 1 delta staging instructions:
//! - `stage_log_delta` (disc `147`): append & hash-verify `DeltaOp` chunks in `DeltaStagePda`
//!   without mutating `ActiveBookRowsPda`. Sets `committed = 1` once `staged_log_hash == snap_log_hash`.
//! - `commit_staged_deltas` (disc `148`): apply verified ops from `DeltaStagePda` into
//!   `ActiveBookRowsPda` + `ActiveBookLegsPda` across 1+ txs, closing `DeltaStagePda` when done.
//! - `abort_delta_stage` (disc `149`): close an unapplied `DeltaStagePda` (`apply_off == 0`)
//!   and refund rent to `payer` without ever touching `ActiveBookRowsPda`.
//!
//! Note: On-chain staging validates hashes and operator limits without tracking per-row token
//! balances. Provers must maintain unique `tth -> row_idx` mappings and validate balances locally
//! before staging.

use pinocchio::{
   AccountView, ProgramResult, address::address_eq, cpi::{Seed, Signer},
   error::ProgramError, hint::unlikely,
};
use pinocchio_log::log;
use pinocchio_system::ID as SYSTEM_ID;
use zeropod::{Layout, ZeroPod};

use crate::{
   ID,
   constants::{ADDRESS_LEN, MAX_RFQ_PARLAY_LEGS},
   errors::SpammError,
   helpers::{
      close_pda_return_rent, create_pda_account, find_active_book_rows_pda, find_delta_stage_pda,
      get_portfolio_mode, get_rent, top_up_and_resize_pda, verify_active_book_legs_pda,
      verify_active_book_rows_pda, verify_delta_stage_pda, verify_mode1_vault_accounts,
      verify_rent_sysvar, verify_system_program,
   },
   instructions::portfolio::snapshot_and_delta::{BookDeltaCursor, apply_staged_delta_op},
   readers::{read_address_ref_unchecked, read_u16_le_unchecked},
   state::{
      ACTIVE_BOOK_HEADER_LEN, ActiveBookHeader, BOOK_LOCK_DELTA_COMMIT, BOOK_LOCK_UNLOCKED,
      BookLeg, DELTA_ADD_NEW_LEG_WIRE_LEN, DELTA_STAGE_DISCRIMINATOR, DELTA_STAGE_HEADER_LEN,
      DELTA_STAGE_SEED, DeltaAddNewLegWire, DeltaStageHeader, EventId, LOG_OP_ADD, LOG_OP_REMOVE,
      MAX_BOOK_OPERATORS, MAX_BOOK_ROWS, MAX_SINGLE_REALLOC_BYTES, MmEncumbrancePdaData,
      ParsedDeltaOp, compute_ticket_type_hash_from_legs_with, fold_log_hash,
      fold_rollback_log_hash, is_mode1_enabled, parse_next_delta_op, read_book_operator,
      read_book_row,
   },
};

pub const STAGE_LOG_DELTA_IX_DISCRIMINATOR: u8 = 147;
pub const COMMIT_STAGED_DELTAS_IX_DISCRIMINATOR: u8 = 148;
pub const ABORT_DELTA_STAGE_IX_DISCRIMINATOR: u8 = 149;

#[inline(always)]
fn compute_staged_add_new_tth(
   kind: u8,
   num_legs: usize,
   legs_slice: &[u8],
) -> Result<[u8; 32], ProgramError> {
   compute_ticket_type_hash_from_legs_with(kind, num_legs, |l| {
      let l_off = l * DELTA_ADD_NEW_LEG_WIRE_LEN;
      // SAFETY: caller verified `legs_slice.len() == num_legs * DELTA_ADD_NEW_LEG_WIRE_LEN`.
      let lw = unsafe {
         DeltaAddNewLegWire::view_unchecked(&legs_slice[l_off..l_off + DELTA_ADD_NEW_LEG_WIRE_LEN])
      };
      Ok((
         EventId::own(lw.event_id()),
         lw.player(),
         lw.mkt(),
         lw.period(),
         lw.operator(),
         lw.side(),
         lw.rollback_deadline(),
         lw.odds_scaled(),
      ))
   })
}

const STAGED_TTH_LEN: usize = 32;
const STAGE_NUM_OPERATORS_OFFSET: usize =
   DELTA_STAGE_HEADER_LEN - MAX_BOOK_OPERATORS * ADDRESS_LEN - 1;
const STAGE_OPERATORS_OFFSET: usize = STAGE_NUM_OPERATORS_OFFSET + 1;

/// Incrementally record operators from one newly staged `AddNew` / `RollbackNew` op directly in
/// `DeltaStageHeader` so operator-cap enforcement is O(chunk_legs) with zero stack allocation.
fn stage_record_leg_operators(
   hdr_bytes: &mut [u8],
   num_legs: usize,
   legs_bytes: &[u8],
) -> ProgramResult {
   let mut num_ops = hdr_bytes[STAGE_NUM_OPERATORS_OFFSET] as usize;
   if unlikely(num_ops > MAX_BOOK_OPERATORS) {
      return Err(ProgramError::InvalidAccountData);
   }
   for l in 0..num_legs {
      let l_off = l * DELTA_ADD_NEW_LEG_WIRE_LEN;
      let lw = unsafe {
         DeltaAddNewLegWire::view_unchecked(&legs_bytes[l_off..l_off + DELTA_ADD_NEW_LEG_WIRE_LEN])
      };
      let op = lw.operator();
      let mut found = false;
      for i in 0..num_ops {
         let off = STAGE_OPERATORS_OFFSET + i * ADDRESS_LEN;
         let stored = unsafe { read_address_ref_unchecked(hdr_bytes.as_ptr(), off) };
         if address_eq(stored, op) {
            found = true;
            break;
         }
      }
      if !found {
         if unlikely(num_ops >= MAX_BOOK_OPERATORS) {
            return Err(ProgramError::AccountDataTooSmall);
         }
         let off = STAGE_OPERATORS_OFFSET + num_ops * ADDRESS_LEN;
         hdr_bytes[off..off + ADDRESS_LEN].copy_from_slice(op.as_ref());
         num_ops += 1;
      }
   }
   hdr_bytes[STAGE_NUM_OPERATORS_OFFSET] = num_ops as u8;
   Ok(())
}

fn count_add_new_ops(data: &[u8]) -> Result<usize, ProgramError> {
   let mut off = 0usize;
   let mut count = 0usize;
   while off < data.len() {
      match parse_next_delta_op(data, &mut off)? {
         ParsedDeltaOp::AddNew { .. } | ParsedDeltaOp::RollbackNew { .. } => count += 1,
         ParsedDeltaOp::AddExisting { .. }
         | ParsedDeltaOp::Remove { .. }
         | ParsedDeltaOp::RollbackExisting { .. } => {}
      }
   }
   Ok(count)
}

#[inline]
fn read_row_tth(
   book_data: &[u8],
   table_bytes: &[u8],
   base_num_rows: usize,
   row_idx: usize,
) -> Result<[u8; 32], ProgramError> {
   if row_idx < base_num_rows {
      Ok(read_book_row(book_data, row_idx)?.ticket_type_hash)
   } else {
      Ok(read_staged_tth(table_bytes, row_idx - base_num_rows))
   }
}

#[inline]
fn read_staged_tth(table: &[u8], idx: usize) -> [u8; 32] {
   let off = idx * STAGED_TTH_LEN;
   let mut tth = [0u8; 32];
   tth.copy_from_slice(&table[off..off + STAGED_TTH_LEN]);
   tth
}

#[inline]
fn write_staged_tth(table: &mut [u8], idx: usize, tth: &[u8; 32]) {
   let off = idx * STAGED_TTH_LEN;
   table[off..off + STAGED_TTH_LEN].copy_from_slice(tth);
}

/// Accounts (11):
/// 0. `payer` (writable signer) — `mm_admin` or `config.authority`; pays `DeltaStagePda` rent
/// 1. `mm_program` (readonly)
/// 2. `mm_config_pda` (readonly)
/// 3. `config_pda` (readonly)
/// 4. `mm_encumbrance_pda` (readonly)
/// 5. `mint` (readonly)
/// 6. `active_book_rows_pda` (readonly) — never mutated during staging
/// 7. `delta_stage_pda` (writable)
/// 8. `rent_sysvar` (readonly)
/// 9. `system_program` (readonly)
/// 10. `clock_sysvar` (readonly)
///
/// Data: packed stream of `DeltaOp`s (`1..=MAX_SINGLE_REALLOC_BYTES`).
#[inline(never)]
pub fn process_stage_delta(accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
   let [
      payer,
      mm_program,
      mm_config_pda,
      config_pda,
      mm_encumbrance_pda,
      mint,
      active_book_rows_pda,
      delta_stage_pda,
      rent_sysvar,
      system_program,
      clock_sysvar,
   ] = accounts else {
      log!("stage_log_delta: accounts mismatch");
      return Err(ProgramError::NotEnoughAccountKeys);
   };

   if unlikely(data.is_empty() || data.len() > MAX_SINGLE_REALLOC_BYTES) {
      return Err(ProgramError::InvalidInstructionData);
   }
   let added_new_rows = count_add_new_ops(data)?;
   let extra_bytes = data
      .len()
      .checked_add(
         added_new_rows
            .checked_mul(STAGED_TTH_LEN)
            .ok_or(ProgramError::ArithmeticOverflow)?,
      )
      .ok_or(ProgramError::ArithmeticOverflow)?;
   if unlikely(extra_bytes > MAX_SINGLE_REALLOC_BYTES) {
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
   if unlikely(!is_mode1_enabled(get_portfolio_mode(mm_encumbrance_pda)?)) {
      return Err(SpammError::PortfolioModeMismatch.into());
   }
   verify_active_book_rows_pda(active_book_rows_pda, mm_program, mint.address())?;

   let (book_seq, book_hash, book_num_rows) = {
      let book_raw = active_book_rows_pda.try_borrow()?;
      let hdr = unsafe { ActiveBookHeader::view_unchecked(&book_raw[..ACTIVE_BOOK_HEADER_LEN]) };
      if unlikely(hdr.session_locked() != BOOK_LOCK_UNLOCKED) {
         return Err(SpammError::ProofSessionActive.into());
      }
      (
         hdr.synced_seq(),
         ZeroPod::own(hdr.synced_log_hash()),
         hdr.num_rows(),
      )
   };

   if delta_stage_pda.data_len() == 0 && delta_stage_pda.owned_by(&SYSTEM_ID) {
      let (expected, bump) = find_delta_stage_pda(mm_program.address(), mint.address());
      if unlikely(!address_eq(delta_stage_pda.address(), &expected)) {
         return Err(ProgramError::InvalidSeeds);
      }
      let init_len = DELTA_STAGE_HEADER_LEN
         .checked_add(extra_bytes)
         .ok_or(ProgramError::ArithmeticOverflow)?;
      if unlikely(init_len > MAX_SINGLE_REALLOC_BYTES) {
         return Err(ProgramError::InvalidInstructionData);
      }
      let bump_seed = [bump];
      let seeds = [
         Seed::from(DELTA_STAGE_SEED),
         Seed::from(mm_program.address().as_ref()),
         Seed::from(mint.address().as_ref()),
         Seed::from(&bump_seed),
      ];
      create_pda_account(
         payer,
         delta_stage_pda,
         get_rent(rent_sysvar, init_len as u64)?,
         init_len as u64,
         &ID,
         &[Signer::from(&seeds)],
      )?;
      let mut raw = delta_stage_pda.try_borrow_mut()?;
      let stage_hdr_bytes = raw.as_mut();
      let hdr = DeltaStageHeader::view_checked_mut(stage_hdr_bytes)?;
      hdr.set_discriminator(DELTA_STAGE_DISCRIMINATOR)?;
      hdr.set_bump(bump)?;
      hdr.set_payer(*payer.address())?;
      hdr.set_base_seq(book_seq)?;
      hdr.set_base_log_hash(&book_hash)?;
      hdr.set_base_num_rows(book_num_rows)?;
      hdr.set_staged_seq(book_seq)?;
      hdr.set_staged_log_hash(&book_hash)?;
      hdr.set_staged_num_rows(book_num_rows)?;
      hdr.set_committed(0)?;
      hdr.set_apply_off(0)?;
      hdr.set_ops_len(0)?;
      let book_raw = active_book_rows_pda.try_borrow()?;
      let book_hdr =
         unsafe { ActiveBookHeader::view_unchecked(&book_raw[..ACTIVE_BOOK_HEADER_LEN]) };
      let init_num_ops = book_hdr.num_operators() as usize;
      if unlikely(init_num_ops > MAX_BOOK_OPERATORS) {
         return Err(ProgramError::InvalidAccountData);
      }
      stage_hdr_bytes[STAGE_NUM_OPERATORS_OFFSET] = init_num_ops as u8;
      for i in 0..init_num_ops {
         let op = read_book_operator(&book_raw, i as u8)?;
         let off = STAGE_OPERATORS_OFFSET + i * ADDRESS_LEN;
         stage_hdr_bytes[off..off + ADDRESS_LEN].copy_from_slice(op.as_ref());
      }
   } else {
      verify_delta_stage_pda(delta_stage_pda, mm_program, mint.address())?;
      {
         let raw = delta_stage_pda.try_borrow()?;
         let hdr = DeltaStageHeader::view_checked(raw.as_ref())?;
         if unlikely(hdr.committed() != 0) {
            return Err(SpammError::ProofSessionActive.into());
         }
         if unlikely(!address_eq(payer.address(), hdr.payer())) {
            return Err(ProgramError::IncorrectAuthority);
         }
         let base_hash: [u8; 32] = ZeroPod::own(hdr.base_log_hash());
         if unlikely(
            hdr.base_seq() != book_seq
               || base_hash != book_hash
               || hdr.base_num_rows() != book_num_rows,
         ) {
            return Err(SpammError::ProofSessionMismatch.into());
         }
      }
      let new_len = delta_stage_pda
         .data_len()
         .checked_add(extra_bytes)
         .ok_or(ProgramError::ArithmeticOverflow)?;
      top_up_and_resize_pda(delta_stage_pda, payer, rent_sysvar, new_len)?;
   }

   let book_raw = active_book_rows_pda.try_borrow()?;
   let book_data = book_raw.as_ref();
   let mut stage_raw = delta_stage_pda.try_borrow_mut()?;
   let stage_data = stage_raw.as_mut();

   let (base_num_rows, mut staged_seq, mut staged_hash, mut staged_num_rows, old_ops_len) = {
      let hdr = DeltaStageHeader::view_checked(stage_data)?;
      (
         hdr.base_num_rows() as usize,
         hdr.staged_seq(),
         ZeroPod::own(hdr.staged_log_hash()),
         hdr.staged_num_rows() as usize,
         hdr.ops_len() as usize,
      )
   };

   let old_new_rows = staged_num_rows.saturating_sub(base_num_rows);
   let old_table_start = DELTA_STAGE_HEADER_LEN + old_ops_len;
   let old_table_len = old_new_rows * STAGED_TTH_LEN;
   let new_table_start = old_table_start
      .checked_add(data.len())
      .ok_or(ProgramError::ArithmeticOverflow)?;
   let new_table_end = new_table_start
      .checked_add((old_new_rows + added_new_rows) * STAGED_TTH_LEN)
      .ok_or(ProgramError::ArithmeticOverflow)?;
   if unlikely(new_table_end > stage_data.len()) {
      return Err(ProgramError::AccountDataTooSmall);
   }
   if old_table_len > 0 {
      stage_data.copy_within(old_table_start..old_table_start + old_table_len, new_table_start);
   }
   stage_data[old_table_start..new_table_start].copy_from_slice(data);

   let new_ops_len = new_table_start - DELTA_STAGE_HEADER_LEN;
   let (hdr_bytes, rest) = stage_data.split_at_mut(DELTA_STAGE_HEADER_LEN);
   let (all_ops, table_bytes) = rest.split_at_mut(new_ops_len);
   let mut off = old_ops_len;
   while off < all_ops.len() {
      match parse_next_delta_op(all_ops, &mut off)? {
         ParsedDeltaOp::AddExisting {
            row_idx,
            stake: add_stake,
            reserved_profit: add_profit,
         } => {
            if unlikely(row_idx >= staged_num_rows) {
               return Err(ProgramError::InvalidInstructionData);
            }
            let tth = read_row_tth(book_data, table_bytes, base_num_rows, row_idx)?;
            staged_hash = fold_log_hash(&staged_hash, LOG_OP_ADD, &tth, add_stake, add_profit);
         }
         ParsedDeltaOp::AddNew {
            kind,
            stake,
            reserved_profit,
            num_legs,
            legs_bytes,
         } => {
            if unlikely(staged_num_rows >= MAX_BOOK_ROWS) {
               return Err(ProgramError::AccountDataTooSmall);
            }
            stage_record_leg_operators(hdr_bytes, num_legs, legs_bytes)?;
            let tth = compute_staged_add_new_tth(kind, num_legs, legs_bytes)?;
            write_staged_tth(table_bytes, staged_num_rows - base_num_rows, &tth);
            staged_num_rows += 1;
            staged_hash = fold_log_hash(&staged_hash, LOG_OP_ADD, &tth, stake, reserved_profit);
         }
         ParsedDeltaOp::Remove {
            row_idx,
            stake: rem_stake,
            reserved_profit: rem_profit,
         } => {
            if unlikely(row_idx >= staged_num_rows) {
               return Err(ProgramError::InvalidInstructionData);
            }
            let tth = read_row_tth(book_data, table_bytes, base_num_rows, row_idx)?;
            staged_hash =
               fold_log_hash(&staged_hash, LOG_OP_REMOVE, &tth, rem_stake, rem_profit);
         }
         ParsedDeltaOp::RollbackExisting {
            from_row_idx: old_row_idx,
            to_row_idx: new_row_idx,
            stake,
            reserved_profit,
         } => {
            if unlikely(old_row_idx >= staged_num_rows || new_row_idx >= staged_num_rows) {
               return Err(ProgramError::InvalidInstructionData);
            }
            let old_tth = read_row_tth(book_data, table_bytes, base_num_rows, old_row_idx)?;
            let new_tth = read_row_tth(book_data, table_bytes, base_num_rows, new_row_idx)?;
            if unlikely(old_tth == new_tth) {
               return Err(ProgramError::InvalidInstructionData);
            }
            staged_hash =
               fold_rollback_log_hash(&staged_hash, &old_tth, &new_tth, stake, reserved_profit);
         }
         ParsedDeltaOp::RollbackNew {
            from_row_idx: old_row_idx,
            kind,
            stake,
            reserved_profit,
            num_legs,
            legs_bytes,
         } => {
            if unlikely(old_row_idx >= staged_num_rows) {
               return Err(ProgramError::InvalidInstructionData);
            }
            if unlikely(staged_num_rows >= MAX_BOOK_ROWS) {
               return Err(ProgramError::AccountDataTooSmall);
            }
            stage_record_leg_operators(hdr_bytes, num_legs, legs_bytes)?;
            let old_tth = read_row_tth(book_data, table_bytes, base_num_rows, old_row_idx)?;
            let new_tth = compute_staged_add_new_tth(kind, num_legs, legs_bytes)?;
            if unlikely(new_tth == old_tth) {
               return Err(ProgramError::InvalidInstructionData);
            }
            write_staged_tth(table_bytes, staged_num_rows - base_num_rows, &new_tth);
            staged_num_rows += 1;
            staged_hash =
               fold_rollback_log_hash(&staged_hash, &old_tth, &new_tth, stake, reserved_profit);
         }
      }
      staged_seq = staged_seq
         .checked_add(1)
         .ok_or(ProgramError::ArithmeticOverflow)?;
   }

   let is_committed = {
      let enc_raw = mm_encumbrance_pda.try_borrow()?;
      let enc = MmEncumbrancePdaData::view_checked(enc_raw.as_ref())?;
      let snap_hash: [u8; 32] = ZeroPod::own(enc.snap_log_hash());
      u8::from(staged_seq == enc.snap_seq() && staged_hash == snap_hash)
   };

   let hdr = DeltaStageHeader::view_checked_mut(stage_data)?;
   hdr.set_staged_seq(staged_seq)?;
   hdr.set_staged_log_hash(&staged_hash)?;
   hdr.set_staged_num_rows(staged_num_rows as u16)?;
   hdr.set_ops_len(new_ops_len as u32)?;
   hdr.set_committed(is_committed)?;
   Ok(())
}

/// Accounts (11):
/// 0. `authority` (signer) — `mm_admin` or `config.authority`
/// 1. `payer` (writable) — `stage.payer`; receives `DeltaStagePda` rent when commit finishes
/// 2. `mm_program` (readonly)
/// 3. `mm_config_pda` (readonly)
/// 4. `config_pda` (readonly)
/// 5. `mm_encumbrance_pda` (readonly)
/// 6. `mint` (readonly)
/// 7. `active_book_rows_pda` (writable)
/// 8. `active_book_legs_pda` (writable)
/// 9. `delta_stage_pda` (writable)
/// 10. `clock_sysvar` (readonly)
///
/// Data: empty (apply all remaining ops) or `max_ops: u16 LE` (`0` = all remaining).
#[inline(never)]
pub fn process_commit_staged_deltas(accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
   let [
      authority,
      payer,
      mm_program,
      mm_config_pda,
      config_pda,
      mm_encumbrance_pda,
      mint,
      active_book_rows_pda,
      active_book_legs_pda,
      delta_stage_pda,
      clock_sysvar,
   ] = accounts else {
      log!("commit_staged_deltas: accounts mismatch");
      return Err(ProgramError::NotEnoughAccountKeys);
   };

   let max_ops = if data.is_empty() {
      usize::MAX
   } else if data.len() == 2 {
      let n = unsafe { read_u16_le_unchecked(data.as_ptr(), 0) } as usize;
      if n == 0 { usize::MAX } else { n }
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
   if unlikely(!is_mode1_enabled(get_portfolio_mode(mm_encumbrance_pda)?)) {
      return Err(SpammError::PortfolioModeMismatch.into());
   }
   verify_active_book_rows_pda(active_book_rows_pda, mm_program, mint.address())?;
   verify_active_book_legs_pda(active_book_legs_pda, mm_program, mint.address())?;
   verify_delta_stage_pda(delta_stage_pda, mm_program, mint.address())?;

   let finished = {
      let mut stage_raw = delta_stage_pda.try_borrow_mut()?;
      let stage_data = stage_raw.as_mut();
      let (
         base_seq,
         base_hash,
         base_num_rows,
         staged_seq,
         staged_hash,
         mut apply_off,
         ops_len,
      ): (u64, [u8; 32], u16, u64, [u8; 32], usize, usize) = {
         let sh = DeltaStageHeader::view_checked(stage_data)?;
         if unlikely(sh.committed() != 1) {
            return Err(SpammError::ProofLogHashMismatch.into());
         }
         if unlikely(!address_eq(payer.address(), sh.payer())) {
            return Err(ProgramError::InvalidAccountData);
         }
         (
            sh.base_seq(),
            ZeroPod::own(sh.base_log_hash()),
            sh.base_num_rows(),
            sh.staged_seq(),
            ZeroPod::own(sh.staged_log_hash()),
            sh.apply_off() as usize,
            sh.ops_len() as usize,
         )
      };

      if unlikely(DELTA_STAGE_HEADER_LEN + ops_len > stage_data.len() || apply_off > ops_len) {
         return Err(ProgramError::InvalidAccountData);
      }

      let mut rows_raw = active_book_rows_pda.try_borrow_mut()?;
      let rows_data = rows_raw.as_mut();
      let mut legs_raw = active_book_legs_pda.try_borrow_mut()?;
      let legs_data = legs_raw.as_mut();

      let mut cur = {
         let hdr =
            unsafe { ActiveBookHeader::view_unchecked(&rows_data[..ACTIVE_BOOK_HEADER_LEN]) };
         let book_hash: [u8; 32] = ZeroPod::own(hdr.synced_log_hash());
         if apply_off == 0 {
            if unlikely(
               hdr.session_locked() != BOOK_LOCK_UNLOCKED
                  || hdr.synced_seq() != base_seq
                  || book_hash != base_hash
                  || hdr.num_rows() != base_num_rows,
            ) {
               return Err(SpammError::ProofSessionMismatch.into());
            }
         } else if unlikely(hdr.session_locked() != BOOK_LOCK_DELTA_COMMIT) {
            return Err(SpammError::ProofSessionMismatch.into());
         }
         BookDeltaCursor {
            synced_seq: hdr.synced_seq(),
            synced_hash: book_hash,
            num_rows: hdr.num_rows() as usize,
            live_rows: hdr.live_rows() as usize,
            leg_pool_len: hdr.leg_pool_len(),
         }
      };

      let ops_slice = &stage_data[DELTA_STAGE_HEADER_LEN..DELTA_STAGE_HEADER_LEN + ops_len];
      let staged_tth_table = &stage_data[DELTA_STAGE_HEADER_LEN + ops_len..];
      let mut legs_scratch = [BookLeg::ZERO; MAX_RFQ_PARLAY_LEGS];
      let mut applied = 0usize;
      while apply_off < ops_len && applied < max_ops {
         apply_staged_delta_op(
            ops_slice,
            &mut apply_off,
            rows_data,
            legs_data,
            staged_tth_table,
            base_num_rows as usize,
            &mut cur,
            &mut legs_scratch,
         )?;
         applied += 1;
      }

      let done = apply_off == ops_len;
      if done {
         if unlikely(cur.synced_seq != staged_seq) {
            return Err(SpammError::ProofLogHashMismatch.into());
         }
         cur.synced_hash = staged_hash;
      }

      let hdr =
         unsafe { ActiveBookHeader::view_unchecked_mut(&mut rows_data[..ACTIVE_BOOK_HEADER_LEN]) };
      hdr.set_synced_seq(cur.synced_seq)?;
      hdr.set_synced_log_hash(&cur.synced_hash)?;
      hdr.set_num_rows(cur.num_rows as u16)?;
      hdr.set_live_rows(cur.live_rows as u16)?;
      hdr.set_leg_pool_len(cur.leg_pool_len)?;
      hdr.set_session_locked(if done {
         BOOK_LOCK_UNLOCKED
      } else {
         BOOK_LOCK_DELTA_COMMIT
      })?;

      if !done {
         let sh = DeltaStageHeader::view_checked_mut(stage_data)?;
         sh.set_apply_off(apply_off as u32)?;
      }
      done
   };

   if finished {
      close_pda_return_rent(delta_stage_pda, payer)?;
   }
   Ok(())
}

/// Accounts (10):
/// 0. `authority` (signer) — `mm_admin` or `config.authority`
/// 1. `payer` (writable) — `stage.payer`; receives closed `DeltaStagePda` rent
/// 2. `mm_program` (readonly)
/// 3. `mm_config_pda` (readonly)
/// 4. `config_pda` (readonly)
/// 5. `mm_encumbrance_pda` (readonly)
/// 6. `mint` (readonly)
/// 7. `active_book_rows_pda` (readonly) — must be closed or not `BOOK_LOCK_DELTA_COMMIT` when `apply_off != 0`
/// 8. `delta_stage_pda` (writable)
/// 9. `clock_sysvar` (readonly)
///
/// Data: none. Allowed while `stage.apply_off == 0`, or after `close_active_book` has closed the
/// half-committed `ActiveBookRowsPda`.
pub fn process_abort_delta_stage(accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
   let [
      authority,
      payer,
      mm_program,
      mm_config_pda,
      config_pda,
      mm_encumbrance_pda,
      mint,
      active_book_rows_pda,
      delta_stage_pda,
      clock_sysvar,
   ] = accounts else {
      log!("abort_delta_stage: accounts mismatch");
      return Err(ProgramError::NotEnoughAccountKeys);
   };

   if unlikely(!data.is_empty()) {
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
   verify_delta_stage_pda(delta_stage_pda, mm_program, mint.address())?;

   let book_in_delta_commit =
      if active_book_rows_pda.data_len() == 0 && active_book_rows_pda.owned_by(&SYSTEM_ID) {
         let (expected, _) = find_active_book_rows_pda(mm_program.address(), mint.address());
         if unlikely(!address_eq(active_book_rows_pda.address(), &expected)) {
            return Err(ProgramError::InvalidSeeds);
         }
         false
      } else {
         verify_active_book_rows_pda(active_book_rows_pda, mm_program, mint.address())?;
         let book_raw = active_book_rows_pda.try_borrow()?;
         let book_hdr =
            unsafe { ActiveBookHeader::view_unchecked(&book_raw[..ACTIVE_BOOK_HEADER_LEN]) };
         book_hdr.session_locked() == BOOK_LOCK_DELTA_COMMIT
      };

   {
      let raw = delta_stage_pda.try_borrow()?;
      let hdr = DeltaStageHeader::view_checked(raw.as_ref())?;
      if unlikely(!address_eq(payer.address(), hdr.payer())) {
         return Err(ProgramError::InvalidAccountData);
      }
      if unlikely(hdr.apply_off() != 0 && book_in_delta_commit) {
         return Err(SpammError::ProofSessionActive.into());
      }
   }

   close_pda_return_rent(delta_stage_pda, payer)
}
