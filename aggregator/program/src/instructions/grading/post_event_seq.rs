//! Create or append to an `EventSeqPDA` recording `(seq: u16, max_valid_ts: u64)` final valid
//! timestamps per `event_state_sequence` for `(operator, event_id)`.
//!
//! Strictly append-only: each incoming entry must have `seq` strictly greater than the previous
//! entry (and the existing tail entry, or `0` for a fresh account). Gaps are allowed for invalid
//! sequences that are skipped.
//!
//! Accounts (6):
//! 0. `authority` (writable signer) — `operator` or `config.authority`; pays rent / realloc top-up
//! 1. `config_pda` (readonly)
//! 2. `event_seq_pda` (writable)
//! 3. `rent_sysvar` (readonly)
//! 4. `system_program` (readonly)
//! 5. `clock_sysvar` (readonly)
//!
//! Data: [`PostEventSeqIxHeader`] (43 bytes) + `[EventSeqEntry; N]` (`N >= 1`, strictly ascending `seq`).

use pinocchio::{
   AccountView, ProgramResult, address::address_eq,
   cpi::{Seed, Signer},
   error::ProgramError, hint::unlikely,
};
use pinocchio_log::log;
use pinocchio_system::ID as SYSTEM_ID;
use zeropod::Layout;
use zeropod::ZeroPod;

use crate::{
   ID,
   helpers::{
      clock_unix_timestamp_u64, create_pda_account, find_event_seq_pda, get_rent,
      top_up_and_resize_pda, verify_authority, verify_clock_sysvar, verify_config_pda,
      verify_rent_sysvar, verify_signer, verify_system_program,
   },
   state::{
      EVENT_SEQ_DISCRIMINATOR, EVENT_SEQ_ENTRY_LEN, EVENT_SEQ_HEADER_LEN, EVENT_SEQ_SEED,
      EventId, EventSeqEntry, EventSeqPdaHeader, MAX_EVENT_SEQ_ENTRIES,
      POST_EVENT_SEQ_IX_HEADER_LEN, PostEventSeqIxHeader, event_seq_account_len,
      read_event_seq_entry,
   },
};

pub const POST_EVENT_SEQ_IX_DISCRIMINATOR: u8 = 107;

#[inline(always)]
fn read_ix_entry(entries_bytes: &[u8], idx: usize) -> EventSeqEntry {
   let off = idx * EVENT_SEQ_ENTRY_LEN;
   // SAFETY: caller verified `entries_bytes.len() == count * EVENT_SEQ_ENTRY_LEN` and `idx < count`.
   EventSeqEntry::own(unsafe {
      EventSeqEntry::view_unchecked(&entries_bytes[off..off + EVENT_SEQ_ENTRY_LEN])
   })
}

#[inline(always)]
fn validate_strictly_ascending(entries_bytes: &[u8], in_count: usize, mut prev_seq: u16) -> ProgramResult {
   for i in 0..in_count {
      let seq = read_ix_entry(entries_bytes, i).seq;
      if unlikely(seq <= prev_seq) {
         log!("post_event_seq: entries must have strictly ascending seq > last_seq");
         return Err(ProgramError::InvalidInstructionData);
      }
      prev_seq = seq;
   }
   Ok(())
}

#[inline(always)]
fn write_header(out: &mut [u8], bump: u8, count: usize, updated_at: u64) -> ProgramResult {
   let hdr = EventSeqPdaHeader {
      discriminator: EVENT_SEQ_DISCRIMINATOR,
      bump,
      count: count as u16,
      updated_at,
   };
   zeropod::write(&hdr, &mut out[..EVENT_SEQ_HEADER_LEN])?;
   Ok(())
}

pub fn process(accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
   let [
      authority,
      config_pda,
      event_seq_pda,
      rent_sysvar,
      system_program,
      clock_sysvar,
   ] = accounts else {
      log!("post_event_seq: accounts mismatch");
      return Err(ProgramError::NotEnoughAccountKeys);
   };

   if unlikely(data.len() < POST_EVENT_SEQ_IX_HEADER_LEN + EVENT_SEQ_ENTRY_LEN) {
      log!("post_event_seq: instruction data too short");
      return Err(ProgramError::InvalidInstructionData);
   }
   let entries_bytes = &data[POST_EVENT_SEQ_IX_HEADER_LEN..];
   if unlikely(entries_bytes.len() % EVENT_SEQ_ENTRY_LEN != 0) {
      log!("post_event_seq: trailing entries misaligned");
      return Err(ProgramError::InvalidInstructionData);
   }
   let in_count = entries_bytes.len() / EVENT_SEQ_ENTRY_LEN;
   if unlikely(in_count == 0 || in_count > MAX_EVENT_SEQ_ENTRIES) {
      return Err(ProgramError::InvalidInstructionData);
   }

   // SAFETY: `data.len() >= POST_EVENT_SEQ_IX_HEADER_LEN` checked above.
   let ix_hdr =
      unsafe { PostEventSeqIxHeader::view_unchecked(&data[..POST_EVENT_SEQ_IX_HEADER_LEN]) };
   let operator = ix_hdr.operator();
   let event_id = EventId::own(ix_hdr.event_id());

   verify_signer(authority)?;
   verify_config_pda(config_pda, true)?;
   verify_rent_sysvar(rent_sysvar)?;
   verify_system_program(system_program)?;
   verify_clock_sysvar(clock_sysvar)?;

   if !address_eq(authority.address(), operator) {
      verify_authority(authority, config_pda)?;
   }

   let event_id_wire = event_id.as_wire_bytes();
   let (expected, bump) = find_event_seq_pda(operator, &event_id_wire);
   if unlikely(!address_eq(event_seq_pda.address(), &expected)) {
      log!("post_event_seq: event_seq_pda seeds mismatch");
      return Err(ProgramError::InvalidSeeds);
   }

   let now = clock_unix_timestamp_u64(clock_sysvar)?;

   if event_seq_pda.data_len() == 0 && event_seq_pda.owned_by(&SYSTEM_ID) {
      validate_strictly_ascending(entries_bytes, in_count, 0)?;
      let space = event_seq_account_len(in_count);
      let bump_seed = [bump];
      let signer_seeds = [
         Seed::from(EVENT_SEQ_SEED),
         Seed::from(operator.as_ref()),
         Seed::from(event_id_wire.as_slice()),
         Seed::from(&bump_seed),
      ];
      create_pda_account(
         authority,
         event_seq_pda,
         get_rent(rent_sysvar, space as u64)?,
         space as u64,
         &ID,
         &[Signer::from(&signer_seeds)],
      )?;
      let mut raw = event_seq_pda.try_borrow_mut()?;
      let out = raw.as_mut();
      write_header(out, bump, in_count, now)?;
      out[EVENT_SEQ_HEADER_LEN..space].copy_from_slice(entries_bytes);
      return Ok(());
   }

   if unlikely(!event_seq_pda.owned_by(&ID)) {
      return Err(ProgramError::InvalidAccountOwner);
   }

   let (old_count, last_seq) = {
      let raw = event_seq_pda.try_borrow()?;
      let cur_data = raw.as_ref();
      let hdr = EventSeqPdaHeader::decode(cur_data)?;
      if unlikely(hdr.bump != bump) {
         return Err(ProgramError::InvalidAccountData);
      }
      let oc = hdr.count as usize;
      let tail = if oc > 0 { read_event_seq_entry(cur_data, oc - 1)?.seq } else { 0 };
      (oc, tail)
   };

   validate_strictly_ascending(entries_bytes, in_count, last_seq)?;

   let new_count = old_count
      .checked_add(in_count)
      .ok_or(ProgramError::ArithmeticOverflow)?;
   if unlikely(new_count > MAX_EVENT_SEQ_ENTRIES) {
      log!("post_event_seq: exceeds MAX_EVENT_SEQ_ENTRIES");
      return Err(ProgramError::AccountDataTooSmall);
   }

   let new_space = event_seq_account_len(new_count);
   top_up_and_resize_pda(event_seq_pda, authority, rent_sysvar, new_space)?;

   let mut raw = event_seq_pda.try_borrow_mut()?;
   let out = raw.as_mut();
   let write_off = event_seq_account_len(old_count);
   out[write_off..new_space].copy_from_slice(entries_bytes);
   write_header(out, bump, new_count, now)
}
