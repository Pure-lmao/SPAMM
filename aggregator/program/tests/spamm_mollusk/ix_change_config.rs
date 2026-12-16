//! `change_config_status` tests.
use solana_instruction::AccountMeta;
use solana_program_error::ProgramError;
use solana_sdk_ids::system_program;
use spamm_aggregator::constants::{
   MAX_LIVE_CASHOUT_DELAY, MAX_LIVE_ROLLBACK_BUCKET_SECS,
};
use spamm_aggregator::instructions::{
   MESSAGE_IX_DISCRIMINATOR, SET_LIVE_CASHOUT_DELAY_IX_DISCRIMINATOR,
   SET_LIVE_ROLLBACK_BUCKET_SECS_IX_DISCRIMINATOR,
};
use spamm_aggregator::state::ConfigPdaData;

use crate::common::{
   admin, assert_ok_record_cu, assert_program_err, config_pda, read_config_authority_status,
   record_cu_success, wrong_signer, Env,
};

#[test]
fn change_config_pause_toggle() {
   let mut env = Env::new();
   env.bootstrap_agg_only();
   // Measure active transition after an explicit pause (bootstrap already active).
   let ix_pause_first = env.agg_ix(
      1,
      vec![0u8],
      vec![
         AccountMeta::new(admin(), true),
         AccountMeta::new(config_pda(), false),
         AccountMeta::new_readonly(system_program::ID, false),
      ],
   );
   assert!(env.run_ix(ix_pause_first).program_result.is_ok());
   assert_eq!(read_config_authority_status(&env, &config_pda()).1, 0u8);

   let ix_act = env.agg_ix(
      1,
      vec![1],
      vec![
         AccountMeta::new(admin(), true),
         AccountMeta::new(config_pda(), false),
         AccountMeta::new_readonly(system_program::ID, false),
      ],
   );
   let r = env.run_ix(ix_act);
   assert!(r.program_result.is_ok());
   assert_eq!(read_config_authority_status(&env, &config_pda()).1, 1u8);
   record_cu_success("change_config_status/active", &r);

   let ix_paused = env.agg_ix(
      1,
      vec![0],
      vec![
         AccountMeta::new(admin(), true),
         AccountMeta::new(config_pda(), false),
         AccountMeta::new_readonly(system_program::ID, false),
      ],
   );
   let r2 = env.run_ix(ix_paused);
   assert!(r2.program_result.is_ok());
   assert_eq!(read_config_authority_status(&env, &config_pda()).1, 0u8);
   record_cu_success("change_config_status/paused", &r2);
}

#[test]
fn change_config_non_admin() {
   let mut env = Env::new();
   env.bootstrap_agg_only();
   let ix = env.agg_ix(
      1,
      vec![1],
      vec![
         AccountMeta::new(wrong_signer(), true),
         AccountMeta::new(config_pda(), false),
         AccountMeta::new_readonly(system_program::ID, false),
      ],
   );
   let r = env.run_ix(ix);
   assert_program_err(&r, ProgramError::IncorrectAuthority);
}

#[test]
fn change_config_bad_status_byte() {
   let mut env = Env::new();
   env.bootstrap_agg_only();
   let ix = env.agg_ix(
      1,
      vec![2],
      vec![
         AccountMeta::new(admin(), true),
         AccountMeta::new(config_pda(), false),
         AccountMeta::new_readonly(system_program::ID, false),
      ],
   );
   let r = env.run_ix(ix);
   assert_program_err(&r, ProgramError::InvalidInstructionData);
}

#[test]
fn change_config_wrong_data_len() {
   let mut env = Env::new();
   env.bootstrap_agg_only();
   let ix = env.agg_ix(
      1,
      vec![],
      vec![
         AccountMeta::new(admin(), true),
         AccountMeta::new(config_pda(), false),
         AccountMeta::new_readonly(system_program::ID, false),
      ],
   );
   let r = env.run_ix(ix);
   assert_program_err(&r, ProgramError::InvalidInstructionData);
}

#[test]
fn change_config_wrong_config_pda() {
   let mut env = Env::new();
   env.bootstrap_agg_only();
   let bad = solana_pubkey::Pubkey::new_from_array([0x77; 32]);
   env.upsert(bad, crate::common::system_owned_empty());
   let ix = env.agg_ix(
      1,
      vec![1],
      vec![
         AccountMeta::new(admin(), true),
         AccountMeta::new(bad, false),
         AccountMeta::new_readonly(system_program::ID, false),
      ],
   );
   let r = env.run_ix(ix);
   assert_program_err(&r, ProgramError::InvalidSeeds);
}

#[test]
fn set_live_cashout_delay_happy_and_errors() {
   let mut env = Env::new();
   env.bootstrap_agg_only();

   // Initialized to 0 by init_program
   let cfg = &env.accounts.iter().find(|(k, _)| *k == config_pda()).unwrap().1;
   assert_eq!(ConfigPdaData::read_live_cashout_delay(&cfg.data).unwrap(), 0);

   // Update to 15s
   let ix = env.agg_ix(
      SET_LIVE_CASHOUT_DELAY_IX_DISCRIMINATOR,
      15u32.to_le_bytes().to_vec(),
      vec![
         AccountMeta::new_readonly(admin(), true),
         AccountMeta::new(config_pda(), false),
         AccountMeta::new_readonly(system_program::ID, false),
      ],
   );
   let r = env.run_ix(ix);
   assert!(r.program_result.is_ok(), "{:?}", r);
   record_cu_success("set_live_cashout_delay", &r);
   let cfg = &env.accounts.iter().find(|(k, _)| *k == config_pda()).unwrap().1;
   assert_eq!(ConfigPdaData::read_live_cashout_delay(&cfg.data).unwrap(), 15);

   // Non-admin rejected
   let bad_auth = env.agg_ix(
      SET_LIVE_CASHOUT_DELAY_IX_DISCRIMINATOR,
      10u32.to_le_bytes().to_vec(),
      vec![
         AccountMeta::new_readonly(wrong_signer(), true),
         AccountMeta::new(config_pda(), false),
         AccountMeta::new_readonly(system_program::ID, false),
      ],
   );
   assert_program_err(&env.run_ix(bad_auth), ProgramError::IncorrectAuthority);

   // Over MAX_LIVE_CASHOUT_DELAY rejected
   let over_max = env.agg_ix(
      SET_LIVE_CASHOUT_DELAY_IX_DISCRIMINATOR,
      (MAX_LIVE_CASHOUT_DELAY + 1).to_le_bytes().to_vec(),
      vec![
         AccountMeta::new_readonly(admin(), true),
         AccountMeta::new(config_pda(), false),
         AccountMeta::new_readonly(system_program::ID, false),
      ],
   );
   assert_program_err(&env.run_ix(over_max), ProgramError::InvalidInstructionData);

   // Bad payload length rejected
   let bad_len = env.agg_ix(
      SET_LIVE_CASHOUT_DELAY_IX_DISCRIMINATOR,
      vec![1, 2],
      vec![
         AccountMeta::new_readonly(admin(), true),
         AccountMeta::new(config_pda(), false),
         AccountMeta::new_readonly(system_program::ID, false),
      ],
   );
   assert_program_err(&env.run_ix(bad_len), ProgramError::InvalidInstructionData);
}

#[test]
fn set_live_rollback_bucket_secs_happy_and_errors() {
   let mut env = Env::new();
   env.bootstrap_agg_only();

   let new_secs = MAX_LIVE_ROLLBACK_BUCKET_SECS.min(300);
   let ix = env.agg_ix(
      SET_LIVE_ROLLBACK_BUCKET_SECS_IX_DISCRIMINATOR,
      new_secs.to_le_bytes().to_vec(),
      vec![
         AccountMeta::new_readonly(admin(), true),
         AccountMeta::new(config_pda(), false),
         AccountMeta::new_readonly(system_program::ID, false),
      ],
   );
   let r = env.run_ix(ix);
   assert_ok_record_cu("set_live_rollback_bucket_secs", &r);
   let cfg = &env.accounts.iter().find(|(k, _)| *k == config_pda()).unwrap().1;
   assert_eq!(
      ConfigPdaData::read_live_rollback_bucket_secs(&cfg.data).unwrap(),
      new_secs
   );

   let bad_auth = env.agg_ix(
      SET_LIVE_ROLLBACK_BUCKET_SECS_IX_DISCRIMINATOR,
      10u32.to_le_bytes().to_vec(),
      vec![
         AccountMeta::new_readonly(wrong_signer(), true),
         AccountMeta::new(config_pda(), false),
         AccountMeta::new_readonly(system_program::ID, false),
      ],
   );
   assert_program_err(&env.run_ix(bad_auth), ProgramError::IncorrectAuthority);

   let over_max = env.agg_ix(
      SET_LIVE_ROLLBACK_BUCKET_SECS_IX_DISCRIMINATOR,
      (MAX_LIVE_ROLLBACK_BUCKET_SECS + 1).to_le_bytes().to_vec(),
      vec![
         AccountMeta::new_readonly(admin(), true),
         AccountMeta::new(config_pda(), false),
         AccountMeta::new_readonly(system_program::ID, false),
      ],
   );
   assert_program_err(&env.run_ix(over_max), ProgramError::InvalidInstructionData);

   let bad_len = env.agg_ix(
      SET_LIVE_ROLLBACK_BUCKET_SECS_IX_DISCRIMINATOR,
      vec![1, 2],
      vec![
         AccountMeta::new_readonly(admin(), true),
         AccountMeta::new(config_pda(), false),
         AccountMeta::new_readonly(system_program::ID, false),
      ],
   );
   assert_program_err(&env.run_ix(bad_len), ProgramError::InvalidInstructionData);
}

#[test]
fn message_signed_operator_success() {
   let mut env = Env::new();
   env.bootstrap_agg_only();
   let ix = env.agg_ix(
      MESSAGE_IX_DISCRIMINATOR,
      b"off-chain-index-marker".to_vec(),
      vec![AccountMeta::new_readonly(admin(), true)],
   );
   let r = env.run_ix(ix);
   assert_ok_record_cu("message", &r);

   let unsigned = env.agg_ix(
      MESSAGE_IX_DISCRIMINATOR,
      vec![],
      vec![AccountMeta::new_readonly(admin(), false)],
   );
   assert_program_err(&env.run_ix(unsigned), ProgramError::MissingRequiredSignature);
}
