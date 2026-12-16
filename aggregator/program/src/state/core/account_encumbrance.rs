//! Per-MM per-mint encumbrance and Mode 1 portfolio-log PDA (`["encumbrance", mm, mint]`, disc `5`).

use pinocchio::{error::ProgramError, hint::unlikely};
use zeropod::{Layout, ZeroPod};

use crate::assert_wire_fields;

pub const MM_ENCUMBRANCE_PDA_SEED: &[u8] = b"encumbrance";
pub const MM_ENCUMBRANCE_PDA_DISCRIMINATOR: u8 = 5;
pub const MM_ENCUMBRANCE_PDA_LEGACY_LEN: usize = 1 + 1 + 8 + 4;

pub const PORTFOLIO_MODE_GRIDS: u8 = 0;
pub const PORTFOLIO_MODE_STREAMING: u8 = 1;

#[derive(Copy, Clone, ZeroPod)]
#[repr(C)]
pub struct MmEncumbrancePdaData {
   pub discriminator: u8,
   pub bump: u8,
   /// Reserved collateral floor; withdraw/deregister require balance >= encumbrance.
   pub encumbrance: u64,
   /// Open cashout tickets where this MM is the filling MM for this mint.
   pub open_cashout_tickets: u32,
   /// `0` = Mode 0 (per-event grids/staircases), `1` = Mode 1 (portfolio streaming proofs).
   pub portfolio_mode: u8,
   /// Monotonic counter incremented on every Mode 1 fill or settle.
   pub seq: u64,
   /// Rolling sha256 commitment of Mode 1 ADD/REMOVE events.
   pub log_hash: [u8; 32],
   /// Exact sum of gross `total_payout = stake + reserved_profit` across all open Mode 1 bets (`0` => book empty).
   pub open_total_payout: u64,
   /// Wrapping running total of gross `stake + reserved_profit` added by fills (plus late-rollback bumps).
   pub cum_payout_added: u64,
   /// Wrapping running total of actual tokens transferred out of `liability_ata` on settles.
   pub cum_payouts_paid: u64,
   /// Last verified Mode 1 checkpoint sequence.
   pub verified_seq: u64,
   /// Last verified Mode 1 checkpoint log hash.
   pub verified_log_hash: [u8; 32],
   /// Unix timestamp of the last finalized Mode 1 proof.
   pub last_verified_ts: u32,
   /// Active frozen snapshot sequence for an in-flight proof.
   pub snap_seq: u64,
   /// Active frozen snapshot log hash.
   pub snap_log_hash: [u8; 32],
   /// `cum_payout_added` captured at `snapshot_portfolio`.
   pub snap_cum_payout_added: u64,
   /// `cum_payouts_paid` captured at `snapshot_portfolio`.
   pub snap_cum_payouts_paid: u64,
   /// Unix timestamp captured at `snapshot_portfolio` for Mode 1 rollback-window checks.
   pub snap_ts: u32,
}

assert_wire_fields!(MmEncumbrancePdaData;
   discriminator: 1,
   bump: 1,
   encumbrance: 8,
   open_cashout_tickets: 4,
   portfolio_mode: 1,
   seq: 8,
   log_hash: 32,
   open_total_payout: 8,
   cum_payout_added: 8,
   cum_payouts_paid: 8,
   verified_seq: 8,
   verified_log_hash: 32,
   last_verified_ts: 4,
   snap_seq: 8,
   snap_log_hash: 32,
   snap_cum_payout_added: 8,
   snap_cum_payouts_paid: 8,
   snap_ts: 4,
);

pub const MM_ENCUMBRANCE_PDA_LEN: usize = match MmEncumbrancePdaData::SIZE {
   Some(n) => n,
   None => panic!("MmEncumbrancePdaData must be fixed-size"),
};

impl MmEncumbrancePdaData {
   #[inline(always)]
   pub const fn new(bump: u8) -> Self {
      Self {
         discriminator: MM_ENCUMBRANCE_PDA_DISCRIMINATOR,
         bump,
         encumbrance: 0,
         open_cashout_tickets: 0,
         portfolio_mode: PORTFOLIO_MODE_GRIDS,
         seq: 0,
         log_hash: [0u8; 32],
         open_total_payout: 0,
         cum_payout_added: 0,
         cum_payouts_paid: 0,
         verified_seq: 0,
         verified_log_hash: [0u8; 32],
         last_verified_ts: 0,
         snap_seq: 0,
         snap_log_hash: [0u8; 32],
         snap_cum_payout_added: 0,
         snap_cum_payouts_paid: 0,
         snap_ts: 0,
      }
   }

   #[inline(always)]
   pub fn view_checked(data: &[u8]) -> Result<&MmEncumbrancePdaDataView, ProgramError> {
      if unlikely(data.len() < MM_ENCUMBRANCE_PDA_LEN) {
         return Err(ProgramError::InvalidAccountData);
      }
      // SAFETY: length checked.
      Ok(unsafe { Self::view_unchecked(&data[..MM_ENCUMBRANCE_PDA_LEN]) })
   }

   #[inline(always)]
   pub fn view_checked_mut(data: &mut [u8]) -> Result<&mut MmEncumbrancePdaDataView, ProgramError> {
      if unlikely(data.len() < MM_ENCUMBRANCE_PDA_LEN) {
         return Err(ProgramError::InvalidAccountData);
      }
      // SAFETY: length checked.
      Ok(unsafe { Self::view_unchecked_mut(&mut data[..MM_ENCUMBRANCE_PDA_LEN]) })
   }

   #[inline(always)]
   pub fn read_bump(data: &[u8]) -> Result<u8, ProgramError> {
      Ok(Self::view_checked(data)?.bump())
   }

   #[inline(always)]
   pub fn read_encumbrance(data: &[u8]) -> Result<u64, ProgramError> {
      Ok(Self::view_checked(data)?.encumbrance())
   }

   #[inline(always)]
   pub fn read_open_cashout_tickets(data: &[u8]) -> Result<u32, ProgramError> {
      Ok(Self::view_checked(data)?.open_cashout_tickets())
   }

   #[inline(always)]
   pub fn read_portfolio_mode(data: &[u8]) -> Result<u8, ProgramError> {
      Ok(Self::view_checked(data)?.portfolio_mode())
   }

   #[inline(always)]
   pub fn read_open_total_payout(data: &[u8]) -> Result<u64, ProgramError> {
      Ok(Self::view_checked(data)?.open_total_payout())
   }

   #[inline(always)]
   pub fn write_encumbrance(data: &mut [u8], encumbrance: u64) -> Result<(), ProgramError> {
      Self::view_checked_mut(data)?.set_encumbrance(encumbrance)?;
      Ok(())
   }

   #[inline(always)]
   pub fn write_open_cashout_tickets(
      data: &mut [u8],
      open_cashout_tickets: u32,
   ) -> Result<(), ProgramError> {
      Self::view_checked_mut(data)?.set_open_cashout_tickets(open_cashout_tickets)?;
      Ok(())
   }

   #[inline(always)]
   pub fn write_portfolio_mode(data: &mut [u8], mode: u8) -> Result<(), ProgramError> {
      Self::view_checked_mut(data)?.set_portfolio_mode(mode)?;
      Ok(())
   }
}
