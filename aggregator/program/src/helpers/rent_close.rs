use core::mem::MaybeUninit;

use pinocchio::{
   AccountView, Address, ProgramResult, Resize, cpi::{CpiAccount, Signer}, error::ProgramError, hint::unlikely,
   instruction::InstructionAccount,
};
use pinocchio_log::log;
use pinocchio_system::instructions::{Allocate, Assign, CreateAccount, Transfer as SystemTransfer};
use pinocchio_token::instructions::{Batch, CloseAccount, IntoBatch, Transfer as TokenTransfer};

use crate::{
   constants::{
      SAFE_CLOSE_ATA_BATCH_CPI_ACCOUNTS, SAFE_CLOSE_ATA_BATCH_IX_CAP, SETTLE_TOKEN_BATCH_MAX_INNER_DATA,
   },
   readers::read_u64_le_unchecked,
};

use super::account_reads::get_token_account_balance;

/// Move all lamports from `pda` to `recipient`, then [`AccountView::close`].
/// Pass `system_program` on the instruction so the runtime can credit the recipient.
#[inline(never)]
pub fn close_pda_return_rent(
   pda: &mut AccountView,
   recipient: &mut AccountView,
) -> ProgramResult {
   let dest_lamports = recipient.lamports();
   let pda_lamports = pda.lamports();

   pda.set_lamports(0);
   recipient.set_lamports(dest_lamports + pda_lamports);
   pda.close()?;
   Ok(())
}

/// Create a program-owned PDA. If `to` already holds lamports, tops up rent then
/// `Allocate` + `Assign` instead of `CreateAccount` (prefunded / dusted addresses).
#[inline(never)]
pub fn create_pda_account(
   from: &AccountView,
   to: &AccountView,
   lamports: u64,
   space: u64,
   owner: &Address,
   signers: &[Signer],
) -> ProgramResult {
   if to.lamports() == 0 {
      return CreateAccount {
         from,
         to,
         lamports,
         space,
         owner,
      }
      .invoke_signed(signers);
   }

   let top_up = lamports.saturating_sub(to.lamports());
   if top_up > 0 {
      SystemTransfer {
         from,
         to,
         lamports: top_up,
      }
      .invoke()?;
   }
   Allocate {
      account: to,
      space,
   }
   .invoke_signed(signers)?;
   Assign {
      account: to,
      owner,
   }
   .invoke_signed(signers)
}

/// Top up rent from `payer` via System Transfer if needed, then `resize` `pda` to `new_len`.
#[inline(never)]
pub fn top_up_and_resize_pda(
   pda: &mut AccountView,
   payer: &AccountView,
   rent_sysvar: &AccountView,
   new_len: usize,
) -> ProgramResult {
   if pda.data_len() >= new_len {
      return Ok(());
   }
   let new_rent = get_rent(rent_sysvar, new_len as u64)?;
   let cur_lamports = pda.lamports();
   if new_rent > cur_lamports {
      let need = new_rent
         .checked_sub(cur_lamports)
         .ok_or(ProgramError::ArithmeticOverflow)?;
      SystemTransfer {
         from: payer,
         to: pda,
         lamports: need,
      }
      .invoke()?;
   }
   pda.resize(new_len)?;
   Ok(())
}

#[inline(always)]
pub fn safe_close_ata(
   ata: &mut AccountView,
   lamport_dest: &mut AccountView,
   token_dest: &mut AccountView,
   authority: &AccountView,
   signers: &[Signer],
) -> ProgramResult {
   let token_balance = get_token_account_balance(ata)?;
   let mut batch_data = [const {
      MaybeUninit::<u8>::uninit()
   }; 1 + SAFE_CLOSE_ATA_BATCH_IX_CAP * (2 + SETTLE_TOKEN_BATCH_MAX_INNER_DATA)];
   let mut batch_ix_accounts =
      [const { MaybeUninit::<InstructionAccount>::uninit() }; SAFE_CLOSE_ATA_BATCH_CPI_ACCOUNTS];
   let mut batch_accounts =
      [const { MaybeUninit::<CpiAccount>::uninit() }; SAFE_CLOSE_ATA_BATCH_CPI_ACCOUNTS];
   let mut batch = Batch::new(
      &mut batch_data,
      &mut batch_ix_accounts,
      &mut batch_accounts,
   )?;
   if token_balance > 0 {
      TokenTransfer::new(ata, token_dest, authority, token_balance).into_batch(&mut batch)?;
   }
   CloseAccount::new(ata, lamport_dest, authority).into_batch(&mut batch)?;
   // SAFETY: ATA/authority accounts validated by caller before batching.
   unsafe { batch.invoke_signed_unchecked(signers)? };
   Ok(())
}

pub fn get_rent(rent_sysvar: &AccountView, space: u64) -> Result<u64, ProgramError> {
   // SAFETY: rent account is verified in verify_rent_sysvar by caller
   if unlikely(space == 0) {
      return Ok(0);
   }
   let lamports_per_byte = unsafe { read_u64_le_unchecked(rent_sysvar.data_ptr(), 0) };
   // (overhead + space) * lamports_per_byte
   let rent = (128u64).checked_add(space).and_then(|s| s.checked_mul(lamports_per_byte)).ok_or_else(|| {
      log!("get_rent: arithmetic overflow");
      ProgramError::ArithmeticOverflow
   })?;
   Ok(rent)
}