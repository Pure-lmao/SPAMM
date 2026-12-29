//! Mode 1 snapshot & delta replay instructions:
//! - `snapshot_portfolio` (disc `140`): bookmark `(seq, log_hash, cum_payout_added, cum_payouts_paid)`
//! - `apply_log_delta` (disc `141`): replay packed `ADD`/`REMOVE` events into `ActiveBookRowsPda`
//!   + `ActiveBookLegsPda`, advancing `synced_seq` and `synced_log_hash`.

use pinocchio::{AccountView, ProgramResult, error::ProgramError, hint::unlikely};
use pinocchio_log::log;
use zeropod::{Layout, ZeroPod};

use crate::{
   constants::MAX_RFQ_PARLAY_LEGS,
   errors::SpammError,
   helpers::{
      clock_unix_timestamp_u64, get_portfolio_mode, verify_active_book_legs_pda,
      verify_active_book_rows_pda, verify_mode1_vault_accounts,
   },
   state::{
      ACTIVE_BOOK_HEADER_LEN, ActiveBookHeader, BOOK_LOCK_UNLOCKED, BOOK_ROW_FLAG_IS_MULTI_EVENT,
      BOOK_ROW_FLAG_IS_NEGATED, BOOK_ROW_FLAG_IS_PARLAY, BookLeg, BookRow,
      DELTA_ADD_NEW_LEG_WIRE_LEN, DeltaAddNewLegWire, EventId, LOG_OP_ADD, LOG_OP_REMOVE,
      MAX_BOOK_ROWS, MmEncumbrancePdaData, NO_ISLAND_ID, ParsedDeltaOp, TICKET_KIND_NEGATED_PARLAY,
      TICKET_KIND_PARLAY, canonical_book_leg_odds, compute_book_row_mod_max_profit,
      compute_book_row_ticket_type_hash_with, fold_log_hash, fold_rollback_log_hash,
      get_or_add_book_operator, is_mode1_enabled, mark_cached_island_dirty, parse_next_delta_op,
      read_book_leg, read_book_operator, read_book_row, write_book_leg, write_book_row,
   },
};

pub use crate::state::{
   DELTA_OP_ADD_EXISTING, DELTA_OP_ADD_NEW, DELTA_OP_REMOVE, DELTA_OP_ROLLBACK_EXISTING,
   DELTA_OP_ROLLBACK_NEW,
};

pub const SNAPSHOT_PORTFOLIO_IX_DISCRIMINATOR: u8 = 140;
pub const APPLY_LOG_DELTA_IX_DISCRIMINATOR: u8 = 141;

/// Accounts (8):
/// 0. `authority` (signer)
/// 1. `mm_program` (readonly)
/// 2. `mm_config_pda` (readonly)
/// 3. `config_pda` (readonly)
/// 4. `mm_encumbrance_pda` (writable)
/// 5. `mint` (readonly)
/// 6. `active_book_rows_pda` (readonly)
/// 7. `clock_sysvar` (readonly)
///
/// Data: none.
pub fn process_snapshot(accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
   let [
      authority,
      mm_program,
      mm_config_pda,
      config_pda,
      mm_encumbrance_pda,
      mint,
      active_book_rows_pda,
      clock_sysvar,
   ] = accounts else {
      log!("snapshot_portfolio: accounts mismatch");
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
   verify_active_book_rows_pda(active_book_rows_pda, mm_program, mint.address())?;
   {
      let raw = active_book_rows_pda.try_borrow()?;
      let hdr = unsafe { ActiveBookHeader::view_unchecked(&raw[..ACTIVE_BOOK_HEADER_LEN]) };
      if unlikely(hdr.session_locked() != 0) {
         return Err(SpammError::ProofSessionActive.into());
      }
   }

   let now = clock_unix_timestamp_u64(clock_sysvar)?;
   let mut raw = mm_encumbrance_pda.try_borrow_mut()?;
   let v = MmEncumbrancePdaData::view_checked_mut(raw.as_mut())?;
   if unlikely(!is_mode1_enabled(v.portfolio_mode())) {
      return Err(SpammError::PortfolioModeMismatch.into());
   }
   let seq = v.seq();
   let log_hash: [u8; 32] = ZeroPod::own(v.log_hash());
   let cum_added = v.cum_payout_added();
   let cum_paid = v.cum_payouts_paid();
   v.set_snap_seq(seq)?;
   v.set_snap_log_hash(&log_hash)?;
   v.set_snap_cum_payout_added(cum_added)?;
   v.set_snap_cum_payouts_paid(cum_paid)?;
   v.set_post_snap_unverified_loss_released(0)?;
   v.set_snap_ts(now)?;
   Ok(())
}

/// Mutable active-book cursors threaded across `apply_single_delta_op` calls.
pub(crate) struct BookDeltaCursor {
   pub synced_seq: u64,
   pub synced_hash: [u8; 32],
   pub num_rows: usize,
   pub live_rows: usize,
   pub leg_pool_len: u32,
}

/// Decrement `(stake, reserved_profit)` on `row`, updating `live_rows` and `modified_win_max_profit`.
fn decrement_book_row(
   row: &mut BookRow,
   rem_stake: u64,
   rem_profit: u64,
   legs_data: &[u8],
   cur: &mut BookDeltaCursor,
   legs_scratch: &mut [BookLeg; MAX_RFQ_PARLAY_LEGS],
) -> ProgramResult {
   if unlikely(row.reserved_profit < rem_profit || row.stake < rem_stake) {
      return Err(ProgramError::InvalidAccountData);
   }
   row.stake -= rem_stake;
   row.reserved_profit -= rem_profit;
   if row.stake == 0 && row.reserved_profit == 0 {
      row.modified_win_max_profit = 0;
      cur.live_rows = cur
         .live_rows
         .checked_sub(1)
         .ok_or(ProgramError::ArithmeticOverflow)?;
   } else if row.num_legs <= 1 || (row.flags & BOOK_ROW_FLAG_IS_NEGATED) != 0 {
      row.modified_win_max_profit = 0;
   } else {
      let n_legs = row.num_legs as usize;
      for l in 0..n_legs {
         legs_scratch[l] = read_book_leg(legs_data, row.leg_start + l as u32)?;
      }
      let (mod_max, _) = compute_book_row_mod_max_profit(
         row.stake,
         row.reserved_profit,
         false,
         &legs_scratch[..n_legs],
      )?;
      row.modified_win_max_profit = mod_max;
   }
   Ok(())
}

/// Increment `(stake, reserved_profit)` on `row`, updating `live_rows` and `modified_win_max_profit`.
fn increment_book_row(
   row: &mut BookRow,
   add_stake: u64,
   add_profit: u64,
   legs_data: &[u8],
   cur: &mut BookDeltaCursor,
   legs_scratch: &mut [BookLeg; MAX_RFQ_PARLAY_LEGS],
) -> ProgramResult {
   let was_dead = row.stake == 0 && row.reserved_profit == 0;
   row.stake = row
      .stake
      .checked_add(add_stake)
      .ok_or(ProgramError::ArithmeticOverflow)?;
   row.reserved_profit = row
      .reserved_profit
      .checked_add(add_profit)
      .ok_or(ProgramError::ArithmeticOverflow)?;
   if row.num_legs <= 1 || (row.flags & BOOK_ROW_FLAG_IS_NEGATED) != 0 {
      row.modified_win_max_profit = 0;
   } else {
      let n_legs = row.num_legs as usize;
      for l in 0..n_legs {
         legs_scratch[l] = read_book_leg(legs_data, row.leg_start + l as u32)?;
      }
      let (mod_max, _) = compute_book_row_mod_max_profit(
         row.stake,
         row.reserved_profit,
         false,
         &legs_scratch[..n_legs],
      )?;
      row.modified_win_max_profit = mod_max;
   }
   if was_dead {
      cur.live_rows += 1;
   }
   Ok(())
}

/// Decode packed `DeltaAddNewLegWire` slice into `legs_scratch[..num_legs]`.
fn decode_delta_legs_into(
   kind: u8,
   num_legs: usize,
   legs_bytes: &[u8],
   rows_data: &mut [u8],
   legs_scratch: &mut [BookLeg; MAX_RFQ_PARLAY_LEGS],
) -> ProgramResult {
   for l in 0..num_legs {
      let l_off = l * DELTA_ADD_NEW_LEG_WIRE_LEN;
      // SAFETY: `parse_next_delta_op` verified `legs_bytes.len() == num_legs * DELTA_ADD_NEW_LEG_WIRE_LEN`.
      let lw = unsafe {
         DeltaAddNewLegWire::view_unchecked(&legs_bytes[l_off..l_off + DELTA_ADD_NEW_LEG_WIRE_LEN])
      };
      let odds_scaled = canonical_book_leg_odds(kind, lw.odds_scaled());
      let operator_idx = get_or_add_book_operator(rows_data, lw.operator())?;
      legs_scratch[l] = BookLeg {
         event_id: EventId::own(lw.event_id()),
         player: lw.player(),
         mkt: lw.mkt(),
         period: lw.period(),
         operator_idx,
         side: lw.side(),
         rollback_deadline: lw.rollback_deadline(),
         odds_scaled,
      };
   }
   Ok(())
}

/// Write a new `BookRow` and its legs from `legs_scratch[..num_legs]`, advancing `cur`.
fn append_book_row(
   kind: u8,
   tth: [u8; 32],
   stake: u64,
   reserved_profit: u64,
   num_legs: usize,
   rows_data: &mut [u8],
   legs_data: &mut [u8],
   cur: &mut BookDeltaCursor,
   legs_scratch: &[BookLeg; MAX_RFQ_PARLAY_LEGS],
) -> ProgramResult {
   let is_negated = kind == TICKET_KIND_NEGATED_PARLAY;
   let (mod_max, is_multi) = compute_book_row_mod_max_profit(
      stake,
      reserved_profit,
      is_negated,
      &legs_scratch[..num_legs],
   )?;
   let mut flags = 0u8;
   if kind == TICKET_KIND_PARLAY || kind == TICKET_KIND_NEGATED_PARLAY {
      flags |= BOOK_ROW_FLAG_IS_PARLAY;
   }
   if is_negated {
      flags |= BOOK_ROW_FLAG_IS_NEGATED;
   }
   if is_multi {
      flags |= BOOK_ROW_FLAG_IS_MULTI_EVENT;
   }
   let leg_start = cur.leg_pool_len;
   for l in 0..num_legs {
      write_book_leg(legs_data, leg_start + l as u32, &legs_scratch[l])?;
   }
   cur.leg_pool_len = cur
      .leg_pool_len
      .checked_add(num_legs as u32)
      .ok_or(ProgramError::ArithmeticOverflow)?;
   let row = BookRow {
      ticket_type_hash: tth,
      stake,
      reserved_profit,
      modified_win_max_profit: mod_max,
      leg_start,
      num_legs: num_legs as u8,
      flags,
      island_id: NO_ISLAND_ID,
   };
   write_book_row(rows_data, cur.num_rows, &row)?;
   cur.num_rows += 1;
   cur.live_rows += 1;
   Ok(())
}

/// Apply one pre-verified staged `DeltaOp` from `DeltaStagePda` without re-hashing `tth` or `log_hash`.
/// `staged_tth_table` holds the 32-byte `tth` for each new row starting at `base_num_rows`.
pub(crate) fn apply_staged_delta_op(
   data: &[u8],
   off: &mut usize,
   rows_data: &mut [u8],
   legs_data: &mut [u8],
   staged_tth_table: &[u8],
   base_num_rows: usize,
   cur: &mut BookDeltaCursor,
   legs_scratch: &mut [BookLeg; MAX_RFQ_PARLAY_LEGS],
) -> ProgramResult {
   match parse_next_delta_op(data, off)? {
      ParsedDeltaOp::AddExisting {
         row_idx,
         stake: add_stake,
         reserved_profit: add_profit,
      } => {
         if unlikely(row_idx >= cur.num_rows) {
            return Err(ProgramError::InvalidInstructionData);
         }
         let mut row = read_book_row(rows_data, row_idx)?;
         mark_cached_island_dirty(rows_data, row.island_id);
         row.island_id = NO_ISLAND_ID;
         increment_book_row(&mut row, add_stake, add_profit, legs_data, cur, legs_scratch)?;
         write_book_row(rows_data, row_idx, &row)?;
      }
      ParsedDeltaOp::AddNew {
         kind,
         stake,
         reserved_profit,
         num_legs,
         legs_bytes,
      } => {
         if unlikely(cur.num_rows >= MAX_BOOK_ROWS) {
            return Err(ProgramError::AccountDataTooSmall);
         }
         let tth_idx = cur
            .num_rows
            .checked_sub(base_num_rows)
            .ok_or(ProgramError::InvalidAccountData)?;
         let tth_off = tth_idx * 32;
         if unlikely(tth_off + 32 > staged_tth_table.len()) {
            return Err(ProgramError::InvalidAccountData);
         }
         let mut tth = [0u8; 32];
         tth.copy_from_slice(&staged_tth_table[tth_off..tth_off + 32]);
         decode_delta_legs_into(kind, num_legs, legs_bytes, rows_data, legs_scratch)?;
         append_book_row(
            kind,
            tth,
            stake,
            reserved_profit,
            num_legs,
            rows_data,
            legs_data,
            cur,
            legs_scratch,
         )?;
      }
      ParsedDeltaOp::Remove {
         row_idx,
         stake: rem_stake,
         reserved_profit: rem_profit,
      } => {
         if unlikely(row_idx >= cur.num_rows) {
            return Err(ProgramError::InvalidInstructionData);
         }
         let mut row = read_book_row(rows_data, row_idx)?;
         mark_cached_island_dirty(rows_data, row.island_id);
         row.island_id = NO_ISLAND_ID;
         decrement_book_row(&mut row, rem_stake, rem_profit, legs_data, cur, legs_scratch)?;
         write_book_row(rows_data, row_idx, &row)?;
      }
      ParsedDeltaOp::RollbackExisting {
         from_row_idx: old_row_idx,
         to_row_idx: new_row_idx,
         stake,
         reserved_profit,
      } => {
         if unlikely(old_row_idx >= cur.num_rows || new_row_idx >= cur.num_rows) {
            return Err(ProgramError::InvalidInstructionData);
         }
         let mut old_row = read_book_row(rows_data, old_row_idx)?;
         let mut new_row = read_book_row(rows_data, new_row_idx)?;
         if unlikely(old_row.ticket_type_hash == new_row.ticket_type_hash) {
            return Err(ProgramError::InvalidInstructionData);
         }
         mark_cached_island_dirty(rows_data, old_row.island_id);
         mark_cached_island_dirty(rows_data, new_row.island_id);
         old_row.island_id = NO_ISLAND_ID;
         new_row.island_id = NO_ISLAND_ID;
         decrement_book_row(&mut old_row, stake, reserved_profit, legs_data, cur, legs_scratch)?;
         increment_book_row(&mut new_row, stake, reserved_profit, legs_data, cur, legs_scratch)?;
         write_book_row(rows_data, old_row_idx, &old_row)?;
         write_book_row(rows_data, new_row_idx, &new_row)?;
      }
      ParsedDeltaOp::RollbackNew {
         from_row_idx: old_row_idx,
         kind,
         stake,
         reserved_profit,
         num_legs,
         legs_bytes,
      } => {
         if unlikely(old_row_idx >= cur.num_rows) {
            return Err(ProgramError::InvalidInstructionData);
         }
         if unlikely(cur.num_rows >= MAX_BOOK_ROWS) {
            return Err(ProgramError::AccountDataTooSmall);
         }
         let mut old_row = read_book_row(rows_data, old_row_idx)?;
         if unlikely(old_row.reserved_profit < reserved_profit || old_row.stake < stake) {
            return Err(ProgramError::InvalidAccountData);
         }
         let tth_idx = cur
            .num_rows
            .checked_sub(base_num_rows)
            .ok_or(ProgramError::InvalidAccountData)?;
         let tth_off = tth_idx * 32;
         if unlikely(tth_off + 32 > staged_tth_table.len()) {
            return Err(ProgramError::InvalidAccountData);
         }
         let mut new_tth = [0u8; 32];
         new_tth.copy_from_slice(&staged_tth_table[tth_off..tth_off + 32]);
         if unlikely(new_tth == old_row.ticket_type_hash) {
            return Err(ProgramError::InvalidInstructionData);
         }
         decode_delta_legs_into(kind, num_legs, legs_bytes, rows_data, legs_scratch)?;
         mark_cached_island_dirty(rows_data, old_row.island_id);
         old_row.island_id = NO_ISLAND_ID;
         decrement_book_row(&mut old_row, stake, reserved_profit, legs_data, cur, legs_scratch)?;
         write_book_row(rows_data, old_row_idx, &old_row)?;
         append_book_row(
            kind,
            new_tth,
            stake,
            reserved_profit,
            num_legs,
            rows_data,
            legs_data,
            cur,
            legs_scratch,
         )?;
      }
   }
   cur.synced_seq = cur
      .synced_seq
      .checked_add(1)
      .ok_or(ProgramError::ArithmeticOverflow)?;
   Ok(())
}

/// Apply one packed `DeltaOp` at `*off` in `data` onto `rows_data` + `legs_data`.
pub(crate) fn apply_single_delta_op(
   data: &[u8],
   off: &mut usize,
   rows_data: &mut [u8],
   legs_data: &mut [u8],
   cur: &mut BookDeltaCursor,
   legs_scratch: &mut [BookLeg; MAX_RFQ_PARLAY_LEGS],
) -> ProgramResult {
   match parse_next_delta_op(data, off)? {
      ParsedDeltaOp::AddExisting {
         row_idx,
         stake: add_stake,
         reserved_profit: add_profit,
      } => {
         if unlikely(row_idx >= cur.num_rows) {
            return Err(ProgramError::InvalidInstructionData);
         }
         let mut row = read_book_row(rows_data, row_idx)?;
         mark_cached_island_dirty(rows_data, row.island_id);
         row.island_id = NO_ISLAND_ID;
         increment_book_row(&mut row, add_stake, add_profit, legs_data, cur, legs_scratch)?;
         write_book_row(rows_data, row_idx, &row)?;
         cur.synced_hash = fold_log_hash(
            &cur.synced_hash,
            LOG_OP_ADD,
            &row.ticket_type_hash,
            add_stake,
            add_profit,
         );
      }
      ParsedDeltaOp::AddNew {
         kind,
         stake,
         reserved_profit,
         num_legs,
         legs_bytes,
      } => {
         if unlikely(cur.num_rows >= MAX_BOOK_ROWS) {
            return Err(ProgramError::AccountDataTooSmall);
         }
         decode_delta_legs_into(kind, num_legs, legs_bytes, rows_data, legs_scratch)?;
         let tth = compute_book_row_ticket_type_hash_with(
            kind,
            &legs_scratch[..num_legs],
            |idx| read_book_operator(rows_data, idx),
         )?;
         append_book_row(
            kind,
            tth,
            stake,
            reserved_profit,
            num_legs,
            rows_data,
            legs_data,
            cur,
            legs_scratch,
         )?;
         cur.synced_hash =
            fold_log_hash(&cur.synced_hash, LOG_OP_ADD, &tth, stake, reserved_profit);
      }
      ParsedDeltaOp::Remove {
         row_idx,
         stake: rem_stake,
         reserved_profit: rem_profit,
      } => {
         if unlikely(row_idx >= cur.num_rows) {
            return Err(ProgramError::InvalidInstructionData);
         }
         let mut row = read_book_row(rows_data, row_idx)?;
         mark_cached_island_dirty(rows_data, row.island_id);
         row.island_id = NO_ISLAND_ID;
         decrement_book_row(&mut row, rem_stake, rem_profit, legs_data, cur, legs_scratch)?;
         write_book_row(rows_data, row_idx, &row)?;
         cur.synced_hash = fold_log_hash(
            &cur.synced_hash,
            LOG_OP_REMOVE,
            &row.ticket_type_hash,
            rem_stake,
            rem_profit,
         );
      }
      ParsedDeltaOp::RollbackExisting {
         from_row_idx: old_row_idx,
         to_row_idx: new_row_idx,
         stake,
         reserved_profit,
      } => {
         if unlikely(old_row_idx >= cur.num_rows || new_row_idx >= cur.num_rows) {
            return Err(ProgramError::InvalidInstructionData);
         }
         let mut old_row = read_book_row(rows_data, old_row_idx)?;
         let mut new_row = read_book_row(rows_data, new_row_idx)?;
         if unlikely(old_row.ticket_type_hash == new_row.ticket_type_hash) {
            return Err(ProgramError::InvalidInstructionData);
         }
         mark_cached_island_dirty(rows_data, old_row.island_id);
         mark_cached_island_dirty(rows_data, new_row.island_id);
         old_row.island_id = NO_ISLAND_ID;
         new_row.island_id = NO_ISLAND_ID;
         decrement_book_row(&mut old_row, stake, reserved_profit, legs_data, cur, legs_scratch)?;
         increment_book_row(&mut new_row, stake, reserved_profit, legs_data, cur, legs_scratch)?;
         write_book_row(rows_data, old_row_idx, &old_row)?;
         write_book_row(rows_data, new_row_idx, &new_row)?;
         cur.synced_hash = fold_rollback_log_hash(
            &cur.synced_hash,
            &old_row.ticket_type_hash,
            &new_row.ticket_type_hash,
            stake,
            reserved_profit,
         );
      }
      ParsedDeltaOp::RollbackNew {
         from_row_idx: old_row_idx,
         kind,
         stake,
         reserved_profit,
         num_legs,
         legs_bytes,
      } => {
         if unlikely(old_row_idx >= cur.num_rows) {
            return Err(ProgramError::InvalidInstructionData);
         }
         if unlikely(cur.num_rows >= MAX_BOOK_ROWS) {
            return Err(ProgramError::AccountDataTooSmall);
         }
         let mut old_row = read_book_row(rows_data, old_row_idx)?;
         if unlikely(old_row.reserved_profit < reserved_profit || old_row.stake < stake) {
            return Err(ProgramError::InvalidAccountData);
         }
         decode_delta_legs_into(kind, num_legs, legs_bytes, rows_data, legs_scratch)?;
         let new_tth = compute_book_row_ticket_type_hash_with(
            kind,
            &legs_scratch[..num_legs],
            |idx| read_book_operator(rows_data, idx),
         )?;
         if unlikely(new_tth == old_row.ticket_type_hash) {
            return Err(ProgramError::InvalidInstructionData);
         }
         mark_cached_island_dirty(rows_data, old_row.island_id);
         old_row.island_id = NO_ISLAND_ID;
         append_book_row(
            kind,
            new_tth,
            stake,
            reserved_profit,
            num_legs,
            rows_data,
            legs_data,
            cur,
            legs_scratch,
         )?;
         decrement_book_row(&mut old_row, stake, reserved_profit, legs_data, cur, legs_scratch)?;
         write_book_row(rows_data, old_row_idx, &old_row)?;
         cur.synced_hash = fold_rollback_log_hash(
            &cur.synced_hash,
            &old_row.ticket_type_hash,
            &new_tth,
            stake,
            reserved_profit,
         );
      }
   }
   cur.synced_seq = cur
      .synced_seq
      .checked_add(1)
      .ok_or(ProgramError::ArithmeticOverflow)?;
   Ok(())
}

/// Accounts (9):
/// 0. `authority` (signer)
/// 1. `mm_program` (readonly)
/// 2. `mm_config_pda` (readonly)
/// 3. `config_pda` (readonly)
/// 4. `mm_encumbrance_pda` (readonly)
/// 5. `mint` (readonly)
/// 6. `active_book_rows_pda` (writable)
/// 7. `active_book_legs_pda` (writable)
/// 8. `clock_sysvar` (readonly)
///
/// Data: packed stream of `DeltaOp`s (`0` = ADD_EXISTING, `1` = ADD_NEW, `2` = REMOVE,
/// `3` = ROLLBACK_EXISTING, `4` = ROLLBACK_NEW).
/// Strictly atomic: reverts with `ProofLogHashMismatch` unless the batch converges to
/// `(snap_seq, snap_log_hash)`. For multi-tx delta catch-up, use `stage_log_delta` +
/// `commit_staged_deltas`.
#[inline(never)]
pub fn process_apply_delta(accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
   let [
      authority,
      mm_program,
      mm_config_pda,
      config_pda,
      mm_encumbrance_pda,
      mint,
      active_book_rows_pda,
      active_book_legs_pda,
      clock_sysvar,
   ] = accounts else {
      log!("apply_log_delta: accounts mismatch");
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
   if unlikely(!is_mode1_enabled(get_portfolio_mode(mm_encumbrance_pda)?)) {
      return Err(SpammError::PortfolioModeMismatch.into());
   }
   verify_active_book_rows_pda(active_book_rows_pda, mm_program, mint.address())?;
   verify_active_book_legs_pda(active_book_legs_pda, mm_program, mint.address())?;

   let mut rows_raw = active_book_rows_pda.try_borrow_mut()?;
   let rows_data = rows_raw.as_mut();
   let mut legs_raw = active_book_legs_pda.try_borrow_mut()?;
   let legs_data = legs_raw.as_mut();

   let mut cur = {
      let hdr = unsafe { ActiveBookHeader::view_unchecked(&rows_data[..ACTIVE_BOOK_HEADER_LEN]) };
      if unlikely(hdr.session_locked() != BOOK_LOCK_UNLOCKED) {
         return Err(SpammError::ProofSessionActive.into());
      }
      BookDeltaCursor {
         synced_seq: hdr.synced_seq(),
         synced_hash: ZeroPod::own(hdr.synced_log_hash()),
         num_rows: hdr.num_rows() as usize,
         live_rows: hdr.live_rows() as usize,
         leg_pool_len: hdr.leg_pool_len(),
      }
   };

   let mut off = 0usize;
   let mut legs_scratch = [BookLeg::ZERO; MAX_RFQ_PARLAY_LEGS];
   while off < data.len() {
      apply_single_delta_op(
         data,
         &mut off,
         rows_data,
         legs_data,
         &mut cur,
         &mut legs_scratch,
      )?;
   }

   {
      let enc_raw = mm_encumbrance_pda.try_borrow()?;
      let enc = MmEncumbrancePdaData::view_checked(enc_raw.as_ref())?;
      let snap_hash: [u8; 32] = ZeroPod::own(enc.snap_log_hash());
      if unlikely(cur.synced_seq != enc.snap_seq() || cur.synced_hash != snap_hash) {
         return Err(SpammError::ProofLogHashMismatch.into());
      }
   }

   let hdr =
      unsafe { ActiveBookHeader::view_unchecked_mut(&mut rows_data[..ACTIVE_BOOK_HEADER_LEN]) };
   hdr.set_synced_seq(cur.synced_seq)?;
   hdr.set_synced_log_hash(&cur.synced_hash)?;
   hdr.set_num_rows(cur.num_rows as u16)?;
   hdr.set_live_rows(cur.live_rows as u16)?;
   hdr.set_leg_pool_len(cur.leg_pool_len)?;
   Ok(())
}
