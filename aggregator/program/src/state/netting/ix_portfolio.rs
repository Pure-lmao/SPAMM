//! Wire payload structs and stream parsers for Mode 1 portfolio instructions (`136`, `141`, `143`, `144`).

use pinocchio::{Address, error::ProgramError, hint::unlikely};
use zeropod::{Layout, ZeroPod};

use crate::{
   assert_wire_fields,
   constants::{ADDRESS_LEN, MAX_RFQ_PARLAY_LEGS},
   readers::{read_u16_le_unchecked, read_u64_le_unchecked},
   state::{
      ids::EventId,
      netting::account_portfolio::{
         FRAC_WEIGHT_DENOM, ISLAND_MASK_BYTES, ISLAND_MASK_WORDS, MAX_CLIQUE_GROUPS,
         MAX_ISLAND_ROWS, MAX_SINGLE_REALLOC_BYTES, TICKET_KIND_NEGATED_PARLAY,
         TICKET_KIND_PARLAY, TICKET_KIND_SINGLE,
      },
   },
};

pub const DELTA_OP_ADD_EXISTING: u8 = 0;
pub const DELTA_OP_ADD_NEW: u8 = 1;
pub const DELTA_OP_REMOVE: u8 = 2;
pub const DELTA_OP_ROLLBACK_EXISTING: u8 = 3;
pub const DELTA_OP_ROLLBACK_NEW: u8 = 4;

pub const TREE_OP_SPLIT_MARKET: u8 = 0;
pub const TREE_OP_LEAF_SUM: u8 = 1;
pub const TREE_OP_LEAF_CLIQUES: u8 = 2;
pub const TREE_OP_LEAF_EVENT_GRID: u8 = 3;
pub const TREE_OP_LEAF_EVENT_STAIRCASE: u8 = 4;
pub const TREE_OP_LEAF_FIGHT_GRID: u8 = 5;
pub const TREE_OP_LEAF_GRID_CHUNK: u8 = 6;

pub const LEAF_CHUNK_KIND_EVENT_GRID: u8 = 1;
pub const LEAF_CHUNK_KIND_EVENT_STAIRCASE: u8 = 2;
pub const LEAF_CHUNK_KIND_FIGHT_GRID: u8 = 3;

#[derive(Copy, Clone, ZeroPod)]
#[repr(C)]
pub struct GrowActiveBookIxData {
   pub add_rows_bytes: u32,
   pub add_legs_bytes: u32,
}

assert_wire_fields!(GrowActiveBookIxData;
   add_rows_bytes: 4,
   add_legs_bytes: 4,
);

pub const GROW_ACTIVE_BOOK_IX_LEN: usize = match GrowActiveBookIxData::SIZE {
   Some(n) => n,
   None => panic!("GrowActiveBookIxData must be fixed-size"),
};

impl GrowActiveBookIxData {
   #[inline(always)]
   pub fn decode(data: &[u8]) -> Result<(usize, usize), ProgramError> {
      if unlikely(data.len() != GROW_ACTIVE_BOOK_IX_LEN) {
         return Err(ProgramError::InvalidInstructionData);
      }
      // SAFETY: length checked.
      let v = unsafe { Self::view_unchecked(data) };
      let add_rows = v.add_rows_bytes() as usize;
      let add_legs = v.add_legs_bytes() as usize;
      if unlikely(add_rows > MAX_SINGLE_REALLOC_BYTES || add_legs > MAX_SINGLE_REALLOC_BYTES) {
         return Err(ProgramError::InvalidInstructionData);
      }
      Ok((add_rows, add_legs))
   }
}

/// Packed leg wire struct inside `DELTA_OP_ADD_NEW` (67 bytes).
#[derive(Copy, Clone, ZeroPod)]
#[repr(C)]
pub struct DeltaAddNewLegWire {
   pub event_id: EventId,
   pub player: u64,
   pub mkt: u16,
   pub period: u8,
   pub operator: Address,
   pub side: u8,
   pub rollback_deadline: u64,
   pub odds_scaled: u32,
}

assert_wire_fields!(DeltaAddNewLegWire;
   event_id: EventId::WIRE_SIZE,
   player: 8,
   mkt: 2,
   period: 1,
   operator: ADDRESS_LEN,
   side: 1,
   rollback_deadline: 8,
   odds_scaled: 4,
);

pub const DELTA_ADD_NEW_LEG_WIRE_LEN: usize = match DeltaAddNewLegWire::SIZE {
   Some(n) => n,
   None => panic!("DeltaAddNewLegWire must be fixed-size"),
};

/// Wire body for `DELTA_OP_ADD_EXISTING` (`0`) and `DELTA_OP_REMOVE` (`2`) (18 bytes).
#[derive(Copy, Clone, ZeroPod)]
#[repr(C)]
pub struct DeltaRowMutationWire {
   pub row_idx: u16,
   pub stake: u64,
   pub reserved_profit: u64,
}

assert_wire_fields!(DeltaRowMutationWire;
   row_idx: 2,
   stake: 8,
   reserved_profit: 8,
);

pub const DELTA_ROW_MUTATION_WIRE_LEN: usize = match DeltaRowMutationWire::SIZE {
   Some(n) => n,
   None => panic!("DeltaRowMutationWire must be fixed-size"),
};

/// Fixed prefix for `DELTA_OP_ADD_NEW` (`1`) before `[DeltaAddNewLegWire; num_legs]` (18 bytes).
#[derive(Copy, Clone, ZeroPod)]
#[repr(C)]
pub struct DeltaAddNewHeaderWire {
   pub kind: u8,
   pub stake: u64,
   pub reserved_profit: u64,
   pub num_legs: u8,
}

assert_wire_fields!(DeltaAddNewHeaderWire;
   kind: 1,
   stake: 8,
   reserved_profit: 8,
   num_legs: 1,
);

pub const DELTA_ADD_NEW_HEADER_WIRE_LEN: usize = match DeltaAddNewHeaderWire::SIZE {
   Some(n) => n,
   None => panic!("DeltaAddNewHeaderWire must be fixed-size"),
};

/// Wire body for `DELTA_OP_ROLLBACK_EXISTING` (`3`) (20 bytes).
#[derive(Copy, Clone, ZeroPod)]
#[repr(C)]
pub struct DeltaRollbackExistingWire {
   pub from_row_idx: u16,
   pub to_row_idx: u16,
   pub stake: u64,
   pub reserved_profit: u64,
}

assert_wire_fields!(DeltaRollbackExistingWire;
   from_row_idx: 2,
   to_row_idx: 2,
   stake: 8,
   reserved_profit: 8,
);

pub const DELTA_ROLLBACK_EXISTING_WIRE_LEN: usize = match DeltaRollbackExistingWire::SIZE {
   Some(n) => n,
   None => panic!("DeltaRollbackExistingWire must be fixed-size"),
};

/// Fixed prefix for `DELTA_OP_ROLLBACK_NEW` (`4`) before `[DeltaAddNewLegWire; num_legs]` (20 bytes).
#[derive(Copy, Clone, ZeroPod)]
#[repr(C)]
pub struct DeltaRollbackNewHeaderWire {
   pub from_row_idx: u16,
   pub kind: u8,
   pub stake: u64,
   pub reserved_profit: u64,
   pub num_legs: u8,
}

assert_wire_fields!(DeltaRollbackNewHeaderWire;
   from_row_idx: 2,
   kind: 1,
   stake: 8,
   reserved_profit: 8,
   num_legs: 1,
);

pub const DELTA_ROLLBACK_NEW_HEADER_WIRE_LEN: usize = match DeltaRollbackNewHeaderWire::SIZE {
   Some(n) => n,
   None => panic!("DeltaRollbackNewHeaderWire must be fixed-size"),
};

/// Decoded single `DeltaOp` from an `apply_log_delta` (`141`) or `stage_log_delta` (`147`) stream.
pub enum ParsedDeltaOp<'a> {
   AddExisting {
      row_idx: usize,
      stake: u64,
      reserved_profit: u64,
   },
   AddNew {
      kind: u8,
      stake: u64,
      reserved_profit: u64,
      num_legs: usize,
      legs_bytes: &'a [u8],
   },
   Remove {
      row_idx: usize,
      stake: u64,
      reserved_profit: u64,
   },
   RollbackExisting {
      from_row_idx: usize,
      to_row_idx: usize,
      stake: u64,
      reserved_profit: u64,
   },
   RollbackNew {
      from_row_idx: usize,
      kind: u8,
      stake: u64,
      reserved_profit: u64,
      num_legs: usize,
      legs_bytes: &'a [u8],
   },
}

/// Parse and structurally validate one `DeltaOp` at `*off` in `data`, advancing `*off`.
pub fn parse_next_delta_op<'a>(
   data: &'a [u8],
   off: &mut usize,
) -> Result<ParsedDeltaOp<'a>, ProgramError> {
   if unlikely(*off >= data.len()) {
      return Err(ProgramError::InvalidInstructionData);
   }
   let op = data[*off];
   *off += 1;
   match op {
      DELTA_OP_ADD_EXISTING | DELTA_OP_REMOVE => {
         if unlikely(*off + DELTA_ROW_MUTATION_WIRE_LEN > data.len()) {
            return Err(ProgramError::InvalidInstructionData);
         }
         // SAFETY: bounds checked above.
         let m = unsafe {
            DeltaRowMutationWire::view_unchecked(&data[*off..*off + DELTA_ROW_MUTATION_WIRE_LEN])
         };
         let row_idx = m.row_idx() as usize;
         let stake = m.stake();
         let reserved_profit = m.reserved_profit();
         *off += DELTA_ROW_MUTATION_WIRE_LEN;
         if unlikely(stake == 0 && reserved_profit == 0) {
            return Err(ProgramError::InvalidInstructionData);
         }
         if op == DELTA_OP_ADD_EXISTING {
            Ok(ParsedDeltaOp::AddExisting {
               row_idx,
               stake,
               reserved_profit,
            })
         } else {
            Ok(ParsedDeltaOp::Remove {
               row_idx,
               stake,
               reserved_profit,
            })
         }
      }
      DELTA_OP_ADD_NEW => {
         if unlikely(*off + DELTA_ADD_NEW_HEADER_WIRE_LEN > data.len()) {
            return Err(ProgramError::InvalidInstructionData);
         }
         // SAFETY: bounds checked above.
         let hdr_w = unsafe {
            DeltaAddNewHeaderWire::view_unchecked(
               &data[*off..*off + DELTA_ADD_NEW_HEADER_WIRE_LEN],
            )
         };
         let kind = hdr_w.kind();
         let stake = hdr_w.stake();
         let reserved_profit = hdr_w.reserved_profit();
         let num_legs = hdr_w.num_legs() as usize;
         *off += DELTA_ADD_NEW_HEADER_WIRE_LEN;
         let valid_kind = (kind == TICKET_KIND_SINGLE && num_legs == 1)
            || ((kind == TICKET_KIND_PARLAY || kind == TICKET_KIND_NEGATED_PARLAY)
               && (2..=MAX_RFQ_PARLAY_LEGS).contains(&num_legs));
         if unlikely(!valid_kind || (stake == 0 && reserved_profit == 0)) {
            return Err(ProgramError::InvalidInstructionData);
         }
         let legs_bytes_len = num_legs * DELTA_ADD_NEW_LEG_WIRE_LEN;
         if unlikely(*off + legs_bytes_len > data.len()) {
            return Err(ProgramError::InvalidInstructionData);
         }
         let legs_bytes = &data[*off..*off + legs_bytes_len];
         *off += legs_bytes_len;
         Ok(ParsedDeltaOp::AddNew {
            kind,
            stake,
            reserved_profit,
            num_legs,
            legs_bytes,
         })
      }
      DELTA_OP_ROLLBACK_EXISTING => {
         if unlikely(*off + DELTA_ROLLBACK_EXISTING_WIRE_LEN > data.len()) {
            return Err(ProgramError::InvalidInstructionData);
         }
         // SAFETY: bounds checked above.
         let m = unsafe {
            DeltaRollbackExistingWire::view_unchecked(
               &data[*off..*off + DELTA_ROLLBACK_EXISTING_WIRE_LEN],
            )
         };
         let from_row_idx = m.from_row_idx() as usize;
         let to_row_idx = m.to_row_idx() as usize;
         let stake = m.stake();
         let reserved_profit = m.reserved_profit();
         *off += DELTA_ROLLBACK_EXISTING_WIRE_LEN;
         if unlikely(from_row_idx == to_row_idx || (stake == 0 && reserved_profit == 0)) {
            return Err(ProgramError::InvalidInstructionData);
         }
         Ok(ParsedDeltaOp::RollbackExisting {
            from_row_idx,
            to_row_idx,
            stake,
            reserved_profit,
         })
      }
      DELTA_OP_ROLLBACK_NEW => {
         if unlikely(*off + DELTA_ROLLBACK_NEW_HEADER_WIRE_LEN > data.len()) {
            return Err(ProgramError::InvalidInstructionData);
         }
         // SAFETY: bounds checked above.
         let hdr_w = unsafe {
            DeltaRollbackNewHeaderWire::view_unchecked(
               &data[*off..*off + DELTA_ROLLBACK_NEW_HEADER_WIRE_LEN],
            )
         };
         let from_row_idx = hdr_w.from_row_idx() as usize;
         let kind = hdr_w.kind();
         let stake = hdr_w.stake();
         let reserved_profit = hdr_w.reserved_profit();
         let num_legs = hdr_w.num_legs() as usize;
         *off += DELTA_ROLLBACK_NEW_HEADER_WIRE_LEN;
         let valid_kind = (kind == TICKET_KIND_SINGLE && num_legs == 1)
            || ((kind == TICKET_KIND_PARLAY || kind == TICKET_KIND_NEGATED_PARLAY)
               && (2..=MAX_RFQ_PARLAY_LEGS).contains(&num_legs));
         if unlikely(!valid_kind || (stake == 0 && reserved_profit == 0)) {
            return Err(ProgramError::InvalidInstructionData);
         }
         let legs_bytes_len = num_legs * DELTA_ADD_NEW_LEG_WIRE_LEN;
         if unlikely(*off + legs_bytes_len > data.len()) {
            return Err(ProgramError::InvalidInstructionData);
         }
         let legs_bytes = &data[*off..*off + legs_bytes_len];
         *off += legs_bytes_len;
         Ok(ParsedDeltaOp::RollbackNew {
            from_row_idx,
            kind,
            stake,
            reserved_profit,
            num_legs,
            legs_bytes,
         })
      }
      _ => Err(ProgramError::InvalidInstructionData),
   }
}

/// Fixed prefix for `start_island` (`143`) before `[u16; island_len]` (10 bytes).
#[derive(Copy, Clone, ZeroPod)]
#[repr(C)]
pub struct StartIslandIxHeader {
   pub island_cap_c: u64,
   pub island_len: u16,
}

assert_wire_fields!(StartIslandIxHeader;
   island_cap_c: 8,
   island_len: 2,
);

pub const START_ISLAND_IX_HEADER_LEN: usize = match StartIslandIxHeader::SIZE {
   Some(n) => n,
   None => panic!("StartIslandIxHeader must be fixed-size"),
};

impl StartIslandIxHeader {
   /// Validate `start_island` payload and return
   /// `(island_cap_c, island_len, trailing_bytes, has_weights)`.
   ///
   /// Supports both:
   /// - Non-fractional: `10 + 2 * len` bytes (`[row_idx: u16; len]`, each defaults to `10_000` bps)
   /// - Fractional: `10 + 4 * len` bytes (`[row_idx: u16; len]` + `[weight_bps: u16; len]`)
   #[inline(always)]
   pub fn parse<'a>(data: &'a [u8]) -> Result<(u64, usize, &'a [u8], bool), ProgramError> {
      if unlikely(data.len() < START_ISLAND_IX_HEADER_LEN) {
         return Err(ProgramError::InvalidInstructionData);
      }
      // SAFETY: length checked.
      let hdr = unsafe { Self::view_unchecked(&data[..START_ISLAND_IX_HEADER_LEN]) };
      let cap = hdr.island_cap_c();
      let len = hdr.island_len() as usize;
      if unlikely(len == 0 || len > MAX_ISLAND_ROWS) {
         return Err(ProgramError::InvalidInstructionData);
      }
      let trailing_len = data.len() - START_ISLAND_IX_HEADER_LEN;
      let has_weights = if trailing_len == len * 2 {
         false
      } else if trailing_len == len * 4 {
         true
      } else {
         return Err(ProgramError::InvalidInstructionData);
      };
      Ok((cap, len, &data[START_ISLAND_IX_HEADER_LEN..], has_weights))
   }

   /// Read `local_i`-th `u16` row index from `trailing_bytes`.
   #[inline(always)]
   pub fn read_row_idx(trailing_bytes: &[u8], local_i: usize) -> usize {
      // SAFETY: caller verified `trailing_bytes.len() >= island_len * 2` and `local_i < island_len`.
      unsafe { read_u16_le_unchecked(trailing_bytes.as_ptr(), local_i * 2) as usize }
   }

   /// Read `local_i`-th `u16` fractional weight in bps (`1..=FRAC_WEIGHT_DENOM`).
   #[inline(always)]
   pub fn read_row_weight(
      trailing_bytes: &[u8],
      island_len: usize,
      local_i: usize,
      has_weights: bool,
   ) -> u16 {
      if !has_weights {
         return FRAC_WEIGHT_DENOM;
      }
      // SAFETY: caller verified `trailing_bytes.len() == island_len * 4` and `local_i < island_len`.
      unsafe {
         read_u16_le_unchecked(trailing_bytes.as_ptr(), (island_len + local_i) * 2)
      }
   }
}

/// Decoded single operation from a `step_verify_tree` instruction stream.
pub enum ParsedTreeOp {
   SplitMarket { local_row: usize, leg_idx: u32 },
   LeafSum,
   LeafCliques { num_groups: usize, group_masks: [[u64; ISLAND_MASK_WORDS]; MAX_CLIQUE_GROUPS] },
   LeafEventGrid { local_row: usize, leg_idx: u32 },
   LeafEventStaircase { local_row: usize, leg_idx: u32 },
   LeafFightGrid { local_row: usize, leg_idx: u32 },
   LeafGridChunk {
      kind: u8,
      local_row: usize,
      leg_idx: u32,
      cell_start: u16,
      cell_end: u16,
   },
}

/// Decode the next `TreeOp` at `*off` from `data`, advancing `*off`.
#[inline(always)]
pub fn parse_next_tree_op(data: &[u8], off: &mut usize) -> Result<ParsedTreeOp, ProgramError> {
   let op = data[*off];
   *off += 1;
   match op {
      TREE_OP_SPLIT_MARKET => {
         if unlikely(*off + 3 > data.len()) {
            return Err(ProgramError::InvalidInstructionData);
         }
         let local_row = unsafe { read_u16_le_unchecked(data.as_ptr(), *off) as usize };
         let leg_idx = data[*off + 2] as u32;
         *off += 3;
         Ok(ParsedTreeOp::SplitMarket { local_row, leg_idx })
      }
      TREE_OP_LEAF_SUM => Ok(ParsedTreeOp::LeafSum),
      TREE_OP_LEAF_CLIQUES => {
         if unlikely(*off >= data.len()) {
            return Err(ProgramError::InvalidInstructionData);
         }
         let num_groups = data[*off] as usize;
         *off += 1;
         if unlikely(
            num_groups == 0
               || num_groups > MAX_CLIQUE_GROUPS
               || *off + num_groups * ISLAND_MASK_BYTES > data.len(),
         ) {
            return Err(ProgramError::InvalidInstructionData);
         }
         let mut group_masks = [[0u64; ISLAND_MASK_WORDS]; MAX_CLIQUE_GROUPS];
         for g in 0..num_groups {
            for w in 0..ISLAND_MASK_WORDS {
               // SAFETY: `*off + num_groups * ISLAND_MASK_BYTES <= data.len()`.
               group_masks[g][w] = unsafe {
                  read_u64_le_unchecked(data.as_ptr(), *off + g * ISLAND_MASK_BYTES + w * 8)
               };
            }
         }
         *off += num_groups * ISLAND_MASK_BYTES;
         Ok(ParsedTreeOp::LeafCliques {
            num_groups,
            group_masks,
         })
      }
      TREE_OP_LEAF_EVENT_GRID => {
         if unlikely(*off + 3 > data.len()) {
            return Err(ProgramError::InvalidInstructionData);
         }
         let local_row = unsafe { read_u16_le_unchecked(data.as_ptr(), *off) as usize };
         let leg_idx = data[*off + 2] as u32;
         *off += 3;
         Ok(ParsedTreeOp::LeafEventGrid { local_row, leg_idx })
      }
      TREE_OP_LEAF_EVENT_STAIRCASE => {
         if unlikely(*off + 3 > data.len()) {
            return Err(ProgramError::InvalidInstructionData);
         }
         let local_row = unsafe { read_u16_le_unchecked(data.as_ptr(), *off) as usize };
         let leg_idx = data[*off + 2] as u32;
         *off += 3;
         Ok(ParsedTreeOp::LeafEventStaircase { local_row, leg_idx })
      }
      TREE_OP_LEAF_FIGHT_GRID => {
         if unlikely(*off + 3 > data.len()) {
            return Err(ProgramError::InvalidInstructionData);
         }
         let local_row = unsafe { read_u16_le_unchecked(data.as_ptr(), *off) as usize };
         let leg_idx = data[*off + 2] as u32;
         *off += 3;
         Ok(ParsedTreeOp::LeafFightGrid { local_row, leg_idx })
      }
      TREE_OP_LEAF_GRID_CHUNK => {
         if unlikely(*off + 8 > data.len()) {
            return Err(ProgramError::InvalidInstructionData);
         }
         let kind = data[*off];
         let local_row = unsafe { read_u16_le_unchecked(data.as_ptr(), *off + 1) as usize };
         let leg_idx = data[*off + 3] as u32;
         let cell_start = unsafe { read_u16_le_unchecked(data.as_ptr(), *off + 4) };
         let cell_end = unsafe { read_u16_le_unchecked(data.as_ptr(), *off + 6) };
         *off += 8;
         Ok(ParsedTreeOp::LeafGridChunk {
            kind,
            local_row,
            leg_idx,
            cell_start,
            cell_end,
         })
      }
      _ => Err(ProgramError::InvalidInstructionData),
   }
}
