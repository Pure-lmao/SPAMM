//! Active book lifecycle instructions for Mode 1 vaults:
//! - `grow_active_book` (disc `136`): lazily create and/or resize `ActiveBookRowsPda` & `ActiveBookLegsPda`
//! - `compact_active_book` (disc `137`): strip dead rows (`reserved_profit == 0`) & compact leg pool
//! - `close_active_book` (disc `138`): close empty active book PDAs and refund rent

use pinocchio::{
   AccountView, Address, ProgramResult, address::address_eq, cpi::{Seed, Signer},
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
      find_active_book_rows_pda, get_open_total_payout, get_portfolio_mode, get_rent,
      top_up_and_resize_pda, verify_active_book_legs_pda, verify_active_book_rows_pda,
      verify_authority, verify_config_pda, verify_mint, verify_mm_admin,
      verify_mm_encumbrance_pda, verify_mm_program_executable, verify_mode1_vault_accounts,
      verify_rent_sysvar, verify_signer, verify_system_program,
   },
   state::{
      ACTIVE_BOOK_HEADER_LEN, ACTIVE_BOOK_LEGS_DISCRIMINATOR, ACTIVE_BOOK_LEGS_HEADER_LEN,
      ACTIVE_BOOK_LEGS_SEED, ACTIVE_BOOK_ROWS_DISCRIMINATOR, ACTIVE_BOOK_ROWS_SEED,
      ActiveBookHeader, ActiveBookLegsHeader, BOOK_LEG_LEN, BOOK_LOCK_PROOF_SESSION, BOOK_ROW_LEN,
      GrowActiveBookIxData, MAX_BOOK_OPERATORS, MmEncumbrancePdaData, PORTFOLIO_MODE_STREAMING,
      read_book_leg, read_book_operator, read_book_row, write_book_leg, write_book_row,
   },
};

pub const GROW_ACTIVE_BOOK_IX_DISCRIMINATOR: u8 = 136;
pub const COMPACT_ACTIVE_BOOK_IX_DISCRIMINATOR: u8 = 137;
pub const CLOSE_ACTIVE_BOOK_IX_DISCRIMINATOR: u8 = 138;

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

   if unlikely(get_portfolio_mode(mm_encumbrance_pda)? != PORTFOLIO_MODE_STREAMING) {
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
         if unlikely(hdr.session_locked() == BOOK_LOCK_PROOF_SESSION) {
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
/// Data: none.
pub fn process_compact(accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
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
      log!("compact_active_book: accounts mismatch");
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
   verify_active_book_legs_pda(active_book_legs_pda, mm_program, mint.address())?;

   let mut rows_raw = active_book_rows_pda.try_borrow_mut()?;
   let rows_data = rows_raw.as_mut();
   let mut legs_raw = active_book_legs_pda.try_borrow_mut()?;
   let legs_data = legs_raw.as_mut();

   let (num_rows, old_leg_pool, old_num_ops) = {
      let hdr = unsafe { ActiveBookHeader::view_unchecked(&rows_data[..ACTIVE_BOOK_HEADER_LEN]) };
      if unlikely(hdr.session_locked() != 0) {
         return Err(SpammError::ProofSessionActive.into());
      }
      (
         hdr.num_rows() as usize,
         hdr.leg_pool_len() as usize,
         hdr.num_operators() as usize,
      )
   };
   if unlikely(old_num_ops > MAX_BOOK_OPERATORS) {
      return Err(ProgramError::InvalidAccountData);
   }
   let mut old_ops = [Address::default(); MAX_BOOK_OPERATORS];
   for i in 0..old_num_ops {
      old_ops[i] = *read_book_operator(rows_data, i as u8)?;
   }
   let mut op_remap = [u8::MAX; MAX_BOOK_OPERATORS];
   let mut new_ops = [Address::default(); MAX_BOOK_OPERATORS];
   let mut new_num_ops = 0usize;

   // In-place monotonic compaction: since rows are appended in strictly increasing `leg_start`
   // order, `write_leg <= row.leg_start` holds for every surviving row.
   let mut write_row = 0usize;
   let mut write_leg = 0u32;
   for read_row in 0..num_rows {
      let mut row = read_book_row(rows_data, read_row)?;
      if row.stake == 0 && row.reserved_profit == 0 {
         continue;
      }
      let n_legs = row.num_legs as u32;
      let old_start = row.leg_start;
      for l in 0..n_legs {
         let mut leg = read_book_leg(legs_data, old_start + l)?;
         let old_op = leg.operator_idx as usize;
         if unlikely(old_op >= old_num_ops) {
            return Err(ProgramError::InvalidAccountData);
         }
         if op_remap[old_op] == u8::MAX {
            op_remap[old_op] = new_num_ops as u8;
            new_ops[new_num_ops] = old_ops[old_op];
            new_num_ops += 1;
         }
         let new_op = op_remap[old_op];
         if write_leg != old_start || leg.operator_idx != new_op {
            leg.operator_idx = new_op;
            write_book_leg(legs_data, write_leg + l, &leg)?;
         }
      }
      row.leg_start = write_leg;
      write_leg = write_leg
         .checked_add(n_legs)
         .ok_or(ProgramError::ArithmeticOverflow)?;
      if write_row != read_row || row.leg_start != old_start {
         write_book_row(rows_data, write_row, &row)?;
      }
      write_row += 1;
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
   if verify_authority(authority, config_pda).is_err() {
      verify_mm_admin(authority, mm_program, mm_config_pda)?;
   }

   verify_active_book_rows_pda(active_book_rows_pda, mm_program, mint.address())?;
   verify_active_book_legs_pda(active_book_legs_pda, mm_program, mint.address())?;

   if unlikely(get_open_total_payout(mm_encumbrance_pda)? != 0) {
      return Err(SpammError::PortfolioBookNotEmpty.into());
   }
   {
      let raw = active_book_rows_pda.try_borrow()?;
      let hdr = unsafe { ActiveBookHeader::view_unchecked(&raw[..ACTIVE_BOOK_HEADER_LEN]) };
      if unlikely(hdr.session_locked() != 0) {
         return Err(SpammError::ProofSessionActive.into());
      }
   }

   close_pda_return_rent(active_book_rows_pda, rent_recipient)?;
   close_pda_return_rent(active_book_legs_pda, rent_recipient)?;
   Ok(())
}
