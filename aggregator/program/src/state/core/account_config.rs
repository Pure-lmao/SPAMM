//! Global aggregator configuration PDA (`["config"]`, discriminator `4`).

use pinocchio::{Address, address::address_eq, cpi::Seed, error::ProgramError, hint::unlikely};
use zeropod::{Layout, ZeroPod};

use crate::{
   assert_wire_fields,
   constants::{
      ADDRESS_LEN, CONFIG_PDA_BUMP, CONFIG_PDA_SEED, DEFAULT_LIVE_ROLLBACK_BUCKET_SECS,
      MAX_APPROVED_NETTING_OPERATORS,
   },
   readers::read_address_ref_unchecked,
};

pub const CONFIG_PDA_DISCRIMINATOR: u8 = 4;
pub const CONFIG_PDA_LEGACY_LEN: usize = 1 + 1 + ADDRESS_LEN + 4;

#[derive(Copy, Clone, ZeroPod)]
#[repr(C)]
pub struct ConfigPdaData {
   pub discriminator: u8,
   pub status: u8,
   pub authority: Address,
   pub live_cashout_delay: u32,
   pub live_rollback_bucket_secs: u32,
   pub num_netting_operators: u8,
   pub netting_operators: [Address; MAX_APPROVED_NETTING_OPERATORS],
}

assert_wire_fields!(ConfigPdaData;
   discriminator: 1,
   status: 1,
   authority: ADDRESS_LEN,
   live_cashout_delay: 4,
   live_rollback_bucket_secs: 4,
   num_netting_operators: 1,
   netting_operators: MAX_APPROVED_NETTING_OPERATORS * ADDRESS_LEN,
);

/// Aggregator config PDA packed size.
pub const CONFIG_PDA_LEN: usize = match ConfigPdaData::SIZE {
   Some(n) => n,
   None => panic!("ConfigPdaData must be fixed-size"),
};

pub const CONFIG_PDA_BUMP_SEED: [u8; 1] = [CONFIG_PDA_BUMP];

pub fn config_signer_seeds() -> [Seed<'static>; 2] {
   [
      Seed::from(CONFIG_PDA_SEED),
      Seed::from(&CONFIG_PDA_BUMP_SEED),
   ]
}

const CONFIG_NUM_NETTING_OPERATORS_OFFSET: usize = CONFIG_PDA_LEGACY_LEN + 4;
const CONFIG_NETTING_OPERATORS_OFFSET: usize = CONFIG_NUM_NETTING_OPERATORS_OFFSET + 1;

impl ConfigPdaData {
   #[inline(always)]
   pub fn view_checked(data: &[u8]) -> Result<&ConfigPdaDataView, ProgramError> {
      if unlikely(data.len() < CONFIG_PDA_LEN) {
         return Err(ProgramError::InvalidAccountData);
      }
      // SAFETY: length checked.
      Ok(unsafe { Self::view_unchecked(&data[..CONFIG_PDA_LEN]) })
   }

   #[inline(always)]
   pub fn view_checked_mut(data: &mut [u8]) -> Result<&mut ConfigPdaDataView, ProgramError> {
      if unlikely(data.len() < CONFIG_PDA_LEN) {
         return Err(ProgramError::InvalidAccountData);
      }
      // SAFETY: length checked.
      Ok(unsafe { Self::view_unchecked_mut(&mut data[..CONFIG_PDA_LEN]) })
   }

   #[inline(always)]
   pub fn read_status(data: &[u8]) -> Result<u8, ProgramError> {
      Ok(Self::view_checked(data)?.status())
   }

   #[inline(always)]
   pub fn read_authority(data: &[u8]) -> Result<Address, ProgramError> {
      Ok(*Self::view_checked(data)?.authority())
   }

   /// Read `authority` reference from a legacy (pre-migration) 38-byte `ConfigPda`.
   #[inline(always)]
   pub fn read_legacy_authority(data: &[u8]) -> Result<Address, ProgramError> {
      if unlikely(data.len() != CONFIG_PDA_LEGACY_LEN || data[0] != CONFIG_PDA_DISCRIMINATOR) {
         return Err(ProgramError::InvalidAccountData);
      }
      // SAFETY: `CONFIG_PDA_LEGACY_LEN == 38`, bytes `2..34` hold `authority`.
      Ok(*unsafe { read_address_ref_unchecked(data.as_ptr(), 2) })
   }

   #[inline(always)]
   pub fn read_live_cashout_delay(data: &[u8]) -> Result<u32, ProgramError> {
      Ok(Self::view_checked(data)?.live_cashout_delay())
   }

   #[inline(always)]
   pub fn read_live_rollback_bucket_secs(data: &[u8]) -> Result<u32, ProgramError> {
      Ok(Self::view_checked(data)?.live_rollback_bucket_secs())
   }

   /// Compute the coarse bucketed rollback deadline for a live ticket filled at `now`.
   /// `bucket_secs == 0` disables automatic expiry (`u32::MAX` => rollback always unconditional).
   #[inline(always)]
   pub const fn compute_rollback_deadline(now: u32, bucket_secs: u32) -> u32 {
      if bucket_secs == 0 {
         return u32::MAX;
      }
      (now / bucket_secs)
         .saturating_add(2)
         .saturating_mul(bucket_secs)
   }

   #[inline(always)]
   pub fn write_status(data: &mut [u8], status: u8) -> Result<(), ProgramError> {
      Self::view_checked_mut(data)?.set_status(status)?;
      Ok(())
   }

   #[inline(always)]
   pub fn write_live_cashout_delay(data: &mut [u8], delay: u32) -> Result<(), ProgramError> {
      Self::view_checked_mut(data)?.set_live_cashout_delay(delay)?;
      Ok(())
   }

   #[inline(always)]
   pub fn write_live_rollback_bucket_secs(
      data: &mut [u8],
      bucket_secs: u32,
   ) -> Result<(), ProgramError> {
      Self::view_checked_mut(data)?.set_live_rollback_bucket_secs(bucket_secs)?;
      Ok(())
   }

   /// Initialize a freshly allocated `ConfigPda` in place without stacking a 1 KB struct.
   #[inline(always)]
   pub fn init_in_place(data: &mut [u8], authority: &Address) -> Result<(), ProgramError> {
      if unlikely(data.len() < CONFIG_PDA_LEN) {
         return Err(ProgramError::InvalidAccountData);
      }
      data[..CONFIG_PDA_LEN].fill(0);
      // SAFETY: length checked.
      let config_view = unsafe { Self::view_unchecked_mut(&mut data[..CONFIG_PDA_LEN]) };
      config_view.set_discriminator(CONFIG_PDA_DISCRIMINATOR)?;
      config_view.set_status(0)?;
      config_view.set_authority(*authority)?;
      config_view.set_live_cashout_delay(0)?;
      config_view.set_live_rollback_bucket_secs(DEFAULT_LIVE_ROLLBACK_BUCKET_SECS)?;
      config_view.set_num_netting_operators(0)?;
      Ok(())
   }

   /// True if `operator` is on the config's approved-netting-operators list.
   #[inline(always)]
   pub fn is_netting_operator_approved(
      data: &[u8],
      operator: &Address,
   ) -> Result<bool, ProgramError> {
      if unlikely(data.len() < CONFIG_PDA_LEN) {
         return Err(ProgramError::InvalidAccountData);
      }
      let count = data[CONFIG_NUM_NETTING_OPERATORS_OFFSET] as usize;
      if unlikely(count > MAX_APPROVED_NETTING_OPERATORS) {
         return Err(ProgramError::InvalidAccountData);
      }
      for i in 0..count {
         let off = CONFIG_NETTING_OPERATORS_OFFSET + i * ADDRESS_LEN;
         // SAFETY: `count <= MAX_APPROVED_NETTING_OPERATORS` and `data.len() >= CONFIG_PDA_LEN`.
         let stored = unsafe { read_address_ref_unchecked(data.as_ptr(), off) };
         if address_eq(stored, operator) {
            return Ok(true);
         }
      }
      Ok(false)
   }

   /// Add or remove `operator` on the config's approved-netting-operators list (idempotent).
   pub fn set_netting_operator_approved(
      data: &mut [u8],
      operator: &Address,
      approved: bool,
   ) -> Result<(), ProgramError> {
      if unlikely(data.len() < CONFIG_PDA_LEN) {
         return Err(ProgramError::InvalidAccountData);
      }
      let count = data[CONFIG_NUM_NETTING_OPERATORS_OFFSET] as usize;
      if unlikely(count > MAX_APPROVED_NETTING_OPERATORS) {
         return Err(ProgramError::InvalidAccountData);
      }
      let mut found = None;
      for i in 0..count {
         let off = CONFIG_NETTING_OPERATORS_OFFSET + i * ADDRESS_LEN;
         // SAFETY: `count <= MAX_APPROVED_NETTING_OPERATORS` and `data.len() >= CONFIG_PDA_LEN`.
         let stored = unsafe { read_address_ref_unchecked(data.as_ptr(), off) };
         if address_eq(stored, operator) {
            found = Some(i);
            break;
         }
      }
      if approved {
         if found.is_some() {
            return Ok(());
         }
         if unlikely(count >= MAX_APPROVED_NETTING_OPERATORS) {
            return Err(ProgramError::AccountDataTooSmall);
         }
         let off = CONFIG_NETTING_OPERATORS_OFFSET + count * ADDRESS_LEN;
         data[off..off + ADDRESS_LEN].copy_from_slice(operator.as_ref());
         data[CONFIG_NUM_NETTING_OPERATORS_OFFSET] = (count + 1) as u8;
      } else if let Some(idx) = found {
         let last = count - 1;
         let dst_off = CONFIG_NETTING_OPERATORS_OFFSET + idx * ADDRESS_LEN;
         let last_off = CONFIG_NETTING_OPERATORS_OFFSET + last * ADDRESS_LEN;
         if idx != last {
            data.copy_within(last_off..last_off + ADDRESS_LEN, dst_off);
         }
         data[last_off..last_off + ADDRESS_LEN].fill(0);
         data[CONFIG_NUM_NETTING_OPERATORS_OFFSET] = last as u8;
      }
      Ok(())
   }
}
