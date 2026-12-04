use pinocchio::Address;
use spamm_aggregator::state::{MM_ACCOUNT_CONFIG_DISCRIMINATOR, MM_CONFIG_PDA_HEADER_LEN};
use zeropod::{Layout, ZeroPod};

/// Promo MM config: aggregator `MmAccountConfig` header then a local `status` flag.
#[derive(Copy, Clone, ZeroPod)]
#[repr(C)]
pub struct Config {
   pub discriminator: u8,
   pub bump: u8,
   pub admin: Address,
   pub rfq_signer: Address,
   pub status: bool,
}

pub const CONFIG_DISCRIMINATOR: u8 = MM_ACCOUNT_CONFIG_DISCRIMINATOR;
pub const CONFIG_SIZE: usize = match Config::SIZE {
   Some(n) => n,
   None => panic!("Config must be fixed-size"),
};
pub const CONFIG_ADMIN_OFFSET: usize = 2;
pub const STATUS_OFFSET: usize = MM_CONFIG_PDA_HEADER_LEN;

const _: () = assert!(CONFIG_SIZE == MM_CONFIG_PDA_HEADER_LEN + 1);
const _: () = assert!(STATUS_OFFSET == 66);

impl Config {
   pub fn from_account_data(data: &[u8]) -> Result<Self, ()> {
      if data.len() < CONFIG_SIZE {
         return Err(());
      }
      // SAFETY: length checked.
      let config_view = unsafe { Self::view_unchecked(&data[..CONFIG_SIZE]) };
      Ok(Self::own(config_view))
   }

   pub fn write_to_ptr(self, dst: &mut [u8]) -> Result<(), ()> {
      if dst.len() < CONFIG_SIZE {
         return Err(());
      }
      zeropod::write(&self, &mut dst[..CONFIG_SIZE]).map_err(|_| ())?;
      Ok(())
   }
}
