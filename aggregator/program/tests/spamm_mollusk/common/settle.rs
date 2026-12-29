//! Settle instruction metas and builders (Result PDA + Mode 0 netting slots included).

use solana_instruction::{AccountMeta, Instruction};
use solana_pubkey::Pubkey;

use mollusk_svm_programs_token::token;
use spamm_aggregator::instructions::{SETTLE_BET_IX_DISCRIMINATOR, SETTLE_PARLAY_IX_DISCRIMINATOR};

use super::fixtures::*;
use super::mm_keys::MmKeys;

fn system_program_id() -> Pubkey {
   solana_sdk_ids::system_program::ID
}

fn settle_escrow_and_dest(
   owner: &Pubkey,
   ticket_id: u64,
   is_parlay: bool,
) -> (AccountMeta, AccountMeta) {
   (
      AccountMeta::new_readonly(cashout_escrow_pda_for(owner, ticket_id, is_parlay), false),
      AccountMeta::new_readonly(user(), false),
   )
}

/// Single live filler group; `result_pda` defaults to system program (for `RolledBack` tickets).
pub fn settle_bet_metas(bet_pda: Pubkey, ticket_id: u64) -> Vec<AccountMeta> {
   settle_bet_metas_with_result_and_netting(
      bet_pda,
      ticket_id,
      system_program_id(),
      system_program_id(),
   )
}

pub fn settle_bet_metas_with_netting(
   bet_pda: Pubkey,
   ticket_id: u64,
   netting_pda: Pubkey,
) -> Vec<AccountMeta> {
   settle_bet_metas_with_result_and_netting(
      bet_pda,
      ticket_id,
      system_program_id(),
      netting_pda,
   )
}

pub fn settle_bet_metas_with_result_and_netting(
   bet_pda: Pubkey,
   ticket_id: u64,
   result_pda: Pubkey,
   netting_pda: Pubkey,
) -> Vec<AccountMeta> {
   settle_bet_metas_with_result_seq_and_netting(
      bet_pda,
      ticket_id,
      result_pda,
      system_program_id(),
      netting_pda,
   )
}

pub fn settle_bet_metas_with_result_seq_and_netting(
   bet_pda: Pubkey,
   ticket_id: u64,
   result_pda: Pubkey,
   event_seq_pda: Pubkey,
   netting_pda: Pubkey,
) -> Vec<AccountMeta> {
   let sys = system_program_id();
   let tok = token::ID;
   let mm = mm_program_id();
   let netting_meta = if netting_pda == sys {
      AccountMeta::new_readonly(sys, false)
   } else {
      AccountMeta::new(netting_pda, false)
   };
   let (escrow, dest_enc) = settle_escrow_and_dest(&user(), ticket_id, false);
   vec![
      AccountMeta::new(user(), true),
      AccountMeta::new(bet_pda, false),
      AccountMeta::new(bet_feepayer(), false),
      AccountMeta::new_readonly(user(), false),
      AccountMeta::new(user_collateral_ata(), false),
      AccountMeta::new_readonly(config_pda(), false),
      AccountMeta::new_readonly(agg_program_id(), false),
      AccountMeta::new_readonly(mint_pubkey(), false),
      AccountMeta::new_readonly(tok, false),
      escrow,
      dest_enc,
      AccountMeta::new_readonly(result_pda, false),
      AccountMeta::new_readonly(event_seq_pda, false),
      AccountMeta::new_readonly(mm, false),
      AccountMeta::new_readonly(mm_config_pda(), false),
      AccountMeta::new(encumbrance_pda(), false),
      AccountMeta::new(liability_token_ata(), false),
      netting_meta,
   ]
}

pub fn settle_bet_instruction(bet_pda: Pubkey, ticket_id: u64) -> Instruction {
   Instruction::new_with_bytes(
      agg_program_id(),
      &[SETTLE_BET_IX_DISCRIMINATOR],
      settle_bet_metas(bet_pda, ticket_id),
   )
}

pub fn settle_bet_instruction_with_result(
   bet_pda: Pubkey,
   ticket_id: u64,
   result_pda: Pubkey,
) -> Instruction {
   settle_bet_instruction_with_result_and_netting(
      bet_pda,
      ticket_id,
      result_pda,
      system_program_id(),
   )
}

pub fn settle_bet_instruction_with_result_and_seq(
   bet_pda: Pubkey,
   ticket_id: u64,
   result_pda: Pubkey,
   event_seq_pda: Pubkey,
) -> Instruction {
   settle_bet_instruction_with_result_seq_and_netting(
      bet_pda,
      ticket_id,
      result_pda,
      event_seq_pda,
      system_program_id(),
   )
}

pub fn settle_bet_instruction_with_result_and_netting(
   bet_pda: Pubkey,
   ticket_id: u64,
   result_pda: Pubkey,
   netting_pda: Pubkey,
) -> Instruction {
   settle_bet_instruction_with_result_seq_and_netting(
      bet_pda,
      ticket_id,
      result_pda,
      system_program_id(),
      netting_pda,
   )
}

pub fn settle_bet_instruction_with_result_seq_and_netting(
   bet_pda: Pubkey,
   ticket_id: u64,
   result_pda: Pubkey,
   event_seq_pda: Pubkey,
   netting_pda: Pubkey,
) -> Instruction {
   Instruction::new_with_bytes(
      agg_program_id(),
      &[SETTLE_BET_IX_DISCRIMINATOR],
      settle_bet_metas_with_result_seq_and_netting(
         bet_pda,
         ticket_id,
         result_pda,
         event_seq_pda,
         netting_pda,
      ),
   )
}

pub fn settle_bet_instruction_mms(
   user_pk: Pubkey,
   user_ata: Pubkey,
   bet_pda: Pubkey,
   ticket_id: u64,
   groups: &[(&MmKeys, Pubkey)],
) -> Instruction {
   settle_bet_instruction_mms_with_result(
      user_pk,
      user_ata,
      bet_pda,
      ticket_id,
      system_program_id(),
      groups,
   )
}

pub fn settle_bet_instruction_mms_with_result(
   user_pk: Pubkey,
   user_ata: Pubkey,
   bet_pda: Pubkey,
   ticket_id: u64,
   result_pda: Pubkey,
   groups: &[(&MmKeys, Pubkey)],
) -> Instruction {
   let sys = system_program_id();
   let tok = token::ID;
   let (escrow, dest_enc) = settle_escrow_and_dest(&user_pk, ticket_id, false);
   let mut metas = vec![
      AccountMeta::new(user_pk, true),
      AccountMeta::new(bet_pda, false),
      AccountMeta::new(bet_feepayer(), false),
      AccountMeta::new_readonly(user_pk, false),
      AccountMeta::new(user_ata, false),
      AccountMeta::new_readonly(config_pda(), false),
      AccountMeta::new_readonly(agg_program_id(), false),
      AccountMeta::new_readonly(mint_pubkey(), false),
      AccountMeta::new_readonly(tok, false),
      escrow,
      dest_enc,
      AccountMeta::new_readonly(result_pda, false),
      AccountMeta::new_readonly(sys, false),
   ];
   for (keys, netting) in groups {
      let netting_meta = if *netting == sys {
         AccountMeta::new_readonly(sys, false)
      } else {
         AccountMeta::new(*netting, false)
      };
      metas.extend([
         AccountMeta::new_readonly(keys.program_id, false),
         AccountMeta::new_readonly(keys.config, false),
         AccountMeta::new(keys.encumbrance(), false),
         AccountMeta::new(keys.liability_ata(), false),
         netting_meta,
      ]);
   }
   Instruction::new_with_bytes(agg_program_id(), &[SETTLE_BET_IX_DISCRIMINATOR], metas)
}

pub fn settle_bet_instruction_with_netting(
   bet_pda: Pubkey,
   ticket_id: u64,
   netting_pda: Pubkey,
) -> Instruction {
   settle_bet_instruction_with_result_and_netting(
      bet_pda,
      ticket_id,
      system_program_id(),
      netting_pda,
   )
}

pub fn settle_parlay_metas(bet_pda: Pubkey, ticket_id: u64) -> Vec<AccountMeta> {
   settle_parlay_metas_for(
      &MmKeys::default_mm(),
      bet_pda,
      ticket_id,
      system_program_id(),
      system_program_id(),
   )
}

pub fn settle_parlay_metas_for(
   keys: &MmKeys,
   bet_pda: Pubkey,
   ticket_id: u64,
   mm_netting_pda: Pubkey,
   result_pda: Pubkey,
) -> Vec<AccountMeta> {
   let sys = system_program_id();
   let tok = token::ID;
   let (escrow, dest_enc) = settle_escrow_and_dest(&user(), ticket_id, true);
   let netting_meta = if mm_netting_pda == sys {
      AccountMeta::new_readonly(sys, false)
   } else {
      AccountMeta::new(mm_netting_pda, false)
   };
   vec![
      AccountMeta::new(user(), true),
      AccountMeta::new(bet_pda, false),
      AccountMeta::new(bet_feepayer(), false),
      AccountMeta::new_readonly(user(), false),
      AccountMeta::new(user_collateral_ata(), false),
      AccountMeta::new_readonly(config_pda(), false),
      AccountMeta::new_readonly(agg_program_id(), false),
      AccountMeta::new_readonly(mint_pubkey(), false),
      AccountMeta::new_readonly(tok, false),
      AccountMeta::new_readonly(keys.program_id, false),
      AccountMeta::new_readonly(keys.config, false),
      AccountMeta::new(keys.encumbrance(), false),
      AccountMeta::new(keys.liability_ata(), false),
      escrow,
      dest_enc,
      netting_meta,
      AccountMeta::new_readonly(result_pda, false),
   ]
}

pub fn settle_parlay_instruction(bet_pda: Pubkey, ticket_id: u64) -> Instruction {
   Instruction::new_with_bytes(
      agg_program_id(),
      &[SETTLE_PARLAY_IX_DISCRIMINATOR],
      settle_parlay_metas(bet_pda, ticket_id),
   )
}

pub fn settle_parlay_instruction_for(
   keys: &MmKeys,
   bet_pda: Pubkey,
   ticket_id: u64,
   mm_netting_pda: Pubkey,
   result_pda: Pubkey,
   early_loss_leg_idx: Option<u8>,
) -> Instruction {
   settle_parlay_instruction_for_with_seqs(
      keys,
      bet_pda,
      ticket_id,
      mm_netting_pda,
      result_pda,
      early_loss_leg_idx,
      &[],
   )
}

pub fn settle_parlay_instruction_for_with_seqs(
   keys: &MmKeys,
   bet_pda: Pubkey,
   ticket_id: u64,
   mm_netting_pda: Pubkey,
   result_pda: Pubkey,
   early_loss_leg_idx: Option<u8>,
   event_seq_pdas: &[Pubkey],
) -> Instruction {
   let mut data = vec![SETTLE_PARLAY_IX_DISCRIMINATOR];
   if let Some(leg_idx) = early_loss_leg_idx {
      data.push(leg_idx);
   }
   let mut metas = settle_parlay_metas_for(keys, bet_pda, ticket_id, mm_netting_pda, result_pda);
   for seq_pda in event_seq_pdas {
      metas.push(AccountMeta::new_readonly(*seq_pda, false));
   }
   Instruction::new_with_bytes(agg_program_id(), &data, metas)
}

/// Settle a single-bet **cashout** ticket: owner is the filling MM program id.
/// `user_ata` is the MM **liability** ATA, not an ATA owned by the MM program id.
pub fn settle_cashout_metas(
   cashout_pda: Pubkey,
   orig_bet_id: u64,
) -> Vec<AccountMeta> {
   settle_cashout_metas_with_result(cashout_pda, orig_bet_id, system_program_id())
}

pub fn settle_cashout_metas_with_result(
   cashout_pda: Pubkey,
   orig_bet_id: u64,
   result_pda: Pubkey,
) -> Vec<AccountMeta> {
   settle_cashout_metas_for(
      &MmKeys::default_mm(),
      &MmKeys::default_mm(),
      cashout_pda,
      orig_bet_id,
      result_pda,
      system_program_id(),
   )
}

pub fn settle_cashout_metas_for(
   owner_mm: &MmKeys,
   filler_mm: &MmKeys,
   cashout_pda: Pubkey,
   orig_bet_id: u64,
   result_pda: Pubkey,
   netting_pda: Pubkey,
) -> Vec<AccountMeta> {
   settle_cashout_metas_for_with_seq(
      owner_mm,
      filler_mm,
      cashout_pda,
      orig_bet_id,
      result_pda,
      system_program_id(),
      netting_pda,
   )
}

pub fn settle_cashout_metas_for_with_seq(
   owner_mm: &MmKeys,
   filler_mm: &MmKeys,
   cashout_pda: Pubkey,
   orig_bet_id: u64,
   result_pda: Pubkey,
   event_seq_pda: Pubkey,
   netting_pda: Pubkey,
) -> Vec<AccountMeta> {
   let sys = system_program_id();
   let tok = token::ID;
   let netting_meta = if netting_pda == sys {
      AccountMeta::new_readonly(sys, false)
   } else {
      AccountMeta::new(netting_pda, false)
   };
   vec![
      AccountMeta::new(user(), true),
      AccountMeta::new(cashout_pda, false),
      AccountMeta::new(bet_feepayer(), false),
      AccountMeta::new_readonly(owner_mm.program_id, false),
      AccountMeta::new(owner_mm.liability_ata(), false),
      AccountMeta::new_readonly(config_pda(), false),
      AccountMeta::new_readonly(agg_program_id(), false),
      AccountMeta::new_readonly(mint_pubkey(), false),
      AccountMeta::new_readonly(tok, false),
      AccountMeta::new_readonly(cashout_escrow_pda_for(&user(), orig_bet_id, false), false),
      AccountMeta::new(owner_mm.encumbrance(), false),
      AccountMeta::new_readonly(result_pda, false),
      AccountMeta::new_readonly(event_seq_pda, false),
      AccountMeta::new_readonly(filler_mm.program_id, false),
      AccountMeta::new_readonly(filler_mm.config, false),
      AccountMeta::new(filler_mm.encumbrance(), false),
      AccountMeta::new(filler_mm.liability_ata(), false),
      netting_meta,
   ]
}

pub fn settle_cashout_instruction(
   cashout_pda: Pubkey,
   orig_bet_id: u64,
) -> Instruction {
   settle_cashout_instruction_with_result(
      cashout_pda,
      orig_bet_id,
      system_program_id(),
   )
}

pub fn settle_cashout_instruction_with_result(
   cashout_pda: Pubkey,
   orig_bet_id: u64,
   result_pda: Pubkey,
) -> Instruction {
   Instruction::new_with_bytes(
      agg_program_id(),
      &[SETTLE_BET_IX_DISCRIMINATOR],
      settle_cashout_metas_with_result(cashout_pda, orig_bet_id, result_pda),
   )
}

pub fn settle_cashout_parlay_instruction_for(
   owner_mm: &MmKeys,
   filler_mm: &MmKeys,
   cashout_pda: Pubkey,
   orig_bet_id: u64,
   mm_netting_pda: Pubkey,
   result_pda: Pubkey,
   early_loss_leg_idx: Option<u8>,
) -> Instruction {
   let sys = system_program_id();
   let tok = token::ID;
   let netting_meta = if mm_netting_pda == sys {
      AccountMeta::new_readonly(sys, false)
   } else {
      AccountMeta::new(mm_netting_pda, false)
   };
   let mut data = vec![SETTLE_PARLAY_IX_DISCRIMINATOR];
   if let Some(leg_idx) = early_loss_leg_idx {
      data.push(leg_idx);
   }
   Instruction::new_with_bytes(
      agg_program_id(),
      &data,
      vec![
         AccountMeta::new(user(), true),
         AccountMeta::new(cashout_pda, false),
         AccountMeta::new(bet_feepayer(), false),
         AccountMeta::new_readonly(owner_mm.program_id, false),
         AccountMeta::new(owner_mm.liability_ata(), false),
         AccountMeta::new_readonly(config_pda(), false),
         AccountMeta::new_readonly(agg_program_id(), false),
         AccountMeta::new_readonly(mint_pubkey(), false),
         AccountMeta::new_readonly(tok, false),
         AccountMeta::new_readonly(filler_mm.program_id, false),
         AccountMeta::new_readonly(filler_mm.config, false),
         AccountMeta::new(filler_mm.encumbrance(), false),
         AccountMeta::new(filler_mm.liability_ata(), false),
         AccountMeta::new_readonly(cashout_escrow_pda_for(&user(), orig_bet_id, true), false),
         AccountMeta::new(owner_mm.encumbrance(), false),
         netting_meta,
         AccountMeta::new_readonly(result_pda, false),
      ],
   )
}
