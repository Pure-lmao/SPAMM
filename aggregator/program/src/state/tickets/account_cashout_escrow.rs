//! Live cashout delay escrow PDA.
//!
//! Seeds: **`["cashout_escrow", user_address, orig_bet_id_le, is_parlay_u8]`**.


use pinocchio::{Address, error::ProgramError, hint::unlikely};
use zeropod::{Layout, ZeroPod};

use crate::{
   assert_wire_fields,
   constants::ADDRESS_LEN,
};

pub const CASHOUT_ESCROW_SEED: &[u8] = b"cashout_escrow";
pub const CASHOUT_ESCROW_DISCRIMINATOR: u8 = 7;

#[derive(Copy, Clone, ZeroPod)]
#[repr(C)]
pub struct CashoutEscrow {
   pub discriminator: u8,
   pub bump: u8,
   pub owner: Address,
   pub feepayer: Address,
   pub orig_bet_id: u64,
   pub mint: Address,
   pub cashout_id: u64,
   pub timestamp: u64,
   pub amount: u64,
   pub payout_removed: u64,
   pub payment: u64,
   pub market_maker: Address,
   pub is_parlay: bool,
   /// Canonical escrow ATA (`cashout_escrow_pda` / `mint`), verified once on creation.
   pub escrow_ata: Address,
}

assert_wire_fields!(CashoutEscrow;
   discriminator: 1,
   bump: 1,
   owner: ADDRESS_LEN,
   feepayer: ADDRESS_LEN,
   orig_bet_id: 8,
   mint: ADDRESS_LEN,
   cashout_id: 8,
   timestamp: 8,
   amount: 8,
   payout_removed: 8,
   payment: 8,
   market_maker: ADDRESS_LEN,
   is_parlay: 1,
   escrow_ata: ADDRESS_LEN,
);

pub const CASHOUT_ESCROW_LEN: usize = match CashoutEscrow::SIZE {
   Some(n) => n,
   None => panic!("CashoutEscrow must be fixed-size"),
};

impl CashoutEscrow {
   #[inline(always)]
   pub fn view(data: &[u8]) -> Result<&CashoutEscrowView, ProgramError> {
      if unlikely(data.len() != CASHOUT_ESCROW_LEN || data[0] != CASHOUT_ESCROW_DISCRIMINATOR) {
         return Err(ProgramError::InvalidAccountData);
      }
      // SAFETY: length and discriminator checked.
      Ok(unsafe { Self::view_unchecked(data) })
   }

   #[inline(always)]
   pub fn decode(data: &[u8]) -> Result<Self, ProgramError> {
      Ok(Self::own(Self::view(data)?))
   }

   #[inline(always)]
   pub fn write_to_account(&self, out: &mut [u8]) -> Result<(), ProgramError> {
      if unlikely(out.len() != CASHOUT_ESCROW_LEN) {
         return Err(ProgramError::InvalidAccountData);
      }
      zeropod::write(self, out)?;
      Ok(())
   }
}
