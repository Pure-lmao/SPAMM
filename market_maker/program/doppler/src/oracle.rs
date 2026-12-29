//! Oracle account / ix payload layout inside the BPF loader input buffer.
//!
//! **Account data** (oracle account, 104 bytes):
//! `[discriminator u8][bump u8][market_id 86 B][sequence u32][payload T]`
//! starting at `ACCOUNT_DATA_BASE` (`0x28c0`), matching the SPAMM `MmMarketData` layout.
//!
//! **Instruction data**: `[discriminator u8][sequence u32][payload T]` starting at `IX_DATA_BASE`
//! (`0x5138`, since 104 bytes is already 8-byte aligned = `0x68`: `0x28c0 + 0x68 + 0x2800 + 0x08 + 0x08`).

/// Start of this oracle account’s data in the serialized buffer (`RuntimeAccount` payload).
const ACCOUNT_DATA_BASE: usize = 0x28c0;

/// After account `discriminator` (1) + `bump` (1) + `market_id` (86): `sequence: u32`.
const ORACLE_SEQUENCE: usize = ACCOUNT_DATA_BASE + 88;

/// Immediately after `sequence: u32`: `payload: T`.
const ORACLE_PAYLOAD: usize = ORACLE_SEQUENCE + 4;

/// First byte of this instruction’s data (discriminator).
const IX_DATA_BASE: usize = 0x5138;

pub struct Oracle<T: Sized + Copy>(core::marker::PhantomData<T>);

impl<T: Sized + Copy> Oracle<T> {
   /// After ix discriminator: `sequence: u32`.
   const IX_SEQUENCE: usize = IX_DATA_BASE + 1;

   /// After `sequence: u32`: `payload: T`.
   const IX_PAYLOAD: usize = IX_DATA_BASE + 1 + 4;

   /// # Safety
   ///
   /// `ptr` must point at the VM input buffer from the BPF loader, with valid regions for all reads/writes.
   #[inline(always)]
   pub unsafe fn check_and_update(ptr: *mut u8) {
      let current_sequence = crate::read::<u32>(ptr, ORACLE_SEQUENCE);
      let new_sequence = crate::read::<u32>(ptr, Self::IX_SEQUENCE);

      if new_sequence <= current_sequence {
         #[cfg(target_os = "solana")]
         unsafe {
            core::arch::asm!("lddw r0, 2\nexit");
         }
      }

      let new_payload = crate::read::<T>(ptr, Self::IX_PAYLOAD);
      crate::write(ptr, ORACLE_SEQUENCE, new_sequence);
      crate::write(ptr, ORACLE_PAYLOAD, new_payload);
   }
}
