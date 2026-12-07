use pinocchio::error::ProgramError;
use zeropod::{Layout, ZeroPod};

use crate::assert_wire_fields;

use super::other::EventGameState;

#[derive(Copy, Clone, ZeroPod)]
#[repr(C)]
pub struct FillCashoutIxData {
   pub orig_bet_id: u64,
   pub cashout_id: u64,
   pub amount: u64,
   pub min_payout: u64,
   pub event_state_sequence: u16,
   pub event_game_state: EventGameState,
}

assert_wire_fields!(FillCashoutIxData;
   orig_bet_id: 8,
   cashout_id: 8,
   amount: 8,
   min_payout: 8,
   event_state_sequence: 2,
   event_game_state: 8,
);

pub const FILL_CASHOUT_IX_DATA_LEN: usize = match FillCashoutIxData::SIZE {
   Some(n) => n,
   None => panic!("FillCashoutIxData must be fixed-size"),
};

impl FillCashoutIxData {
   #[inline(always)]
   pub fn decode(data: &[u8]) -> Result<Self, ProgramError> {
      if data.len() != FILL_CASHOUT_IX_DATA_LEN {
         return Err(ProgramError::InvalidInstructionData);
      }
      // SAFETY: length checked for fixed wire size.
      let fill_cashout_view = unsafe { Self::view_unchecked(data) };
      Ok(Self::own(fill_cashout_view))
   }

   #[inline(always)]
   pub fn write_wire(&self, out: &mut [u8]) -> Result<(), ProgramError> {
      if out.len() != FILL_CASHOUT_IX_DATA_LEN {
         return Err(ProgramError::InvalidInstructionData);
      }
      zeropod::write(self, out)?;
      Ok(())
   }
}
