//! `EventSeqPDA` layout and valid-sequence-timestamp verification.
//!
//! Seeds: `["event_seq", operator, event_id_wire]`.
//! Stores sorted `(seq: u16, max_valid_ts: u64)` entries where `max_valid_ts` is the final valid
//! Unix timestamp for bets placed at `event_state_sequence == seq`. Any live bet whose timestamp
//! exceeds `max_valid_ts` for its `event_state_sequence` is rejected at settle time until rolled back.

use pinocchio::{
   AccountView, Address, ProgramResult, address::address_eq, error::ProgramError, hint::unlikely,
};
use pinocchio_log::log;
use pinocchio_system::ID as SYSTEM_ID;
use zeropod::{Layout, ZeroPod};

use crate::{
   ID, assert_wire_fields,
   constants::ADDRESS_LEN,
   errors::SpammError,
   helpers::{derive_event_seq_pda, find_event_seq_pda},
   state::ids::EventId,
};

pub const EVENT_SEQ_SEED: &[u8] = b"event_seq";
pub const EVENT_SEQ_DISCRIMINATOR: u8 = 16;
pub const MAX_EVENT_SEQ_ENTRIES: usize = 512;

#[derive(Copy, Clone, ZeroPod)]
#[repr(C)]
pub struct EventSeqPdaHeader {
   pub discriminator: u8,
   pub bump: u8,
   pub count: u16,
   pub updated_at: u64,
}

assert_wire_fields!(EventSeqPdaHeader;
   discriminator: 1,
   bump: 1,
   count: 2,
   updated_at: 8,
);

pub const EVENT_SEQ_HEADER_LEN: usize = match EventSeqPdaHeader::SIZE {
   Some(n) => n,
   None => panic!("EventSeqPdaHeader must be fixed-size"),
};

#[derive(Copy, Clone, ZeroPod, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct EventSeqEntry {
   pub seq: u16,
   pub max_valid_ts: u64,
}

assert_wire_fields!(EventSeqEntry;
   seq: 2,
   max_valid_ts: 8,
);

pub const EVENT_SEQ_ENTRY_LEN: usize = match EventSeqEntry::SIZE {
   Some(n) => n,
   None => panic!("EventSeqEntry must be fixed-size"),
};

#[inline(always)]
pub const fn event_seq_account_len(count: usize) -> usize {
   EVENT_SEQ_HEADER_LEN + count * EVENT_SEQ_ENTRY_LEN
}

/// Wire prefix for `post_event_seq` (`107`) before `[EventSeqEntry; N]` (`43` bytes).
#[derive(Copy, Clone, ZeroPod)]
#[repr(C)]
pub struct PostEventSeqIxHeader {
   pub event_id: EventId,
   pub operator: Address,
}

assert_wire_fields!(PostEventSeqIxHeader;
   event_id: EventId::WIRE_SIZE,
   operator: ADDRESS_LEN,
);

pub const POST_EVENT_SEQ_IX_HEADER_LEN: usize = match PostEventSeqIxHeader::SIZE {
   Some(n) => n,
   None => panic!("PostEventSeqIxHeader must be fixed-size"),
};

impl EventSeqPdaHeader {
   #[inline(always)]
   pub fn decode(data: &[u8]) -> Result<Self, ProgramError> {
      if unlikely(data.len() < EVENT_SEQ_HEADER_LEN || data[0] != EVENT_SEQ_DISCRIMINATOR) {
         return Err(ProgramError::InvalidAccountData);
      }
      // SAFETY: length and discriminator checked.
      let hdr = Self::own(unsafe { Self::view_unchecked(&data[..EVENT_SEQ_HEADER_LEN]) });
      let expected_len = event_seq_account_len(hdr.count as usize);
      if unlikely(hdr.count as usize > MAX_EVENT_SEQ_ENTRIES || data.len() != expected_len) {
         return Err(ProgramError::InvalidAccountData);
      }
      Ok(hdr)
   }
}

#[inline(always)]
pub fn read_event_seq_entry(data: &[u8], idx: usize) -> Result<EventSeqEntry, ProgramError> {
   let off = EVENT_SEQ_HEADER_LEN + idx * EVENT_SEQ_ENTRY_LEN;
   let end = off + EVENT_SEQ_ENTRY_LEN;
   if unlikely(end > data.len()) {
      return Err(ProgramError::InvalidAccountData);
   }
   // SAFETY: bounds checked.
   Ok(EventSeqEntry::own(unsafe {
      EventSeqEntry::view_unchecked(&data[off..end])
   }))
}

#[inline(always)]
pub fn write_event_seq_entry(
   data: &mut [u8],
   idx: usize,
   entry: &EventSeqEntry,
) -> ProgramResult {
   let off = EVENT_SEQ_HEADER_LEN + idx * EVENT_SEQ_ENTRY_LEN;
   let end = off + EVENT_SEQ_ENTRY_LEN;
   if unlikely(end > data.len()) {
      return Err(ProgramError::AccountDataTooSmall);
   }
   zeropod::write(entry, &mut data[off..end])?;
   Ok(())
}

/// Binary-search sorted `EventSeqPDA` bytes for `bet_seq` and enforce `bet_ts <= max_valid_ts`.
#[inline(always)]
pub fn check_seq_timestamp_in_bytes(
   data: &[u8],
   count: usize,
   bet_seq: u16,
   bet_ts: u64,
   require_exists: bool,
) -> ProgramResult {
   let mut lo = 0usize;
   let mut hi = count;
   while lo < hi {
      let mid = lo + ((hi - lo) >> 1);
      let entry = read_event_seq_entry(data, mid)?;
      if entry.seq < bet_seq {
         lo = mid + 1;
      } else if entry.seq > bet_seq {
         hi = mid;
      } else {
         if unlikely(bet_ts > entry.max_valid_ts) {
            log!(
               "event_seq: bet ts {} > max_valid_ts {} for seq {}",
               bet_ts,
               entry.max_valid_ts,
               bet_seq as u64
            );
            return Err(SpammError::BetOutsideValidSeqRange.into());
         }
         return Ok(());
      }
   }
   if unlikely(lo < count || require_exists) {
      log!("event_seq: seq {} skipped or unposted", bet_seq as u64);
      return Err(SpammError::BetOutsideValidSeqRange.into());
   }
   Ok(())
}

/// Verify `event_seq_pda` is the exact PDA for `(operator, event_id)` and that `(bet_seq, bet_ts)`
/// falls within the valid timestamp bound for `bet_seq`.
/// When `require_exists` is `true` (settlement), an uninitialized `EventSeqPDA` errors with
/// `SpammError::ResultNotPosted` rather than silently succeeding.
pub fn verify_bet_valid_in_event_seq(
   event_seq_pda: &AccountView,
   operator: &Address,
   event_id: &EventId,
   bet_seq: u16,
   bet_ts: u64,
   require_exists: bool,
) -> ProgramResult {
   let event_id_wire = event_id.as_wire_bytes();
   if event_seq_pda.is_data_empty() && event_seq_pda.owned_by(&SYSTEM_ID) {
      let (expected, _) = find_event_seq_pda(operator, &event_id_wire);
      if unlikely(!address_eq(event_seq_pda.address(), &expected)) {
         log!("event_seq: uninitialized account does not match derived EventSeqPDA");
         return Err(ProgramError::InvalidSeeds);
      }
      if require_exists {
         log!("event_seq: EventSeqPDA does not exist");
         return Err(SpammError::ResultNotPosted.into());
      }
      return Ok(());
   }
   if unlikely(!event_seq_pda.owned_by(&ID)) {
      log!("event_seq: invalid owner");
      return Err(ProgramError::InvalidAccountOwner);
   }
   let raw = event_seq_pda.try_borrow()?;
   let data = raw.as_ref();
   let hdr = EventSeqPdaHeader::decode(data)?;
   let expected = derive_event_seq_pda(operator, &event_id_wire, hdr.bump);
   if unlikely(!address_eq(event_seq_pda.address(), &expected)) {
      log!("event_seq: PDA seeds mismatch");
      return Err(ProgramError::InvalidSeeds);
   }
   check_seq_timestamp_in_bytes(data, hdr.count as usize, bet_seq, bet_ts, require_exists)
}
