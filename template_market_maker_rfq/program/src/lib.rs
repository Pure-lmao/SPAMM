#![no_std]

pub mod instructions;

mod checks;

use pinocchio::{error::ProgramError, AccountView, Address, ProgramResult};
use pinocchio_log::log;

#[cfg(feature = "bpf-entrypoint")]
mod bpf_entrypoint {
   use pinocchio::{AccountView, Address, ProgramResult, no_allocator, program_entrypoint};

   program_entrypoint!(process_instruction);
   no_allocator!();

   fn process_instruction(
      program_id: &Address,
      accounts: &mut [AccountView],
      instruction_data: &[u8],
   ) -> ProgramResult {
      super::dispatch(program_id, accounts, instruction_data)
   }
}

pub fn dispatch(
   program_id: &Address,
   accounts: &mut [AccountView],
   instruction_data: &[u8],
) -> ProgramResult {
   let Some((discriminator, data)) = instruction_data.split_first() else {
      log!("instruction data empty");
      return Err(ProgramError::InvalidInstructionData);
   };
   instructions::dispatch(
      program_id,
      *discriminator,
      data,
      instruction_data,
      accounts,
   )
}
