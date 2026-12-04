//! `register_mm` tests.

use mollusk_svm_programs_token::{associated_token, token};
use solana_instruction::AccountMeta;
use solana_program_error::ProgramError;

use solana_pubkey::Pubkey;

use crate::common::{
   assert_encumbrance_discriminator, assert_program_err, encumbrance_pda, event_id_soccer, liability_token_ata,
   market_spread_pregame, mm_admin, mm_list_pda, mm_program_id, oracle_body_two_outcome, read_encumbrance,
   read_mm_list_tail, record_cu_success, user, wrong_signer, Env,
};

fn register_metas(signer: solana_pubkey::Pubkey, mm_prog: solana_pubkey::Pubkey) -> Vec<AccountMeta> {
   let mut metas = Env::register_mm_metas();
   metas[0] = AccountMeta::new(signer, true);
   metas[1] = AccountMeta::new_readonly(mm_prog, false);
   metas
}

#[test]
fn register_mm_success() {
   let mut env = Env::new();
   let eid = event_id_soccer();
   let mid = market_spread_pregame(eid);
   let body = oracle_body_two_outcome(20_000, 20_000);
   let r = env.bootstrap_mm_with_markets(&[(mid, body.as_slice())]);
   assert!(r.program_result.is_ok());
   let (n, addrs) = read_mm_list_tail(&env, &mm_list_pda());
   assert_eq!(n, 1);
   assert_eq!(addrs[0], mm_program_id());
   assert_encumbrance_discriminator(&env, &encumbrance_pda());
   assert_eq!(read_encumbrance(&env, &encumbrance_pda()), 0);
   record_cu_success("register_mm", &r);
}

#[test]
fn register_mm_twice_fails() {
   let mut env = Env::new();
   env.bootstrap_default_mm_spread();
   let ix = env.agg_ix(2, vec![], register_metas(mm_admin(), mm_program_id()));
   let r = env.run_ix(ix);
   assert_program_err(
      &r,
      ProgramError::Custom(spamm_aggregator::SpammError::AccountAlreadyExists as u32),
   );
}

#[test]
fn register_mm_wrong_mm_admin_signer() {
   let mut env = Env::new();
   env.bootstrap_agg_only();
   let eid = event_id_soccer();
   let mid = market_spread_pregame(eid);
   let body = oracle_body_two_outcome(20_000, 20_000);
   env.prepare_mm_for_register(&[(mid, body.as_slice())]);
   env.upsert(encumbrance_pda(), crate::common::system_owned_empty());
   env.upsert(liability_token_ata(), crate::common::system_owned_empty());
   let ix = env.agg_ix(2, vec![], register_metas(wrong_signer(), mm_program_id()));
   let r = env.run_ix(ix);
   assert_program_err(&r, ProgramError::IncorrectAuthority);
}

/// `mm_program` is not executable (`verify_mm_program_executable` → `IncorrectProgramId`).
#[test]
fn register_mm_non_executable_mm_program() {
   let mut env = Env::new();
   env.bootstrap_agg_only();
   let eid = event_id_soccer();
   let mid = market_spread_pregame(eid);
   let body = oracle_body_two_outcome(20_000, 20_000);
   env.prepare_mm_for_register(&[(mid, body.as_slice())]);
   env.upsert(encumbrance_pda(), crate::common::system_owned_empty());
   env.upsert(liability_token_ata(), crate::common::system_owned_empty());
   let ix = env.agg_ix(2, vec![], register_metas(mm_admin(), user()));
   let r = env.run_ix(ix);
   assert_program_err(&r, ProgramError::IncorrectProgramId);
}

/// Executable account at wrong pubkey: config PDA is owned by the real MM program, not this account.
#[test]
fn register_mm_executable_foreign_mm_program_id() {
   let mut env = Env::new();
   env.bootstrap_agg_only();
   let eid = event_id_soccer();
   let mid = market_spread_pregame(eid);
   let body = oracle_body_two_outcome(20_000, 20_000);
   env.prepare_mm_for_register(&[(mid, body.as_slice())]);
   env.upsert(encumbrance_pda(), crate::common::system_owned_empty());
   env.upsert(liability_token_ata(), crate::common::system_owned_empty());
   env.upsert(wrong_signer(), crate::common::clone_account_stub());
   let ix = env.agg_ix(2, vec![], register_metas(mm_admin(), wrong_signer()));
   let r = env.run_ix(ix);
   assert_program_err(&r, ProgramError::InvalidAccountOwner);
}

#[test]
fn register_mm_nonempty_ix_data() {
   let mut env = Env::new();
   env.bootstrap_default_mm_spread();
   let ix = env.agg_ix(2, vec![1], register_metas(mm_admin(), mm_program_id()));
   let r = env.run_ix(ix);
   assert_program_err(&r, ProgramError::InvalidInstructionData);
}

#[test]
fn register_mm_wrong_our_config_pda_rejected() {
   let mut env = Env::new();
   env.bootstrap_agg_only();
   let eid = event_id_soccer();
   let mid = market_spread_pregame(eid);
   let body = oracle_body_two_outcome(20_000, 20_000);
   env.prepare_mm_for_register(&[(mid, body.as_slice())]);
   env.upsert(encumbrance_pda(), crate::common::system_owned_empty());
   env.upsert(liability_token_ata(), crate::common::system_owned_empty());
   let fake = Pubkey::new_from_array([0xC3; 32]);
   env.upsert(fake, crate::common::system_owned_empty());
   let mut metas = register_metas(mm_admin(), mm_program_id());
   metas[3] = AccountMeta::new_readonly(fake, false);
   let ix = env.agg_ix(2, vec![], metas);
   let r = env.run_ix(ix);
   assert_program_err(&r, ProgramError::InvalidSeeds);
}

#[test]
fn register_mm_wrong_mm_list_pda_rejected() {
   let mut env = Env::new();
   env.bootstrap_agg_only();
   let eid = event_id_soccer();
   let mid = market_spread_pregame(eid);
   let body = oracle_body_two_outcome(20_000, 20_000);
   env.prepare_mm_for_register(&[(mid, body.as_slice())]);
   env.upsert(encumbrance_pda(), crate::common::system_owned_empty());
   env.upsert(liability_token_ata(), crate::common::system_owned_empty());
   let fake_list = Pubkey::new_from_array([0xC4; 32]);
   env.upsert(fake_list, crate::common::system_owned_empty());
   let mut metas = register_metas(mm_admin(), mm_program_id());
   metas[4] = AccountMeta::new(fake_list, false);
   let ix = env.agg_ix(2, vec![], metas);
   let r = env.run_ix(ix);
   assert_program_err(&r, ProgramError::InvalidSeeds);
}

#[test]
fn register_mm_wrong_mint_rejected() {
   let mut env = Env::new();
   env.bootstrap_agg_only();
   let eid = event_id_soccer();
   let mid = market_spread_pregame(eid);
   let body = oracle_body_two_outcome(20_000, 20_000);
   env.prepare_mm_for_register(&[(mid, body.as_slice())]);
   env.upsert(crate::common::mm_info_pda(), crate::common::system_owned_empty());
   let reg = env.run_ix(env.agg_ix(2, vec![], register_metas(mm_admin(), mm_program_id())));
   assert!(reg.program_result.is_ok(), "register_mm {:?}", reg);
   let fake_mint = Pubkey::new_from_array([0xC5; 32]);
   env.upsert(fake_mint, crate::common::system_owned_empty());
   env.upsert(encumbrance_pda(), crate::common::system_owned_empty());
   env.upsert(liability_token_ata(), crate::common::system_owned_empty());
   let sys = mollusk_svm::program::keyed_account_for_system_program().0;
   let ix = env.agg_ix(
      4,
      vec![],
      vec![
         AccountMeta::new(mm_admin(), true),
         AccountMeta::new_readonly(mm_program_id(), false),
         AccountMeta::new_readonly(crate::common::mm_config_pda(), false),
         AccountMeta::new_readonly(mm_list_pda(), false),
         AccountMeta::new(encumbrance_pda(), false),
         AccountMeta::new(liability_token_ata(), false),
         AccountMeta::new_readonly(crate::common::mm_collateral_ata(), false),
         AccountMeta::new_readonly(fake_mint, false),
         AccountMeta::new_readonly(token::ID, false),
         AccountMeta::new_readonly(associated_token::ID, false),
         AccountMeta::new_readonly(crate::common::rent_sysvar_pubkey(), false),
         AccountMeta::new_readonly(sys, false),
         AccountMeta::new(crate::common::mm_info_pda(), false),
      ],
   );
   let r = env.run_ix(ix);
   assert_program_err(&r, ProgramError::InvalidAccountOwner);
}

#[test]
fn register_mm_wrong_system_program_rejected() {
   let mut env = Env::new();
   env.bootstrap_agg_only();
   let eid = event_id_soccer();
   let mid = market_spread_pregame(eid);
   let body = oracle_body_two_outcome(20_000, 20_000);
   env.prepare_mm_for_register(&[(mid, body.as_slice())]);
   env.upsert(encumbrance_pda(), crate::common::system_owned_empty());
   env.upsert(liability_token_ata(), crate::common::system_owned_empty());
   let mut metas = register_metas(mm_admin(), mm_program_id());
   metas[6] = AccountMeta::new_readonly(user(), false);
   let ix = env.agg_ix(2, vec![], metas);
   let r = env.run_ix(ix);
   assert_program_err(&r, ProgramError::IncorrectProgramId);
}

#[test]
fn register_mm_corrupted_mm_list_header_rejected() {
   let mut env = Env::new();
   env.bootstrap_agg_only();
   let eid = event_id_soccer();
   let mid = market_spread_pregame(eid);
   let body = oracle_body_two_outcome(20_000, 20_000);
   env.prepare_mm_for_register(&[(mid, body.as_slice())]);
   env.upsert(encumbrance_pda(), crate::common::system_owned_empty());
   env.upsert(liability_token_ata(), crate::common::system_owned_empty());
   env.upsert(crate::common::mm_info_pda(), crate::common::system_owned_empty());
   let mut bad = crate::common::system_owned_empty();
   bad.data = vec![0u8; 4];
   env.upsert(mm_list_pda(), bad);
   let ix = env.agg_ix(2, vec![], register_metas(mm_admin(), mm_program_id()));
   let r = env.run_ix(ix);
   assert_program_err(&r, ProgramError::InvalidAccountData);
}

#[test]
fn register_mm_starts_blacklisted_and_set_mm_blacklist_toggles() {
   use spamm_aggregator::state::MmInfoHeader;
   let mut env = Env::new();
   env.bootstrap_agg_only();
   let eid = event_id_soccer();
   let mid = market_spread_pregame(eid);
   let body = oracle_body_two_outcome(20_000, 20_000);
   env.prepare_mm_for_register(&[(mid, body.as_slice())]);
   env.upsert(crate::common::mm_info_pda(), crate::common::system_owned_empty());
   let reg = env.run_ix(env.agg_ix(2, vec![], register_metas(mm_admin(), mm_program_id())));
   assert!(reg.program_result.is_ok(), "register_mm {:?}", reg);

   let info = env.get_account(&crate::common::mm_info_pda()).expect("mm_info");
   assert_eq!(MmInfoHeader::read_blacklisted(&info.data).unwrap(), 1);

   let unbl = env.set_mm_blacklist_execute(mm_program_id(), false);
   assert!(unbl.program_result.is_ok(), "set_mm_blacklist(0) {:?}", unbl);
   let info = env.get_account(&crate::common::mm_info_pda()).expect("mm_info");
   assert_eq!(MmInfoHeader::read_blacklisted(&info.data).unwrap(), 0);

   let bl = env.set_mm_blacklist_execute(mm_program_id(), true);
   assert!(bl.program_result.is_ok(), "set_mm_blacklist(1) {:?}", bl);
   let info = env.get_account(&crate::common::mm_info_pda()).expect("mm_info");
   assert_eq!(MmInfoHeader::read_blacklisted(&info.data).unwrap(), 1);
}

#[test]
fn create_mm_auth_migrates_legacy_rfq_and_vaults() {
   use spamm_aggregator::state::{
      other::MM_ENCUMBRANCE_PDA_LEN, MmInfo, RfqRegisterLine, LEGACY_RFQ_REGISTER_HEADER_LEN,
      LEGACY_RFQ_REGISTER_LEN, MM_INFO_DISCRIMINATOR, RFQ_REGISTER_LINE_LEN,
   };
   let mut env = Env::new();
   env.bootstrap_default_mm_spread();

   let enc = env.get_account(&encumbrance_pda()).expect("enc");
   assert_eq!(enc.data.len(), MM_ENCUMBRANCE_PDA_LEN);

   // Simulate pre-migration state: remove mm_info and create a legacy ["rfq_register", mm_program] PDA with 1 salt.
   env.upsert(crate::common::mm_info_pda(), crate::common::system_owned_empty());

   let legacy_pk = crate::common::legacy_rfq_register_pda_for(&mm_program_id());
   let (_, legacy_bump) = Pubkey::find_program_address(
      &[b"rfq_register", mm_program_id().as_ref()],
      &crate::common::agg_program_id(),
   );
   let mut legacy_data = vec![0u8; LEGACY_RFQ_REGISTER_LEN];
   legacy_data[0] = MM_INFO_DISCRIMINATOR;
   legacy_data[1] = legacy_bump;
   let sample_line = RfqRegisterLine {
      expiry: 1_900_000_000,
      maker_salt: 42_424_242,
   };
   zeropod::write(
      &sample_line,
      &mut legacy_data
         [LEGACY_RFQ_REGISTER_HEADER_LEN..LEGACY_RFQ_REGISTER_HEADER_LEN + RFQ_REGISTER_LINE_LEN],
   )
   .unwrap();
   env.upsert(
      legacy_pk,
      solana_account::Account {
         lamports: 10_000_000,
         data: legacy_data,
         owner: crate::common::agg_program_id(),
         executable: false,
         rent_epoch: 0,
      },
   );

   let sys = mollusk_svm::program::keyed_account_for_system_program().0;
   let ix = env.agg_ix(
      253,
      vec![0],
      vec![
         AccountMeta::new(crate::common::admin(), true),
         AccountMeta::new_readonly(mm_program_id(), false),
         AccountMeta::new_readonly(crate::common::config_pda(), false),
         AccountMeta::new_readonly(mm_list_pda(), false),
         AccountMeta::new(crate::common::mm_info_pda(), false),
         AccountMeta::new(legacy_pk, false),
         AccountMeta::new_readonly(crate::common::rent_sysvar_pubkey(), false),
         AccountMeta::new_readonly(sys, false),
         AccountMeta::new_readonly(crate::common::mint_pubkey(), false),
         AccountMeta::new_readonly(encumbrance_pda(), false),
      ],
   );
   let r = env.run_ix(ix);
   assert!(r.program_result.is_ok(), "create_mm_auth {:?}", r);

   let info_acct = env.get_account(&crate::common::mm_info_pda()).expect("mm_info");
   let info = MmInfo::decode(&info_acct.data).expect("decode mm_info");
   assert_eq!(info.blacklisted, 0);
   assert_eq!(info.open_vaults, 1);
   assert_eq!(info.lines[0].expiry, 1_900_000_000);
   assert_eq!(info.lines[0].maker_salt, 42_424_242);

   let legacy_after = env.get_account(&legacy_pk);
   assert!(
      legacy_after.is_none() || legacy_after.unwrap().lamports == 0,
      "legacy rfq_register should be closed"
   );
}
