//! Active book lifecycle instructions for Mode 1 vaults:
//! - `grow_active_book` (disc `136`): lazily create and/or resize `ActiveBookRowsPda` & `ActiveBookLegsPda`
//! - `compact_active_book` (disc `137`): strip dead rows (`stake == 0 && reserved_profit == 0`) & compact leg pool
//! - `close_active_book` (disc `138`): close empty active book PDAs and refund rent

use pinocchio::{
   AccountView, Address, ProgramResult, Resize, address::address_eq, cpi::{Seed, Signer},
   error::ProgramError, hint::unlikely,
};
use pinocchio_log::log;
use pinocchio_system::ID as SYSTEM_ID;
use zeropod::{Layout, ZeroPod};

use crate::{
   ID,
   errors::SpammError,
   helpers::{
      close_pda_return_rent, create_pda_account, find_active_book_legs_pda,
      find_active_book_rows_pda, get_open_total_payout_mode1, get_portfolio_mode, get_rent,
      top_up_and_resize_pda, verify_active_book_legs_pda, verify_active_book_rows_pda,
      verify_authority, verify_config_pda, verify_mint, verify_mm_admin,
      verify_mm_encumbrance_pda, verify_mm_program_executable, verify_mode1_vault_accounts,
      verify_rent_sysvar, verify_signer, verify_system_program,
   },
   readers::{read_u16_le_unchecked, read_u32_le_unchecked},
   state::{
      ACTIVE_BOOK_HEADER_LEN, ACTIVE_BOOK_LEGS_DISCRIMINATOR, ACTIVE_BOOK_LEGS_HEADER_LEN,
      ACTIVE_BOOK_LEGS_SEED, ACTIVE_BOOK_ROWS_DISCRIMINATOR, ACTIVE_BOOK_ROWS_SEED,
      ActiveBookHeader, ActiveBookLegsHeader, BOOK_LEG_LEN, BOOK_LOCK_COMPACT,
      BOOK_LOCK_PROOF_SESSION, BOOK_LOCK_UNLOCKED, BOOK_ROW_LEN, GrowActiveBookIxData,
      MAX_BOOK_OPERATORS, MAX_MODE1_LOG_BUF_CAPACITY, MAX_SINGLE_REALLOC_BYTES,
      MM_ENCUMBRANCE_PDA_LEN, MODE1_LOG_BUF_HEADER_LEN, MODE1_LOG_BUF_MAGIC, MmEncumbrancePdaData,
      Mode1LogBufferHeader, NO_ISLAND_ID, clear_all_cached_islands, is_mode1_enabled,
      read_book_leg, read_book_operator, read_book_row, write_book_leg, write_book_row,
   },
};

pub const GROW_ACTIVE_BOOK_IX_DISCRIMINATOR: u8 = 136;
pub const COMPACT_ACTIVE_BOOK_IX_DISCRIMINATOR: u8 = 137;
pub const CLOSE_ACTIVE_BOOK_IX_DISCRIMINATOR: u8 = 138;
pub const GROW_MODE1_LOG_BUF_IX_DISCRIMINATOR: u8 = 139;

/// Accounts (11):
/// 0. `payer` (writable signer) — `config.authority`, `mm_admin`, or fallback prover
/// 1. `mm_program` (readonly)
/// 2. `mm_config_pda` (readonly)
/// 3. `config_pda` (readonly)
/// 4. `mm_encumbrance_pda` (readonly)
/// 5. `mint` (readonly)
/// 6. `active_book_rows_pda` (writable)
/// 7. `active_book_legs_pda` (writable)
/// 8. `rent_sysvar` (readonly)
/// 9. `system_program` (readonly)
/// 10. `clock_sysvar` (readonly)
///
/// Data (8 bytes): `add_rows_bytes: u32 LE` + `add_legs_bytes: u32 LE` (each `<= 10_240`).
pub fn process_grow(accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
   let [
      payer,
      mm_program,
      mm_config_pda,
      config_pda,
      mm_encumbrance_pda,
      mint,
      active_book_rows_pda,
      active_book_legs_pda,
      rent_sysvar,
      system_program,
      clock_sysvar,
   ] = accounts else {
      log!("grow_active_book: accounts mismatch");
      return Err(ProgramError::NotEnoughAccountKeys);
   };

   let (add_rows, add_legs) = GrowActiveBookIxData::decode(data)?;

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

   // Create or grow `ActiveBookRowsPda`.
   if active_book_rows_pda.data_len() == 0 && active_book_rows_pda.owned_by(&SYSTEM_ID) {
      let (expected, bump) = find_active_book_rows_pda(mm_program.address(), mint.address());
      if unlikely(!address_eq(active_book_rows_pda.address(), &expected)) {
         return Err(ProgramError::InvalidSeeds);
      }
      let init_len = ACTIVE_BOOK_HEADER_LEN
         .checked_add(add_rows)
         .ok_or(ProgramError::ArithmeticOverflow)?;
      if unlikely(init_len > MAX_SINGLE_REALLOC_BYTES) {
         return Err(ProgramError::InvalidInstructionData);
      }
      let bump_seed = [bump];
      let seeds = [
         Seed::from(ACTIVE_BOOK_ROWS_SEED),
         Seed::from(mm_program.address().as_ref()),
         Seed::from(mint.address().as_ref()),
         Seed::from(&bump_seed),
      ];
      create_pda_account(
         payer,
         active_book_rows_pda,
         get_rent(rent_sysvar, init_len as u64)?,
         init_len as u64,
         &ID,
         &[Signer::from(&seeds)],
      )?;
      let (verified_seq, verified_hash): (u64, [u8; 32]) = {
         let enc_raw = mm_encumbrance_pda.try_borrow()?;
         let v = MmEncumbrancePdaData::view_checked(enc_raw.as_ref())?;
         (v.verified_seq(), ZeroPod::own(v.verified_log_hash()))
      };
      let mut raw = active_book_rows_pda.try_borrow_mut()?;
      let hdr = unsafe { ActiveBookHeader::view_unchecked_mut(&mut raw[..ACTIVE_BOOK_HEADER_LEN]) };
      hdr.set_discriminator(ACTIVE_BOOK_ROWS_DISCRIMINATOR)?;
      hdr.set_bump(bump)?;
      hdr.set_synced_seq(verified_seq)?;
      hdr.set_synced_log_hash(&verified_hash)?;
      hdr.set_session_locked(0)?;
      hdr.set_num_operators(0)?;
      hdr.set_num_rows(0)?;
      hdr.set_live_rows(0)?;
      hdr.set_leg_pool_len(0)?;
   } else {
      verify_active_book_rows_pda(active_book_rows_pda, mm_program, mint.address())?;
      {
         let raw = active_book_rows_pda.try_borrow()?;
         let hdr = unsafe { ActiveBookHeader::view_unchecked(&raw[..ACTIVE_BOOK_HEADER_LEN]) };
         if unlikely(
            hdr.session_locked() == BOOK_LOCK_PROOF_SESSION
               || hdr.session_locked() == BOOK_LOCK_COMPACT,
         ) {
            return Err(SpammError::ProofSessionActive.into());
         }
      }
      if add_rows > 0 {
         let new_len = active_book_rows_pda
            .data_len()
            .checked_add(add_rows)
            .ok_or(ProgramError::ArithmeticOverflow)?;
         top_up_and_resize_pda(active_book_rows_pda, payer, rent_sysvar, new_len)?;
      }
   }

   // Create or grow `ActiveBookLegsPda`.
   if active_book_legs_pda.data_len() == 0 && active_book_legs_pda.owned_by(&SYSTEM_ID) {
      let (expected, bump) = find_active_book_legs_pda(mm_program.address(), mint.address());
      if unlikely(!address_eq(active_book_legs_pda.address(), &expected)) {
         return Err(ProgramError::InvalidSeeds);
      }
      let init_len = ACTIVE_BOOK_LEGS_HEADER_LEN
         .checked_add(add_legs)
         .ok_or(ProgramError::ArithmeticOverflow)?;
      if unlikely(init_len > MAX_SINGLE_REALLOC_BYTES) {
         return Err(ProgramError::InvalidInstructionData);
      }
      let bump_seed = [bump];
      let seeds = [
         Seed::from(ACTIVE_BOOK_LEGS_SEED),
         Seed::from(mm_program.address().as_ref()),
         Seed::from(mint.address().as_ref()),
         Seed::from(&bump_seed),
      ];
      create_pda_account(
         payer,
         active_book_legs_pda,
         get_rent(rent_sysvar, init_len as u64)?,
         init_len as u64,
         &ID,
         &[Signer::from(&seeds)],
      )?;
      let mut raw = active_book_legs_pda.try_borrow_mut()?;
      let hdr = unsafe {
         ActiveBookLegsHeader::view_unchecked_mut(&mut raw[..ACTIVE_BOOK_LEGS_HEADER_LEN])
      };
      hdr.set_discriminator(ACTIVE_BOOK_LEGS_DISCRIMINATOR)?;
      hdr.set_bump(bump)?;
   } else {
      verify_active_book_legs_pda(active_book_legs_pda, mm_program, mint.address())?;
      if add_legs > 0 {
         let new_len = active_book_legs_pda
            .data_len()
            .checked_add(add_legs)
            .ok_or(ProgramError::ArithmeticOverflow)?;
         top_up_and_resize_pda(active_book_legs_pda, payer, rent_sysvar, new_len)?;
      }
   }

   Ok(())
}

/// Accounts (11):
/// 0. `authority` (signer)
/// 1. `rent_recipient` (writable) — `mm_admin`; receives excess rent from shrunk PDAs
/// 2. `mm_program` (readonly)
/// 3. `mm_config_pda` (readonly)
/// 4. `config_pda` (readonly)
/// 5. `mm_encumbrance_pda` (readonly)
/// 6. `mint` (readonly)
/// 7. `active_book_rows_pda` (writable)
/// 8. `active_book_legs_pda` (writable)
/// 9. `rent_sysvar` (readonly)
/// 10. `clock_sysvar` (readonly)
///
/// Data: empty (compact all remaining rows/legs) or `max_rows: u16 LE` + `max_legs: u32 LE`
/// (`0` = unlimited for that axis). Always advances by at least 1 row per call when `read_row < num_rows`.
pub fn process_compact(accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
   let [
      authority,
      rent_recipient,
      mm_program,
      mm_config_pda,
      config_pda,
      mm_encumbrance_pda,
      mint,
      active_book_rows_pda,
      active_book_legs_pda,
      rent_sysvar,
      clock_sysvar,
   ] = accounts else {
      log!("compact_active_book: accounts mismatch");
      return Err(ProgramError::NotEnoughAccountKeys);
   };
   verify_rent_sysvar(rent_sysvar)?;
   verify_mm_admin(rent_recipient, mm_program, mm_config_pda)?;

   let (max_rows, max_legs) = if data.is_empty() {
      (usize::MAX, usize::MAX)
   } else if data.len() == 6 {
      let r = unsafe { read_u16_le_unchecked(data.as_ptr(), 0) } as usize;
      let l = unsafe { read_u32_le_unchecked(data.as_ptr(), 2) } as usize;
      (
         if r == 0 { usize::MAX } else { r },
         if l == 0 { usize::MAX } else { l },
      )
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

   let mut rows_raw = active_book_rows_pda.try_borrow_mut()?;
   let rows_data = rows_raw.as_mut();
   let mut legs_raw = active_book_legs_pda.try_borrow_mut()?;
   let legs_data = legs_raw.as_mut();

   let (
      num_rows,
      old_leg_pool,
      old_num_ops,
      mut read_row,
      mut write_row,
      mut write_leg,
      mut new_num_ops,
      mut op_remap,
   ) = {
      let hdr = unsafe { ActiveBookHeader::view_unchecked(&rows_data[..ACTIVE_BOOK_HEADER_LEN]) };
      let lock = hdr.session_locked();
      if unlikely(lock != BOOK_LOCK_UNLOCKED && lock != BOOK_LOCK_COMPACT) {
         return Err(SpammError::ProofSessionActive.into());
      }
      let num_rows = hdr.num_rows() as usize;
      let old_leg_pool = hdr.leg_pool_len() as usize;
      let old_num_ops = hdr.num_operators() as usize;
      if lock == BOOK_LOCK_COMPACT {
         (
            num_rows,
            old_leg_pool,
            old_num_ops,
            hdr.compact_read_row() as usize,
            hdr.compact_write_row() as usize,
            hdr.compact_write_leg(),
            hdr.compact_new_num_ops() as usize,
            ZeroPod::own(hdr.compact_op_remap()),
         )
      } else {
         (
            num_rows,
            old_leg_pool,
            old_num_ops,
            0usize,
            0usize,
            0u32,
            0usize,
            [u8::MAX; MAX_BOOK_OPERATORS],
         )
      }
   };
   if unlikely(old_num_ops > MAX_BOOK_OPERATORS || new_num_ops > MAX_BOOK_OPERATORS) {
      return Err(ProgramError::InvalidAccountData);
   }
   if unlikely(read_row > num_rows || write_row > read_row) {
      return Err(ProgramError::InvalidAccountData);
   }

   // In-place monotonic compaction: since rows are appended in strictly increasing `leg_start`
   // order, `write_leg <= row.leg_start` holds for every surviving row.
   let mut rows_processed = 0usize;
   let mut legs_processed = 0usize;
   while read_row < num_rows && rows_processed < max_rows {
      let mut row = read_book_row(rows_data, read_row)?;
      if row.stake == 0 && row.reserved_profit == 0 {
         read_row += 1;
         rows_processed += 1;
         continue;
      }
      let n_legs = row.num_legs as u32;
      if legs_processed > 0 && legs_processed.saturating_add(n_legs as usize) > max_legs {
         break;
      }
      let old_start = row.leg_start;
      for l in 0..n_legs {
         let mut leg = read_book_leg(legs_data, old_start + l)?;
         let old_op = leg.operator_idx as usize;
         if unlikely(old_op >= old_num_ops) {
            return Err(ProgramError::InvalidAccountData);
         }
         if op_remap[old_op] == u8::MAX {
            op_remap[old_op] = new_num_ops as u8;
            new_num_ops += 1;
         }
         let new_op = op_remap[old_op];
         if write_leg != old_start || leg.operator_idx != new_op {
            leg.operator_idx = new_op;
            write_book_leg(legs_data, write_leg + l, &leg)?;
         }
      }
      let had_island = row.island_id != NO_ISLAND_ID;
      row.island_id = NO_ISLAND_ID;
      row.leg_start = write_leg;
      write_leg = write_leg
         .checked_add(n_legs)
         .ok_or(ProgramError::ArithmeticOverflow)?;
      if write_row != read_row || row.leg_start != old_start || had_island {
         write_book_row(rows_data, write_row, &row)?;
      }
      write_row += 1;
      read_row += 1;
      rows_processed += 1;
      legs_processed = legs_processed.saturating_add(n_legs as usize);
   }

   if read_row < num_rows {
      let hdr =
         unsafe { ActiveBookHeader::view_unchecked_mut(&mut rows_data[..ACTIVE_BOOK_HEADER_LEN]) };
      hdr.set_session_locked(BOOK_LOCK_COMPACT)?;
      hdr.set_compact_read_row(read_row as u16)?;
      hdr.set_compact_write_row(write_row as u16)?;
      hdr.set_compact_write_leg(write_leg)?;
      hdr.set_compact_new_num_ops(new_num_ops as u8)?;
      hdr.set_compact_op_remap(&op_remap)?;
      return Ok(());
   }

   let mut new_ops = [Address::default(); MAX_BOOK_OPERATORS];
   for old_op in 0..old_num_ops {
      let mapped = op_remap[old_op];
      if mapped != u8::MAX {
         new_ops[mapped as usize] = *read_book_operator(rows_data, old_op as u8)?;
      }
   }

   // Zero trailing dead row and leg slots for cleanliness.
   let clear_rows_start = ACTIVE_BOOK_HEADER_LEN + write_row * BOOK_ROW_LEN;
   let clear_rows_end = ACTIVE_BOOK_HEADER_LEN + num_rows * BOOK_ROW_LEN;
   if clear_rows_start < clear_rows_end && clear_rows_end <= rows_data.len() {
      rows_data[clear_rows_start..clear_rows_end].fill(0);
   }
   let clear_legs_start = ACTIVE_BOOK_LEGS_HEADER_LEN + (write_leg as usize) * BOOK_LEG_LEN;
   let clear_legs_end = ACTIVE_BOOK_LEGS_HEADER_LEN + old_leg_pool * BOOK_LEG_LEN;
   if clear_legs_start < clear_legs_end && clear_legs_end <= legs_data.len() {
      legs_data[clear_legs_start..clear_legs_end].fill(0);
   }

   let hdr = unsafe { ActiveBookHeader::view_unchecked_mut(&mut rows_data[..ACTIVE_BOOK_HEADER_LEN]) };
   hdr.set_num_operators(new_num_ops as u8)?;
   hdr.set_operators(&new_ops)?;
   hdr.set_num_rows(write_row as u16)?;
   hdr.set_live_rows(write_row as u16)?;
   hdr.set_leg_pool_len(write_leg)?;
   hdr.set_session_locked(BOOK_LOCK_UNLOCKED)?;
   hdr.set_compact_read_row(0)?;
   hdr.set_compact_write_row(0)?;
   hdr.set_compact_write_leg(0)?;
   hdr.set_compact_new_num_ops(0)?;
   hdr.set_compact_op_remap(&[0u8; MAX_BOOK_OPERATORS])?;
   clear_all_cached_islands(rows_data);

   drop(rows_raw);
   drop(legs_raw);

   let target_rows_len = ACTIVE_BOOK_HEADER_LEN
      .checked_add(
         write_row
            .checked_mul(BOOK_ROW_LEN)
            .ok_or(ProgramError::ArithmeticOverflow)?,
      )
      .ok_or(ProgramError::ArithmeticOverflow)?;
   if active_book_rows_pda.data_len() > target_rows_len {
      let new_rent = get_rent(rent_sysvar, target_rows_len as u64)?;
      let cur_lamports = active_book_rows_pda.lamports();
      if cur_lamports > new_rent {
         let sweep = cur_lamports - new_rent;
         active_book_rows_pda.set_lamports(new_rent);
         rent_recipient.set_lamports(rent_recipient.lamports() + sweep);
      }
      active_book_rows_pda.resize(target_rows_len)?;
   }

   let target_legs_len = ACTIVE_BOOK_LEGS_HEADER_LEN
      .checked_add(
         (write_leg as usize)
            .checked_mul(BOOK_LEG_LEN)
            .ok_or(ProgramError::ArithmeticOverflow)?,
      )
      .ok_or(ProgramError::ArithmeticOverflow)?;
   if active_book_legs_pda.data_len() > target_legs_len {
      let new_rent = get_rent(rent_sysvar, target_legs_len as u64)?;
      let cur_lamports = active_book_legs_pda.lamports();
      if cur_lamports > new_rent {
         let sweep = cur_lamports - new_rent;
         active_book_legs_pda.set_lamports(new_rent);
         rent_recipient.set_lamports(rent_recipient.lamports() + sweep);
      }
      active_book_legs_pda.resize(target_legs_len)?;
   }
   Ok(())
}

/// Accounts (10):
/// 0. `authority` (signer) — `mm_admin` or `config.authority`
/// 1. `rent_recipient` (writable) — receives rent from closed book PDAs
/// 2. `mm_program` (readonly)
/// 3. `mm_config_pda` (readonly)
/// 4. `config_pda` (readonly)
/// 5. `mm_encumbrance_pda` (readonly)
/// 6. `mint` (readonly)
/// 7. `active_book_rows_pda` (writable)
/// 8. `active_book_legs_pda` (writable)
/// 9. `system_program` (readonly)
///
/// Data: none.
pub fn process_close(accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
   let [
      authority,
      rent_recipient,
      mm_program,
      mm_config_pda,
      config_pda,
      mm_encumbrance_pda,
      mint,
      active_book_rows_pda,
      active_book_legs_pda,
      system_program,
   ] = accounts else {
      log!("close_active_book: accounts mismatch");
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
      verify_mm_admin(rent_recipient, mm_program, mm_config_pda)?;
   }

   verify_active_book_rows_pda(active_book_rows_pda, mm_program, mint.address())?;
   verify_active_book_legs_pda(active_book_legs_pda, mm_program, mint.address())?;

   if unlikely(get_open_total_payout_mode1(mm_encumbrance_pda)? != 0) {
      return Err(SpammError::PortfolioBookNotEmpty.into());
   }
   {
      let raw = active_book_rows_pda.try_borrow()?;
      let hdr = unsafe { ActiveBookHeader::view_unchecked(&raw[..ACTIVE_BOOK_HEADER_LEN]) };
      if unlikely(hdr.session_locked() == BOOK_LOCK_PROOF_SESSION) {
         return Err(SpammError::ProofSessionActive.into());
      }
   }

   close_pda_return_rent(active_book_rows_pda, rent_recipient)?;
   close_pda_return_rent(active_book_legs_pda, rent_recipient)?;
   Ok(())
}

/// Grow or initialize the trailing `NRB1` compact ring buffer inside `MmEncumbrancePdaData`.
///
/// Accounts (9):
/// 0. `payer` (writable signer) — `config.authority`, `mm_admin`, or fallback prover
/// 1. `mm_program` (readonly)
/// 2. `mm_config_pda` (readonly)
/// 3. `config_pda` (readonly)
/// 4. `mm_encumbrance_pda` (writable)
/// 5. `mint` (readonly)
/// 6. `rent_sysvar` (readonly)
/// 7. `system_program` (readonly)
/// 8. `clock_sysvar` (readonly)
///
/// Data (4 bytes): `add_bytes: u32 LE` (`1..=MAX_SINGLE_REALLOC_BYTES`).
pub fn process_grow_log_buf(accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
   let [
      payer,
      mm_program,
      mm_config_pda,
      config_pda,
      mm_encumbrance_pda,
      mint,
      rent_sysvar,
      system_program,
      clock_sysvar,
   ] = accounts else {
      log!("grow_mode1_log_buf: accounts mismatch");
      return Err(ProgramError::NotEnoughAccountKeys);
   };

   if unlikely(data.len() != 4) {
      return Err(ProgramError::InvalidInstructionData);
   }
   let add_bytes = u32::from_le_bytes([data[0], data[1], data[2], data[3]]) as usize;
   if unlikely(add_bytes == 0 || add_bytes > MAX_SINGLE_REALLOC_BYTES) {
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

   let old_len = mm_encumbrance_pda.data_len();
   let new_len = old_len
      .checked_add(add_bytes)
      .ok_or(ProgramError::ArithmeticOverflow)?;
   let ring_start = MM_ENCUMBRANCE_PDA_LEN + MODE1_LOG_BUF_HEADER_LEN;
   if unlikely(new_len < ring_start) {
      return Err(ProgramError::InvalidInstructionData);
   }
   let new_capacity = new_len - ring_start;
   if unlikely(new_capacity > MAX_MODE1_LOG_BUF_CAPACITY) {
      return Err(ProgramError::InvalidInstructionData);
   }

   let was_initialized = {
      let raw = mm_encumbrance_pda.try_borrow()?;
      Mode1LogBufferHeader::view_checked(raw.as_ref()).is_some()
   };
   let (old_head, old_tail, old_used, old_capacity) = if was_initialized {
      let raw = mm_encumbrance_pda.try_borrow()?;
      let hdr = Mode1LogBufferHeader::view_checked(raw.as_ref()).unwrap();
      (
         hdr.head_offset() as usize,
         hdr.tail_offset() as usize,
         hdr.used_bytes() as usize,
         hdr.capacity() as usize,
      )
   } else {
      (0, 0, 0, 0)
   };

   top_up_and_resize_pda(mm_encumbrance_pda, payer, rent_sysvar, new_len)?;

   let mut raw = mm_encumbrance_pda.try_borrow_mut()?;
   let buf = raw.as_mut();
   if !was_initialized {
      let hdr_slice = &mut buf[MM_ENCUMBRANCE_PDA_LEN..ring_start];
      let hdr = unsafe { Mode1LogBufferHeader::view_unchecked_mut(hdr_slice) };
      hdr.set_magic(&MODE1_LOG_BUF_MAGIC)?;
      hdr.set_head_offset(0)?;
      hdr.set_tail_offset(0)?;
      hdr.set_used_bytes(0)?;
      hdr.set_oldest_seq(0)?;
      hdr.set_newest_seq(0)?;
      hdr.set_capacity(new_capacity as u32)?;
   } else {
      let mut new_head = old_head;
      if old_used > 0 && old_head >= old_tail && old_head < old_capacity {
         let ring = &mut buf[ring_start..ring_start + new_capacity];
         ring.copy_within(old_head..old_capacity, old_head + add_bytes);
         new_head = old_head + add_bytes;
      }
      let hdr_slice = &mut buf[MM_ENCUMBRANCE_PDA_LEN..ring_start];
      let hdr = unsafe { Mode1LogBufferHeader::view_unchecked_mut(hdr_slice) };
      hdr.set_head_offset(new_head as u32)?;
      hdr.set_capacity(new_capacity as u32)?;
   }
   Ok(())
}
