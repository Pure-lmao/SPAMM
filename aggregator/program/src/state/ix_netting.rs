use pinocchio::{Address, error::ProgramError};
use zeropod::{Layout, ZeroPod};

use crate::{
   assert_wire_fields,
   constants::ADDRESS_LEN,
};

use super::ids::EventId;

#[derive(Copy, Clone, ZeroPod)]
#[repr(C)]
pub struct NettingScopeIxData {
   pub event_id: EventId,
   pub operator: Address,
   pub mint: Address,
}

assert_wire_fields!(NettingScopeIxData;
   event_id: EventId::WIRE_SIZE,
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
      let netting_scope_view = unsafe { Self::view_unchecked(data) };
      Ok(Self::own(netting_scope_view))
   }
}

#[derive(Copy, Clone, ZeroPod)]
#[repr(C)]
pub struct AddLineToLiabilityNettingIxData {
   pub event_id: EventId,
   pub operator: Address,
   pub mint: Address,
   pub period: u8,
   pub mkt: u16,
}

assert_wire_fields!(AddLineToLiabilityNettingIxData;
   event_id: EventId::WIRE_SIZE,
   operator: ADDRESS_LEN,
   mint: ADDRESS_LEN,
   period: 1,
   mkt: 2,
);

pub const ADD_LINE_TO_LIABILITY_NETTING_IX_LEN: usize =
   match AddLineToLiabilityNettingIxData::SIZE {
   Some(n) => n,
   None => panic!("AddLineToLiabilityNettingIxData must be fixed-size"),
};

impl AddLineToLiabilityNettingIxData {
   #[inline(always)]
   pub fn decode(data: &[u8]) -> Result<Self, ProgramError> {
      if data.len() != ADD_LINE_TO_LIABILITY_NETTING_IX_LEN {
         return Err(ProgramError::InvalidInstructionData);
      }
      // SAFETY: length checked for fixed wire size.
      let add_line_view = unsafe { Self::view_unchecked(data) };
      Ok(Self::own(add_line_view))
   }

   #[inline(always)]
   pub fn write_wire(&self, out: &mut [u8]) -> Result<(), ProgramError> {
      if out.len() != ADD_LINE_TO_LIABILITY_NETTING_IX_LEN {
         return Err(ProgramError::InvalidInstructionData);
      }
      zeropod::write(self, out)?;
      Ok(())
   }
}

#[derive(Copy, Clone, ZeroPod)]
#[repr(C)]
pub struct RemoveLineFromLiabilityNettingIxData {
   pub event_id: EventId,
   pub operator: Address,
   pub mint: Address,
   pub period: u8,
   pub mkt: u16,
}

assert_wire_fields!(RemoveLineFromLiabilityNettingIxData;
   event_id: EventId::WIRE_SIZE,
   operator: ADDRESS_LEN,
   mint: ADDRESS_LEN,
   period: 1,
   mkt: 2,
);

pub const REMOVE_LINE_FROM_LIABILITY_NETTING_IX_LEN: usize =
   match RemoveLineFromLiabilityNettingIxData::SIZE {
   Some(n) => n,
   None => panic!("RemoveLineFromLiabilityNettingIxData must be fixed-size"),
};

impl RemoveLineFromLiabilityNettingIxData {
   #[inline(always)]
   pub fn decode(data: &[u8]) -> Result<Self, ProgramError> {
      if data.len() != REMOVE_LINE_FROM_LIABILITY_NETTING_IX_LEN {
         return Err(ProgramError::InvalidInstructionData);
      }
      // SAFETY: length checked for fixed wire size.
      let remove_line_view = unsafe { Self::view_unchecked(data) };
      Ok(Self::own(remove_line_view))
   }

   #[inline(always)]
   pub fn write_wire(&self, out: &mut [u8]) -> Result<(), ProgramError> {
      if out.len() != REMOVE_LINE_FROM_LIABILITY_NETTING_IX_LEN {
         return Err(ProgramError::InvalidInstructionData);
      }
      zeropod::write(self, out)?;
      Ok(())
   }
}
