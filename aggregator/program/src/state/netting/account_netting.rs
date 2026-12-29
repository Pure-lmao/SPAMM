//! Mode 0 per-MM per-(event, period, operator, mint) instant netting PDA.
//!
//! Seeds: `["netting", mm_program, event_id_wire, &[period], operator, mint]`.
//! Common 24-byte prefix shared by all 4 `NettingKind` variants (`1` FixedScorelineGrid,
//! `2` Dynamic2DStaircase, `3` Separate1DStaircases, `4` FightGrid):
//! `[0] discriminator (6), [1] bump, [2] netting_kind (1..=4), [3] period, [4..15] event_id,
//! [15] route_new_to_mode1, [16..24] event_cancelled_payout`.
//!
//! Cells store **half-atoms** (`2x` token units) so quarter-ball `HalfWon` (`2*stake + profit`)
//! and `HalfLost` (`stake`) contributions are strictly linear across arbitrary odd partial cashouts.
//! Peak fields and `event_cancelled_payout` remain in `1x` token atoms via `ceil_half_atoms`.

use pinocchio::{AccountView, error::ProgramError, hint::unlikely};
use zeropod::ZeroPod;

use crate::{
   assert_wire_fields,
   constants::MAX_RFQ_PARLAY_LEGS,
   helpers::top_up_and_resize_pda,
   readers::{read_i16_le_unchecked, read_u64_le_unchecked},
   state::{
      EventId, MarketId,
      account_bet::BetResult,
      account_result::{evaluate_fight_market, evaluate_score_market},
      netting_grids::{
         AxisCuts, FIXED_GRID_CELLS, GridLegSpec, MAX_1D_CELLS, MAX_1D_CUTS, MAX_2D_MARGIN_CUTS,
         MAX_2D_TOTAL_CUTS, NettingKind, band_bounds, band_rep, count_missing_cuts,
         evaluate_margin_total_market, fight_grid_cell_count, fight_grid_market_eligible,
         fight_grid_rep_outcome, find_cut, fixed_grid_market_eligible, fixed_grid_rep_score,
         is_impossible_2d_box, staircase_cuts_for_market,
      },
   },
   writers::{write_i16_le_unchecked, write_u64_le_unchecked},
};

pub const NETTING_PDA_SEED: &[u8] = b"netting";
pub const NETTING_PDA_DISCRIMINATOR: u8 = 6;

#[derive(Copy, Clone, ZeroPod)]
#[repr(C)]
pub struct NettingCommonHeader {
   pub discriminator: u8,
   pub bump: u8,
   pub netting_kind: u8,
   pub period: u8,
   pub event_id: EventId,
   /// `0` = normal (accept new Mode 0 fills), `1` = frozen (new fills route to Mode 1 in Mode 2).
   pub route_new_to_mode1: u8,
   /// Total payout owed if this event is `Cancelled` (sum of netted stakes).
   pub event_cancelled_payout: u64,
}

assert_wire_fields!(NettingCommonHeader;
   discriminator: 1,
   bump: 1,
   netting_kind: 1,
   period: 1,
   event_id: EventId::WIRE_SIZE,
   route_new_to_mode1: 1,
   event_cancelled_payout: 8,
);

pub const NETTING_COMMON_HEADER_LEN: usize = match NettingCommonHeader::SIZE {
   Some(n) => n,
   None => panic!("NettingCommonHeader must be fixed-size"),
};
pub const NETTING_PDA_MIN_LEN: usize = NETTING_COMMON_HEADER_LEN;
pub const NETTING_FREEZE_OFFSET: usize = 15;
pub const NETTING_CANCEL_PAYOUT_OFFSET: usize = NETTING_COMMON_HEADER_LEN - 8;
pub const NETTING_SPORT_OFFSET: usize = 4 + 8 + 2;

/// Kind 1 (`FixedScorelineGrid`) & Kind 4 (`FightGrid`) fixed header before `u64` cells.
#[derive(Copy, Clone, ZeroPod)]
#[repr(C)]
pub struct GridPeakHeader {
   pub common: NettingCommonHeader,
   pub peak: u64,
}

assert_wire_fields!(GridPeakHeader;
   common: NETTING_COMMON_HEADER_LEN,
   peak: 8,
);

/// Kind 2 (`Dynamic2DStaircase`) fixed header before dynamic `(num_t + 1) * (num_m + 1)` cells.
#[derive(Copy, Clone, ZeroPod)]
#[repr(C)]
pub struct Dyn2DHeader {
   pub common: NettingCommonHeader,
   pub num_m: u8,
   pub num_t: u8,
   pub m_cuts: [i16; MAX_2D_MARGIN_CUTS],
   pub t_cuts: [i16; MAX_2D_TOTAL_CUTS],
   pub peak: u64,
}

assert_wire_fields!(Dyn2DHeader;
   common: NETTING_COMMON_HEADER_LEN,
   num_m: 1,
   num_t: 1,
   m_cuts: MAX_2D_MARGIN_CUTS * 2,
   t_cuts: MAX_2D_TOTAL_CUTS * 2,
   peak: 8,
);

/// Kind 3 (`Separate1DStaircases`) fixed header before margin and total cell arrays.
#[derive(Copy, Clone, ZeroPod)]
#[repr(C)]
pub struct Sep1DHeader {
   pub common: NettingCommonHeader,
   pub num_m: u8,
   pub num_t: u8,
   pub m_peak: u64,
   pub t_peak: u64,
   pub m_cuts: [i16; MAX_1D_CUTS],
   pub t_cuts: [i16; MAX_1D_CUTS],
}

assert_wire_fields!(Sep1DHeader;
   common: NETTING_COMMON_HEADER_LEN,
   num_m: 1,
   num_t: 1,
   m_peak: 8,
   t_peak: 8,
   m_cuts: MAX_1D_CUTS * 2,
   t_cuts: MAX_1D_CUTS * 2,
);

// Kind 1: FixedScorelineGrid
pub const FIXED_GRID_PEAK_OFFSET: usize = NETTING_COMMON_HEADER_LEN;
pub const FIXED_GRID_CELLS_OFFSET: usize = match GridPeakHeader::SIZE {
   Some(n) => n,
   None => panic!("GridPeakHeader must be fixed-size"),
};
pub const FIXED_GRID_ACCOUNT_LEN: usize = FIXED_GRID_CELLS_OFFSET + FIXED_GRID_CELLS * 8;

// Kind 2: Dynamic2DStaircase
pub const DYN2D_NUM_M_OFFSET: usize = NETTING_COMMON_HEADER_LEN;
pub const DYN2D_NUM_T_OFFSET: usize = DYN2D_NUM_M_OFFSET + 1;
pub const DYN2D_M_CUTS_OFFSET: usize = DYN2D_NUM_T_OFFSET + 1;
pub const DYN2D_T_CUTS_OFFSET: usize = DYN2D_M_CUTS_OFFSET + MAX_2D_MARGIN_CUTS * 2;
pub const DYN2D_PEAK_OFFSET: usize = DYN2D_T_CUTS_OFFSET + MAX_2D_TOTAL_CUTS * 2;
pub const DYN2D_CELLS_OFFSET: usize = match Dyn2DHeader::SIZE {
   Some(n) => n,
   None => panic!("Dyn2DHeader must be fixed-size"),
};
const _: () = assert!(DYN2D_PEAK_OFFSET + 8 == DYN2D_CELLS_OFFSET);
pub const DYN2D_INITIAL_CELL_CAPACITY: usize = 16;
pub const DYN2D_INITIAL_ALLOC_LEN: usize = DYN2D_CELLS_OFFSET + DYN2D_INITIAL_CELL_CAPACITY * 8;

// Kind 3: Separate1DStaircases
pub const SEP1D_NUM_M_OFFSET: usize = NETTING_COMMON_HEADER_LEN;
pub const SEP1D_NUM_T_OFFSET: usize = SEP1D_NUM_M_OFFSET + 1;
pub const SEP1D_M_PEAK_OFFSET: usize = SEP1D_NUM_T_OFFSET + 1;
pub const SEP1D_T_PEAK_OFFSET: usize = SEP1D_M_PEAK_OFFSET + 8;
pub const SEP1D_M_CUTS_OFFSET: usize = SEP1D_T_PEAK_OFFSET + 8;
pub const SEP1D_T_CUTS_OFFSET: usize = SEP1D_M_CUTS_OFFSET + MAX_1D_CUTS * 2;
pub const SEP1D_M_CELLS_OFFSET: usize = match Sep1DHeader::SIZE {
   Some(n) => n,
   None => panic!("Sep1DHeader must be fixed-size"),
};
const _: () = assert!(SEP1D_T_CUTS_OFFSET + MAX_1D_CUTS * 2 == SEP1D_M_CELLS_OFFSET);
pub const SEP1D_T_CELLS_OFFSET: usize = SEP1D_M_CELLS_OFFSET + MAX_1D_CELLS * 8;
pub const SEP1D_ACCOUNT_LEN: usize = SEP1D_T_CELLS_OFFSET + MAX_1D_CELLS * 8;

// Kind 4: FightGrid (Combat: MMA 95 cells = 791 bytes, Boxing 164 cells = 1343 bytes)
pub const FIGHT_GRID_PEAK_OFFSET: usize = FIXED_GRID_PEAK_OFFSET;
pub const FIGHT_GRID_CELLS_OFFSET: usize = FIXED_GRID_CELLS_OFFSET;

#[inline(always)]
pub fn fight_grid_account_len(sport: u8) -> usize {
   FIGHT_GRID_CELLS_OFFSET + fight_grid_cell_count(sport) * 8
}

/// Initial byte size to allocate for `create_netting_account`.
#[inline(always)]
pub fn initial_netting_alloc_len(kind: NettingKind, sport: u8) -> usize {
   match kind {
      NettingKind::FixedScorelineGrid => FIXED_GRID_ACCOUNT_LEN,
      NettingKind::Dynamic2DStaircase => DYN2D_INITIAL_ALLOC_LEN,
      NettingKind::Separate1DStaircases => SEP1D_ACCOUNT_LEN,
      NettingKind::FightGrid => fight_grid_account_len(sport),
   }
}

/// Write the common header prefix into a newly created (zeroed) `NettingPda`.
pub fn init_netting_account_bytes(
   data: &mut [u8],
   bump: u8,
   kind: NettingKind,
   period: u8,
   event_id: EventId,
) -> Result<(), ProgramError> {
   let min_len = initial_netting_alloc_len(kind, event_id.sport);
   if unlikely(data.len() < min_len) {
      return Err(ProgramError::InvalidAccountData);
   }
   let hdr = NettingCommonHeader {
      discriminator: NETTING_PDA_DISCRIMINATOR,
      bump,
      netting_kind: kind as u8,
      period,
      event_id,
      route_new_to_mode1: 0,
      event_cancelled_payout: 0,
   };
   zeropod::write(&hdr, &mut data[..NETTING_COMMON_HEADER_LEN])?;
   Ok(())
}

#[inline(always)]
fn read_u64(data: &[u8], off: usize) -> u64 {
   // SAFETY: callers validate account length for the variant layout.
   unsafe { read_u64_le_unchecked(data.as_ptr(), off) }
}

#[inline(always)]
fn write_u64(data: &mut [u8], off: usize, v: u64) {
   // SAFETY: callers validate account length for the variant layout.
   unsafe { write_u64_le_unchecked(data.as_mut_ptr(), off, v) };
}

#[inline(always)]
fn read_i16(data: &[u8], off: usize) -> i16 {
   // SAFETY: callers validate account length for the variant layout.
   unsafe { read_i16_le_unchecked(data.as_ptr(), off) }
}

#[inline(always)]
fn write_i16(data: &mut [u8], off: usize, v: i16) {
   // SAFETY: callers validate account length for the variant layout.
   unsafe { write_i16_le_unchecked(data.as_mut_ptr(), off, v) };
}

#[inline(always)]
fn read_cuts_arr<const N: usize>(data: &[u8], base: usize, count: usize) -> [i16; N] {
   let mut out = [0i16; N];
   for i in 0..count {
      out[i] = read_i16(data, base + i * 2);
   }
   out
}

#[inline(always)]
fn write_cuts_arr<const N: usize>(data: &mut [u8], base: usize, cuts: &[i16; N], count: usize) {
   for i in 0..count {
      write_i16(data, base + i * 2, cuts[i]);
   }
}

/// Linear half-atom (`2x`) cell contribution so odd partial cashouts on quarter-ball markets
/// unwind to exact zero without stranded rounding residuals.
#[inline(always)]
fn single_contrib_2x(
   res: BetResult,
   stake: u64,
   profit: u64,
   is_live_rollbackable: bool,
) -> Option<u64> {
   match res {
      BetResult::Won => stake.checked_add(profit)?.checked_mul(2),
      BetResult::HalfWon => stake.checked_mul(2)?.checked_add(profit),
      BetResult::Push | BetResult::Cancelled | BetResult::RolledBack => stake.checked_mul(2),
      BetResult::HalfLost => {
         if is_live_rollbackable {
            stake.checked_mul(2)
         } else {
            Some(stake)
         }
      }
      BetResult::Lost => {
         if is_live_rollbackable {
            stake.checked_mul(2)
         } else {
            Some(0)
         }
      }
      _ => Some(0),
   }
}

/// Difference in `2x` half-atom cell contribution between live-rollbackable (`true`) and
/// non-rollbackable (`false`) states: `2 * stake` for `Lost`, `stake` for `HalfLost`, else `0`.
#[inline(always)]
fn live_rollback_delta_2x(res: BetResult, stake: u64) -> Option<u64> {
   match res {
      BetResult::Lost => stake.checked_mul(2),
      BetResult::HalfLost => Some(stake),
      _ => Some(0),
   }
}

#[inline(always)]
fn ceil_half_atoms(v_2x: u64) -> u64 {
   (v_2x >> 1) + (v_2x & 1)
}

/// Find which old band index in `0..=old_num` contains integer value `rep`.
#[inline(always)]
fn old_band_for_rep(old_cuts: &[i16], old_num: usize, rep: i32) -> usize {
   for i in 0..old_num {
      if rep <= (old_cuts[i] as i32) {
         return i;
      }
   }
   old_num
}

/// Insert sorted cut into fixed-size array `cuts[..*len]`.
fn insert_cut_sorted<const N: usize>(
   cuts: &mut [i16; N],
   len: &mut usize,
   cut: i16,
) -> Result<(), ProgramError> {
   let Err(ins) = find_cut(cuts, *len, cut) else {
      return Ok(());
   };
   if unlikely(*len >= N) {
      return Err(ProgramError::InvalidAccountData);
   }
   for i in (ins..*len).rev() {
      cuts[i + 1] = cuts[i];
   }
   cuts[ins] = cut;
   *len += 1;
   Ok(())
}

/// In-place margin cut insertion on `Dynamic2DStaircase` bytes (zero stack cell buffers).
fn dyn2d_insert_margin_cut_bytes(data: &mut [u8], cut: i16) -> Result<(), ProgramError> {
   let num_m = data[DYN2D_NUM_M_OFFSET] as usize;
   let num_t = data[DYN2D_NUM_T_OFFSET] as usize;
   let mut m_cuts = read_cuts_arr::<MAX_2D_MARGIN_CUTS>(data, DYN2D_M_CUTS_OFFSET, num_m);
   let Err(ins) = find_cut(&m_cuts, num_m, cut) else {
      return Ok(());
   };
   if unlikely(num_m >= MAX_2D_MARGIN_CUTS) {
      return Err(ProgramError::InvalidAccountData);
   }
   let old_cols = num_m + 1;
   let new_cols = old_cols + 1;
   let rows = num_t + 1;
   let needed = DYN2D_CELLS_OFFSET + rows * new_cols * 8;
   if unlikely(data.len() < needed) {
      return Err(ProgramError::AccountDataTooSmall);
   }

   for r in (0..rows).rev() {
      let old_base = r * old_cols;
      let new_base = r * new_cols;
      for c in (ins + 1..old_cols).rev() {
         let v = read_u64(data, DYN2D_CELLS_OFFSET + (old_base + c) * 8);
         write_u64(data, DYN2D_CELLS_OFFSET + (new_base + c + 1) * 8, v);
      }
      let dup = read_u64(data, DYN2D_CELLS_OFFSET + (old_base + ins) * 8);
      write_u64(data, DYN2D_CELLS_OFFSET + (new_base + ins + 1) * 8, dup);
      write_u64(data, DYN2D_CELLS_OFFSET + (new_base + ins) * 8, dup);
      if r > 0 {
         for c in (0..ins).rev() {
            let v = read_u64(data, DYN2D_CELLS_OFFSET + (old_base + c) * 8);
            write_u64(data, DYN2D_CELLS_OFFSET + (new_base + c) * 8, v);
         }
      }
   }

   let mut next_m = num_m;
   insert_cut_sorted(&mut m_cuts, &mut next_m, cut)?;
   write_cuts_arr(data, DYN2D_M_CUTS_OFFSET, &m_cuts, next_m);
   data[DYN2D_NUM_M_OFFSET] = next_m as u8;
   Ok(())
}

/// In-place total cut insertion on `Dynamic2DStaircase` bytes (zero stack cell buffers).
fn dyn2d_insert_total_cut_bytes(data: &mut [u8], cut: i16) -> Result<(), ProgramError> {
   let num_m = data[DYN2D_NUM_M_OFFSET] as usize;
   let num_t = data[DYN2D_NUM_T_OFFSET] as usize;
   let mut t_cuts = read_cuts_arr::<MAX_2D_TOTAL_CUTS>(data, DYN2D_T_CUTS_OFFSET, num_t);
   let Err(ins) = find_cut(&t_cuts, num_t, cut) else {
      return Ok(());
   };
   if unlikely(num_t >= MAX_2D_TOTAL_CUTS) {
      return Err(ProgramError::InvalidAccountData);
   }
   let cols = num_m + 1;
   let old_rows = num_t + 1;
   let new_rows = old_rows + 1;
   let needed = DYN2D_CELLS_OFFSET + new_rows * cols * 8;
   if unlikely(data.len() < needed) {
      return Err(ProgramError::AccountDataTooSmall);
   }

   let row_bytes = cols * 8;
   let old_tail_start = DYN2D_CELLS_OFFSET + (ins + 1) * row_bytes;
   let old_end = DYN2D_CELLS_OFFSET + old_rows * row_bytes;
   if old_tail_start < old_end {
      data.copy_within(
         old_tail_start..old_end,
         DYN2D_CELLS_OFFSET + (ins + 2) * row_bytes,
      );
   }
   let src_start = DYN2D_CELLS_OFFSET + ins * row_bytes;
   let dst_start = DYN2D_CELLS_OFFSET + (ins + 1) * row_bytes;
   data.copy_within(src_start..src_start + row_bytes, dst_start);

   let mut next_t = num_t;
   insert_cut_sorted(&mut t_cuts, &mut next_t, cut)?;
   write_cuts_arr(data, DYN2D_T_CUTS_OFFSET, &t_cuts, next_t);
   data[DYN2D_NUM_T_OFFSET] = next_t as u8;
   Ok(())
}

/// In-place cut insertion on one axis of `Separate1DStaircases`.
fn sep1d_insert_cut_bytes(
   data: &mut [u8],
   is_total: bool,
   cut: i16,
) -> Result<(), ProgramError> {
   let (num_off, cuts_off, cells_off) = if is_total {
      (SEP1D_NUM_T_OFFSET, SEP1D_T_CUTS_OFFSET, SEP1D_T_CELLS_OFFSET)
   } else {
      (SEP1D_NUM_M_OFFSET, SEP1D_M_CUTS_OFFSET, SEP1D_M_CELLS_OFFSET)
   };
   let num = data[num_off] as usize;
   let mut cuts = read_cuts_arr::<MAX_1D_CUTS>(data, cuts_off, num);
   let Err(ins) = find_cut(&cuts, num, cut) else {
      return Ok(());
   };
   if unlikely(num >= MAX_1D_CUTS) {
      return Err(ProgramError::InvalidAccountData);
   }
   let old_cells = num + 1;
   for i in (ins + 1..old_cells).rev() {
      let v = read_u64(data, cells_off + i * 8);
      write_u64(data, cells_off + (i + 1) * 8, v);
   }
   let dup = read_u64(data, cells_off + ins * 8);
   write_u64(data, cells_off + (ins + 1) * 8, dup);

   let mut next_num = num;
   insert_cut_sorted(&mut cuts, &mut next_num, cut)?;
   write_cuts_arr(data, cuts_off, &cuts, next_num);
   data[num_off] = next_num as u8;
   Ok(())
}

/// True if any cell on the Mode 0 `NettingPda` still holds non-zero open exposure.
pub fn netting_has_open_profit(data: &[u8]) -> Result<bool, ProgramError> {
   if unlikely(data.len() < NETTING_COMMON_HEADER_LEN || data[0] != NETTING_PDA_DISCRIMINATOR) {
      return Err(ProgramError::InvalidAccountData);
   }
   if read_u64(data, NETTING_CANCEL_PAYOUT_OFFSET) != 0 {
      return Ok(true);
   }
   match NettingKind::from_u8(data[2])? {
      NettingKind::FixedScorelineGrid => {
         if unlikely(data.len() < FIXED_GRID_ACCOUNT_LEN) {
            return Err(ProgramError::InvalidAccountData);
         }
         for i in 0..FIXED_GRID_CELLS {
            if read_u64(data, FIXED_GRID_CELLS_OFFSET + i * 8) != 0 {
               return Ok(true);
            }
         }
         Ok(false)
      }
      NettingKind::Dynamic2DStaircase => {
         if unlikely(data.len() < DYN2D_CELLS_OFFSET + 8) {
            return Err(ProgramError::InvalidAccountData);
         }
         let num_m = data[DYN2D_NUM_M_OFFSET] as usize;
         let num_t = data[DYN2D_NUM_T_OFFSET] as usize;
         if unlikely(num_m > MAX_2D_MARGIN_CUTS || num_t > MAX_2D_TOTAL_CUTS) {
            return Err(ProgramError::InvalidAccountData);
         }
         let total_cells = (num_m + 1) * (num_t + 1);
         if unlikely(data.len() < DYN2D_CELLS_OFFSET + total_cells * 8) {
            return Err(ProgramError::InvalidAccountData);
         }
         for i in 0..total_cells {
            if read_u64(data, DYN2D_CELLS_OFFSET + i * 8) != 0 {
               return Ok(true);
            }
         }
         Ok(false)
      }
      NettingKind::Separate1DStaircases => {
         if unlikely(data.len() < SEP1D_ACCOUNT_LEN) {
            return Err(ProgramError::InvalidAccountData);
         }
         let num_m = data[SEP1D_NUM_M_OFFSET] as usize;
         let num_t = data[SEP1D_NUM_T_OFFSET] as usize;
         if unlikely(num_m > MAX_1D_CUTS || num_t > MAX_1D_CUTS) {
            return Err(ProgramError::InvalidAccountData);
         }
         for i in 0..=num_m {
            if read_u64(data, SEP1D_M_CELLS_OFFSET + i * 8) != 0 {
               return Ok(true);
            }
         }
         for i in 0..=num_t {
            if read_u64(data, SEP1D_T_CELLS_OFFSET + i * 8) != 0 {
               return Ok(true);
            }
         }
         Ok(false)
      }
      NettingKind::FightGrid => {
         let sport = data[NETTING_SPORT_OFFSET];
         let n_cells = fight_grid_cell_count(sport);
         if unlikely(n_cells == 0 || data.len() < FIGHT_GRID_CELLS_OFFSET + n_cells * 8) {
            return Err(ProgramError::InvalidAccountData);
         }
         for i in 0..n_cells {
            if read_u64(data, FIGHT_GRID_CELLS_OFFSET + i * 8) != 0 {
               return Ok(true);
            }
         }
         Ok(false)
      }
   }
}

/// Preview the encumbrance delta (`new_peak - old_peak`) for adding a single bet to a Mode 0
/// `NettingPda` without mutating or resizing the account. Returns `None` if ineligible, frozen,
/// or at cut cap.
pub fn preview_single_netting(
   netting_pda: &AccountView,
   market_id: &MarketId,
   side: u8,
   stake: u64,
   profit_on_win: u64,
   is_live_rollbackable: bool,
) -> Option<u64> {
   preview_single_netting_inner(
      netting_pda,
      market_id,
      side,
      stake,
      profit_on_win,
      is_live_rollbackable,
      false,
   )
}

/// Same as [`preview_single_netting`] but bypasses `route_new_to_mode1` (used by `migrate_*_mode1_to_mode0`).
pub fn preview_single_netting_ignore_freeze(
   netting_pda: &AccountView,
   market_id: &MarketId,
   side: u8,
   stake: u64,
   profit_on_win: u64,
   is_live_rollbackable: bool,
) -> Option<u64> {
   preview_single_netting_inner(
      netting_pda,
      market_id,
      side,
      stake,
      profit_on_win,
      is_live_rollbackable,
      true,
   )
}

fn preview_single_netting_inner(
   netting_pda: &AccountView,
   market_id: &MarketId,
   side: u8,
   stake: u64,
   profit_on_win: u64,
   is_live_rollbackable: bool,
   ignore_freeze: bool,
) -> Option<u64> {
   let data =
      unsafe { core::slice::from_raw_parts(netting_pda.data_ptr(), netting_pda.data_len()) };
   if unlikely(data.len() < NETTING_COMMON_HEADER_LEN || data[0] != NETTING_PDA_DISCRIMINATOR) {
      return None;
   }
   if !ignore_freeze && data[NETTING_FREEZE_OFFSET] != 0 {
      return None;
   }
   if unlikely(data[3] != market_id.period) {
      return None;
   }
   let kind = NettingKind::from_u8(data[2]).ok()?;
   let sport = market_id.event_id.sport;
   let period = market_id.period;
   let player = market_id.player;
   let mkt = market_id.mkt;
   let is_live = is_live_rollbackable;
   let old_cancel = read_u64(data, NETTING_CANCEL_PAYOUT_OFFSET);
   let new_cancel = old_cancel.checked_add(stake)?;

   match kind {
      NettingKind::FixedScorelineGrid => {
         if !fixed_grid_market_eligible(sport, period, player, mkt)
            || data.len() < FIXED_GRID_ACCOUNT_LEN
         {
            return None;
         }
         let old_peak = read_u64(data, FIXED_GRID_PEAK_OFFSET);
         let mut new_grid_peak = 0u64;
         for idx in 0..FIXED_GRID_CELLS {
            let cur = read_u64(data, FIXED_GRID_CELLS_OFFSET + idx * 8);
            let (h, a) = fixed_grid_rep_score(idx);
            let res = evaluate_score_market(mkt, side, h, a).ok()?;
            let next = cur.checked_add(single_contrib_2x(res, stake, profit_on_win, is_live)?)?;
            if next > new_grid_peak {
               new_grid_peak = next;
            }
         }
         let new_peak = core::cmp::max(ceil_half_atoms(new_grid_peak), new_cancel);
         new_peak.checked_sub(old_peak)
      }
      NettingKind::Dynamic2DStaircase => {
         let cuts = staircase_cuts_for_market(sport, period, player, mkt)?;
         if data.len() < DYN2D_CELLS_OFFSET + 8 {
            return None;
         }
         let old_num_m = data[DYN2D_NUM_M_OFFSET] as usize;
         let old_num_t = data[DYN2D_NUM_T_OFFSET] as usize;
         if old_num_m > MAX_2D_MARGIN_CUTS || old_num_t > MAX_2D_TOTAL_CUTS {
            return None;
         }
         let old_cols = old_num_m + 1;
         let old_rows = old_num_t + 1;
         if data.len() < DYN2D_CELLS_OFFSET + old_rows * old_cols * 8 {
            return None;
         }
         let old_m = read_cuts_arr::<MAX_2D_MARGIN_CUTS>(data, DYN2D_M_CUTS_OFFSET, old_num_m);
         let old_t = read_cuts_arr::<MAX_2D_TOTAL_CUTS>(data, DYN2D_T_CUTS_OFFSET, old_num_t);
         let miss_m = count_missing_cuts(&old_m, old_num_m, &cuts.margin, cuts.margin_len);
         let miss_t = count_missing_cuts(&old_t, old_num_t, &cuts.total, cuts.total_len);
         if old_num_m + miss_m > MAX_2D_MARGIN_CUTS || old_num_t + miss_t > MAX_2D_TOTAL_CUTS {
            return None;
         }

         let mut new_m = old_m;
         let mut new_num_m = old_num_m;
         for i in 0..cuts.margin_len {
            insert_cut_sorted(&mut new_m, &mut new_num_m, cuts.margin[i]).ok()?;
         }
         let mut new_t = old_t;
         let mut new_num_t = old_num_t;
         for i in 0..cuts.total_len {
            insert_cut_sorted(&mut new_t, &mut new_num_t, cuts.total[i]).ok()?;
         }

         let old_peak = read_u64(data, DYN2D_PEAK_OFFSET);
         let mut new_grid_peak = 0u64;
         for r in 0..=new_num_t {
            let (t_lo, t_hi) = band_bounds(&new_t, new_num_t, r, true);
            let t_rep = band_rep(t_lo, t_hi);
            let old_r = old_band_for_rep(&old_t, old_num_t, t_rep);
            for c in 0..=new_num_m {
               let (m_lo, m_hi) = band_bounds(&new_m, new_num_m, c, false);
               if is_impossible_2d_box(m_lo, m_hi, t_lo, t_hi) {
                  continue;
               }
               let m_rep = band_rep(m_lo, m_hi);
               let old_c = old_band_for_rep(&old_m, old_num_m, m_rep);
               let cur = read_u64(data, DYN2D_CELLS_OFFSET + (old_r * old_cols + old_c) * 8);
               let res = evaluate_margin_total_market(mkt, side, m_rep, t_rep).ok()?;
               let next = cur.checked_add(single_contrib_2x(res, stake, profit_on_win, is_live)?)?;
               if next > new_grid_peak {
                  new_grid_peak = next;
               }
            }
         }
         let new_peak = core::cmp::max(ceil_half_atoms(new_grid_peak), new_cancel);
         new_peak.checked_sub(old_peak)
      }
      NettingKind::Separate1DStaircases => {
         let cuts = staircase_cuts_for_market(sport, period, player, mkt)?;
         if data.len() < SEP1D_ACCOUNT_LEN {
            return None;
         }
         // Pure single-axis only (margin OR total, not joint FT+OU).
         let is_total = match (cuts.margin_len > 0, cuts.total_len > 0) {
            (true, false) => false,
            (false, true) => true,
            _ => return None,
         };
         let (num_off, cuts_off, cells_off, req, req_len) = if is_total {
            (
               SEP1D_NUM_T_OFFSET,
               SEP1D_T_CUTS_OFFSET,
               SEP1D_T_CELLS_OFFSET,
               &cuts.total[..],
               cuts.total_len,
            )
         } else {
            (
               SEP1D_NUM_M_OFFSET,
               SEP1D_M_CUTS_OFFSET,
               SEP1D_M_CELLS_OFFSET,
               &cuts.margin[..],
               cuts.margin_len,
            )
         };
         let old_num = data[num_off] as usize;
         if old_num > MAX_1D_CUTS {
            return None;
         }
         let old_cuts = read_cuts_arr::<MAX_1D_CUTS>(data, cuts_off, old_num);
         let miss = count_missing_cuts(&old_cuts, old_num, req, req_len);
         if old_num + miss > MAX_1D_CUTS {
            return None;
         }
         let mut new_cuts = old_cuts;
         let mut new_num = old_num;
         for i in 0..req_len {
            insert_cut_sorted(&mut new_cuts, &mut new_num, req[i]).ok()?;
         }
         let old_m_peak = read_u64(data, SEP1D_M_PEAK_OFFSET);
         let old_t_peak = read_u64(data, SEP1D_T_PEAK_OFFSET);
         let old_eff = core::cmp::max(old_m_peak.checked_add(old_t_peak)?, old_cancel);
         let mut new_axis_peak = 0u64;
         for idx in 0..=new_num {
            let (lo, hi) = band_bounds(&new_cuts, new_num, idx, is_total);
            let rep = band_rep(lo, hi);
            let old_idx = old_band_for_rep(&old_cuts, old_num, rep);
            let cur = read_u64(data, cells_off + old_idx * 8);
            let (m_rep, t_rep) = if is_total { (0, rep) } else { (rep, 0) };
            let res = evaluate_margin_total_market(mkt, side, m_rep, t_rep).ok()?;
            let next = cur.checked_add(single_contrib_2x(res, stake, profit_on_win, is_live)?)?;
            if next > new_axis_peak {
               new_axis_peak = next;
            }
         }
         let new_axis_atoms = ceil_half_atoms(new_axis_peak);
         let new_sum_peaks = if is_total {
            old_m_peak.checked_add(new_axis_atoms)?
         } else {
            new_axis_atoms.checked_add(old_t_peak)?
         };
         let new_eff = core::cmp::max(new_sum_peaks, new_cancel);
         new_eff.checked_sub(old_eff)
      }
      NettingKind::FightGrid => {
         if !fight_grid_market_eligible(sport, period, player, mkt, side) {
            return None;
         }
         let n_cells = fight_grid_cell_count(sport);
         if n_cells == 0 || data.len() < FIGHT_GRID_CELLS_OFFSET + n_cells * 8 {
            return None;
         }
         let old_peak = read_u64(data, FIGHT_GRID_PEAK_OFFSET);
         let mut new_grid_peak = 0u64;
         for idx in 0..n_cells {
            let cur = read_u64(data, FIGHT_GRID_CELLS_OFFSET + idx * 8);
            let outcome = fight_grid_rep_outcome(sport, idx);
            let res = evaluate_fight_market(mkt, side, outcome).ok()?;
            let next = cur.checked_add(single_contrib_2x(res, stake, profit_on_win, is_live)?)?;
            if next > new_grid_peak {
               new_grid_peak = next;
            }
         }
         let new_peak = core::cmp::max(ceil_half_atoms(new_grid_peak), new_cancel);
         new_peak.checked_sub(old_peak)
      }
   }
}

#[inline(always)]
fn apply_cell_delta(cur: u64, delta: u64, is_add: bool) -> Result<u64, ProgramError> {
   if delta == 0 {
      Ok(cur)
   } else if is_add {
      cur.checked_add(delta).ok_or(ProgramError::ArithmeticOverflow)
   } else {
      cur.checked_sub(delta).ok_or(ProgramError::ArithmeticOverflow)
   }
}

/// Apply a cell-level delta across any Mode 0 `NettingKind` on an already-sized account buffer.
/// Used by both `mutate_single_netting` (fill/settle) and `mutate_single_live_reserve` (crank/restore).
fn mutate_single_cells_on_bytes<F>(
   data: &mut [u8],
   kind: NettingKind,
   market_id: &MarketId,
   side: u8,
   cancel_delta: u64,
   is_add: bool,
   mut delta_2x: F,
) -> Result<(u64, u64), ProgramError>
where
   F: FnMut(BetResult) -> Option<u64>,
{
   let sport = market_id.event_id.sport;
   let period = market_id.period;
   let player = market_id.player;
   let mkt = market_id.mkt;
   let old_cancel = read_u64(data, NETTING_CANCEL_PAYOUT_OFFSET);
   let new_cancel = apply_cell_delta(old_cancel, cancel_delta, is_add)?;

   match kind {
      NettingKind::FixedScorelineGrid => {
         if unlikely(!fixed_grid_market_eligible(sport, period, player, mkt)) {
            return Err(ProgramError::InvalidAccountData);
         }
         if unlikely(data.len() < FIXED_GRID_ACCOUNT_LEN) {
            return Err(ProgramError::InvalidAccountData);
         }
         let old_peak = read_u64(data, FIXED_GRID_PEAK_OFFSET);
         let mut new_grid_peak = 0u64;
         for idx in 0..FIXED_GRID_CELLS {
            let off = FIXED_GRID_CELLS_OFFSET + idx * 8;
            let cur = read_u64(data, off);
            let (h, a) = fixed_grid_rep_score(idx);
            let res = evaluate_score_market(mkt, side, h, a)?;
            let delta = delta_2x(res).ok_or(ProgramError::ArithmeticOverflow)?;
            let next = apply_cell_delta(cur, delta, is_add)?;
            if delta != 0 {
               write_u64(data, off, next);
            }
            if next > new_grid_peak {
               new_grid_peak = next;
            }
         }
         let new_peak = core::cmp::max(ceil_half_atoms(new_grid_peak), new_cancel);
         if cancel_delta != 0 {
            write_u64(data, NETTING_CANCEL_PAYOUT_OFFSET, new_cancel);
         }
         write_u64(data, FIXED_GRID_PEAK_OFFSET, new_peak);
         Ok((old_peak, new_peak))
      }
      NettingKind::Dynamic2DStaircase => {
         let _cuts = staircase_cuts_for_market(sport, period, player, mkt)
            .ok_or(ProgramError::InvalidAccountData)?;
         if unlikely(data.len() < DYN2D_CELLS_OFFSET + 8) {
            return Err(ProgramError::InvalidAccountData);
         }
         let num_m = data[DYN2D_NUM_M_OFFSET] as usize;
         let num_t = data[DYN2D_NUM_T_OFFSET] as usize;
         if unlikely(num_m > MAX_2D_MARGIN_CUTS || num_t > MAX_2D_TOTAL_CUTS) {
            return Err(ProgramError::InvalidAccountData);
         }
         let cols = num_m + 1;
         let rows = num_t + 1;
         if unlikely(data.len() < DYN2D_CELLS_OFFSET + rows * cols * 8) {
            return Err(ProgramError::InvalidAccountData);
         }
         let m_cuts = read_cuts_arr::<MAX_2D_MARGIN_CUTS>(data, DYN2D_M_CUTS_OFFSET, num_m);
         let t_cuts = read_cuts_arr::<MAX_2D_TOTAL_CUTS>(data, DYN2D_T_CUTS_OFFSET, num_t);
         let old_peak = read_u64(data, DYN2D_PEAK_OFFSET);
         let mut new_grid_peak = 0u64;
         for r in 0..=num_t {
            let (t_lo, t_hi) = band_bounds(&t_cuts, num_t, r, true);
            let t_rep = band_rep(t_lo, t_hi);
            for c in 0..=num_m {
               let (m_lo, m_hi) = band_bounds(&m_cuts, num_m, c, false);
               let m_rep = band_rep(m_lo, m_hi);
               let res = evaluate_margin_total_market(mkt, side, m_rep, t_rep)?;
               let delta = delta_2x(res).ok_or(ProgramError::ArithmeticOverflow)?;
               let off = DYN2D_CELLS_OFFSET + (r * cols + c) * 8;
               let cur = read_u64(data, off);
               let next = apply_cell_delta(cur, delta, is_add)?;
               if delta != 0 {
                  write_u64(data, off, next);
               }
               if !is_impossible_2d_box(m_lo, m_hi, t_lo, t_hi) && next > new_grid_peak {
                  new_grid_peak = next;
               }
            }
         }
         let new_peak = core::cmp::max(ceil_half_atoms(new_grid_peak), new_cancel);
         if cancel_delta != 0 {
            write_u64(data, NETTING_CANCEL_PAYOUT_OFFSET, new_cancel);
         }
         write_u64(data, DYN2D_PEAK_OFFSET, new_peak);
         Ok((old_peak, new_peak))
      }
      NettingKind::Separate1DStaircases => {
         let cuts = staircase_cuts_for_market(sport, period, player, mkt)
            .ok_or(ProgramError::InvalidAccountData)?;
         if unlikely(data.len() < SEP1D_ACCOUNT_LEN) {
            return Err(ProgramError::InvalidAccountData);
         }
         let is_total = match (cuts.margin_len > 0, cuts.total_len > 0) {
            (true, false) => false,
            (false, true) => true,
            _ => return Err(ProgramError::InvalidAccountData),
         };
         let (num_off, peak_off, cuts_off, cells_off) = if is_total {
            (
               SEP1D_NUM_T_OFFSET,
               SEP1D_T_PEAK_OFFSET,
               SEP1D_T_CUTS_OFFSET,
               SEP1D_T_CELLS_OFFSET,
            )
         } else {
            (
               SEP1D_NUM_M_OFFSET,
               SEP1D_M_PEAK_OFFSET,
               SEP1D_M_CUTS_OFFSET,
               SEP1D_M_CELLS_OFFSET,
            )
         };
         let old_m_peak = read_u64(data, SEP1D_M_PEAK_OFFSET);
         let old_t_peak = read_u64(data, SEP1D_T_PEAK_OFFSET);
         let old_eff = core::cmp::max(
            old_m_peak
               .checked_add(old_t_peak)
               .ok_or(ProgramError::ArithmeticOverflow)?,
            old_cancel,
         );
         let num = data[num_off] as usize;
         if unlikely(num > MAX_1D_CUTS) {
            return Err(ProgramError::InvalidAccountData);
         }
         let axis_cuts = read_cuts_arr::<MAX_1D_CUTS>(data, cuts_off, num);
         let mut new_axis_peak = 0u64;
         for idx in 0..=num {
            let (lo, hi) = band_bounds(&axis_cuts, num, idx, is_total);
            let rep = band_rep(lo, hi);
            let (m_rep, t_rep) = if is_total { (0, rep) } else { (rep, 0) };
            let res = evaluate_margin_total_market(mkt, side, m_rep, t_rep)?;
            let delta = delta_2x(res).ok_or(ProgramError::ArithmeticOverflow)?;
            let off = cells_off + idx * 8;
            let cur = read_u64(data, off);
            let next = apply_cell_delta(cur, delta, is_add)?;
            if delta != 0 {
               write_u64(data, off, next);
            }
            if next > new_axis_peak {
               new_axis_peak = next;
            }
         }
         let new_axis_atoms = ceil_half_atoms(new_axis_peak);
         write_u64(data, peak_off, new_axis_atoms);
         if cancel_delta != 0 {
            write_u64(data, NETTING_CANCEL_PAYOUT_OFFSET, new_cancel);
         }
         let new_sum_peaks = if is_total {
            old_m_peak
               .checked_add(new_axis_atoms)
               .ok_or(ProgramError::ArithmeticOverflow)?
         } else {
            new_axis_atoms
               .checked_add(old_t_peak)
               .ok_or(ProgramError::ArithmeticOverflow)?
         };
         let new_eff = core::cmp::max(new_sum_peaks, new_cancel);
         Ok((old_eff, new_eff))
      }
      NettingKind::FightGrid => {
         if unlikely(!fight_grid_market_eligible(sport, period, player, mkt, side)) {
            return Err(ProgramError::InvalidAccountData);
         }
         let n_cells = fight_grid_cell_count(sport);
         if unlikely(n_cells == 0 || data.len() < FIGHT_GRID_CELLS_OFFSET + n_cells * 8) {
            return Err(ProgramError::InvalidAccountData);
         }
         let old_peak = read_u64(data, FIGHT_GRID_PEAK_OFFSET);
         let mut new_grid_peak = 0u64;
         for idx in 0..n_cells {
            let off = FIGHT_GRID_CELLS_OFFSET + idx * 8;
            let cur = read_u64(data, off);
            let outcome = fight_grid_rep_outcome(sport, idx);
            let res = evaluate_fight_market(mkt, side, outcome)?;
            let delta = delta_2x(res).ok_or(ProgramError::ArithmeticOverflow)?;
            let next = apply_cell_delta(cur, delta, is_add)?;
            if delta != 0 {
               write_u64(data, off, next);
            }
            if next > new_grid_peak {
               new_grid_peak = next;
            }
         }
         let new_peak = core::cmp::max(ceil_half_atoms(new_grid_peak), new_cancel);
         if cancel_delta != 0 {
            write_u64(data, NETTING_CANCEL_PAYOUT_OFFSET, new_cancel);
         }
         write_u64(data, FIGHT_GRID_PEAK_OFFSET, new_peak);
         Ok((old_peak, new_peak))
      }
   }
}

/// Apply (+1) or unwind (-1) a single bet on a Mode 0 `NettingPda` (growing `Dynamic2DStaircase`
/// via `feepayer` + `rent_sysvar` on add if needed). Returns `(old_effective_peak, new_effective_peak)`.
pub fn mutate_single_netting(
   netting_pda: &mut AccountView,
   market_id: &MarketId,
   side: u8,
   stake: u64,
   profit_on_win: u64,
   is_live_rollbackable: bool,
   is_add: bool,
   payer: Option<&AccountView>,
   rent_sysvar: Option<&AccountView>,
) -> Result<(u64, u64), ProgramError> {
   let kind = {
      let raw = netting_pda.try_borrow()?;
      if unlikely(raw.len() < NETTING_COMMON_HEADER_LEN || raw[0] != NETTING_PDA_DISCRIMINATOR) {
         return Err(ProgramError::InvalidAccountData);
      }
      if unlikely(raw[3] != market_id.period) {
         return Err(ProgramError::InvalidAccountData);
      }
      NettingKind::from_u8(raw[2])?
   };

   if is_add {
      let sport = market_id.event_id.sport;
      let period = market_id.period;
      let player = market_id.player;
      let mkt = market_id.mkt;
      match kind {
         NettingKind::Dynamic2DStaircase => {
            let cuts = staircase_cuts_for_market(sport, period, player, mkt)
               .ok_or(ProgramError::InvalidAccountData)?;
            let needed_len = {
               let raw = netting_pda.try_borrow()?;
               let data = raw.as_ref();
               let num_m = data[DYN2D_NUM_M_OFFSET] as usize;
               let num_t = data[DYN2D_NUM_T_OFFSET] as usize;
               let old_m = read_cuts_arr::<MAX_2D_MARGIN_CUTS>(data, DYN2D_M_CUTS_OFFSET, num_m);
               let old_t = read_cuts_arr::<MAX_2D_TOTAL_CUTS>(data, DYN2D_T_CUTS_OFFSET, num_t);
               let next_m = num_m + count_missing_cuts(&old_m, num_m, &cuts.margin, cuts.margin_len);
               let next_t = num_t + count_missing_cuts(&old_t, num_t, &cuts.total, cuts.total_len);
               if unlikely(next_m > MAX_2D_MARGIN_CUTS || next_t > MAX_2D_TOTAL_CUTS) {
                  return Err(ProgramError::InvalidAccountData);
               }
               DYN2D_CELLS_OFFSET + (next_m + 1) * (next_t + 1) * 8
            };
            if netting_pda.data_len() < needed_len {
               let p = payer.ok_or(ProgramError::NotEnoughAccountKeys)?;
               let r = rent_sysvar.ok_or(ProgramError::NotEnoughAccountKeys)?;
               top_up_and_resize_pda(netting_pda, p, r, needed_len)?;
            }
            let mut raw = netting_pda.try_borrow_mut()?;
            let data = raw.as_mut();
            for i in 0..cuts.margin_len {
               dyn2d_insert_margin_cut_bytes(data, cuts.margin[i])?;
            }
            for i in 0..cuts.total_len {
               dyn2d_insert_total_cut_bytes(data, cuts.total[i])?;
            }
         }
         NettingKind::Separate1DStaircases => {
            let cuts = staircase_cuts_for_market(sport, period, player, mkt)
               .ok_or(ProgramError::InvalidAccountData)?;
            let is_total = match (cuts.margin_len > 0, cuts.total_len > 0) {
               (true, false) => false,
               (false, true) => true,
               _ => return Err(ProgramError::InvalidAccountData),
            };
            let mut raw = netting_pda.try_borrow_mut()?;
            let data = raw.as_mut();
            if unlikely(data.len() < SEP1D_ACCOUNT_LEN) {
               return Err(ProgramError::InvalidAccountData);
            }
            let (req, req_len) = if is_total {
               (&cuts.total[..], cuts.total_len)
            } else {
               (&cuts.margin[..], cuts.margin_len)
            };
            for i in 0..req_len {
               sep1d_insert_cut_bytes(data, is_total, req[i])?;
            }
         }
         NettingKind::FixedScorelineGrid | NettingKind::FightGrid => {}
      }
   }

   let mut raw = netting_pda.try_borrow_mut()?;
   mutate_single_cells_on_bytes(
      raw.as_mut(),
      kind,
      market_id,
      side,
      stake,
      is_add,
      |res| single_contrib_2x(res, stake, profit_on_win, is_live_rollbackable),
   )
}

/// Apply a single bet fill onto `netting_pda`.
pub fn apply_fill_single_netting(
   netting_pda: &mut AccountView,
   market_id: &MarketId,
   side: u8,
   stake: u64,
   profit_on_win: u64,
   is_live_rollbackable: bool,
   payer: &AccountView,
   rent_sysvar: &AccountView,
) -> Result<u64, ProgramError> {
   let (old_peak, new_peak) = mutate_single_netting(
      netting_pda,
      market_id,
      side,
      stake,
      profit_on_win,
      is_live_rollbackable,
      true,
      Some(payer),
      Some(rent_sysvar),
   )?;
   new_peak.checked_sub(old_peak).ok_or(ProgramError::ArithmeticOverflow)
}

/// Unwind a single bet settle from `netting_pda`, returning the peak drop (`old_peak - new_peak`).
pub fn apply_settle_single_netting(
   netting_pda: &mut AccountView,
   market_id: &MarketId,
   side: u8,
   stake: u64,
   profit_on_win: u64,
   is_live_rollbackable: bool,
) -> Result<u64, ProgramError> {
   let (old_peak, new_peak) = mutate_single_netting(
      netting_pda,
      market_id,
      side,
      stake,
      profit_on_win,
      is_live_rollbackable,
      false,
      None,
      None,
   )?;
   old_peak.checked_sub(new_peak).ok_or(ProgramError::ArithmeticOverflow)
}

/// Apply a Mode 0 single-bet fill in one pass if eligible, unfrozen, and within cut caps.
/// Returns `Ok(Some(delta))` when netted, `Ok(None)` without mutating when ineligible/frozen/capped.
pub fn try_apply_fill_single_netting(
   netting_pda: &mut AccountView,
   market_id: &MarketId,
   side: u8,
   stake: u64,
   profit_on_win: u64,
   is_live_rollbackable: bool,
   payer: &AccountView,
   rent_sysvar: &AccountView,
) -> Result<Option<u64>, ProgramError> {
   let eligible = {
      let data =
         unsafe { core::slice::from_raw_parts(netting_pda.data_ptr(), netting_pda.data_len()) };
      if unlikely(
         data.len() < NETTING_COMMON_HEADER_LEN
            || data[0] != NETTING_PDA_DISCRIMINATOR
            || data[NETTING_FREEZE_OFFSET] != 0
            || data[3] != market_id.period,
      ) {
         false
      } else if let Ok(kind) = NettingKind::from_u8(data[2]) {
         let sport = market_id.event_id.sport;
         let period = market_id.period;
         let player = market_id.player;
         let mkt = market_id.mkt;
         match kind {
            NettingKind::FixedScorelineGrid => {
               fixed_grid_market_eligible(sport, period, player, mkt)
                  && data.len() >= FIXED_GRID_ACCOUNT_LEN
            }
            NettingKind::Dynamic2DStaircase => {
               if let Some(cuts) = staircase_cuts_for_market(sport, period, player, mkt) {
                  if data.len() < DYN2D_CELLS_OFFSET + 8 {
                     false
                  } else {
                     let old_num_m = data[DYN2D_NUM_M_OFFSET] as usize;
                     let old_num_t = data[DYN2D_NUM_T_OFFSET] as usize;
                     if old_num_m > MAX_2D_MARGIN_CUTS || old_num_t > MAX_2D_TOTAL_CUTS {
                        false
                     } else {
                        let mut sim_m =
                           read_cuts_arr::<MAX_2D_MARGIN_CUTS>(data, DYN2D_M_CUTS_OFFSET, old_num_m);
                        let mut sim_m_len = old_num_m;
                        let mut sim_t =
                           read_cuts_arr::<MAX_2D_TOTAL_CUTS>(data, DYN2D_T_CUTS_OFFSET, old_num_t);
                        let mut sim_t_len = old_num_t;
                        let mut ok = true;
                        for i in 0..cuts.margin_len {
                           if insert_cut_sorted(&mut sim_m, &mut sim_m_len, cuts.margin[i]).is_err()
                           {
                              ok = false;
                              break;
                           }
                        }
                        if ok {
                           for i in 0..cuts.total_len {
                              if insert_cut_sorted(&mut sim_t, &mut sim_t_len, cuts.total[i])
                                 .is_err()
                              {
                                 ok = false;
                                 break;
                              }
                           }
                        }
                        ok
                     }
                  }
               } else {
                  false
               }
            }
            NettingKind::Separate1DStaircases => {
               if let Some(cuts) = staircase_cuts_for_market(sport, period, player, mkt) {
                  if data.len() < SEP1D_ACCOUNT_LEN
                     || (cuts.margin_len > 0 && cuts.total_len > 0)
                     || (cuts.margin_len == 0 && cuts.total_len == 0)
                  {
                     false
                  } else {
                     let is_total = cuts.total_len > 0;
                     let (num_off, cuts_off, req, req_len) = if is_total {
                        (SEP1D_NUM_T_OFFSET, SEP1D_T_CUTS_OFFSET, &cuts.total[..], cuts.total_len)
                     } else {
                        (
                           SEP1D_NUM_M_OFFSET,
                           SEP1D_M_CUTS_OFFSET,
                           &cuts.margin[..],
                           cuts.margin_len,
                        )
                     };
                     let old_num = data[num_off] as usize;
                     if old_num > MAX_1D_CUTS {
                        false
                     } else {
                        let mut sim = read_cuts_arr::<MAX_1D_CUTS>(data, cuts_off, old_num);
                        let mut sim_len = old_num;
                        let mut ok = true;
                        for i in 0..req_len {
                           if insert_cut_sorted(&mut sim, &mut sim_len, req[i]).is_err() {
                              ok = false;
                              break;
                           }
                        }
                        ok
                     }
                  }
               } else {
                  false
               }
            }
            NettingKind::FightGrid => {
               let n_cells = fight_grid_cell_count(sport);
               fight_grid_market_eligible(sport, period, player, mkt, side)
                  && n_cells > 0
                  && data[NETTING_SPORT_OFFSET] == sport
                  && data.len() >= FIGHT_GRID_CELLS_OFFSET + n_cells * 8
            }
         }
      } else {
         false
      }
   };
   if !eligible {
      return Ok(None);
   }
   let delta = apply_fill_single_netting(
      netting_pda,
      market_id,
      side,
      stake,
      profit_on_win,
      is_live_rollbackable,
      payer,
      rent_sysvar,
   )?;
   Ok(Some(delta))
}

/// Preview the peak drop (`old_peak - new_peak`) for unwinding a single bet from a Mode 0
/// `NettingPda` without mutating or resizing the account.
pub fn preview_settle_single_netting(
   netting_pda: &AccountView,
   market_id: &MarketId,
   side: u8,
   stake: u64,
   profit_on_win: u64,
   is_live_rollbackable: bool,
) -> Result<u64, ProgramError> {
   let raw = netting_pda.try_borrow()?;
   let data = raw.as_ref();
   if unlikely(data.len() < NETTING_COMMON_HEADER_LEN || data[0] != NETTING_PDA_DISCRIMINATOR) {
      return Err(ProgramError::InvalidAccountData);
   }
   if unlikely(data[3] != market_id.period) {
      return Err(ProgramError::InvalidAccountData);
   }
   let kind = NettingKind::from_u8(data[2])?;
   let sport = market_id.event_id.sport;
   let period = market_id.period;
   let player = market_id.player;
   let mkt = market_id.mkt;
   let is_live = is_live_rollbackable;
   let old_cancel = read_u64(data, NETTING_CANCEL_PAYOUT_OFFSET);
   let new_cancel = old_cancel
      .checked_sub(stake)
      .ok_or(ProgramError::ArithmeticOverflow)?;

   match kind {
      NettingKind::FixedScorelineGrid => {
         if unlikely(!fixed_grid_market_eligible(sport, period, player, mkt)) {
            return Err(ProgramError::InvalidAccountData);
         }
         if unlikely(data.len() < FIXED_GRID_ACCOUNT_LEN) {
            return Err(ProgramError::InvalidAccountData);
         }
         let old_peak = read_u64(data, FIXED_GRID_PEAK_OFFSET);
         let mut new_grid_peak = 0u64;
         for idx in 0..FIXED_GRID_CELLS {
            let cur = read_u64(data, FIXED_GRID_CELLS_OFFSET + idx * 8);
            let (h, a) = fixed_grid_rep_score(idx);
            let res = evaluate_score_market(mkt, side, h, a)?;
            let contrib = single_contrib_2x(res, stake, profit_on_win, is_live)
               .ok_or(ProgramError::ArithmeticOverflow)?;
            let next = if contrib == 0 {
               cur
            } else {
               cur.checked_sub(contrib)
                  .ok_or(ProgramError::ArithmeticOverflow)?
            };
            if next > new_grid_peak {
               new_grid_peak = next;
            }
         }
         let new_peak = core::cmp::max(ceil_half_atoms(new_grid_peak), new_cancel);
         old_peak
            .checked_sub(new_peak)
            .ok_or(ProgramError::ArithmeticOverflow)
      }
      NettingKind::Dynamic2DStaircase => {
         let cuts = staircase_cuts_for_market(sport, period, player, mkt)
            .ok_or(ProgramError::InvalidAccountData)?;
         let _ = cuts;
         if unlikely(data.len() < DYN2D_CELLS_OFFSET + 8) {
            return Err(ProgramError::InvalidAccountData);
         }
         let num_m = data[DYN2D_NUM_M_OFFSET] as usize;
         let num_t = data[DYN2D_NUM_T_OFFSET] as usize;
         if unlikely(num_m > MAX_2D_MARGIN_CUTS || num_t > MAX_2D_TOTAL_CUTS) {
            return Err(ProgramError::InvalidAccountData);
         }
         let cols = num_m + 1;
         let rows = num_t + 1;
         if unlikely(data.len() < DYN2D_CELLS_OFFSET + rows * cols * 8) {
            return Err(ProgramError::InvalidAccountData);
         }
         let m_cuts = read_cuts_arr::<MAX_2D_MARGIN_CUTS>(data, DYN2D_M_CUTS_OFFSET, num_m);
         let t_cuts = read_cuts_arr::<MAX_2D_TOTAL_CUTS>(data, DYN2D_T_CUTS_OFFSET, num_t);
         let old_peak = read_u64(data, DYN2D_PEAK_OFFSET);
         let mut new_grid_peak = 0u64;
         for r in 0..=num_t {
            let (t_lo, t_hi) = band_bounds(&t_cuts, num_t, r, true);
            let t_rep = band_rep(t_lo, t_hi);
            for c in 0..=num_m {
               let (m_lo, m_hi) = band_bounds(&m_cuts, num_m, c, false);
               if is_impossible_2d_box(m_lo, m_hi, t_lo, t_hi) {
                  continue;
               }
               let m_rep = band_rep(m_lo, m_hi);
               let res = evaluate_margin_total_market(mkt, side, m_rep, t_rep)?;
               let contrib = single_contrib_2x(res, stake, profit_on_win, is_live)
                  .ok_or(ProgramError::ArithmeticOverflow)?;
               let cur = read_u64(data, DYN2D_CELLS_OFFSET + (r * cols + c) * 8);
               let next = if contrib == 0 {
                  cur
               } else {
                  cur.checked_sub(contrib)
                     .ok_or(ProgramError::ArithmeticOverflow)?
               };
               if next > new_grid_peak {
                  new_grid_peak = next;
               }
            }
         }
         let new_peak = core::cmp::max(ceil_half_atoms(new_grid_peak), new_cancel);
         old_peak
            .checked_sub(new_peak)
            .ok_or(ProgramError::ArithmeticOverflow)
      }
      NettingKind::Separate1DStaircases => {
         let cuts = staircase_cuts_for_market(sport, period, player, mkt)
            .ok_or(ProgramError::InvalidAccountData)?;
         if unlikely(data.len() < SEP1D_ACCOUNT_LEN) {
            return Err(ProgramError::InvalidAccountData);
         }
         let is_total = match (cuts.margin_len > 0, cuts.total_len > 0) {
            (true, false) => false,
            (false, true) => true,
            _ => return Err(ProgramError::InvalidAccountData),
         };
         let (num_off, cuts_off, cells_off) = if is_total {
            (SEP1D_NUM_T_OFFSET, SEP1D_T_CUTS_OFFSET, SEP1D_T_CELLS_OFFSET)
         } else {
            (SEP1D_NUM_M_OFFSET, SEP1D_M_CUTS_OFFSET, SEP1D_M_CELLS_OFFSET)
         };
         let num = data[num_off] as usize;
         if unlikely(num > MAX_1D_CUTS) {
            return Err(ProgramError::InvalidAccountData);
         }
         let axis_cuts = read_cuts_arr::<MAX_1D_CUTS>(data, cuts_off, num);
         let old_m_peak = read_u64(data, SEP1D_M_PEAK_OFFSET);
         let old_t_peak = read_u64(data, SEP1D_T_PEAK_OFFSET);
         let old_eff = core::cmp::max(
            old_m_peak
               .checked_add(old_t_peak)
               .ok_or(ProgramError::ArithmeticOverflow)?,
            old_cancel,
         );
         let mut new_axis_peak = 0u64;
         for idx in 0..=num {
            let (lo, hi) = band_bounds(&axis_cuts, num, idx, is_total);
            let rep = band_rep(lo, hi);
            let (m_rep, t_rep) = if is_total { (0, rep) } else { (rep, 0) };
            let res = evaluate_margin_total_market(mkt, side, m_rep, t_rep)?;
            let contrib = single_contrib_2x(res, stake, profit_on_win, is_live)
               .ok_or(ProgramError::ArithmeticOverflow)?;
            let cur = read_u64(data, cells_off + idx * 8);
            let next = if contrib == 0 {
               cur
            } else {
               cur.checked_sub(contrib)
                  .ok_or(ProgramError::ArithmeticOverflow)?
            };
            if next > new_axis_peak {
               new_axis_peak = next;
            }
         }
         let new_axis_atoms = ceil_half_atoms(new_axis_peak);
         let new_sum_peaks = if is_total {
            old_m_peak
               .checked_add(new_axis_atoms)
               .ok_or(ProgramError::ArithmeticOverflow)?
         } else {
            new_axis_atoms
               .checked_add(old_t_peak)
               .ok_or(ProgramError::ArithmeticOverflow)?
         };
         let new_eff = core::cmp::max(new_sum_peaks, new_cancel);
         old_eff
            .checked_sub(new_eff)
            .ok_or(ProgramError::ArithmeticOverflow)
      }
      NettingKind::FightGrid => {
         if unlikely(!fight_grid_market_eligible(sport, period, player, mkt, side)) {
            return Err(ProgramError::InvalidAccountData);
         }
         let n_cells = fight_grid_cell_count(sport);
         if unlikely(n_cells == 0 || data.len() < FIGHT_GRID_CELLS_OFFSET + n_cells * 8) {
            return Err(ProgramError::InvalidAccountData);
         }
         let old_peak = read_u64(data, FIGHT_GRID_PEAK_OFFSET);
         let mut new_grid_peak = 0u64;
         for idx in 0..n_cells {
            let cur = read_u64(data, FIGHT_GRID_CELLS_OFFSET + idx * 8);
            let outcome = fight_grid_rep_outcome(sport, idx);
            let res = evaluate_fight_market(mkt, side, outcome)?;
            let contrib = single_contrib_2x(res, stake, profit_on_win, is_live)
               .ok_or(ProgramError::ArithmeticOverflow)?;
            let next = if contrib == 0 {
               cur
            } else {
               cur.checked_sub(contrib)
                  .ok_or(ProgramError::ArithmeticOverflow)?
            };
            if next > new_grid_peak {
               new_grid_peak = next;
            }
         }
         let new_peak = core::cmp::max(ceil_half_atoms(new_grid_peak), new_cancel);
         old_peak
            .checked_sub(new_peak)
            .ok_or(ProgramError::ArithmeticOverflow)
      }
   }
}

/// Adjust a single live bet's rollback reserve on a Mode 0 `NettingPda` without changing
/// `cancel_payout` or resizing cuts.
/// - `is_restore == false` (deadline crank): subtracts `2 * stake` from `Lost` cells and
///   `stake` from `HalfLost` cells (`2x` half-atoms).
/// - `is_restore == true` (late rollback after crank): adds `2 * stake` to `Lost` cells and
///   `stake` to `HalfLost` cells (`2x` half-atoms).
/// Returns `(old_effective_peak, new_effective_peak)`.
pub fn mutate_single_live_reserve(
   netting_pda: &mut AccountView,
   market_id: &MarketId,
   side: u8,
   stake: u64,
   is_restore: bool,
) -> Result<(u64, u64), ProgramError> {
   let mut raw = netting_pda.try_borrow_mut()?;
   let data = raw.as_mut();
   if unlikely(data.len() < NETTING_COMMON_HEADER_LEN || data[0] != NETTING_PDA_DISCRIMINATOR) {
      return Err(ProgramError::InvalidAccountData);
   }
   if unlikely(data[3] != market_id.period) {
      return Err(ProgramError::InvalidAccountData);
   }
   let kind = NettingKind::from_u8(data[2])?;
   mutate_single_cells_on_bytes(
      data,
      kind,
      market_id,
      side,
      0,
      is_restore,
      |res| live_rollback_delta_2x(res, stake),
   )
}

/// Drop the live-rollback reserve on a Mode 0 `NettingPda` after `now > rollback_deadline`.
/// Returns the peak drop (`old_peak - new_peak`).
pub fn apply_expire_live_single_netting(
   netting_pda: &mut AccountView,
   market_id: &MarketId,
   side: u8,
   stake: u64,
) -> Result<u64, ProgramError> {
   let (old_peak, new_peak) =
      mutate_single_live_reserve(netting_pda, market_id, side, stake, false)?;
   old_peak
      .checked_sub(new_peak)
      .ok_or(ProgramError::ArithmeticOverflow)
}

/// Restore the live-rollback reserve on a Mode 0 `NettingPda` during a late rollback on an
/// already-cranked live ticket. Returns the peak bump (`new_peak - old_peak`).
pub fn apply_restore_live_single_netting(
   netting_pda: &mut AccountView,
   market_id: &MarketId,
   side: u8,
   stake: u64,
) -> Result<u64, ProgramError> {
   let (old_peak, new_peak) =
      mutate_single_live_reserve(netting_pda, market_id, side, stake, true)?;
   new_peak
      .checked_sub(old_peak)
      .ok_or(ProgramError::ArithmeticOverflow)
}

// ============================================================================
// Mode 0 Same-Game SGP Netting Helpers
// ============================================================================

/// Collect all required staircase cuts across an SGP's legs (up to 16 per axis).
fn collect_sgp_2d_cuts(
   legs: &[GridLegSpec],
   old_m: &[i16; MAX_2D_MARGIN_CUTS],
   old_num_m: usize,
   old_t: &[i16; MAX_2D_TOTAL_CUTS],
   old_num_t: usize,
) -> Option<([i16; MAX_2D_MARGIN_CUTS], usize, [i16; MAX_2D_TOTAL_CUTS], usize, bool)> {
   let mut new_m = *old_m;
   let mut new_num_m = old_num_m;
   let mut new_t = *old_t;
   let mut new_num_t = old_num_t;
   let mut any_eligible = false;
   for leg in legs {
      let Some(AxisCuts {
         margin_len,
         margin,
         total_len,
         total,
      }) = staircase_cuts_for_market(leg.sport, leg.period, leg.player, leg.mkt)
      else {
         continue;
      };
      any_eligible = true;
      for i in 0..margin_len {
         insert_cut_sorted(&mut new_m, &mut new_num_m, margin[i]).ok()?;
      }
      for i in 0..total_len {
         insert_cut_sorted(&mut new_t, &mut new_num_t, total[i]).ok()?;
      }
   }
   Some((new_m, new_num_m, new_t, new_num_t, any_eligible))
}

/// Detect whether an SGP can net on a single axis of `Separate1DStaircases`:
/// returns `Some(is_total_axis)` if at least one leg maps to one axis and zero legs map to the other.
fn sgp_sep1d_axis(legs: &[GridLegSpec]) -> Option<bool> {
   let mut has_m = false;
   let mut has_t = false;
   for leg in legs {
      let Some(cuts) = staircase_cuts_for_market(leg.sport, leg.period, leg.player, leg.mkt) else {
         continue;
      };
      if cuts.margin_len > 0 {
         has_m = true;
      }
      if cuts.total_len > 0 {
         has_t = true;
      }
   }
   match (has_m, has_t) {
      (true, false) => Some(false),
      (false, true) => Some(true),
      _ => None,
   }
}

/// Preview peak increase (`new_effective_peak - old_effective_peak`) for adding a Mode 0 SGP's
/// `(grid_payout, cancel_payout)`. Returns `None` if ineligible, frozen, or at cut cap.
pub fn preview_sgp_netting(
   netting_pda: &AccountView,
   period: u8,
   legs: &[GridLegSpec],
   grid_payout: u64,
   cancel_payout: u64,
) -> Option<u64> {
   preview_sgp_netting_inner(
      netting_pda,
      period,
      legs,
      grid_payout,
      cancel_payout,
      false,
   )
}

/// Same as [`preview_sgp_netting`] but bypasses `route_new_to_mode1` (used by `migrate_*_mode1_to_mode0`).
pub fn preview_sgp_netting_ignore_freeze(
   netting_pda: &AccountView,
   period: u8,
   legs: &[GridLegSpec],
   grid_payout: u64,
   cancel_payout: u64,
) -> Option<u64> {
   preview_sgp_netting_inner(
      netting_pda,
      period,
      legs,
      grid_payout,
      cancel_payout,
      true,
   )
}

fn preview_sgp_netting_inner(
   netting_pda: &AccountView,
   period: u8,
   legs: &[GridLegSpec],
   grid_payout: u64,
   cancel_payout: u64,
   ignore_freeze: bool,
) -> Option<u64> {
   if grid_payout == 0 && cancel_payout == 0 {
      return None;
   }
   let data =
      unsafe { core::slice::from_raw_parts(netting_pda.data_ptr(), netting_pda.data_len()) };
   if unlikely(data.len() < NETTING_COMMON_HEADER_LEN || data[0] != NETTING_PDA_DISCRIMINATOR) {
      return None;
   }
   if !ignore_freeze && data[NETTING_FREEZE_OFFSET] != 0 {
      return None;
   }
   if unlikely(data[3] != period) {
      return None;
   }
   let kind = NettingKind::from_u8(data[2]).ok()?;
   let old_cancel = read_u64(data, NETTING_CANCEL_PAYOUT_OFFSET);
   let new_cancel = old_cancel.checked_add(cancel_payout)?;
   let grid_payout_2x = grid_payout.checked_mul(2)?;

   match kind {
      NettingKind::FixedScorelineGrid => {
         if data.len() < FIXED_GRID_ACCOUNT_LEN {
            return None;
         }
         let any_elig = legs
            .iter()
            .any(|l| fixed_grid_market_eligible(l.sport, l.period, l.player, l.mkt));
         if !any_elig {
            return None;
         }
         let old_peak = read_u64(data, FIXED_GRID_PEAK_OFFSET);
         let mut new_grid_peak = 0u64;
         for idx in 0..FIXED_GRID_CELLS {
            let cur = read_u64(data, FIXED_GRID_CELLS_OFFSET + idx * 8);
            let (h, a) = fixed_grid_rep_score(idx);
            let mut alive = true;
            for leg in legs {
               if !fixed_grid_market_eligible(leg.sport, leg.period, leg.player, leg.mkt) {
                  continue;
               }
               if evaluate_score_market(leg.mkt, leg.side, h, a).ok()? == BetResult::Lost {
                  alive = false;
                  break;
               }
            }
            let next = if alive {
               cur.checked_add(grid_payout_2x)?
            } else {
               cur
            };
            if next > new_grid_peak {
               new_grid_peak = next;
            }
         }
         let new_peak = core::cmp::max(ceil_half_atoms(new_grid_peak), new_cancel);
         new_peak.checked_sub(old_peak)
      }
      NettingKind::Dynamic2DStaircase => {
         if data.len() < DYN2D_CELLS_OFFSET + 8 {
            return None;
         }
         let old_num_m = data[DYN2D_NUM_M_OFFSET] as usize;
         let old_num_t = data[DYN2D_NUM_T_OFFSET] as usize;
         if old_num_m > MAX_2D_MARGIN_CUTS || old_num_t > MAX_2D_TOTAL_CUTS {
            return None;
         }
         let old_cols = old_num_m + 1;
         let old_rows = old_num_t + 1;
         if data.len() < DYN2D_CELLS_OFFSET + old_rows * old_cols * 8 {
            return None;
         }
         let old_m = read_cuts_arr::<MAX_2D_MARGIN_CUTS>(data, DYN2D_M_CUTS_OFFSET, old_num_m);
         let old_t = read_cuts_arr::<MAX_2D_TOTAL_CUTS>(data, DYN2D_T_CUTS_OFFSET, old_num_t);
         let (new_m, new_num_m, new_t, new_num_t, any_elig) =
            collect_sgp_2d_cuts(legs, &old_m, old_num_m, &old_t, old_num_t)?;
         if !any_elig {
            return None;
         }
         let old_peak = read_u64(data, DYN2D_PEAK_OFFSET);
         let mut new_grid_peak = 0u64;
         for r in 0..=new_num_t {
            let (t_lo, t_hi) = band_bounds(&new_t, new_num_t, r, true);
            let t_rep = band_rep(t_lo, t_hi);
            let old_r = old_band_for_rep(&old_t, old_num_t, t_rep);
            for c in 0..=new_num_m {
               let (m_lo, m_hi) = band_bounds(&new_m, new_num_m, c, false);
               if is_impossible_2d_box(m_lo, m_hi, t_lo, t_hi) {
                  continue;
               }
               let m_rep = band_rep(m_lo, m_hi);
               let old_c = old_band_for_rep(&old_m, old_num_m, m_rep);
               let cur = read_u64(data, DYN2D_CELLS_OFFSET + (old_r * old_cols + old_c) * 8);
               let mut alive = true;
               for leg in legs {
                  if staircase_cuts_for_market(leg.sport, leg.period, leg.player, leg.mkt).is_none()
                  {
                     continue;
                  }
                  if evaluate_margin_total_market(leg.mkt, leg.side, m_rep, t_rep).ok()?
                     == BetResult::Lost
                  {
                     alive = false;
                     break;
                  }
               }
               let next = if alive {
                  cur.checked_add(grid_payout_2x)?
               } else {
                  cur
               };
               if next > new_grid_peak {
                  new_grid_peak = next;
               }
            }
         }
         let new_peak = core::cmp::max(ceil_half_atoms(new_grid_peak), new_cancel);
         new_peak.checked_sub(old_peak)
      }
      NettingKind::Separate1DStaircases => {
         if data.len() < SEP1D_ACCOUNT_LEN {
            return None;
         }
         let is_total = sgp_sep1d_axis(legs)?;
         let (num_off, cuts_off, cells_off) = if is_total {
            (SEP1D_NUM_T_OFFSET, SEP1D_T_CUTS_OFFSET, SEP1D_T_CELLS_OFFSET)
         } else {
            (SEP1D_NUM_M_OFFSET, SEP1D_M_CUTS_OFFSET, SEP1D_M_CELLS_OFFSET)
         };
         let old_num = data[num_off] as usize;
         if old_num > MAX_1D_CUTS {
            return None;
         }
         let old_cuts = read_cuts_arr::<MAX_1D_CUTS>(data, cuts_off, old_num);
         let mut new_cuts = old_cuts;
         let mut new_num = old_num;
         for leg in legs {
            let Some(cuts) = staircase_cuts_for_market(leg.sport, leg.period, leg.player, leg.mkt)
            else {
               continue;
            };
            let (req, req_len) = if is_total {
               (&cuts.total[..], cuts.total_len)
            } else {
               (&cuts.margin[..], cuts.margin_len)
            };
            for i in 0..req_len {
               insert_cut_sorted(&mut new_cuts, &mut new_num, req[i]).ok()?;
            }
         }
         let old_m_peak = read_u64(data, SEP1D_M_PEAK_OFFSET);
         let old_t_peak = read_u64(data, SEP1D_T_PEAK_OFFSET);
         let old_eff = core::cmp::max(old_m_peak.checked_add(old_t_peak)?, old_cancel);
         let mut new_axis_peak = 0u64;
         for idx in 0..=new_num {
            let (lo, hi) = band_bounds(&new_cuts, new_num, idx, is_total);
            let rep = band_rep(lo, hi);
            let old_idx = old_band_for_rep(&old_cuts, old_num, rep);
            let cur = read_u64(data, cells_off + old_idx * 8);
            let (m_rep, t_rep) = if is_total { (0, rep) } else { (rep, 0) };
            let mut alive = true;
            for leg in legs {
               if staircase_cuts_for_market(leg.sport, leg.period, leg.player, leg.mkt).is_none() {
                  continue;
               }
               if evaluate_margin_total_market(leg.mkt, leg.side, m_rep, t_rep).ok()?
                  == BetResult::Lost
               {
                  alive = false;
                  break;
               }
            }
            let next = if alive {
               cur.checked_add(grid_payout_2x)?
            } else {
               cur
            };
            if next > new_axis_peak {
               new_axis_peak = next;
            }
         }
         let new_axis_atoms = ceil_half_atoms(new_axis_peak);
         let new_sum_peaks = if is_total {
            old_m_peak.checked_add(new_axis_atoms)?
         } else {
            new_axis_atoms.checked_add(old_t_peak)?
         };
         let new_eff = core::cmp::max(new_sum_peaks, new_cancel);
         new_eff.checked_sub(old_eff)
      }
      NettingKind::FightGrid => {
         let sport = data[NETTING_SPORT_OFFSET];
         let n_cells = fight_grid_cell_count(sport);
         if n_cells == 0 || data.len() < FIGHT_GRID_CELLS_OFFSET + n_cells * 8 {
            return None;
         }
         let any_elig = legs
            .iter()
            .any(|l| fight_grid_market_eligible(l.sport, l.period, l.player, l.mkt, l.side));
         if !any_elig {
            return None;
         }
         let old_peak = read_u64(data, FIGHT_GRID_PEAK_OFFSET);
         let mut new_grid_peak = 0u64;
         for idx in 0..n_cells {
            let cur = read_u64(data, FIGHT_GRID_CELLS_OFFSET + idx * 8);
            let outcome = fight_grid_rep_outcome(sport, idx);
            let mut alive = true;
            for leg in legs {
               if !fight_grid_market_eligible(leg.sport, leg.period, leg.player, leg.mkt, leg.side)
               {
                  continue;
               }
               if evaluate_fight_market(leg.mkt, leg.side, outcome).ok()? == BetResult::Lost {
                  alive = false;
                  break;
               }
            }
            let next = if alive {
               cur.checked_add(grid_payout_2x)?
            } else {
               cur
            };
            if next > new_grid_peak {
               new_grid_peak = next;
            }
         }
         let new_peak = core::cmp::max(ceil_half_atoms(new_grid_peak), new_cancel);
         new_peak.checked_sub(old_peak)
      }
   }
}

/// Apply (+1) or unwind (-1) a Mode 0 SGP on `netting_pda`. Returns `(old_eff_peak, new_eff_peak)`.
pub fn mutate_sgp_netting(
   netting_pda: &mut AccountView,
   period: u8,
   legs: &[GridLegSpec],
   grid_payout: u64,
   cancel_payout: u64,
   is_add: bool,
   payer: Option<&AccountView>,
   rent_sysvar: Option<&AccountView>,
) -> Result<(u64, u64), ProgramError> {
   let kind = {
      let raw = netting_pda.try_borrow()?;
      if unlikely(raw.len() < NETTING_COMMON_HEADER_LEN || raw[0] != NETTING_PDA_DISCRIMINATOR) {
         return Err(ProgramError::InvalidAccountData);
      }
      if unlikely(raw[3] != period) {
         return Err(ProgramError::InvalidAccountData);
      }
      NettingKind::from_u8(raw[2])?
   };

   let grid_payout_2x = grid_payout
      .checked_mul(2)
      .ok_or(ProgramError::ArithmeticOverflow)?;

   match kind {
      NettingKind::FixedScorelineGrid => {
         let mut raw = netting_pda.try_borrow_mut()?;
         let data = raw.as_mut();
         if unlikely(data.len() < FIXED_GRID_ACCOUNT_LEN) {
            return Err(ProgramError::InvalidAccountData);
         }
         let mut elig = [(0u16, 0u8); MAX_RFQ_PARLAY_LEGS];
         let mut n_elig = 0usize;
         for leg in legs {
            if fixed_grid_market_eligible(leg.sport, leg.period, leg.player, leg.mkt) {
               elig[n_elig] = (leg.mkt, leg.side);
               n_elig += 1;
            }
         }
         let old_cancel = read_u64(data, NETTING_CANCEL_PAYOUT_OFFSET);
         let new_cancel = if is_add {
            old_cancel.checked_add(cancel_payout)
         } else {
            old_cancel.checked_sub(cancel_payout)
         }
         .ok_or(ProgramError::ArithmeticOverflow)?;
         let old_peak = read_u64(data, FIXED_GRID_PEAK_OFFSET);
         let mut new_grid_peak = 0u64;
         for idx in 0..FIXED_GRID_CELLS {
            let off = FIXED_GRID_CELLS_OFFSET + idx * 8;
            let cur = read_u64(data, off);
            let (h, a) = fixed_grid_rep_score(idx);
            let mut alive = true;
            for &(mkt, side) in &elig[..n_elig] {
               if evaluate_score_market(mkt, side, h, a)? == BetResult::Lost {
                  alive = false;
                  break;
               }
            }
            let next = if alive {
               if is_add {
                  cur.checked_add(grid_payout_2x).ok_or(ProgramError::ArithmeticOverflow)?
               } else {
                  cur.checked_sub(grid_payout_2x).ok_or(ProgramError::ArithmeticOverflow)?
               }
            } else {
               cur
            };
            write_u64(data, off, next);
            if next > new_grid_peak {
               new_grid_peak = next;
            }
         }
         let new_peak = core::cmp::max(ceil_half_atoms(new_grid_peak), new_cancel);
         write_u64(data, NETTING_CANCEL_PAYOUT_OFFSET, new_cancel);
         write_u64(data, FIXED_GRID_PEAK_OFFSET, new_peak);
         Ok((old_peak, new_peak))
      }
      NettingKind::Dynamic2DStaircase => {
         if is_add {
            let needed_len = {
               let raw = netting_pda.try_borrow()?;
               let data = raw.as_ref();
               let old_num_m = data[DYN2D_NUM_M_OFFSET] as usize;
               let old_num_t = data[DYN2D_NUM_T_OFFSET] as usize;
               let old_m = read_cuts_arr::<MAX_2D_MARGIN_CUTS>(data, DYN2D_M_CUTS_OFFSET, old_num_m);
               let old_t = read_cuts_arr::<MAX_2D_TOTAL_CUTS>(data, DYN2D_T_CUTS_OFFSET, old_num_t);
               let (_, next_m, _, next_t, _) =
                  collect_sgp_2d_cuts(legs, &old_m, old_num_m, &old_t, old_num_t)
                     .ok_or(ProgramError::InvalidAccountData)?;
               DYN2D_CELLS_OFFSET + (next_m + 1) * (next_t + 1) * 8
            };
            if netting_pda.data_len() < needed_len {
               let p = payer.ok_or(ProgramError::NotEnoughAccountKeys)?;
               let r = rent_sysvar.ok_or(ProgramError::NotEnoughAccountKeys)?;
               top_up_and_resize_pda(netting_pda, p, r, needed_len)?;
            }
         }
         let mut raw = netting_pda.try_borrow_mut()?;
         let data = raw.as_mut();
         if is_add {
            for leg in legs {
               let Some(cuts) =
                  staircase_cuts_for_market(leg.sport, leg.period, leg.player, leg.mkt)
               else {
                  continue;
               };
               for i in 0..cuts.margin_len {
                  dyn2d_insert_margin_cut_bytes(data, cuts.margin[i])?;
               }
               for i in 0..cuts.total_len {
                  dyn2d_insert_total_cut_bytes(data, cuts.total[i])?;
               }
            }
         }
         let old_cancel = read_u64(data, NETTING_CANCEL_PAYOUT_OFFSET);
         let new_cancel = if is_add {
            old_cancel.checked_add(cancel_payout)
         } else {
            old_cancel.checked_sub(cancel_payout)
         }
         .ok_or(ProgramError::ArithmeticOverflow)?;
         let num_m = data[DYN2D_NUM_M_OFFSET] as usize;
         let num_t = data[DYN2D_NUM_T_OFFSET] as usize;
         let m_cuts = read_cuts_arr::<MAX_2D_MARGIN_CUTS>(data, DYN2D_M_CUTS_OFFSET, num_m);
         let t_cuts = read_cuts_arr::<MAX_2D_TOTAL_CUTS>(data, DYN2D_T_CUTS_OFFSET, num_t);
         let cols = num_m + 1;
         let mut elig = [(0u16, 0u8); MAX_RFQ_PARLAY_LEGS];
         let mut n_elig = 0usize;
         for leg in legs {
            if staircase_cuts_for_market(leg.sport, leg.period, leg.player, leg.mkt).is_some() {
               elig[n_elig] = (leg.mkt, leg.side);
               n_elig += 1;
            }
         }
         let mut m_lo_arr = [None; MAX_2D_MARGIN_CUTS + 1];
         let mut m_hi_arr = [None; MAX_2D_MARGIN_CUTS + 1];
         let mut m_rep_arr = [0i32; MAX_2D_MARGIN_CUTS + 1];
         for c in 0..cols {
            let (m_lo, m_hi) = band_bounds(&m_cuts, num_m, c, false);
            m_lo_arr[c] = m_lo;
            m_hi_arr[c] = m_hi;
            m_rep_arr[c] = band_rep(m_lo, m_hi);
         }
         let old_peak = read_u64(data, DYN2D_PEAK_OFFSET);
         let mut new_grid_peak = 0u64;
         for r in 0..=num_t {
            let (t_lo, t_hi) = band_bounds(&t_cuts, num_t, r, true);
            let t_rep = band_rep(t_lo, t_hi);
            for c in 0..cols {
               let m_rep = m_rep_arr[c];
               let mut alive = true;
               for &(mkt, side) in &elig[..n_elig] {
                  if evaluate_margin_total_market(mkt, side, m_rep, t_rep)? == BetResult::Lost {
                     alive = false;
                     break;
                  }
               }
               let off = DYN2D_CELLS_OFFSET + (r * cols + c) * 8;
               let cur = read_u64(data, off);
               let next = if alive {
                  if is_add {
                     cur.checked_add(grid_payout_2x).ok_or(ProgramError::ArithmeticOverflow)?
                  } else {
                     cur.checked_sub(grid_payout_2x).ok_or(ProgramError::ArithmeticOverflow)?
                  }
               } else {
                  cur
               };
               write_u64(data, off, next);
               if !is_impossible_2d_box(m_lo_arr[c], m_hi_arr[c], t_lo, t_hi)
                  && next > new_grid_peak
               {
                  new_grid_peak = next;
               }
            }
         }
         let new_peak = core::cmp::max(ceil_half_atoms(new_grid_peak), new_cancel);
         write_u64(data, NETTING_CANCEL_PAYOUT_OFFSET, new_cancel);
         write_u64(data, DYN2D_PEAK_OFFSET, new_peak);
         Ok((old_peak, new_peak))
      }
      NettingKind::Separate1DStaircases => {
         let is_total = sgp_sep1d_axis(legs).ok_or(ProgramError::InvalidAccountData)?;
         let mut raw = netting_pda.try_borrow_mut()?;
         let data = raw.as_mut();
         if unlikely(data.len() < SEP1D_ACCOUNT_LEN) {
            return Err(ProgramError::InvalidAccountData);
         }
         if is_add {
            for leg in legs {
               let Some(cuts) =
                  staircase_cuts_for_market(leg.sport, leg.period, leg.player, leg.mkt)
               else {
                  continue;
               };
               let (req, req_len) = if is_total {
                  (&cuts.total[..], cuts.total_len)
               } else {
                  (&cuts.margin[..], cuts.margin_len)
               };
               for i in 0..req_len {
                  sep1d_insert_cut_bytes(data, is_total, req[i])?;
               }
            }
         }
         let old_cancel = read_u64(data, NETTING_CANCEL_PAYOUT_OFFSET);
         let new_cancel = if is_add {
            old_cancel.checked_add(cancel_payout)
         } else {
            old_cancel.checked_sub(cancel_payout)
         }
         .ok_or(ProgramError::ArithmeticOverflow)?;
         let (num_off, peak_off, cuts_off, cells_off) = if is_total {
            (
               SEP1D_NUM_T_OFFSET,
               SEP1D_T_PEAK_OFFSET,
               SEP1D_T_CUTS_OFFSET,
               SEP1D_T_CELLS_OFFSET,
            )
         } else {
            (
               SEP1D_NUM_M_OFFSET,
               SEP1D_M_PEAK_OFFSET,
               SEP1D_M_CUTS_OFFSET,
               SEP1D_M_CELLS_OFFSET,
            )
         };
         let old_m_peak = read_u64(data, SEP1D_M_PEAK_OFFSET);
         let old_t_peak = read_u64(data, SEP1D_T_PEAK_OFFSET);
         let old_eff = core::cmp::max(
            old_m_peak.checked_add(old_t_peak).ok_or(ProgramError::ArithmeticOverflow)?,
            old_cancel,
         );
         let num = data[num_off] as usize;
         let axis_cuts = read_cuts_arr::<MAX_1D_CUTS>(data, cuts_off, num);
         let mut elig = [(0u16, 0u8); MAX_RFQ_PARLAY_LEGS];
         let mut n_elig = 0usize;
         for leg in legs {
            if staircase_cuts_for_market(leg.sport, leg.period, leg.player, leg.mkt).is_some() {
               elig[n_elig] = (leg.mkt, leg.side);
               n_elig += 1;
            }
         }
         let mut new_axis_peak = 0u64;
         for idx in 0..=num {
            let (lo, hi) = band_bounds(&axis_cuts, num, idx, is_total);
            let rep = band_rep(lo, hi);
            let (m_rep, t_rep) = if is_total { (0, rep) } else { (rep, 0) };
            let mut alive = true;
            for &(mkt, side) in &elig[..n_elig] {
               if evaluate_margin_total_market(mkt, side, m_rep, t_rep)? == BetResult::Lost {
                  alive = false;
                  break;
               }
            }
            let off = cells_off + idx * 8;
            let cur = read_u64(data, off);
            let next = if alive {
               if is_add {
                  cur.checked_add(grid_payout_2x).ok_or(ProgramError::ArithmeticOverflow)?
               } else {
                  cur.checked_sub(grid_payout_2x).ok_or(ProgramError::ArithmeticOverflow)?
               }
            } else {
               cur
            };
            write_u64(data, off, next);
            if next > new_axis_peak {
               new_axis_peak = next;
            }
         }
         let new_axis_atoms = ceil_half_atoms(new_axis_peak);
         write_u64(data, peak_off, new_axis_atoms);
         write_u64(data, NETTING_CANCEL_PAYOUT_OFFSET, new_cancel);
         let new_sum_peaks = if is_total {
            old_m_peak.checked_add(new_axis_atoms).ok_or(ProgramError::ArithmeticOverflow)?
         } else {
            new_axis_atoms.checked_add(old_t_peak).ok_or(ProgramError::ArithmeticOverflow)?
         };
         let new_eff = core::cmp::max(new_sum_peaks, new_cancel);
         Ok((old_eff, new_eff))
      }
      NettingKind::FightGrid => {
         let mut raw = netting_pda.try_borrow_mut()?;
         let data = raw.as_mut();
         let sport = data[NETTING_SPORT_OFFSET];
         let n_cells = fight_grid_cell_count(sport);
         if unlikely(n_cells == 0 || data.len() < FIGHT_GRID_CELLS_OFFSET + n_cells * 8) {
            return Err(ProgramError::InvalidAccountData);
         }
         let old_cancel = read_u64(data, NETTING_CANCEL_PAYOUT_OFFSET);
         let new_cancel = if is_add {
            old_cancel.checked_add(cancel_payout)
         } else {
            old_cancel.checked_sub(cancel_payout)
         }
         .ok_or(ProgramError::ArithmeticOverflow)?;
         let old_peak = read_u64(data, FIGHT_GRID_PEAK_OFFSET);
         let mut elig = [(0u16, 0u8); MAX_RFQ_PARLAY_LEGS];
         let mut n_elig = 0usize;
         for leg in legs {
            if fight_grid_market_eligible(leg.sport, leg.period, leg.player, leg.mkt, leg.side) {
               elig[n_elig] = (leg.mkt, leg.side);
               n_elig += 1;
            }
         }
         let mut new_grid_peak = 0u64;
         for idx in 0..n_cells {
            let off = FIGHT_GRID_CELLS_OFFSET + idx * 8;
            let cur = read_u64(data, off);
            let outcome = fight_grid_rep_outcome(sport, idx);
            let mut alive = true;
            for &(mkt, side) in &elig[..n_elig] {
               if evaluate_fight_market(mkt, side, outcome)? == BetResult::Lost {
                  alive = false;
                  break;
               }
            }
            let next = if alive {
               if is_add {
                  cur.checked_add(grid_payout_2x).ok_or(ProgramError::ArithmeticOverflow)?
               } else {
                  cur.checked_sub(grid_payout_2x).ok_or(ProgramError::ArithmeticOverflow)?
               }
            } else {
               cur
            };
            write_u64(data, off, next);
            if next > new_grid_peak {
               new_grid_peak = next;
            }
         }
         let new_peak = core::cmp::max(ceil_half_atoms(new_grid_peak), new_cancel);
         write_u64(data, NETTING_CANCEL_PAYOUT_OFFSET, new_cancel);
         write_u64(data, FIGHT_GRID_PEAK_OFFSET, new_peak);
         Ok((old_peak, new_peak))
      }
   }
}

/// Apply a Mode 0 SGP fill in one pass if eligible, unfrozen, and within cut caps.
/// Returns `Ok(Some(delta))` when netted, `Ok(None)` without mutating when ineligible/frozen/capped.
pub fn try_apply_fill_sgp_netting(
   netting_pda: &mut AccountView,
   period: u8,
   legs: &[GridLegSpec],
   grid_payout: u64,
   cancel_payout: u64,
   payer: &AccountView,
   rent_sysvar: &AccountView,
) -> Result<Option<u64>, ProgramError> {
   let eligible = {
      let data =
         unsafe { core::slice::from_raw_parts(netting_pda.data_ptr(), netting_pda.data_len()) };
      if unlikely(
         data.len() < NETTING_COMMON_HEADER_LEN
            || data[0] != NETTING_PDA_DISCRIMINATOR
            || data[NETTING_FREEZE_OFFSET] != 0
            || data[3] != period,
      ) {
         false
      } else if let Ok(kind) = NettingKind::from_u8(data[2]) {
         match kind {
            NettingKind::FixedScorelineGrid => {
               data.len() >= FIXED_GRID_ACCOUNT_LEN
                  && legs
                     .iter()
                     .any(|l| fixed_grid_market_eligible(l.sport, l.period, l.player, l.mkt))
            }
            NettingKind::Dynamic2DStaircase => {
               if data.len() < DYN2D_CELLS_OFFSET + 8 {
                  false
               } else {
                  let old_num_m = data[DYN2D_NUM_M_OFFSET] as usize;
                  let old_num_t = data[DYN2D_NUM_T_OFFSET] as usize;
                  if old_num_m > MAX_2D_MARGIN_CUTS || old_num_t > MAX_2D_TOTAL_CUTS {
                     false
                  } else {
                     let old_m =
                        read_cuts_arr::<MAX_2D_MARGIN_CUTS>(data, DYN2D_M_CUTS_OFFSET, old_num_m);
                     let old_t =
                        read_cuts_arr::<MAX_2D_TOTAL_CUTS>(data, DYN2D_T_CUTS_OFFSET, old_num_t);
                     collect_sgp_2d_cuts(legs, &old_m, old_num_m, &old_t, old_num_t)
                        .map(|(_, _, _, _, any_elig)| any_elig)
                        .unwrap_or(false)
                  }
               }
            }
            NettingKind::Separate1DStaircases => {
               if data.len() < SEP1D_ACCOUNT_LEN {
                  false
               } else if let Some(is_total) = sgp_sep1d_axis(legs) {
                  let (num_off, cuts_off) = if is_total {
                     (SEP1D_NUM_T_OFFSET, SEP1D_T_CUTS_OFFSET)
                  } else {
                     (SEP1D_NUM_M_OFFSET, SEP1D_M_CUTS_OFFSET)
                  };
                  let old_num = data[num_off] as usize;
                  if old_num > MAX_1D_CUTS {
                     false
                  } else {
                     let mut sim = read_cuts_arr::<MAX_1D_CUTS>(data, cuts_off, old_num);
                     let mut sim_len = old_num;
                     let mut ok = true;
                     for leg in legs {
                        if let Some(cuts) =
                           staircase_cuts_for_market(leg.sport, leg.period, leg.player, leg.mkt)
                        {
                           let (req, req_len) = if is_total {
                              (&cuts.total[..], cuts.total_len)
                           } else {
                              (&cuts.margin[..], cuts.margin_len)
                           };
                           for i in 0..req_len {
                              if insert_cut_sorted(&mut sim, &mut sim_len, req[i]).is_err() {
                                 ok = false;
                                 break;
                              }
                           }
                        }
                        if !ok {
                           break;
                        }
                     }
                     ok
                  }
               } else {
                  false
               }
            }
            NettingKind::FightGrid => {
               let sport = data[NETTING_SPORT_OFFSET];
               let n_cells = fight_grid_cell_count(sport);
               n_cells > 0
                  && data.len() >= FIGHT_GRID_CELLS_OFFSET + n_cells * 8
                  && legs
                     .iter()
                     .any(|l| fight_grid_market_eligible(l.sport, l.period, l.player, l.mkt, l.side))
            }
         }
      } else {
         false
      }
   };
   if !eligible {
      return Ok(None);
   }
   let delta = apply_fill_sgp_netting(
      netting_pda,
      period,
      legs,
      grid_payout,
      cancel_payout,
      payer,
      rent_sysvar,
   )?;
   Ok(Some(delta))
}

/// Apply a Mode 0 SGP fill onto `netting_pda`, returning `new_eff_peak - old_eff_peak`.
pub fn apply_fill_sgp_netting(
   netting_pda: &mut AccountView,
   period: u8,
   legs: &[GridLegSpec],
   grid_payout: u64,
   cancel_payout: u64,
   payer: &AccountView,
   rent_sysvar: &AccountView,
) -> Result<u64, ProgramError> {
   let (old_peak, new_peak) = mutate_sgp_netting(
      netting_pda,
      period,
      legs,
      grid_payout,
      cancel_payout,
      true,
      Some(payer),
      Some(rent_sysvar),
   )?;
   new_peak.checked_sub(old_peak).ok_or(ProgramError::ArithmeticOverflow)
}

/// Unwind a Mode 0 SGP settle from `netting_pda`, returning `old_eff_peak - new_eff_peak`.
pub fn apply_settle_sgp_netting(
   netting_pda: &mut AccountView,
   period: u8,
   legs: &[GridLegSpec],
   grid_payout: u64,
   cancel_payout: u64,
) -> Result<u64, ProgramError> {
   let (old_peak, new_peak) = mutate_sgp_netting(
      netting_pda,
      period,
      legs,
      grid_payout,
      cancel_payout,
      false,
      None,
      None,
   )?;
   old_peak.checked_sub(new_peak).ok_or(ProgramError::ArithmeticOverflow)
}
