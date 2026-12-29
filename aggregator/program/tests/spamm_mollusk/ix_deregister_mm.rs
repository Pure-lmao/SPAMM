//! `deregister_mm` tests.

use solana_instruction::AccountMeta;
use solana_program_pack::Pack;
use spl_token_interface::state::Account as TokenAccount;

use crate::common::{
   admin, assert_encumbrance_discriminator, assert_ok_record_cu, assert_program_err,
   clock_sysvar_pubkey, config_pda, encumbrance_pda, liability_token_ata, mint_pubkey, mm_admin,
   mm_collateral_ata, mm_config_pda, mm_info_pda, mm_list_pda, mm_list_peer_program,
   mm_program_id, patch_mm_list_entries, read_encumbrance, read_mm_list_tail,
   record_cu_success, rent_sysvar_pubkey, wrong_signer, Env,
};
use mollusk_svm_programs_token::{associated_token, token};

fn deregister_metas(
   agg_admin: solana_pubkey::Pubkey,
   mm_admin_pk: solana_pubkey::Pubkey,
   agg_signs: bool,
   mm_signs: bool,
) -> Vec<AccountMeta> {
   let sys = mollusk_svm::program::keyed_account_for_system_program().0;
   vec![
      AccountMeta::new(agg_admin, agg_signs),
      AccountMeta::new(mm_admin_pk, mm_signs),
      AccountMeta::new_readonly(mm_program_id(), false),
      AccountMeta::new_readonly(mm_config_pda(), false),
      AccountMeta::new_readonly(config_pda(), false),
      AccountMeta::new(mm_list_pda(), false),
      AccountMeta::new_readonly(rent_sysvar_pubkey(), false),
      AccountMeta::new_readonly(sys, false),
      AccountMeta::new(mm_info_pda(), false),
      AccountMeta::new_readonly(clock_sysvar_pubkey(), false),
   ]
}

fn close_default_mint_vault(env: &mut Env) {
   let sys = mollusk_svm::program::keyed_account_for_system_program().0;
   let mm = crate::common::MmKeys::default_mm();
   for pda in [
      mm.active_book_rows(),
      mm.active_book_legs(),
      mm.proof_session(),
      mm.delta_stage(),
   ] {
      if env.get_account(&pda).is_none() {
         env.upsert(pda, crate::common::system_owned_empty());
      }
   }
   let ix = env.agg_ix(
      5,
      vec![],
      vec![
         AccountMeta::new(mm_admin(), true),
         AccountMeta::new(mm_admin(), false),
         AccountMeta::new_readonly(mm_program_id(), false),
         AccountMeta::new_readonly(mm_config_pda(), false),
         AccountMeta::new_readonly(config_pda(), false),
         AccountMeta::new(encumbrance_pda(), false),
         AccountMeta::new(liability_token_ata(), false),
         AccountMeta::new(mm_collateral_ata(), false),
         AccountMeta::new_readonly(mint_pubkey(), false),
         AccountMeta::new_readonly(token::ID, false),
         AccountMeta::new_readonly(associated_token::ID, false),
         AccountMeta::new_readonly(sys, false),
         AccountMeta::new(mm_info_pda(), false),
         AccountMeta::new(mm.active_book_rows(), false),
         AccountMeta::new(mm.active_book_legs(), false),
         AccountMeta::new(mm.proof_session(), false),
         AccountMeta::new(mm.delta_stage(), false),
      ],
   );
   let r = env.run_ix(ix);
   assert_ok_record_cu("close_mm_mint_vault", &r);
}

/// Run `register_mm` on-chain, then assert encumbrance PDA + liability ATA match production layout.
fn setup_register_then_deregister_prep(env: &mut Env) {
   let reg_r = env.bootstrap_mm_registered();
   record_cu_success("register_mm", &reg_r);

   let enc = encumbrance_pda();
   assert_encumbrance_discriminator(env, &enc);
   assert_eq!(read_encumbrance(env, &enc), 0);

   let liab_key = liability_token_ata();
   let liab_acct = env
      .get_account(&liab_key)
      .unwrap_or_else(|| panic!("liability ATA missing after register_mm"));
   assert_eq!(liab_acct.owner, token::ID);
   let liab = TokenAccount::unpack_from_slice(&liab_acct.data).expect("liability ATA unpack");
   assert_eq!(liab.owner, enc);
   assert_eq!(liab.mint, mint_pubkey());

   let (n, addrs) = read_mm_list_tail(env, &mm_list_pda());
   assert_eq!(n, 1);
   assert_eq!(addrs[0], mm_program_id());
   close_default_mint_vault(env);
}

#[test]
fn deregister_mm_success() {
   let mut env = Env::new();
   setup_register_then_deregister_prep(&mut env);

   let dereg = env.agg_ix(3, vec![], deregister_metas(admin(), mm_admin(), true, false));
   let r = env.run_ix(dereg);
   assert!(r.program_result.is_ok(), "deregister_mm {:?}", r);

   let (n, _) = read_mm_list_tail(&env, &mm_list_pda());
   assert_eq!(n, 0);
   record_cu_success("deregister_mm", &r);
}

#[test]
fn deregister_mm_self_by_mm_admin() {
   let mut env = Env::new();
   setup_register_then_deregister_prep(&mut env);

   let dereg = env.agg_ix(3, vec![], deregister_metas(admin(), mm_admin(), false, true));
   let r = env.run_ix(dereg);
   assert!(r.program_result.is_ok(), "deregister_mm self {:?}", r);
   let (n, _) = read_mm_list_tail(&env, &mm_list_pda());
   assert_eq!(n, 0);
   record_cu_success("deregister_mm/self", &r);
}

#[test]
fn deregister_mm_wrong_aggregator_admin() {
   let mut env = Env::new();
   setup_register_then_deregister_prep(&mut env);

   let dereg = env.agg_ix(3, vec![], deregister_metas(wrong_signer(), mm_admin(), true, false));
   let r = env.run_ix(dereg);
   assert_program_err(&r, solana_program_error::ProgramError::IncorrectAuthority);
}

#[test]
fn deregister_mm_neither_signer() {
   let mut env = Env::new();
   setup_register_then_deregister_prep(&mut env);

   let dereg = env.agg_ix(3, vec![], deregister_metas(admin(), mm_admin(), false, false));
   let r = env.run_ix(dereg);
   assert_program_err(&r, solana_program_error::ProgramError::MissingRequiredSignature);
}

/// Removing index 0 must copy the trailing pubkey with a byte-wise swap (header len is 3 → misaligned `Address`).
#[test]
fn deregister_mm_removes_first_of_two_preserves_peer() {
   let mut env = Env::new();
   setup_register_then_deregister_prep(&mut env);

   let peer = mm_list_peer_program();
   patch_mm_list_entries(
      &mut env,
      &mm_list_pda(),
      &[mm_program_id(), peer],
   );
   let (n, addrs) = read_mm_list_tail(&env, &mm_list_pda());
   assert_eq!(n, 2);
   assert_eq!(addrs[0], mm_program_id());
   assert_eq!(addrs[1], peer);

   let dereg = env.agg_ix(3, vec![], deregister_metas(admin(), mm_admin(), true, false));
   let r = env.run_ix(dereg);
   assert!(r.program_result.is_ok(), "deregister_mm {:?}", r);

   let (n, addrs) = read_mm_list_tail(&env, &mm_list_pda());
   assert_eq!(n, 1, "one MM should remain");
   assert_eq!(addrs[0], peer, "remaining entry must be the second pubkey");
   record_cu_success("deregister_mm/first_of_two", &r);
}

#[test]
fn deregister_mm_nonempty_ix_data() {
   let mut env = Env::new();
   setup_register_then_deregister_prep(&mut env);

   let dereg = env.agg_ix(3, vec![1], deregister_metas(admin(), mm_admin(), true, false));
   let r = env.run_ix(dereg);
   assert_program_err(&r, solana_program_error::ProgramError::InvalidInstructionData);
}

fn close_mm_mint_vault_ix(env: &Env, mm: &crate::common::MmKeys) -> solana_instruction::Instruction {
   let sys = mollusk_svm::program::keyed_account_for_system_program().0;
   env.agg_ix(
      5,
      vec![],
      vec![
         AccountMeta::new(mm_admin(), true),
         AccountMeta::new(mm_admin(), false),
         AccountMeta::new_readonly(mm_program_id(), false),
         AccountMeta::new_readonly(mm_config_pda(), false),
         AccountMeta::new_readonly(config_pda(), false),
         AccountMeta::new(encumbrance_pda(), false),
         AccountMeta::new(liability_token_ata(), false),
         AccountMeta::new(mm_collateral_ata(), false),
         AccountMeta::new_readonly(mint_pubkey(), false),
         AccountMeta::new_readonly(token::ID, false),
         AccountMeta::new_readonly(associated_token::ID, false),
         AccountMeta::new_readonly(sys, false),
         AccountMeta::new(mm_info_pda(), false),
         AccountMeta::new(mm.active_book_rows(), false),
         AccountMeta::new(mm.active_book_legs(), false),
         AccountMeta::new(mm.proof_session(), false),
         AccountMeta::new(mm.delta_stage(), false),
      ],
   )
}

#[test]
fn close_mm_mint_vault_closes_open_idle_proof_session_and_delta_stage() {
   use spamm_aggregator::state::{
      DELTA_STAGE_DISCRIMINATOR, DELTA_STAGE_HEADER_LEN, DeltaStageHeader,
      PROOF_SESSION_DISCRIMINATOR, ProofSessionPdaData, proof_session_len_for_rows,
   };

   let mut env = Env::new();
   env.bootstrap_mm_registered();
   let mm = crate::common::MmKeys::default_mm();

   let (_, ps_bump) = solana_pubkey::Pubkey::find_program_address(
      &[b"proof_session", mm.program_id.as_ref(), mint_pubkey().as_ref()],
      &crate::common::agg_program_id(),
   );
   let (_, ds_bump) = solana_pubkey::Pubkey::find_program_address(
      &[b"delta_stage", mm.program_id.as_ref(), mint_pubkey().as_ref()],
      &crate::common::agg_program_id(),
   );

   let mm_admin_addr = pinocchio::Address::new_from_array(mm_admin().to_bytes());
   let mut ps_data = vec![0u8; proof_session_len_for_rows(0)];
   {
      let v = ProofSessionPdaData::view_checked_mut(&mut ps_data).unwrap();
      v.set_discriminator(PROOF_SESSION_DISCRIMINATOR).unwrap();
      v.set_bump(ps_bump).unwrap();
      v.set_session_active(0).unwrap();
      v.set_payer(mm_admin_addr).unwrap();
   }
   let mut ds_data = vec![0u8; DELTA_STAGE_HEADER_LEN];
   {
      let v = DeltaStageHeader::view_checked_mut(&mut ds_data).unwrap();
      v.set_discriminator(DELTA_STAGE_DISCRIMINATOR).unwrap();
      v.set_bump(ds_bump).unwrap();
      v.set_payer(mm_admin_addr).unwrap();
   }

   let ps_rent = 5_000_000u64;
   let ds_rent = 3_000_000u64;
   env.upsert(mm.active_book_rows(), crate::common::system_owned_empty());
   env.upsert(mm.active_book_legs(), crate::common::system_owned_empty());
   env.upsert(
      mm.proof_session(),
      solana_account::Account {
         lamports: ps_rent,
         data: ps_data,
         owner: crate::common::agg_program_id(),
         executable: false,
         rent_epoch: 0,
      },
   );
   env.upsert(
      mm.delta_stage(),
      solana_account::Account {
         lamports: ds_rent,
         data: ds_data,
         owner: crate::common::agg_program_id(),
         executable: false,
         rent_epoch: 0,
      },
   );

   let admin_before = env.get_account(&mm_admin()).unwrap().lamports;
   let r = env.run_ix(close_mm_mint_vault_ix(&env, &mm));
   assert!(r.program_result.is_ok(), "close_mm_mint_vault failed: {:?}", r);

   crate::common::assert_account_closed_or_system_empty(&env, &mm.proof_session());
   crate::common::assert_account_closed_or_system_empty(&env, &mm.delta_stage());
   let admin_after = env.get_account(&mm_admin()).unwrap().lamports;
   assert!(
      admin_after >= admin_before + ps_rent + ds_rent,
      "mm_admin should receive proof_session and delta_stage rent (before={admin_before}, after={admin_after})"
   );
}

#[test]
fn close_mm_mint_vault_rejects_active_proof_session() {
   use spamm_aggregator::errors::SpammError;
   use spamm_aggregator::state::{
      PROOF_SESSION_DISCRIMINATOR, ProofSessionPdaData, proof_session_len_for_rows,
   };

   let mut env = Env::new();
   env.bootstrap_mm_registered();
   let mm = crate::common::MmKeys::default_mm();

   let (_, ps_bump) = solana_pubkey::Pubkey::find_program_address(
      &[b"proof_session", mm.program_id.as_ref(), mint_pubkey().as_ref()],
      &crate::common::agg_program_id(),
   );
   let mut ps_data = vec![0u8; proof_session_len_for_rows(0)];
   {
      let v = ProofSessionPdaData::view_checked_mut(&mut ps_data).unwrap();
      v.set_discriminator(PROOF_SESSION_DISCRIMINATOR).unwrap();
      v.set_bump(ps_bump).unwrap();
      v.set_session_active(1).unwrap();
   }

   env.upsert(mm.active_book_rows(), crate::common::system_owned_empty());
   env.upsert(mm.active_book_legs(), crate::common::system_owned_empty());
   env.upsert(
      mm.proof_session(),
      solana_account::Account {
         lamports: 5_000_000,
         data: ps_data,
         owner: crate::common::agg_program_id(),
         executable: false,
         rent_epoch: 0,
      },
   );
   env.upsert(mm.delta_stage(), crate::common::system_owned_empty());

   let r = env.run_ix(close_mm_mint_vault_ix(&env, &mm));
   crate::common::assert_spamm_err(&r, SpammError::ProofSessionActive);
}

/// Regression [H-02]: `close_mm_mint_vault` must not let `mm_admin` sweep rent from a
/// `ProofSessionPda` or `DeltaStagePda` funded by a different `payer` (e.g. aggregator `admin`).
#[test]
fn close_mm_mint_vault_rejects_foreign_payer_proof_session_and_delta_stage() {
   use solana_program_error::ProgramError;
   use spamm_aggregator::state::{
      DELTA_STAGE_DISCRIMINATOR, DELTA_STAGE_HEADER_LEN, DeltaStageHeader,
      PROOF_SESSION_DISCRIMINATOR, ProofSessionPdaData, proof_session_len_for_rows,
   };

   let mut env = Env::new();
   env.bootstrap_mm_registered();
   let mm = crate::common::MmKeys::default_mm();
   let foreign_payer = pinocchio::Address::new_from_array(crate::common::admin().to_bytes());

   let (_, ps_bump) = solana_pubkey::Pubkey::find_program_address(
      &[b"proof_session", mm.program_id.as_ref(), mint_pubkey().as_ref()],
      &crate::common::agg_program_id(),
   );
   let (_, ds_bump) = solana_pubkey::Pubkey::find_program_address(
      &[b"delta_stage", mm.program_id.as_ref(), mint_pubkey().as_ref()],
      &crate::common::agg_program_id(),
   );

   // Foreign payer on ProofSessionPda -> rejected.
   let mut ps_data = vec![0u8; proof_session_len_for_rows(0)];
   {
      let v = ProofSessionPdaData::view_checked_mut(&mut ps_data).unwrap();
      v.set_discriminator(PROOF_SESSION_DISCRIMINATOR).unwrap();
      v.set_bump(ps_bump).unwrap();
      v.set_session_active(0).unwrap();
      v.set_payer(foreign_payer).unwrap();
   }
   env.upsert(mm.active_book_rows(), crate::common::system_owned_empty());
   env.upsert(mm.active_book_legs(), crate::common::system_owned_empty());
   env.upsert(
      mm.proof_session(),
      solana_account::Account {
         lamports: 5_000_000,
         data: ps_data,
         owner: crate::common::agg_program_id(),
         executable: false,
         rent_epoch: 0,
      },
   );
   env.upsert(mm.delta_stage(), crate::common::system_owned_empty());
   let r_ps = env.run_ix(close_mm_mint_vault_ix(&env, &mm));
   crate::common::assert_program_err(&r_ps, ProgramError::IncorrectAuthority);

   // Foreign payer on DeltaStagePda -> rejected.
   let mut ds_data = vec![0u8; DELTA_STAGE_HEADER_LEN];
   {
      let v = DeltaStageHeader::view_checked_mut(&mut ds_data).unwrap();
      v.set_discriminator(DELTA_STAGE_DISCRIMINATOR).unwrap();
      v.set_bump(ds_bump).unwrap();
      v.set_payer(foreign_payer).unwrap();
   }
   env.upsert(mm.proof_session(), crate::common::system_owned_empty());
   env.upsert(
      mm.delta_stage(),
      solana_account::Account {
         lamports: 3_000_000,
         data: ds_data,
         owner: crate::common::agg_program_id(),
         executable: false,
         rent_epoch: 0,
      },
   );
   let r_ds = env.run_ix(close_mm_mint_vault_ix(&env, &mm));
   crate::common::assert_program_err(&r_ds, ProgramError::IncorrectAuthority);
}
