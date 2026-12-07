//! Freebet issuer PDA: authority + open-count bookkeeping; ATA authority for promo funds.
//!
//! PDA seeds: **`["promo_issuer", auth]`** (see [`PROMO_ISSUER_SEED`]).


use pinocchio::{Address, error::ProgramError, hint::unlikely};
use zeropod::{Layout, ZeroPod};

use crate::{
   assert_wire_fields,
   constants::ADDRESS_LEN,
};

pub const PROMO_ISSUER_SEED: &[u8] = b"promo_issuer";
pub const PROMO_ISSUER_DISCRIMINATOR: u8 = 10;

#[derive(Copy, Clone, ZeroPod)]
#[repr(C)]
pub struct PromoIssuer {
   pub discriminator: u8,
   pub bump: u8,
   pub auth: Address,
   pub open_count: u32,
}

assert_wire_fields!(PromoIssuer;
   discriminator: 1,
   bump: 1,
   auth: ADDRESS_LEN,
   open_count: 4,
);

pub const PROMO_ISSUER_LEN: usize = match PromoIssuer::SIZE {
   Some(n) => n,
   None => panic!("PromoIssuer must be fixed-size"),
};

impl PromoIssuer {
   #[inline(always)]
   pub fn view(data: &[u8]) -> Result<&PromoIssuerView, ProgramError> {
      if unlikely(data.len() != PROMO_ISSUER_LEN || data[0] != PROMO_ISSUER_DISCRIMINATOR) {
         return Err(ProgramError::InvalidAccountData);
      }
      // SAFETY: length and discriminator checked.
      Ok(unsafe { Self::view_unchecked(data) })
   }

   #[inline(always)]
   pub fn view_mut(data: &mut [u8]) -> Result<&mut PromoIssuerView, ProgramError> {
      if unlikely(data.len() != PROMO_ISSUER_LEN || data[0] != PROMO_ISSUER_DISCRIMINATOR) {
         return Err(ProgramError::InvalidAccountData);
      }
      // SAFETY: length and discriminator checked.
      Ok(unsafe { Self::view_unchecked_mut(data) })
   }

   #[inline(always)]
   pub fn decode(data: &[u8]) -> Result<Self, ProgramError> {
      Ok(Self::own(Self::view(data)?))
   }

   #[inline(always)]
   pub fn write_to_account(&self, out: &mut [u8]) -> Result<(), ProgramError> {
      if unlikely(out.len() != PROMO_ISSUER_LEN) {
         return Err(ProgramError::InvalidAccountData);
      }
      zeropod::write(self, out)?;
      Ok(())
   }

   #[inline(always)]
   pub fn patch_open_count(data: &mut [u8], open_count: u32) -> Result<(), ProgramError> {
      if unlikely(data.len() != PROMO_ISSUER_LEN) {
         return Err(ProgramError::InvalidAccountData);
      }
      if unlikely(data[0] != PROMO_ISSUER_DISCRIMINATOR) {
         return Err(ProgramError::InvalidAccountData);
      }
      // SAFETY: length and discriminator checked.
      let promo_issuer_view = unsafe { Self::view_unchecked_mut(data) };
      promo_issuer_view.set_open_count(open_count)?;
      Ok(())
   }

   #[inline(always)]
   pub fn read_bump(data: &[u8]) -> Result<u8, ProgramError> {
      if unlikely(data.len() != PROMO_ISSUER_LEN) {
         return Err(ProgramError::InvalidAccountData);
      }
      // SAFETY: length checked.
      let promo_issuer_view = unsafe { Self::view_unchecked(data) };
      Ok(promo_issuer_view.bump())
   }

   #[inline(always)]
   pub fn read_auth(data: &[u8]) -> Result<Address, ProgramError> {
      if unlikely(data.len() != PROMO_ISSUER_LEN) {
         return Err(ProgramError::InvalidAccountData);
      }
      // SAFETY: length checked.
      let promo_issuer_view = unsafe { Self::view_unchecked(data) };
      Ok(*promo_issuer_view.auth())
   }

   #[inline(always)]
   pub fn read_open_count(data: &[u8]) -> Result<u32, ProgramError> {
      if unlikely(data.len() != PROMO_ISSUER_LEN) {
         return Err(ProgramError::InvalidAccountData);
      }
      // SAFETY: length checked.
      let promo_issuer_view = unsafe { Self::view_unchecked(data) };
      Ok(promo_issuer_view.open_count())
   }
}

#[inline(always)]
pub fn bump_open_count(data: &mut [u8], delta: i32) -> Result<u32, ProgramError> {
   let issuer_view = PromoIssuer::view_mut(data)?;
   let cur = issuer_view.open_count();
   let next = if delta >= 0 {
      cur.checked_add(delta as u32).ok_or(ProgramError::ArithmeticOverflow)?
   } else {
      cur.checked_sub((-delta) as u32).ok_or(ProgramError::ArithmeticOverflow)?
   };
   issuer_view.set_open_count(next)?;
   Ok(next)
}
