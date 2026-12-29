//! Per-MM per-mint encumbrance, Mode 1 portfolio-log, and optional trailing `NRB1` ring buffer PDA
//! (`["encumbrance", mm, mint]`, disc `5`).

use pinocchio::{Address, error::ProgramError, hint::unlikely};
use zeropod::{Layout, ZeroPod};

use crate::{
   assert_wire_fields,
   constants::ADDRESS_LEN,
   readers::{read_u16_le_unchecked, read_u64_le_unchecked},
   writers::write_u16_le_unchecked,
};

pub const MM_ENCUMBRANCE_PDA_SEED: &[u8] = b"encumbrance";
pub const MM_ENCUMBRANCE_PDA_DISCRIMINATOR: u8 = 5;

pub const PORTFOLIO_MODE_GRIDS: u8 = 0;
pub const PORTFOLIO_MODE_STREAMING: u8 = 1;
pub const PORTFOLIO_MODE_HYBRID: u8 = 2;

#[inline(always)]
pub const fn is_mode0_enabled(mode: u8) -> bool {
   mode == PORTFOLIO_MODE_GRIDS || mode == PORTFOLIO_MODE_HYBRID
}

#[inline(always)]
pub const fn is_mode1_enabled(mode: u8) -> bool {
   mode == PORTFOLIO_MODE_STREAMING || mode == PORTFOLIO_MODE_HYBRID
}

pub const MODE1_LOG_BUF_MAGIC: [u8; 4] = *b"NRB1";
pub const MODE1_LOG_BUF_HEADER_LEN: usize = 36;

#[derive(Copy, Clone, ZeroPod)]
#[repr(C)]
pub struct MmEncumbrancePdaData {
   pub discriminator: u8,
   pub bump: u8,
   /// Reserved collateral floor for Mode 0 grids + Mode 0 gross-only tickets.
   pub encumbrance_mode0: u64,
   /// Reserved collateral floor for Mode 1 streaming tickets.
   pub encumbrance_mode1: u64,
   /// Open cashout tickets where this MM is the filling MM for this mint.
   pub open_cashout_tickets: u32,
   /// `0` = Mode 0 (grids/staircases), `1` = Mode 1 (streaming), `2` = Mode 2 (hybrid).
   pub portfolio_mode: u8,
   /// Monotonic counter incremented on every Mode 1 fill, settle, or late rollback.
   pub seq: u64,
   /// Rolling sha256 commitment of Mode 1 ADD/REMOVE/ROLLBACK events.
   pub log_hash: [u8; 32],
   /// Exact sum of gross `total_payout = stake + reserved_profit` across all open Mode 1 bets (`0` => Mode 1 book empty).
   pub open_total_payout_mode1: u64,
   /// Wrapping running total of gross `stake + reserved_profit` added by Mode 1 fills (plus late-rollback bumps).
   pub cum_payout_added: u64,
   /// Wrapping running total of actual tokens transferred out of `liability_ata` on Mode 1 settles.
   pub cum_payouts_paid: u64,
   /// Loss portion (`total_payout - actual_payout_paid_out`) released synchronously for tickets filled after `snap_seq`.
   pub post_snap_unverified_loss_released: u64,
   /// Last verified Mode 1 checkpoint sequence.
   pub verified_seq: u64,
   /// Last verified Mode 1 checkpoint log hash.
   pub verified_log_hash: [u8; 32],
   /// Unix timestamp of the last finalized Mode 1 proof.
   pub last_verified_ts: u64,
   /// Active frozen snapshot sequence for an in-flight proof.
   pub snap_seq: u64,
   /// Active frozen snapshot log hash.
   pub snap_log_hash: [u8; 32],
   /// `cum_payout_added` captured at `snapshot_portfolio`.
   pub snap_cum_payout_added: u64,
   /// `cum_payouts_paid` captured at `snapshot_portfolio`.
   pub snap_cum_payouts_paid: u64,
   /// Unix timestamp captured at `snapshot_portfolio` for Mode 1 rollback-window checks.
   pub snap_ts: u64,
   /// Canonical MM collateral ATA (`mm_config_pda` / `mint`), verified once at `init_mm_mint_vault`.
   pub mm_token_account: Address,
   /// Canonical MM liability ATA (`mm_encumbrance_pda` / `mint`), verified once at `init_mm_mint_vault`.
   pub mm_liability_ata: Address,
}

assert_wire_fields!(MmEncumbrancePdaData;
   discriminator: 1,
   bump: 1,
   encumbrance_mode0: 8,
   encumbrance_mode1: 8,
   open_cashout_tickets: 4,
   portfolio_mode: 1,
   seq: 8,
   log_hash: 32,
   open_total_payout_mode1: 8,
   cum_payout_added: 8,
   cum_payouts_paid: 8,
   post_snap_unverified_loss_released: 8,
   verified_seq: 8,
   verified_log_hash: 32,
   last_verified_ts: 8,
   snap_seq: 8,
   snap_log_hash: 32,
   snap_cum_payout_added: 8,
   snap_cum_payouts_paid: 8,
   snap_ts: 8,
   mm_token_account: ADDRESS_LEN,
   mm_liability_ata: ADDRESS_LEN,
);

pub const MM_ENCUMBRANCE_PDA_LEN: usize = match MmEncumbrancePdaData::SIZE {
   Some(n) => n,
   None => panic!("MmEncumbrancePdaData must be fixed-size"),
};

/// Upper bound on trailing ring capacity (enforced in `grow_mode1_log_buf`).
/// Set to Solana's 10 MB account limit for now; single-constant tweak if resource-based
/// tx pricing / loaded-account fees later warrant a tighter cap.
pub const MAX_MODE1_LOG_BUF_CAPACITY: usize =
   10 * 1024 * 1024 - MM_ENCUMBRANCE_PDA_LEN - MODE1_LOG_BUF_HEADER_LEN;

#[derive(Copy, Clone, ZeroPod)]
#[repr(C)]
pub struct Mode1LogBufferHeader {
   pub magic: [u8; 4],
   pub head_offset: u32,
   pub tail_offset: u32,
   pub used_bytes: u32,
   pub oldest_seq: u64,
   pub newest_seq: u64,
   pub capacity: u32,
}

assert_wire_fields!(Mode1LogBufferHeader;
   magic: 4,
   head_offset: 4,
   tail_offset: 4,
   used_bytes: 4,
   oldest_seq: 8,
   newest_seq: 8,
   capacity: 4,
);

const _: () = assert!(
   match Mode1LogBufferHeader::SIZE {
      Some(n) => n,
      None => panic!("Mode1LogBufferHeader must be fixed-size"),
   } == MODE1_LOG_BUF_HEADER_LEN
);

impl Mode1LogBufferHeader {
   #[inline(always)]
   pub fn view_checked(data: &[u8]) -> Option<&Mode1LogBufferHeaderView> {
      if data.len() < MM_ENCUMBRANCE_PDA_LEN + MODE1_LOG_BUF_HEADER_LEN {
         return None;
      }
      let hdr_slice = &data[MM_ENCUMBRANCE_PDA_LEN..MM_ENCUMBRANCE_PDA_LEN + MODE1_LOG_BUF_HEADER_LEN];
      // SAFETY: length checked.
      let view = unsafe { Self::view_unchecked(hdr_slice) };
      let magic: [u8; 4] = zeropod::ZeroPod::own(view.magic());
      if magic != MODE1_LOG_BUF_MAGIC {
         return None;
      }
      Some(view)
   }

   #[inline(always)]
   pub fn view_checked_mut(data: &mut [u8]) -> Option<&mut Mode1LogBufferHeaderView> {
      if data.len() < MM_ENCUMBRANCE_PDA_LEN + MODE1_LOG_BUF_HEADER_LEN {
         return None;
      }
      let hdr_slice =
         &mut data[MM_ENCUMBRANCE_PDA_LEN..MM_ENCUMBRANCE_PDA_LEN + MODE1_LOG_BUF_HEADER_LEN];
      // SAFETY: length checked.
      let view = unsafe { Self::view_unchecked_mut(hdr_slice) };
      let magic: [u8; 4] = zeropod::ZeroPod::own(view.magic());
      if magic != MODE1_LOG_BUF_MAGIC {
         return None;
      }
      Some(view)
   }
}

/// Evict the oldest entry (or trailing wrap pad) at `head_offset`.
#[inline(always)]
fn evict_one_ring_entry(
   ring: &[u8],
   capacity: usize,
   head: &mut usize,
   used: &mut usize,
) {
   if capacity - *head < 2 {
      let pad = capacity - *head;
      *head = 0;
      *used = used.saturating_sub(pad);
      return;
   }
   let rec_len = unsafe { read_u16_le_unchecked(ring.as_ptr(), *head) } as usize;
   if rec_len == 0 {
      let pad = capacity - *head;
      *head = 0;
      *used = used.saturating_sub(pad);
      return;
   }
   let total = 2 + rec_len;
   *head += total;
   if *head >= capacity {
      *head = 0;
   }
   *used = used.saturating_sub(total);
}

/// Best-effort append of a compact `NV1L` record (`[u16 len][op][seq..end]`) into the trailing
/// `NRB1` ring buffer inside `enc_data`. Never fails the calling fill/settle/rollback instruction:
/// if uninitialized or the record exceeds `capacity`, silently skips the ring write (self-CPI
/// always records the event unconditionally).
#[inline(never)]
pub fn try_append_mode1_ring_record(enc_data: &mut [u8], nv1l_payload: &[u8], seq: u64) {
   let ring_start = MM_ENCUMBRANCE_PDA_LEN + MODE1_LOG_BUF_HEADER_LEN;
   if enc_data.len() < ring_start || nv1l_payload.len() < 38 {
      return;
   }
   let (mut head, mut tail, mut used, mut oldest_seq, capacity) = {
      let Some(hdr) = Mode1LogBufferHeader::view_checked(enc_data) else {
         return;
      };
      let cap = hdr.capacity() as usize;
      if cap == 0 || enc_data.len() < ring_start + cap {
         return;
      }
      (
         hdr.head_offset() as usize,
         hdr.tail_offset() as usize,
         hdr.used_bytes() as usize,
         hdr.oldest_seq(),
         cap,
      )
   };

   // Compact record omits magic(4) + version(1) + encumbrance_pda(32) = 37 bytes.
   let op_byte = nv1l_payload[5];
   let tail_bytes = &nv1l_payload[38..];
   let compact_len = 1 + tail_bytes.len();
   let record_total_len = 2 + compact_len;
   if record_total_len > capacity || compact_len > u16::MAX as usize {
      return;
   }

   let was_empty = used == 0;
   let ring = &mut enc_data[ring_start..ring_start + capacity];
   if was_empty {
      head = 0;
      tail = 0;
   } else if head >= capacity || tail >= capacity || used > capacity {
      // Defensive reset if ever corrupted; self-CPI remains the source of truth.
      head = 0;
      tail = 0;
      used = 0;
   }

   // Wrap handling if the new record does not fit contiguously at `tail`.
   if tail + record_total_len > capacity {
      let tail_pad = capacity - tail;
      while used + tail_pad > capacity && used > 0 {
         evict_one_ring_entry(ring, capacity, &mut head, &mut used);
      }
      if used == 0 {
         head = 0;
         tail = 0;
      } else {
         if tail_pad >= 2 {
            unsafe { write_u16_le_unchecked(ring.as_mut_ptr(), tail, 0) };
         }
         tail = 0;
         used += tail_pad;
      }
   }

   // Evict oldest records until there is room for `record_total_len`.
   while used + record_total_len > capacity && used > 0 {
      evict_one_ring_entry(ring, capacity, &mut head, &mut used);
      if used == 0 {
         head = 0;
         tail = 0;
         oldest_seq = 0;
         break;
      }
   }

   // Write `[compact_len: u16 LE][op: u8][seq..end]` at `tail`.
   unsafe { write_u16_le_unchecked(ring.as_mut_ptr(), tail, compact_len as u16) };
   ring[tail + 2] = op_byte;
   ring[tail + 3..tail + record_total_len].copy_from_slice(tail_bytes);
   tail += record_total_len;
   if tail == capacity {
      tail = 0;
   }
   used += record_total_len;

   // Refresh `oldest_seq` by skipping any leading wrap sentinel / 1-byte tail pad.
   while used > 0 {
      if capacity - head < 2 {
         let pad = capacity - head;
         head = 0;
         used = used.saturating_sub(pad);
         continue;
      }
      let len = unsafe { read_u16_le_unchecked(ring.as_ptr(), head) } as usize;
      if len == 0 {
         let pad = capacity - head;
         head = 0;
         used = used.saturating_sub(pad);
         continue;
      }
      if head + 2 + 9 <= capacity {
         oldest_seq = unsafe { read_u64_le_unchecked(ring.as_ptr(), head + 3) };
      } else {
         oldest_seq = seq;
      }
      break;
   }
   if used == 0 {
      oldest_seq = 0;
   }

   if let Some(hdr) = Mode1LogBufferHeader::view_checked_mut(enc_data) {
      let _ = hdr.set_head_offset(head as u32);
      let _ = hdr.set_tail_offset(tail as u32);
      let _ = hdr.set_used_bytes(used as u32);
      let _ = hdr.set_oldest_seq(oldest_seq);
      let _ = hdr.set_newest_seq(seq);
   }
}

impl MmEncumbrancePdaData {
   #[inline(always)]
   pub const fn new(bump: u8, mm_token_account: Address, mm_liability_ata: Address) -> Self {
      Self {
         discriminator: MM_ENCUMBRANCE_PDA_DISCRIMINATOR,
         bump,
         encumbrance_mode0: 0,
         encumbrance_mode1: 0,
         open_cashout_tickets: 0,
         portfolio_mode: PORTFOLIO_MODE_GRIDS,
         seq: 0,
         log_hash: [0u8; 32],
         open_total_payout_mode1: 0,
         cum_payout_added: 0,
         cum_payouts_paid: 0,
         post_snap_unverified_loss_released: 0,
         verified_seq: 0,
         verified_log_hash: [0u8; 32],
         last_verified_ts: 0,
         snap_seq: 0,
         snap_log_hash: [0u8; 32],
         snap_cum_payout_added: 0,
         snap_cum_payouts_paid: 0,
         snap_ts: 0,
         mm_token_account,
         mm_liability_ata,
      }
   }

   #[inline(always)]
   pub fn view_checked(data: &[u8]) -> Result<&MmEncumbrancePdaDataView, ProgramError> {
      if unlikely(data.len() < MM_ENCUMBRANCE_PDA_LEN) {
         return Err(ProgramError::InvalidAccountData);
      }
      // SAFETY: length checked.
      Ok(unsafe { Self::view_unchecked(&data[..MM_ENCUMBRANCE_PDA_LEN]) })
   }

   #[inline(always)]
   pub fn view_checked_mut(data: &mut [u8]) -> Result<&mut MmEncumbrancePdaDataView, ProgramError> {
      if unlikely(data.len() < MM_ENCUMBRANCE_PDA_LEN) {
         return Err(ProgramError::InvalidAccountData);
      }
      // SAFETY: length checked.
      Ok(unsafe { Self::view_unchecked_mut(&mut data[..MM_ENCUMBRANCE_PDA_LEN]) })
   }

   #[inline(always)]
   pub fn total_encumbrance_of(view: &MmEncumbrancePdaDataView) -> Result<u64, ProgramError> {
      view
         .encumbrance_mode0()
         .checked_add(view.encumbrance_mode1())
         .ok_or(ProgramError::ArithmeticOverflow)
   }

   #[inline(always)]
   pub fn read_bump(data: &[u8]) -> Result<u8, ProgramError> {
      Ok(Self::view_checked(data)?.bump())
   }

   #[inline(always)]
   pub fn read_encumbrance_mode0(data: &[u8]) -> Result<u64, ProgramError> {
      Ok(Self::view_checked(data)?.encumbrance_mode0())
   }

   #[inline(always)]
   pub fn read_encumbrance_mode1(data: &[u8]) -> Result<u64, ProgramError> {
      Ok(Self::view_checked(data)?.encumbrance_mode1())
   }

   #[inline(always)]
   pub fn read_total_encumbrance(data: &[u8]) -> Result<u64, ProgramError> {
      let view = Self::view_checked(data)?;
      Self::total_encumbrance_of(view)
   }

   #[inline(always)]
   pub fn read_open_cashout_tickets(data: &[u8]) -> Result<u32, ProgramError> {
      Ok(Self::view_checked(data)?.open_cashout_tickets())
   }

   #[inline(always)]
   pub fn read_portfolio_mode(data: &[u8]) -> Result<u8, ProgramError> {
      Ok(Self::view_checked(data)?.portfolio_mode())
   }

   #[inline(always)]
   pub fn read_open_total_payout_mode1(data: &[u8]) -> Result<u64, ProgramError> {
      Ok(Self::view_checked(data)?.open_total_payout_mode1())
   }

   #[inline(always)]
   pub fn write_encumbrance_mode0(data: &mut [u8], encumbrance_mode0: u64) -> Result<(), ProgramError> {
      Self::view_checked_mut(data)?.set_encumbrance_mode0(encumbrance_mode0)?;
      Ok(())
   }

   #[inline(always)]
   pub fn write_encumbrance_mode1(data: &mut [u8], encumbrance_mode1: u64) -> Result<(), ProgramError> {
      Self::view_checked_mut(data)?.set_encumbrance_mode1(encumbrance_mode1)?;
      Ok(())
   }

   #[inline(always)]
   pub fn write_open_cashout_tickets(
      data: &mut [u8],
      open_cashout_tickets: u32,
   ) -> Result<(), ProgramError> {
      Self::view_checked_mut(data)?.set_open_cashout_tickets(open_cashout_tickets)?;
      Ok(())
   }

   #[inline(always)]
   pub fn write_portfolio_mode(data: &mut [u8], mode: u8) -> Result<(), ProgramError> {
      Self::view_checked_mut(data)?.set_portfolio_mode(mode)?;
      Ok(())
   }
}
