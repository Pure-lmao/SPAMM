//! Per-MM aggregator auth, counters, blacklist flag, and RFQ maker-salt register.
//!
//! Seeds: **`["mm_info", mm_program_address]`**.
//! Layout: [`MmInfoHeader`] + [`RfqRegisterLine`] × [`MM_INFO_RFQ_LINES`].
//! Empty RFQ slots use `expiry == 0`.

use pinocchio::{error::ProgramError, hint::unlikely, AccountView, Address, ProgramResult};
use pinocchio_log::log;
use zeropod::{Layout, ZeroPod};

use crate::{
   assert_wire_fields,
   constants::ADDRESS_LEN,
   errors::SpammError,
};

pub const MM_INFO_SEED: &[u8] = b"mm_info";
pub const MM_INFO_DISCRIMINATOR: u8 = 13;
pub const MM_INFO_RFQ_LINES: usize = 20;

/// One consumed RFQ salt: `expiry` is the signed `offer_expiry`; `maker_salt` is the salt.
/// Packed as `(u64, u64)` with no padding (16 bytes).
#[derive(Copy, Clone, ZeroPod)]
#[repr(C)]
pub struct RfqRegisterLine {
   pub expiry: u64,
   pub maker_salt: u64,
}

assert_wire_fields!(RfqRegisterLine;
   expiry: 8,
   maker_salt: 8,
);

pub const RFQ_REGISTER_LINE_LEN: usize = match RfqRegisterLine::SIZE {
   Some(n) => n,
   None => panic!("RfqRegisterLine must be fixed-size"),
};

#[derive(Copy, Clone, ZeroPod)]
#[repr(C)]
pub struct MmInfoHeader {
   pub discriminator: u8,
   pub bump: u8,
   /// `1` = blacklisted (initial state on `register_mm`), `0` = active.
   pub blacklisted: u8,
   /// Number of open mint vaults (`init_mm_mint_vault` +1, `close_mm_mint_vault` -1).
   pub open_vaults: u8,
   /// MM program address this `mm_info` PDA belongs to (avoids `derive_mm_info_pda` in CPI checks).
   pub mm_program: Address,
}

assert_wire_fields!(MmInfoHeader;
   discriminator: 1,
   bump: 1,
   blacklisted: 1,
   open_vaults: 1,
   mm_program: ADDRESS_LEN,
);

pub const MM_INFO_HEADER_LEN: usize = match MmInfoHeader::SIZE {
   Some(n) => n,
   None => panic!("MmInfoHeader must be fixed-size"),
};
pub const MM_INFO_LINES_OFFSET: usize = MM_INFO_HEADER_LEN;
pub const MM_INFO_LEN: usize = MM_INFO_HEADER_LEN + MM_INFO_RFQ_LINES * RFQ_REGISTER_LINE_LEN;

/// Owned view of the `mm_info` PDA.
#[derive(Clone)]
pub struct MmInfo {
   pub discriminator: u8,
   pub bump: u8,
   pub blacklisted: u8,
   pub open_vaults: u8,
   pub mm_program: Address,
   pub lines: [RfqRegisterLine; MM_INFO_RFQ_LINES],
}

impl RfqRegisterLine {
   #[inline(always)]
   pub const fn empty() -> Self {
      Self {
         expiry: 0,
         maker_salt: 0,
      }
   }
}

impl MmInfoHeader {
   #[inline(always)]
   pub fn read_blacklisted(data: &[u8]) -> Result<u8, ProgramError> {
      if unlikely(data.len() < MM_INFO_HEADER_LEN) {
         return Err(ProgramError::InvalidAccountData);
      }
      let view = unsafe { Self::view_unchecked(&data[..MM_INFO_HEADER_LEN]) };
      Ok(view.blacklisted())
   }

   #[inline(always)]
   pub fn write_blacklisted(data: &mut [u8], blacklisted: u8) -> Result<(), ProgramError> {
      if unlikely(data.len() < MM_INFO_HEADER_LEN) {
         return Err(ProgramError::InvalidAccountData);
      }
      let view = unsafe { Self::view_unchecked_mut(&mut data[..MM_INFO_HEADER_LEN]) };
      view.set_blacklisted(blacklisted)?;
      Ok(())
   }

   #[inline(always)]
   pub fn read_open_vaults(data: &[u8]) -> Result<u8, ProgramError> {
      if unlikely(data.len() < MM_INFO_HEADER_LEN) {
         return Err(ProgramError::InvalidAccountData);
      }
      let view = unsafe { Self::view_unchecked(&data[..MM_INFO_HEADER_LEN]) };
      Ok(view.open_vaults())
   }

   #[inline(always)]
   pub fn read_mm_program(data: &[u8]) -> Result<&Address, ProgramError> {
      if unlikely(data.len() < MM_INFO_HEADER_LEN) {
         return Err(ProgramError::InvalidAccountData);
      }
      let view = unsafe { Self::view_unchecked(&data[..MM_INFO_HEADER_LEN]) };
      Ok(view.mm_program())
   }

   #[inline(always)]
   pub fn write_open_vaults(data: &mut [u8], open_vaults: u8) -> Result<(), ProgramError> {
      if unlikely(data.len() < MM_INFO_HEADER_LEN) {
         return Err(ProgramError::InvalidAccountData);
      }
      let view = unsafe { Self::view_unchecked_mut(&mut data[..MM_INFO_HEADER_LEN]) };
      view.set_open_vaults(open_vaults)?;
      Ok(())
   }
}

impl MmInfo {
   #[inline(always)]
   pub fn decode(data: &[u8]) -> Result<Self, ProgramError> {
      if unlikely(data.len() != MM_INFO_LEN || data[0] != MM_INFO_DISCRIMINATOR) {
         return Err(ProgramError::InvalidAccountData);
      }
      let header_view = unsafe { MmInfoHeader::view_unchecked(&data[..MM_INFO_HEADER_LEN]) };
      let header = MmInfoHeader::own(header_view);
      let mut lines = [RfqRegisterLine::empty(); MM_INFO_RFQ_LINES];
      for i in 0..MM_INFO_RFQ_LINES {
         let off = MM_INFO_LINES_OFFSET + i * RFQ_REGISTER_LINE_LEN;
         let line_view =
            unsafe { RfqRegisterLine::view_unchecked(&data[off..off + RFQ_REGISTER_LINE_LEN]) };
         lines[i] = RfqRegisterLine::own(line_view);
      }
      Ok(Self {
         discriminator: header.discriminator,
         bump: header.bump,
         blacklisted: header.blacklisted,
         open_vaults: header.open_vaults,
         mm_program: header.mm_program,
         lines,
      })
   }

   #[inline(always)]
   pub fn write_to_account(&self, out: &mut [u8]) -> Result<(), ProgramError> {
      if unlikely(out.len() != MM_INFO_LEN) {
         return Err(ProgramError::InvalidAccountData);
      }
      let header = MmInfoHeader {
         discriminator: self.discriminator,
         bump: self.bump,
         blacklisted: self.blacklisted,
         open_vaults: self.open_vaults,
         mm_program: self.mm_program,
      };
      zeropod::write(&header, &mut out[..MM_INFO_HEADER_LEN])?;
      for i in 0..MM_INFO_RFQ_LINES {
         let off = MM_INFO_LINES_OFFSET + i * RFQ_REGISTER_LINE_LEN;
         zeropod::write(&self.lines[i], &mut out[off..off + RFQ_REGISTER_LINE_LEN])?;
      }
      Ok(())
   }

   /// Zero-copy check for any non-expired maker salt directly over `mm_info` bytes.
   #[inline(always)]
   pub fn has_active_lines_in_account(data: &[u8], now: u64) -> Result<bool, ProgramError> {
      if unlikely(data.len() != MM_INFO_LEN || data[0] != MM_INFO_DISCRIMINATOR) {
         return Err(ProgramError::InvalidAccountData);
      }
      for i in 0..MM_INFO_RFQ_LINES {
         let off = MM_INFO_LINES_OFFSET + i * RFQ_REGISTER_LINE_LEN;
         let line =
            unsafe { RfqRegisterLine::view_unchecked(&data[off..off + RFQ_REGISTER_LINE_LEN]) };
         let expiry = line.expiry();
         if expiry != 0 && expiry >= now {
            return Ok(true);
         }
      }
      Ok(false)
   }
}

/// Prune expired lines, reject duplicate `maker_salt`, insert `(offer_expiry, maker_salt)`.
#[inline(never)]
pub fn consume_rfq_maker_salt(
   mm_info_pda: &mut AccountView,
   now: u64,
   offer_expiry: u64,
   maker_salt: u64,
) -> ProgramResult {
   let mut data = mm_info_pda.try_borrow_mut()?;
   let buf = data.as_mut();
   if unlikely(buf.len() != MM_INFO_LEN || buf[0] != MM_INFO_DISCRIMINATOR) {
      return Err(ProgramError::InvalidAccountData);
   }

   let mut free_idx: Option<usize> = None;
   for i in 0..MM_INFO_RFQ_LINES {
      let off = MM_INFO_LINES_OFFSET + i * RFQ_REGISTER_LINE_LEN;
      let line =
         unsafe { RfqRegisterLine::view_unchecked_mut(&mut buf[off..off + RFQ_REGISTER_LINE_LEN]) };
      let mut expiry = line.expiry();
      if expiry != 0 && expiry < now {
         line.set_expiry(0)?;
         line.set_maker_salt(0)?;
         expiry = 0;
      }
      if expiry != 0 {
         if line.maker_salt() == maker_salt {
            log!("mm_info: maker_salt already used");
            return Err(SpammError::RfqMakerIdAlreadyUsed.into());
         }
      } else if free_idx.is_none() {
         free_idx = Some(i);
      }
   }

   let Some(slot) = free_idx else {
      log!("mm_info: no free rfq slots");
      return Err(SpammError::RfqRegisterFull.into());
   };

   let off = MM_INFO_LINES_OFFSET + slot * RFQ_REGISTER_LINE_LEN;
   let line =
      unsafe { RfqRegisterLine::view_unchecked_mut(&mut buf[off..off + RFQ_REGISTER_LINE_LEN]) };
   line.set_expiry(offer_expiry)?;
   line.set_maker_salt(maker_salt)?;
   Ok(())
}
