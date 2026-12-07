use pinocchio::{error::ProgramError, hint::unlikely};
use pinocchio_log::log;
use zeropod::{Layout, ZeroPod};

use crate::{
   assert_wire_fields,
   constants::MAX_PARLAY_LEGS,
   errors::SpammError,
};

use super::other::EventGameState;

#[derive(Copy, Clone, ZeroPod)]
#[repr(C)]
pub struct CashoutSnapshot {
   pub event_state_sequence: u16,
   pub event_game_state: EventGameState,
}

assert_wire_fields!(CashoutSnapshot;
   event_state_sequence: 2,
   event_game_state: 8,
);

pub const CASHOUT_SNAPSHOT_LEN: usize = match CashoutSnapshot::SIZE {
   Some(n) => n,
   None => panic!("CashoutSnapshot must be fixed-size"),
};

impl CashoutSnapshot {
   #[inline(always)]
   pub fn zeroed() -> Self {
      Self {
         event_state_sequence: 0,
         event_game_state: EventGameState::zeroed(),
      }
   }

   #[inline(always)]
   pub fn decode_at(data: &[u8], off: usize) -> Result<Self, ProgramError> {
      let end = off.checked_add(CASHOUT_SNAPSHOT_LEN).ok_or(ProgramError::InvalidInstructionData)?;
      if data.len() < end {
         return Err(ProgramError::InvalidInstructionData);
      }
      // SAFETY: slice length equals CASHOUT_SNAPSHOT_LEN.
      let snapshot_view = unsafe { Self::view_unchecked(&data[off..end]) };
      Ok(Self::own(snapshot_view))
   }

   #[inline(always)]
   pub fn write_at(&self, out: &mut [u8], off: usize) -> Result<(), ProgramError> {
      let end = off.checked_add(CASHOUT_SNAPSHOT_LEN).ok_or(ProgramError::InvalidInstructionData)?;
      if out.len() < end {
         return Err(ProgramError::InvalidInstructionData);
      }
      zeropod::write(self, &mut out[off..end])?;
      Ok(())
   }
}

#[derive(Copy, Clone, ZeroPod)]
#[repr(C)]
pub struct FillParlayCashoutIxHeader {
   pub orig_bet_id: u64,
   pub cashout_id: u64,
   pub amount: u64,
   pub min_payout: u64,
   pub num_legs: u8,
}

assert_wire_fields!(FillParlayCashoutIxHeader;
   orig_bet_id: 8,
   cashout_id: 8,
   amount: 8,
   min_payout: 8,
   num_legs: 1,
);

pub const FILL_PARLAY_CASHOUT_IX_HEADER_LEN: usize = match FillParlayCashoutIxHeader::SIZE {
   Some(n) => n,
   None => panic!("FillParlayCashoutIxHeader must be fixed-size"),
};

pub struct FillParlayCashoutIxData {
   pub orig_bet_id: u64,
   pub cashout_id: u64,
   pub amount: u64,
   pub min_payout: u64,
   pub num_legs: u8,
   pub snapshots: [CashoutSnapshot; MAX_PARLAY_LEGS],
}

impl FillParlayCashoutIxData {
   /// Never inlined: owns `[CashoutSnapshot; MAX_PARLAY_LEGS]` on this frame only.
   #[inline(never)]
   pub fn decode(data: &[u8]) -> Result<Self, ProgramError> {
      if data.len() < FILL_PARLAY_CASHOUT_IX_HEADER_LEN {
         return Err(ProgramError::InvalidInstructionData);
      }
      // SAFETY: header length checked.
      let fill_parlay_cashout_view = unsafe {
         FillParlayCashoutIxHeader::view_unchecked(&data[..FILL_PARLAY_CASHOUT_IX_HEADER_LEN])
      };
      let header = FillParlayCashoutIxHeader::own(fill_parlay_cashout_view);
      let n = header.num_legs as usize;
      if unlikely(n < 2 || n > MAX_PARLAY_LEGS) {
         log!("fill_parlay_cashout: num_legs must be in 2..={}", MAX_PARLAY_LEGS);
         return Err(SpammError::InvalidParlayLegCount.into());
      }
      let expected = FILL_PARLAY_CASHOUT_IX_HEADER_LEN + n * CASHOUT_SNAPSHOT_LEN;
      if data.len() != expected {
         return Err(ProgramError::InvalidInstructionData);
      }
      let mut parsed = Self {
         orig_bet_id: header.orig_bet_id,
         cashout_id: header.cashout_id,
         amount: header.amount,
         min_payout: header.min_payout,
         num_legs: header.num_legs,
         snapshots: [CashoutSnapshot::zeroed(); MAX_PARLAY_LEGS],
      };
      for i in 0..n {
         let off = FILL_PARLAY_CASHOUT_IX_HEADER_LEN + i * CASHOUT_SNAPSHOT_LEN;
         parsed.snapshots[i] = CashoutSnapshot::decode_at(data, off)?;
      }
      Ok(parsed)
   }

   #[inline(always)]
   pub fn write_wire(&self, out: &mut [u8]) -> Result<(), ProgramError> {
      let n = self.num_legs as usize;
      let expected = FILL_PARLAY_CASHOUT_IX_HEADER_LEN + n * CASHOUT_SNAPSHOT_LEN;
      if out.len() != expected {
         return Err(ProgramError::InvalidInstructionData);
      }
      let header = FillParlayCashoutIxHeader {
         orig_bet_id: self.orig_bet_id,
         cashout_id: self.cashout_id,
         amount: self.amount,
         min_payout: self.min_payout,
         num_legs: self.num_legs,
      };
      zeropod::write(&header, &mut out[..FILL_PARLAY_CASHOUT_IX_HEADER_LEN])?;
      for i in 0..n {
         let off = FILL_PARLAY_CASHOUT_IX_HEADER_LEN + i * CASHOUT_SNAPSHOT_LEN;
         self.snapshots[i].write_at(out, off)?;
      }
      Ok(())
   }
}
