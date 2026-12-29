//! Signed-quote RFQ fill for a single bet (one MM).
//!
//! Accounts: **12** fixed + **9** MM.
//!
//! **Fixed (12)**
//! 0. `feepayer` (writable signer)
//! 1. `frontend` (readonly; any account)
//! 2. `user` (readonly signer)
//! 3. `user_ata` (writable)
//! 4. `bet_pda` (writable)
//! 5. `config_pda` (readonly)
//! 6. `aggregator_program` (readonly) — self-CPI target for Mode 1 `emit_mode1_log`
//! 7. `mint` (readonly)
//! 8. `token_program` (readonly)
//! 9. `rent_sysvar` (readonly)
//! 10. `system_program` (readonly)
//! 11. `clock_sysvar` (readonly)
//!
//! **MM (9)**
//! 0. `mm_program` (readonly)
//! 1. `mm_config_pda` (writable)
//! 2. `mm_event_state_pda` (writable)
//! 3. `mm_market_data_pda` (writable)
//! 4. `mm_encumbrance_pda` (writable)
//! 5. `mm_liability_token_account` (writable)
//! 6. `mm_token_account` (writable)
//! 7. `mm_netting_pda` (writable) — netting PDA or system program
//! 8. `mm_info_pda` (writable)
//!
//! Data: [`FillRfqBetIxData`] + ed25519 signature.

use pinocchio::{
   AccountView, Address, ProgramResult, address::address_eq, cpi::{Seed, Signer, invoke_signed},
   error::ProgramError, hint::unlikely,
   instruction::{InstructionAccount, InstructionView},
};
use pinocchio_log::log;
use pinocchio_system::ID as SYSTEM_ID;

use crate::{
   errors::SpammError,
   helpers::{
      calc_potential_payout, calc_potential_profit, clock_unix_timestamp_u64, ensure_pda_unused,
      fill_helpers::{
         compute_liability_shortfall, create_single_bet_account, require_exact_token_increase,
      },
      freebet_helpers::{
         odds_in_freebet_range, require_freebet_mm_allowed, require_freebet_operator_allowed,
         transfer_stake, verify_freebet_for_fill,
      },
      get_encumbrance, get_encumbrance_mode0, get_encumbrance_mode1, get_live_rollback_bucket_secs,
      get_portfolio_mode,
      get_token_account_balance, min_amount_for_decimals, require_positive_reserved_profit,
      verify_clock_sysvar, verify_config_pda, verify_event_state,
      verify_event_state_or_placeholder, verify_mint, verify_mm_config_pda,
      verify_mm_encumbrance_pda, verify_mm_info_pda, verify_mm_market_data_pda,
      verify_mm_market_data_pda_or_placeholder,
      verify_mm_program_executable, verify_netting_pda_or_placeholder, verify_rent_sysvar,
      verify_self_program, frontend_cpi_account, verify_signer, verify_system_program,
      verify_token_account, verify_token_program, verify_vault_liability_ata,
      verify_vault_mm_token_account,
   },
   instructions::fill::fill_bet::FillBetStake,
   rfq_verify::verify_rfq_ed25519_signature,
   state::{
      BET_ACCOUNT_DISCRIMINATOR, BetAccountHeader, BetFiller, ConfigPdaData,
      FILL_BET_RFQ_IX_DISCRIMINATOR, FillRfqBetIxData, FillRfqIxData, MM_INFO_SEED,
      MmAccountConfig, MmEncumbrancePdaData,
      PromoType,
      account_bet::{
         BetResult, NETTING_ROUTE_GROSS_ONLY, NETTING_ROUTE_MODE0_NETTED,
         NETTING_ROUTE_MODE1_STREAMING,
      },
      account_mm_info::consume_rfq_maker_salt,
      account_netting::try_apply_fill_single_netting,
      account_portfolio::record_mode1_fill_single,
      build_rfq_bet_message, is_mode0_enabled, is_mode1_enabled,
      rfq_message::RFQ_BET_MESSAGE_LEN, validate_amount_over_min,
   },
};

pub const FILL_RFQ_BET_IX_DISCRIMINATOR: u8 = 12;

#[inline(never)]
fn verify_rfq_bet_ed25519(
   user: &Address,
   mm_program: &Address,
   mm_config_pda: &AccountView,
   parsed: &FillRfqBetIxData,
   signature: &[u8; 64],
) -> Result<bool, ProgramError> {
   let (rfq_signer, allow_rfq_without_pdas) =
      MmAccountConfig::read_rfq_config(mm_config_pda.try_borrow()?.as_ref())?;
   let mut message = [0u8; RFQ_BET_MESSAGE_LEN];
   build_rfq_bet_message(
      &mut message,
      user,
      parsed.bet_id,
      &parsed.market_id,
      &parsed.event_game_state,
      parsed.event_state_sequence,
      parsed.side,
      parsed.max_stake,
      parsed.odds_scaled,
      parsed.offer_expiry,
      parsed.maker_salt,
      mm_program,
   )?;
   verify_rfq_ed25519_signature(&rfq_signer, signature, &message)?;
   Ok(allow_rfq_without_pdas)
}

#[inline(never)]
pub fn process(accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
   let [
      feepayer,
      frontend,
      user,
      user_ata,
      bet_pda,
      config_pda,
      aggregator_program,
      mint,
      token_program,
      rent_sysvar,
      system_program,
      clock_sysvar,
      mm_accounts @ ..,
   ] = accounts else {
      log!("fill_rfq_bet: accounts mismatch");
      return Err(ProgramError::NotEnoughAccountKeys);
   };
   verify_self_program(aggregator_program)?;
   let (parsed, signature) = FillRfqBetIxData::decode_with_signature(data)?;
   run_fill_rfq_bet(
      feepayer,
      frontend,
      user,
      bet_pda,
      config_pda,
      mint,
      token_program,
      rent_sysvar,
      system_program,
      clock_sysvar,
      mm_accounts,
      parsed,
      signature,
      FillBetStake {
         token_account: user_ata,
         authority: user,
         issuer_sign: None,
         promo_type: PromoType::None,
         promo_account: Address::default(),
         freebet: None,
         boost: None,
      },
   )
}

#[inline(never)]
pub(crate) fn run_fill_rfq_bet(
   feepayer: &AccountView,
   frontend: &AccountView,
   user: &AccountView,
   bet_pda: &mut AccountView,
   config_pda: &AccountView,
   mint: &AccountView,
   token_program: &AccountView,
   rent_sysvar: &AccountView,
   system_program: &AccountView,
   clock_sysvar: &AccountView,
   mm_accounts: &mut [AccountView],
   parsed: FillRfqBetIxData,
   signature: [u8; 64],
   stake: FillBetStake<'_>,
) -> ProgramResult {
   let [
      mm_program_account,
      mm_config_pda,
      mm_event_state_pda,
      mm_market_data_pda,
      mm_encumbrance_pda,
      mm_liability_token_account,
      mm_token_account,
      mm_netting_pda,
      mm_info_pda,
   ] = mm_accounts else {
      log!("fill_rfq_bet: accounts mismatch");
      return Err(ProgramError::NotEnoughAccountKeys);
   };

   verify_signer(&feepayer)?;
   verify_signer(&user)?;
   verify_token_program(token_program)?;
   verify_rent_sysvar(rent_sysvar)?;
   verify_system_program(system_program)?;
   let frontend_cpi = frontend_cpi_account(frontend, system_program);
   verify_clock_sysvar(clock_sysvar)?;
   verify_token_account(true, stake.token_account, stake.authority, mint, token_program, stake.issuer_sign.is_some())?;
   verify_config_pda(config_pda, true)?;
   ensure_pda_unused(bet_pda, "fill_rfq_bet")?;

   let bet_id = parsed.bet_id;
   let amount = parsed.amount;
   let market_id = parsed.market_id;
   let decimals = verify_mint(mint, &market_id.mint)?;
   let min_stake = min_amount_for_decimals(decimals);
   validate_amount_over_min(amount, min_stake, "fill_rfq_bet")?;
   let side = parsed.side;
   let event_game_state = parsed.event_game_state;
   let event_state_sequence = parsed.event_state_sequence;
   let odds_scaled = parsed.odds_scaled;

   let now = clock_unix_timestamp_u64(clock_sysvar)?;
   if unlikely(now > parsed.offer_expiry) {
      log!("fill_rfq_bet: quote expired");
      return Err(SpammError::QuoteExpired.into());
   }
   let rollback_deadline = if event_state_sequence < 2 {
      0
   } else {
      let bucket_secs = get_live_rollback_bucket_secs(config_pda)?;
      ConfigPdaData::compute_rollback_deadline(now, bucket_secs)
   };

   verify_mm_program_executable(mm_program_account)?;
   let mm_address = *mm_program_account.address();

   if let Some(fb) = stake.freebet {
      verify_freebet_for_fill(fb, user.address(), &market_id.mint, amount, 1, now)?;
      require_freebet_mm_allowed(fb, &mm_address)?;
      require_freebet_operator_allowed(fb, &market_id.operator)?;
      if !odds_in_freebet_range(odds_scaled, fb) {
         return Err(SpammError::FreebetOddsOutOfRange.into());
      }
   }

   if unlikely(!verify_mm_config_pda(mm_config_pda, mm_program_account)) {
      log!("fill_rfq_bet: invalid mm config pda");
      return Err(SpammError::MmNotRegistered.into());
   }
   let mm_info_bump = verify_mm_info_pda(mm_info_pda, mm_program_account, true)?;

   let allow_rfq_without_pdas = verify_rfq_bet_ed25519(
      user.address(),
      mm_program_account.address(),
      mm_config_pda,
      &parsed,
      &signature,
   )?;
   consume_rfq_maker_salt(
      mm_info_pda,
      now,
      parsed.offer_expiry,
      parsed.maker_salt,
   )?;

   let market_valid = if allow_rfq_without_pdas {
      verify_mm_market_data_pda_or_placeholder(
         mm_market_data_pda,
         mm_program_account,
         &market_id.as_bytes(),
      )
   } else {
      verify_mm_market_data_pda(
         mm_market_data_pda,
         mm_program_account,
         &market_id.as_bytes(),
      )
   };
   if unlikely(!market_valid) {
      log!("fill_rfq_bet: invalid market data pda");
      return Err(ProgramError::InvalidAccountData);
   }

   let event_valid = if allow_rfq_without_pdas {
      verify_event_state_or_placeholder(
         mm_event_state_pda,
         mm_program_account,
         &market_id.event_id.as_wire_bytes(),
      )
   } else {
      verify_event_state(
         mm_event_state_pda,
         mm_program_account,
         &market_id.event_id.as_wire_bytes(),
         &event_game_state,
         event_state_sequence,
      )
   };
   if unlikely(!event_valid) {
      log!("fill_rfq_bet: invalid event state");
      return Err(ProgramError::InvalidAccountData);
   }

   if verify_mm_encumbrance_pda(mm_encumbrance_pda, mm_program_account, mint.address()).is_none() {
      log!("fill_rfq_bet: invalid encumbrance pda");
      return Err(ProgramError::InvalidAccountData);
   }

   if unlikely(!verify_vault_mm_token_account(
      false,
      mm_token_account,
      mm_config_pda,
      mm_encumbrance_pda,
      mint,
      token_program,
   )?) {
      log!("fill_rfq_bet: invalid mm token account");
      return Err(ProgramError::InvalidAccountData);
   }

   if unlikely(!verify_vault_liability_ata(
      false,
      mm_liability_token_account,
      mm_encumbrance_pda,
      mint,
      token_program,
   )?) {
      log!("fill_rfq_bet: invalid mm liability token account");
      return Err(ProgramError::InvalidAccountData);
   }

   let portfolio_mode = get_portfolio_mode(mm_encumbrance_pda)?;
   if !is_mode0_enabled(portfolio_mode)
      && !address_eq(mm_netting_pda.address(), &SYSTEM_ID)
   {
      log!("fill_rfq_bet: Mode 1 vault cannot use Mode 0 netting pda");
      return Err(SpammError::PortfolioModeMismatch.into());
   }

   if unlikely(!verify_netting_pda_or_placeholder(
      mm_netting_pda,
      mm_program_account,
      &market_id.event_id.as_wire_bytes(),
      market_id.period,
      &market_id.operator,
      &market_id.mint,
   )) {
      log!("fill_rfq_bet: invalid netting pda");
      return Err(ProgramError::InvalidAccountData);
   }

   let Ok(mm_liability_account_balance_before) = get_token_account_balance(mm_liability_token_account) else {
      log!("fill_rfq_bet: failed to read liability balance");
      return Err(ProgramError::InvalidAccountData);
   };

   let Ok(outstanding_liability) = get_encumbrance(mm_encumbrance_pda) else {
      log!("fill_rfq_bet: failed to read encumbrance");
      return Err(ProgramError::InvalidAccountData);
   };

   let Ok(gross_margin) = calc_potential_profit(amount, odds_scaled) else {
      log!("fill_rfq_bet: failed to calc potential profit");
      return Err(ProgramError::InvalidInstructionData);
   };
   require_positive_reserved_profit(amount, gross_margin)?;

   let gross_payout_u64 = amount
      .checked_add(gross_margin)
      .ok_or(ProgramError::ArithmeticOverflow)?;
   let netting_delta: Option<u64> = if !address_eq(mm_netting_pda.address(), &SYSTEM_ID) {
      try_apply_fill_single_netting(
         mm_netting_pda,
         &market_id,
         side,
         amount,
         gross_margin,
         rollback_deadline != 0,
         feepayer,
         rent_sysvar,
      )?
   } else {
      None
   };
   let netting_route = if netting_delta.is_some() {
      NETTING_ROUTE_MODE0_NETTED
   } else if is_mode1_enabled(portfolio_mode) {
      NETTING_ROUTE_MODE1_STREAMING
   } else {
      NETTING_ROUTE_GROSS_ONLY
   };
   let delta = netting_delta.unwrap_or(gross_payout_u64);

   let effective_liab_bal = mm_liability_account_balance_before
      .checked_add(amount)
      .ok_or(ProgramError::ArithmeticOverflow)?;
   let (amount_to_send, _new_total_enc) = compute_liability_shortfall(
      effective_liab_bal,
      outstanding_liability,
      delta,
   )?;

   let fill_ix_data = FillRfqIxData {
      instruction_discriminator: FILL_BET_RFQ_IX_DISCRIMINATOR,
      amount_to_send,
   };
   let mut fill_ix_buf = [0u8; FillRfqIxData::WIRE_LEN];
   fill_ix_data.write_wire(&mut fill_ix_buf)?;

   let market_writable = if allow_rfq_without_pdas {
      !address_eq(mm_market_data_pda.address(), &SYSTEM_ID) && mm_market_data_pda.is_writable()
   } else {
      true
   };
   let event_writable = if allow_rfq_without_pdas {
      !address_eq(mm_event_state_pda.address(), &SYSTEM_ID) && mm_event_state_pda.is_writable()
   } else {
      true
   };
   let fill_rfq_ix_account_metas = [
      InstructionAccount::new(user.address(), false, false),
      InstructionAccount::new(frontend_cpi.address(), false, false),
      InstructionAccount::new(mm_info_pda.address(), false, true),
      InstructionAccount::new(mm_market_data_pda.address(), market_writable, false),
      InstructionAccount::new(mm_event_state_pda.address(), event_writable, false),
      InstructionAccount::new(mm_config_pda.address(), true, false),
      InstructionAccount::new(mm_token_account.address(), true, false),
      InstructionAccount::new(mm_liability_token_account.address(), true, false),
      InstructionAccount::new(mint.address(), false, false),
      InstructionAccount::new(token_program.address(), false, false),
   ];
   let fill_rfq_invoke_accounts = [
      user.as_ref(),
      frontend_cpi.as_ref(),
      mm_info_pda.as_ref(),
      mm_market_data_pda.as_ref(),
      mm_event_state_pda.as_ref(),
      mm_config_pda.as_ref(),
      mm_token_account.as_ref(),
      mm_liability_token_account.as_ref(),
      mint.as_ref(),
      token_program.as_ref(),
   ];
   let mm_info_bump_seed = [mm_info_bump];
   let seeds = [
      Seed::from(MM_INFO_SEED),
      Seed::from(mm_program_account.address().as_ref()),
      Seed::from(&mm_info_bump_seed),
   ];
   invoke_signed(
      &InstructionView {
         program_id: mm_program_account.address(),
         accounts: &fill_rfq_ix_account_metas,
         data: &fill_ix_buf,
      },
      &fill_rfq_invoke_accounts,
      &[Signer::from(&seeds)],
   )?;

   require_exact_token_increase(
      mm_liability_token_account,
      mm_liability_account_balance_before,
      amount_to_send,
   )?;

   transfer_stake(
      stake.token_account,
      mm_liability_token_account,
      stake.authority,
      amount,
      stake.issuer_sign,
   )?;

   let mode1_fill_seq = if netting_route == NETTING_ROUTE_MODE1_STREAMING {
      let next_enc_mode1 = get_encumbrance_mode1(mm_encumbrance_pda)?
         .checked_add(delta)
         .ok_or(ProgramError::ArithmeticOverflow)?;
      record_mode1_fill_single(
         config_pda,
         mm_encumbrance_pda,
         next_enc_mode1,
         &market_id,
         side,
         rollback_deadline,
         amount,
         gross_margin,
      )?
   } else {
      let next_enc_mode0 = get_encumbrance_mode0(mm_encumbrance_pda)?
         .checked_add(delta)
         .ok_or(ProgramError::ArithmeticOverflow)?;
      let mut enc_data = mm_encumbrance_pda.try_borrow_mut()?;
      MmEncumbrancePdaData::write_encumbrance_mode0(enc_data.as_mut(), next_enc_mode0)?;
      0
   };

   let filled_payout = calc_potential_payout(amount, odds_scaled)?;

   let filler = BetFiller {
      mm_address,
      amount,
      reserved_profit: gross_margin,
      odds_scaled,
      netting_route,
      mode1_fill_seq,
   };
   let header = BetAccountHeader {
      discriminator: BET_ACCOUNT_DISCRIMINATOR,
      bump: 0,
      owner: *user.address(),
      frontend: *frontend.address(),
      feepayer: *feepayer.address(),
      bet_id,
      market_id,
      side,
      amount,
      payout: filled_payout,
      timestamp: now,
      promo_type: stake.promo_type,
      promo_account: stake.promo_account,
      event_state_sequence,
      event_game_state,
      result: BetResult::Pending,
      num_fillers: 1,
      rollback_deadline,
      mode0_live_cranked: false,
      has_live_escrow: false,
   };
   create_single_bet_account(
      feepayer,
      user,
      bet_pda,
      rent_sysvar,
      &header,
      core::slice::from_ref(&filler),
      "fill_rfq_bet",
   )?;

   Ok(())
}

