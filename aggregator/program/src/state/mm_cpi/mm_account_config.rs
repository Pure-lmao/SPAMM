
use pinocchio::{Address, error::ProgramError, hint::unlikely};
use zeropod::{Layout, ZeroPod};

use crate::{
   assert_wire_fields,
   constants::ADDRESS_LEN,
};

/// MM-owned config PDA body (`["config"]` under the MM program). Discriminator `101`; `admin`
/// is the key allowed to invoke this aggregator for non-quoting flows that pass `config_pda`.
/// `rfq_signer` verifies off-chain RFQ quote ed25519 signatures.
#[derive(Copy, Clone, ZeroPod)]
#[repr(C)]
pub struct MmAccountConfig {
   pub discriminator: u8,
   pub bump: u8,
   pub admin: Address,
   pub rfq_signer: Address,
   pub allow_rfq_without_pdas: bool,
}

assert_wire_fields!(MmAccountConfig;
   discriminator: 1,
   bump: 1,
   admin: ADDRESS_LEN,
   rfq_signer: ADDRESS_LEN,
   allow_rfq_without_pdas: 1,
);

pub const MM_ACCOUNT_CONFIG_SEED: &[u8] = b"config";
pub const MM_ACCOUNT_CONFIG_DISCRIMINATOR: u8 = 101;
/// Packed header size (`discriminator` + `bump` + `admin` + `rfq_signer` + `allow_rfq_without_pdas`).
/// Account may be longer.
pub const MM_CONFIG_PDA_HEADER_LEN: usize = match MmAccountConfig::SIZE {
   Some(n) => n,
   None => panic!("MmAccountConfig must be fixed-size"),
};

impl MmAccountConfig {
   #[inline(always)]
   pub fn read_bump(data: &[u8]) -> Result<u8, ProgramError> {
      if unlikely(data.len() < MM_CONFIG_PDA_HEADER_LEN) {
         return Err(ProgramError::InvalidAccountData);
      }
      // SAFETY: header length checked.
      let mm_config_view = unsafe { Self::view_unchecked(&data[..MM_CONFIG_PDA_HEADER_LEN]) };
      Ok(mm_config_view.bump())
   }

   #[inline(always)]
   pub fn read_admin(data: &[u8]) -> Result<Address, ProgramError> {
      if unlikely(data.len() < MM_CONFIG_PDA_HEADER_LEN) {
         return Err(ProgramError::InvalidAccountData);
      }
      // SAFETY: header length checked.
      let mm_config_view = unsafe { Self::view_unchecked(&data[..MM_CONFIG_PDA_HEADER_LEN]) };
      Ok(*mm_config_view.admin())
   }

   #[inline(always)]
   pub fn read_rfq_signer(data: &[u8]) -> Result<Address, ProgramError> {
      if unlikely(data.len() < MM_CONFIG_PDA_HEADER_LEN) {
         return Err(ProgramError::InvalidAccountData);
      }
      // SAFETY: header length checked.
      let mm_config_view = unsafe { Self::view_unchecked(&data[..MM_CONFIG_PDA_HEADER_LEN]) };
      Ok(*mm_config_view.rfq_signer())
   }

   #[inline(always)]
   pub fn read_rfq_config(data: &[u8]) -> Result<(Address, bool), ProgramError> {
      if unlikely(data.len() < MM_CONFIG_PDA_HEADER_LEN) {
         return Err(ProgramError::InvalidAccountData);
      }
      // SAFETY: header length checked.
      let mm_config_view = unsafe { Self::view_unchecked(&data[..MM_CONFIG_PDA_HEADER_LEN]) };
      Ok((
         *mm_config_view.rfq_signer(),
         mm_config_view.allow_rfq_without_pdas(),
      ))
   }
}
