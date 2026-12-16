//! Atomic multi-tx Mode 1 delta staging instructions:
//! - `stage_log_delta` (disc `147`): append & hash-verify `DeltaOp` chunks in `DeltaStagePda`
//!   without mutating `ActiveBookRowsPda`. Sets `committed = 1` once `staged_log_hash == snap_log_hash`.
//! - `commit_staged_deltas` (disc `148`): apply verified ops from `DeltaStagePda` into
//!   `ActiveBookRowsPda` + `ActiveBookLegsPda` across 1+ txs, closing `DeltaStagePda` when done.
//! - `abort_delta_stage` (disc `149`): close an unapplied `DeltaStagePda` (`apply_off == 0`)
//!   and refund rent to `payer` without ever touching `ActiveBookRowsPda`.

use pinocchio::{
   AccountView, ProgramResult, address::address_eq, cpi::{Seed, Signer},
   error::ProgramError, hint::unlikely,
};
use pinocchio_log::log;
use pinocchio_system::ID as SYSTEM_ID;
use zeropod::{Layout, ZeroPod};

use crate::{
   ID,
   constants::MAX_RFQ_PARLAY_LEGS,
   errors::SpammError,
   helpers::{
      close_pda_return_rent, create_pda_account, find_delta_stage_pda, get_portfolio_mode,
      get_rent, sha256_parts, top_up_and_resize_pda, verify_active_book_legs_pda,
      verify_active_book_rows_pda, verify_delta_stage_pda, verify_mode1_vault_accounts,
      verify_rent_sysvar, verify_system_program,
   },
   instructions::portfolio::snapshot_and_delta::{BookDeltaCursor, apply_single_delta_op},
   readers::read_u16_le_unchecked,
   state::{
      ACTIVE_BOOK_HEADER_LEN, ActiveBookHeader, BOOK_LOCK_DELTA_COMMIT, BOOK_LOCK_UNLOCKED,
      BookLeg, CANONICAL_LEG_HASH_LEN, DELTA_ADD_NEW_HEADER_WIRE_LEN, DELTA_ADD_NEW_LEG_WIRE_LEN,
      DELTA_OP_ADD_EXISTING, DELTA_OP_ADD_NEW, DELTA_OP_REMOVE, DELTA_ROW_MUTATION_WIRE_LEN,
      DELTA_STAGE_DISCRIMINATOR, DELTA_STAGE_HEADER_LEN, DELTA_STAGE_SEED, DeltaAddNewHeaderWire,
      DeltaAddNewLegWire, DeltaRowMutationWire, DeltaStageHeader, EventId, LOG_OP_ADD,
      LOG_OP_REMOVE, MAX_BOOK_ROWS, MAX_SINGLE_REALLOC_BYTES, MmEncumbrancePdaData,
      PORTFOLIO_MODE_STREAMING, TICKET_KIND_PARLAY, TICKET_KIND_SINGLE, fold_log_hash,
      read_book_row, write_canonical_leg_hash_bytes,
   },
};

pub const STAGE_LOG_DELTA_IX_DISCRIMINATOR: u8 = 147;
pub const COMMIT_STAGED_DELTAS_IX_DISCRIMINATOR: u8 = 148;
pub const ABORT_DELTA_STAGE_IX_DISCRIMINATOR: u8 = 149;

#[inline(never)]
fn compute_staged_add_new_tth(
   kind: u8,
   num_legs: usize,
   legs_slice: &[u8],
) -> Result<[u8; 32], ProgramError> {
   let mut buf = [0u8; 2 + MAX_RFQ_PARLAY_LEGS * CANONICAL_LEG_HASH_LEN];
   buf[0] = kind;
   buf[1] = num_legs as u8;
   for l in 0..num_legs {
      let l_off = l * DELTA_ADD_NEW_LEG_WIRE_LEN;
      // SAFETY: caller verified `legs_slice.len() == num_legs * DELTA_ADD_NEW_LEG_WIRE_LEN`.
      let lw = unsafe {
         DeltaAddNewLegWire::view_unchecked(&legs_slice[l_off..l_off + DELTA_ADD_NEW_LEG_WIRE_LEN])
      };
      let odds_scaled = if kind == TICKET_KIND_SINGLE { 0 } else { lw.odds_scaled() };
      let out_off = 2 + l * CANONICAL_LEG_HASH_LEN;
      let leg_out = unsafe {
         &mut *(buf.as_mut_ptr().add(out_off) as *mut [u8; CANONICAL_LEG_HASH_LEN])
      };
      write_canonical_leg_hash_bytes(
         leg_out,
         &EventId::own(lw.event_id()),
         lw.player(),
         lw.mkt(),
         lw.period(),
         lw.operator(),
         lw.side(),
         lw.rollback_deadline(),
         odds_scaled,
      );
   }
   let total_len = 2 + num_legs * CANONICAL_LEG_HASH_LEN;
   Ok(sha256_parts(&[&buf[..total_len]]))
}

const STAGED_TTH_LEN: usize = 32;

fn count_add_new_ops(data: &[u8]) -> Result<usize, ProgramError> {
   let mut off = 0usize;
   let mut count = 0usize;
   while off < data.len() {
      let op = data[off];
      off += 1;
      match op {
         DELTA_OP_ADD_EXISTING | DELTA_OP_REMOVE => {
            if unlikely(off + DELTA_ROW_MUTATION_WIRE_LEN > data.len()) {
               return Err(ProgramError::InvalidInstructionData);
            }
            off += DELTA_ROW_MUTATION_WIRE_LEN;
         }
         DELTA_OP_ADD_NEW => {
            if unlikely(off + DELTA_ADD_NEW_HEADER_WIRE_LEN > data.len()) {
               return Err(ProgramError::InvalidInstructionData);
            }
            let hdr_w = unsafe {
               DeltaAddNewHeaderWire::view_unchecked(
                  &data[off..off + DELTA_ADD_NEW_HEADER_WIRE_LEN],
               )
            };
            let num_legs = hdr_w.num_legs() as usize;
            off += DELTA_ADD_NEW_HEADER_WIRE_LEN;
            let legs_bytes = num_legs
               .checked_mul(DELTA_ADD_NEW_LEG_WIRE_LEN)
               .ok_or(ProgramError::InvalidInstructionData)?;
            if unlikely(off + legs_bytes > data.len()) {
               return Err(ProgramError::InvalidInstructionData);
            }
            off += legs_bytes;
            count += 1;
         }
         _ => return Err(ProgramError::InvalidInstructionData),
      }
   }
   Ok(count)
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
   if unlikely(get_portfolio_mode(mm_encumbrance_pda)? != PORTFOLIO_MODE_STREAMING) {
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
      let hdr = DeltaStageHeader::view_checked_mut(raw.as_mut())?;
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
   let (ops_region, table_bytes) = stage_data.split_at_mut(new_table_start);
   let all_ops = &ops_region[DELTA_STAGE_HEADER_LEN..new_table_start];
   let mut off = old_ops_len;
   while off < all_ops.len() {
      let op = all_ops[off];
      off += 1;
      match op {
         DELTA_OP_ADD_EXISTING => {
            if unlikely(off + DELTA_ROW_MUTATION_WIRE_LEN > all_ops.len()) {
               return Err(ProgramError::InvalidInstructionData);
            }
            let m = unsafe {
               DeltaRowMutationWire::view_unchecked(
                  &all_ops[off..off + DELTA_ROW_MUTATION_WIRE_LEN],
               )
            };
            let row_idx = m.row_idx() as usize;
            let add_stake = m.stake();
            let add_profit = m.reserved_profit();
            off += DELTA_ROW_MUTATION_WIRE_LEN;
            if unlikely(row_idx >= staged_num_rows || (add_stake == 0 && add_profit == 0)) {
               return Err(ProgramError::InvalidInstructionData);
            }
            let tth = if row_idx < base_num_rows {
               read_book_row(book_data, row_idx)?.ticket_type_hash
            } else {
               read_staged_tth(table_bytes, row_idx - base_num_rows)
            };
            staged_hash = fold_log_hash(&staged_hash, LOG_OP_ADD, &tth, add_stake, add_profit);
            staged_seq = staged_seq
               .checked_add(1)
               .ok_or(ProgramError::ArithmeticOverflow)?;
         }
         DELTA_OP_ADD_NEW => {
            if unlikely(off + DELTA_ADD_NEW_HEADER_WIRE_LEN > all_ops.len()) {
               return Err(ProgramError::InvalidInstructionData);
            }
            let hdr_w = unsafe {
               DeltaAddNewHeaderWire::view_unchecked(
                  &all_ops[off..off + DELTA_ADD_NEW_HEADER_WIRE_LEN],
               )
            };
            let kind = hdr_w.kind();
            let stake = hdr_w.stake();
            let reserved_profit = hdr_w.reserved_profit();
            let num_legs = hdr_w.num_legs() as usize;
            off += DELTA_ADD_NEW_HEADER_WIRE_LEN;
            let valid_kind = (kind == TICKET_KIND_SINGLE && num_legs == 1)
               || (kind == TICKET_KIND_PARLAY && (2..=MAX_RFQ_PARLAY_LEGS).contains(&num_legs));
            if unlikely(!valid_kind || (stake == 0 && reserved_profit == 0)) {
               return Err(ProgramError::InvalidInstructionData);
            }
            let legs_bytes = num_legs * DELTA_ADD_NEW_LEG_WIRE_LEN;
            if unlikely(off + legs_bytes > all_ops.len()) {
               return Err(ProgramError::InvalidInstructionData);
            }
            if unlikely(staged_num_rows >= MAX_BOOK_ROWS) {
               return Err(ProgramError::AccountDataTooSmall);
            }
            let tth =
               compute_staged_add_new_tth(kind, num_legs, &all_ops[off..off + legs_bytes])?;
            off += legs_bytes;
            write_staged_tth(table_bytes, staged_num_rows - base_num_rows, &tth);
            staged_num_rows += 1;
            staged_hash = fold_log_hash(&staged_hash, LOG_OP_ADD, &tth, stake, reserved_profit);
            staged_seq = staged_seq
               .checked_add(1)
               .ok_or(ProgramError::ArithmeticOverflow)?;
         }
         DELTA_OP_REMOVE => {
            if unlikely(off + DELTA_ROW_MUTATION_WIRE_LEN > all_ops.len()) {
               return Err(ProgramError::InvalidInstructionData);
            }
            let m = unsafe {
               DeltaRowMutationWire::view_unchecked(
                  &all_ops[off..off + DELTA_ROW_MUTATION_WIRE_LEN],
               )
            };
            let row_idx = m.row_idx() as usize;
            let rem_stake = m.stake();
            let rem_profit = m.reserved_profit();
            off += DELTA_ROW_MUTATION_WIRE_LEN;
            if unlikely(row_idx >= staged_num_rows || (rem_stake == 0 && rem_profit == 0)) {
               return Err(ProgramError::InvalidInstructionData);
            }
            let tth = if row_idx < base_num_rows {
               read_book_row(book_data, row_idx)?.ticket_type_hash
            } else {
               read_staged_tth(table_bytes, row_idx - base_num_rows)
            };
            staged_hash =
               fold_log_hash(&staged_hash, LOG_OP_REMOVE, &tth, rem_stake, rem_profit);
            staged_seq = staged_seq
               .checked_add(1)
               .ok_or(ProgramError::ArithmeticOverflow)?;
         }
         _ => return Err(ProgramError::InvalidInstructionData),
      }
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
   if unlikely(get_portfolio_mode(mm_encumbrance_pda)? != PORTFOLIO_MODE_STREAMING) {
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
      let mut legs_scratch = [BookLeg::ZERO; MAX_RFQ_PARLAY_LEGS];
      let mut applied = 0usize;
      while apply_off < ops_len && applied < max_ops {
         apply_single_delta_op(
            ops_slice,
            &mut apply_off,
            rows_data,
            legs_data,
            &mut cur,
            &mut legs_scratch,
         )?;
         applied += 1;
      }

      let done = apply_off == ops_len;
      if done && unlikely(cur.synced_seq != staged_seq || cur.synced_hash != staged_hash) {
         return Err(SpammError::ProofLogHashMismatch.into());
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

/// Accounts (9):
/// 0. `authority` (signer) — `mm_admin` or `config.authority`
/// 1. `payer` (writable) — `stage.payer`; receives closed `DeltaStagePda` rent
/// 2. `mm_program` (readonly)
/// 3. `mm_config_pda` (readonly)
/// 4. `config_pda` (readonly)
/// 5. `mm_encumbrance_pda` (readonly)
/// 6. `mint` (readonly)
/// 7. `delta_stage_pda` (writable)
/// 8. `clock_sysvar` (readonly)
///
/// Data: none. Allowed only while `stage.apply_off == 0` (before any mutation to `ActiveBookRowsPda`).
pub fn process_abort_delta_stage(accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
   let [
      authority,
      payer,
      mm_program,
      mm_config_pda,
      config_pda,
      mm_encumbrance_pda,
      mint,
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

   {
      let raw = delta_stage_pda.try_borrow()?;
      let hdr = DeltaStageHeader::view_checked(raw.as_ref())?;
      if unlikely(!address_eq(payer.address(), hdr.payer())) {
         return Err(ProgramError::InvalidAccountData);
      }
      if unlikely(hdr.apply_off() != 0) {
         return Err(SpammError::ProofSessionActive.into());
      }
   }

   close_pda_return_rent(delta_stage_pda, payer)
}
