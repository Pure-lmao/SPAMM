use pinocchio::{Address, error::ProgramError};
use zeropod::{Layout, ZeroPod};

use crate::{
   assert_wire_fields,
   constants::ADDRESS_LEN,
};

use crate::state::ids::EventId;

/// Wire payload for `close_netting_account`.
#[derive(Copy, Clone, ZeroPod)]
#[repr(C)]
pub struct NettingScopeIxData {
   pub event_id: EventId,
   pub period: u8,
   pub operator: Address,
   pub mint: Address,
}

assert_wire_fields!(NettingScopeIxData;
   event_id: EventId::WIRE_SIZE,
   period: 1,
   operator: ADDRESS_LEN,
   mint: ADDRESS_LEN,
);

pub const NETTING_SCOPE_IX_LEN: usize = match NettingScopeIxData::SIZE {
   Some(n) => n,
   None => panic!("NettingScopeIxData must be fixed-size"),
};

impl NettingScopeIxData {
   #[inline(always)]
   pub fn decode(data: &[u8]) -> Result<Self, ProgramError> {
      if data.len() != NETTING_SCOPE_IX_LEN {
         return Err(ProgramError::InvalidInstructionData);
      }
      // SAFETY: length checked for fixed wire size.
      let view = unsafe { Self::view_unchecked(data) };
      Ok(Self::own(view))
   }
}

/// Wire payload for `create_netting_account` (Mode 0).
#[derive(Copy, Clone, ZeroPod)]
#[repr(C)]
pub struct CreateNettingIxData {
   pub event_id: EventId,
   pub period: u8,
   pub operator: Address,
   pub mint: Address,
   pub netting_kind: u8,
}

assert_wire_fields!(CreateNettingIxData;
   event_id: EventId::WIRE_SIZE,
   period: 1,
   operator: ADDRESS_LEN,
   mint: ADDRESS_LEN,
   netting_kind: 1,
);

pub const CREATE_NETTING_IX_LEN: usize = match CreateNettingIxData::SIZE {
   Some(n) => n,
   None => panic!("CreateNettingIxData must be fixed-size"),
};

impl CreateNettingIxData {
   #[inline(always)]
   pub fn decode(data: &[u8]) -> Result<Self, ProgramError> {
      if data.len() != CREATE_NETTING_IX_LEN {
         return Err(ProgramError::InvalidInstructionData);
      }
      // SAFETY: length checked for fixed wire size.
      let view = unsafe { Self::view_unchecked(data) };
      Ok(Self::own(view))
   }
}
