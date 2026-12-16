//! Wire payload structs and stream parsers for Mode 1 portfolio instructions (`136`, `141`, `143`, `144`).

use pinocchio::{Address, error::ProgramError, hint::unlikely};
use zeropod::{Layout, ZeroPod};

use crate::{
   assert_wire_fields,
   constants::ADDRESS_LEN,
   readers::{read_u16_le_unchecked, read_u64_le_unchecked},
   state::{
      ids::EventId,
      netting::account_portfolio::{
         MAX_CLIQUE_GROUPS, MAX_ISLAND_ROWS, MAX_SINGLE_REALLOC_BYTES,
      },
   },
};

pub const DELTA_OP_ADD_EXISTING: u8 = 0;
pub const DELTA_OP_ADD_NEW: u8 = 1;
pub const DELTA_OP_REMOVE: u8 = 2;

pub const TREE_OP_SPLIT_MARKET: u8 = 0;
pub const TREE_OP_LEAF_SUM: u8 = 1;
pub const TREE_OP_LEAF_CLIQUES: u8 = 2;
pub const TREE_OP_LEAF_EVENT_GRID: u8 = 3;
pub const TREE_OP_LEAF_EVENT_STAIRCASE: u8 = 4;
pub const TREE_OP_LEAF_FIGHT_GRID: u8 = 5;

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

/// Packed leg wire struct inside `DELTA_OP_ADD_NEW` (63 bytes).
#[derive(Copy, Clone, ZeroPod)]
#[repr(C)]
pub struct DeltaAddNewLegWire {
   pub event_id: EventId,
   pub player: u64,
   pub mkt: u16,
   pub period: u8,
   pub operator: Address,
   pub side: u8,
   pub rollback_deadline: u32,
   pub odds_scaled: u32,
}

assert_wire_fields!(DeltaAddNewLegWire;
   event_id: EventId::WIRE_SIZE,
   player: 8,
   mkt: 2,
   period: 1,
   operator: ADDRESS_LEN,
   side: 1,
   rollback_deadline: 4,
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
   /// Validate `start_island` payload and return `(island_cap_c, island_len, trailing_row_bytes)`.
   #[inline(always)]
   pub fn parse<'a>(data: &'a [u8]) -> Result<(u64, usize, &'a [u8]), ProgramError> {
      if unlikely(data.len() < START_ISLAND_IX_HEADER_LEN) {
         return Err(ProgramError::InvalidInstructionData);
      }
      // SAFETY: length checked.
      let hdr = unsafe { Self::view_unchecked(&data[..START_ISLAND_IX_HEADER_LEN]) };
      let cap = hdr.island_cap_c();
      let len = hdr.island_len() as usize;
      if unlikely(
         len == 0
            || len > MAX_ISLAND_ROWS
            || data.len() != START_ISLAND_IX_HEADER_LEN + len * 2,
      ) {
         return Err(ProgramError::InvalidInstructionData);
      }
      Ok((cap, len, &data[START_ISLAND_IX_HEADER_LEN..]))
   }

   /// Read `local_i`-th `u16` row index from `trailing_row_bytes`.
   #[inline(always)]
   pub fn read_row_idx(trailing_row_bytes: &[u8], local_i: usize) -> usize {
      // SAFETY: caller verified `trailing_row_bytes.len() == island_len * 2` and `local_i < island_len`.
      unsafe { read_u16_le_unchecked(trailing_row_bytes.as_ptr(), local_i * 2) as usize }
   }
}

/// Decoded single operation from a `step_verify_tree` instruction stream.
pub enum ParsedTreeOp {
   SplitMarket { local_row: usize, leg_idx: u32 },
   LeafSum,
   LeafCliques { num_groups: usize, group_masks: [[u64; 4]; MAX_CLIQUE_GROUPS] },
   LeafEventGrid { local_row: usize, leg_idx: u32 },
   LeafEventStaircase { local_row: usize, leg_idx: u32 },
   LeafFightGrid { local_row: usize, leg_idx: u32 },
}

/// Decode the next `TreeOp` at `*off` from `data`, advancing `*off`.
#[inline(always)]
pub fn parse_next_tree_op(data: &[u8], off: &mut usize) -> Result<ParsedTreeOp, ProgramError> {
   let op = data[*off];
   *off += 1;
   match op {
      TREE_OP_SPLIT_MARKET => {
         if unlikely(*off + 2 > data.len()) {
            return Err(ProgramError::InvalidInstructionData);
         }
         let local_row = data[*off] as usize;
         let leg_idx = data[*off + 1] as u32;
         *off += 2;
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
               || *off + num_groups * 32 > data.len(),
         ) {
            return Err(ProgramError::InvalidInstructionData);
         }
         let mut group_masks = [[0u64; 4]; MAX_CLIQUE_GROUPS];
         for g in 0..num_groups {
            for w in 0..4 {
               // SAFETY: `*off + num_groups * 32 <= data.len()`.
               group_masks[g][w] =
                  unsafe { read_u64_le_unchecked(data.as_ptr(), *off + g * 32 + w * 8) };
            }
         }
         *off += num_groups * 32;
         Ok(ParsedTreeOp::LeafCliques {
            num_groups,
            group_masks,
         })
      }
      TREE_OP_LEAF_EVENT_GRID => {
         if unlikely(*off + 2 > data.len()) {
            return Err(ProgramError::InvalidInstructionData);
         }
         let local_row = data[*off] as usize;
         let leg_idx = data[*off + 1] as u32;
         *off += 2;
         Ok(ParsedTreeOp::LeafEventGrid { local_row, leg_idx })
      }
      TREE_OP_LEAF_EVENT_STAIRCASE => {
         if unlikely(*off + 2 > data.len()) {
            return Err(ProgramError::InvalidInstructionData);
         }
         let local_row = data[*off] as usize;
         let leg_idx = data[*off + 1] as u32;
         *off += 2;
         Ok(ParsedTreeOp::LeafEventStaircase { local_row, leg_idx })
      }
      TREE_OP_LEAF_FIGHT_GRID => {
         if unlikely(*off + 2 > data.len()) {
            return Err(ProgramError::InvalidInstructionData);
         }
         let local_row = data[*off] as usize;
         let leg_idx = data[*off + 1] as u32;
         *off += 2;
         Ok(ParsedTreeOp::LeafFightGrid { local_row, leg_idx })
      }
      _ => Err(ProgramError::InvalidInstructionData),
   }
}
