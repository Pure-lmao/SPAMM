//! Registered market-maker list PDA (`["mm_list"]`, discriminator `3`).

use pinocchio::{error::ProgramError, hint::unlikely};
use zeropod::{Layout, ZeroPod};

use crate::{assert_wire_fields, constants::ADDRESS_LEN};

pub const MM_LIST_PDA_DISCRIMINATOR: u8 = 3;

#[derive(Copy, Clone, ZeroPod)]
#[repr(C)]
pub struct MmListPdaData {
   pub discriminator: u8,
   pub number_of_mms: u16,
   // Tail: `[Address; number_of_mms]`.
}

assert_wire_fields!(MmListPdaData;
   discriminator: 1,
   number_of_mms: 2,
);

pub const MM_LIST_HEADER_LEN: usize = match MmListPdaData::SIZE {
   Some(n) => n,
   None => panic!("MmListPdaData must be fixed-size"),
};

pub const MM_LIST_ENTRY_LEN: usize = ADDRESS_LEN;

impl MmListPdaData {
   #[inline(always)]
   pub fn read_number_of_mms(data: &[u8]) -> Result<u16, ProgramError> {
      if unlikely(data.len() < MM_LIST_HEADER_LEN) {
         return Err(ProgramError::InvalidAccountData);
      }
      // SAFETY: length checked.
      let mm_list_view = unsafe { Self::view_unchecked(&data[..MM_LIST_HEADER_LEN]) };
      Ok(mm_list_view.number_of_mms())
   }

   #[inline(always)]
   pub fn write_number_of_mms(data: &mut [u8], number_of_mms: u16) -> Result<(), ProgramError> {
      if unlikely(data.len() < MM_LIST_HEADER_LEN) {
         return Err(ProgramError::InvalidAccountData);
      }
      // SAFETY: length checked.
      let mm_list_view = unsafe { Self::view_unchecked_mut(&mut data[..MM_LIST_HEADER_LEN]) };
      mm_list_view.set_number_of_mms(number_of_mms)?;
      Ok(())
   }
}
