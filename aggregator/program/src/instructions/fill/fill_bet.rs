//! Loop over the MMs and get their quotes for the bet then fill the bet from best to worst
//! CPI into the fill_bet_quote function and update the outstanding liability amount for each MM and create the bet PDA
//!
//! Accounts: **12** then **9 × N** per MM (`N` = number of market makers).
//!
//! **(12)**
//! 0. `feepayer` (writable signer) — pays netting PDA rent if a fill inserts a new line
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
//! **Per MM (9 each)**
//! 0. `mm_program` (readonly)
//! 1. `mm_config_pda` (writable)
//! 2. `mm_event_state_pda` (writable on fill)
//! 3. `mm_market_data_pda` (writable on fill)
//! 4. `mm_encumbrance_pda` (writable)
//! 5. `mm_liability_token_account` (writable)
//! 6. `mm_token_account` (writable)
//! 7. `mm_netting_pda` (writable) — real netting PDA, or **system program** if no netting account exists;
//! 8. `mm_info_pda` (readonly) — aggregator `["mm_info", mm_program]` PDA; checked `!blacklisted` and signs fill CPI
//!
//! Data (after router discriminator in `lib.rs`), [`FillBetIxData`]:
//!   `bet_id: u64`,
//!   `market_id: MarketId`,
//!   `side: u8` — two-outcome: `0` home, `1` away; three-sided `mkt` 1 or 5: `0` home, `1` away, `2` draw,
//!   `amount: u64`,
//!   `min_odds_scaled: u32`,
//!   `event_state_sequence: u16`,
//!   `event_game_state: EventGameState`,

use core::mem::MaybeUninit;

use crate::{
   constants::MAX_NUMBER_OF_MMS,
   errors::SpammError,
   helpers::{
      boost_helpers::odds_in_boost_range,
      calc_potential_payout, calc_potential_profit, clock_unix_timestamp_u64, ensure_pda_unused,
      fill_helpers::{
         AuctionLiabilityRefund, compute_liability_shortfall, create_single_bet_account,
         parse_quote_return_for_mm, try_auction_liability_deposit,
      },
      freebet_helpers::{
         odds_in_freebet_range, require_freebet_operator_allowed, transfer_stake,
         verify_freebet_for_fill,
      },
      get_encumbrance, get_encumbrance_mode0, get_encumbrance_mode1, get_live_rollback_bucket_secs,
      get_portfolio_mode, get_token_account_balance,
      min_amount_for_decimals, reject_duplicate_mm_programs,
      require_positive_reserved_profit,
      verify_clock_sysvar, verify_config_pda, verify_event_state, verify_mint, verify_mm_config_pda,
      verify_mm_encumbrance_pda, verify_mm_info_pda, verify_mm_market_data_pda,
      verify_mm_program_executable, verify_netting_pda_or_placeholder,
      verify_rent_sysvar, verify_self_program, frontend_cpi_account, verify_signer,
      verify_system_program, verify_token_account, verify_token_program,
      verify_vault_liability_ata, verify_vault_mm_token_account,
   },
   state::{
      BET_ACCOUNT_DISCRIMINATOR, BetAccountHeader, BetFiller, BoostAccountData, ConfigPdaData,
      FILL_BET_QUOTE_IX_DISCRIMINATOR, FillBetIxData, FillBetQuoteIxData, FreebetAccountData,
      GET_QUOTE_IX_DISCRIMINATOR, GetQuoteIxData, MM_INFO_SEED, MMQuote, MmEncumbrancePdaData,
      PromoType,
      account_bet::{
         BetResult, NETTING_ROUTE_GROSS_ONLY, NETTING_ROUTE_MODE0_NETTED,
         NETTING_ROUTE_MODE1_STREAMING,
      },
      account_netting::{
         apply_fill_single_netting, preview_single_netting, try_apply_fill_single_netting,
      },
      account_portfolio::record_mode1_fill_single,
      event_id_wire_from_market_wire, is_mode0_enabled, is_mode1_enabled,
      validate_amount_over_min,
   },
};
use pinocchio::{
   address::address_eq,
   cpi::{invoke, invoke_signed, Seed, Signer},
   error::ProgramError,
   hint::unlikely,
   instruction::{InstructionAccount, InstructionView},
   AccountView, Address, ProgramResult,
};
use pinocchio_log::log;
use pinocchio_system::ID as SYSTEM_ID;
const MM_ACCOUNTS_PER_MM: usize = 9;

pub const FILL_BET_IX_DISCRIMINATOR: u8 = 10;

pub struct FillBetStake<'a> {
   pub token_account: &'a AccountView,
   pub authority: &'a AccountView,
   pub issuer_sign: Option<(u8, Address)>,
   pub promo_type: PromoType,
   pub promo_account: Address,
   pub freebet: Option<&'a FreebetAccountData>,
   pub boost: Option<&'a BoostAccountData>,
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
      log!("fill_bet: accounts mismatch");
      return Err(ProgramError::NotEnoughAccountKeys);
   };
   verify_self_program(aggregator_program)?;
   let parsed = FillBetIxData::decode(data)?;
   run_fill_bet(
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
pub(crate) fn run_fill_bet(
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
   parsed_data: FillBetIxData,
   stake: FillBetStake<'_>,
) -> ProgramResult {
   if mm_accounts.len() / MM_ACCOUNTS_PER_MM > MAX_NUMBER_OF_MMS {
      log!("fill_bet: too many mm accounts");
      return Err(ProgramError::NotEnoughAccountKeys);
   }
   reject_duplicate_mm_programs(mm_accounts, MM_ACCOUNTS_PER_MM)?;
   let number_of_mms = mm_accounts.len() / MM_ACCOUNTS_PER_MM;

   // -----ACCOUNT VERIFICATION-----
   verify_signer(feepayer)?;
   verify_signer(user)?;
   verify_token_program(token_program)?;
   verify_rent_sysvar(rent_sysvar)?;
   verify_system_program(system_program)?;
   let frontend_cpi = frontend_cpi_account(frontend, system_program);
   verify_clock_sysvar(clock_sysvar)?;
   verify_token_account(
      true,
      stake.token_account,
      stake.authority,
      mint,
      token_program,
      stake.issuer_sign.is_some(),
   )?;
   verify_config_pda(config_pda, true)?;
   ensure_pda_unused(bet_pda, "fill_bet")?;

   let bet_id = parsed_data.bet_id;
   let amount = parsed_data.amount;
   let min_odds_scaled = parsed_data.min_odds_scaled;
   let market_id = parsed_data.market_id;
   let decimals = verify_mint(mint, &market_id.mint)?;
   let min_fill = min_amount_for_decimals(decimals);
   validate_amount_over_min(amount, min_fill, "fill_bet")?;
   let side = parsed_data.side;
   let event_game_state = parsed_data.event_game_state;
   let event_state_sequence = parsed_data.event_state_sequence;

   let now = clock_unix_timestamp_u64(clock_sysvar)?;
   let rollback_deadline = if event_state_sequence < 2 {
      0
   } else {
      let bucket_secs = get_live_rollback_bucket_secs(config_pda)?;
      ConfigPdaData::compute_rollback_deadline(now, bucket_secs)
   };
   if let Some(fb) = stake.freebet {
      verify_freebet_for_fill(fb, user.address(), &market_id.mint, amount, 1, now)?;
      require_freebet_operator_allowed(fb, &market_id.operator)?;
   }

   let market_wire = market_id.as_bytes();
   let event_id_wire = event_id_wire_from_market_wire(&market_wire);

   let get_quote_ix_data = GetQuoteIxData {
      instruction_discriminator: GET_QUOTE_IX_DISCRIMINATOR,
      amount,
      odds_scaled: min_odds_scaled,
      market_id,
      side,
      event_game_state,
      event_state_sequence,
   };
   #[cfg(feature = "log")]
   log!(
      "fill_bet: get quote ix amount: {}",
      get_quote_ix_data.amount
   );
   #[cfg(feature = "log")]
   log!(
      "fill_bet: get quote ix odds scaled: {}",
      get_quote_ix_data.odds_scaled
   );
   let mut get_quote_ix_buf = [0u8; GetQuoteIxData::WIRE_LEN];
   get_quote_ix_data.write_wire(&mut get_quote_ix_buf)?;

   let mut mm_quotes = [const { MaybeUninit::<MMQuote>::uninit() }; MAX_NUMBER_OF_MMS];
   let mut valid_quote_count = 0usize;

   for i in 0..number_of_mms {
      let base = i * MM_ACCOUNTS_PER_MM;
      let mm_program_account = &mm_accounts[base];
      let mm_config_pda = &mm_accounts[base + 1];
      let mm_event_state_pda = &mm_accounts[base + 2];
      let mm_market_data_pda = &mm_accounts[base + 3];
      let mm_encumbrance_pda = &mm_accounts[base + 4];
      let mm_liability_token_account = &mm_accounts[base + 5];
      let mm_token_account = &mm_accounts[base + 6];
      let mm_netting_pda = &mm_accounts[base + 7];
      let mm_info_pda = &mm_accounts[base + 8];

      if verify_mm_program_executable(mm_program_account).is_err() {
         #[cfg(feature = "log")]
         log!("fill_bet: mm program not executable");
         continue;
      }

      let Ok(mm_info_bump) = verify_mm_info_pda(mm_info_pda, mm_program_account, true) else {
         #[cfg(feature = "log")]
         log!("fill_bet: invalid or blacklisted mm_info pda");
         continue;
      };

      if let Some(fb) = stake.freebet {
         if !fb.mm_allowed(mm_program_account.address()) {
            #[cfg(feature = "log")]
            log!("fill_bet: mm not on freebet allow list");
            continue;
         }
      }
      if let Some(b) = stake.boost {
         if !b.mm_allowed(mm_program_account.address()) {
            #[cfg(feature = "log")]
            log!("fill_bet: mm not on boost allow list");
            continue;
         }
      }

      let is_valid_mm_config_pda = verify_mm_config_pda(mm_config_pda, &mm_program_account);
      if !is_valid_mm_config_pda {
         #[cfg(feature = "log")]
         log!("fill_bet: invalid mm config pda");
         continue;
      }

      let is_valid_market_data_pda =
         verify_mm_market_data_pda(mm_market_data_pda, mm_program_account, &market_wire);
      if !is_valid_market_data_pda {
         #[cfg(feature = "log")]
         log!("fill_bet: invalid market data pda");
         continue;
      }

      let Some(encumbrance_pda_bump) =
         verify_mm_encumbrance_pda(mm_encumbrance_pda, &mm_program_account, mint.address())
      else {
         #[cfg(feature = "log")]
         log!("fill_bet: invalid encumbrance pda");
         continue;
      };

      let is_valid_mm_token_account = verify_vault_mm_token_account(
         false,
         &mm_token_account,
         &mm_config_pda,
         mm_encumbrance_pda,
         mint,
         token_program,
      )?;
      if !is_valid_mm_token_account {
         #[cfg(feature = "log")]
         log!("fill_bet: invalid mm token account");
         continue;
      }

      let is_valid_mm_liability_token_account = verify_vault_liability_ata(
         false,
         &mm_liability_token_account,
         mm_encumbrance_pda,
         mint,
         token_program,
      )?;
      if !is_valid_mm_liability_token_account {
         #[cfg(feature = "log")]
         log!("fill_bet: invalid mm liability token account");
         continue;
      }

      let is_valid_event_state = verify_event_state(
         mm_event_state_pda,
         mm_program_account,
         event_id_wire,
         &event_game_state,
         event_state_sequence,
      );
      if !is_valid_event_state {
         #[cfg(feature = "log")]
         log!("fill_bet: invalid event state");
         continue;
      }

      let Ok(portfolio_mode) = get_portfolio_mode(mm_encumbrance_pda) else {
         continue;
      };
      if !is_mode0_enabled(portfolio_mode)
         && !address_eq(mm_netting_pda.address(), &SYSTEM_ID)
      {
         #[cfg(feature = "log")]
         log!("fill_bet: Mode 1 vault cannot use Mode 0 netting pda");
         continue;
      }

      let is_valid_mm_netting_pda = verify_netting_pda_or_placeholder(
         mm_netting_pda,
         mm_program_account,
         event_id_wire,
         market_id.period,
         &market_id.operator,
         &market_id.mint,
      );
      if !is_valid_mm_netting_pda {
         #[cfg(feature = "log")]
         log!("fill_bet: invalid mm netting pda");
         continue;
      }

      let get_quote_ix_accounts = [
         InstructionAccount::new(user.address(), false, false),
         InstructionAccount::new(frontend_cpi.address(), false, false),
         InstructionAccount::new(clock_sysvar.address(), false, false),
         InstructionAccount::new(mm_market_data_pda.address(), false, false),
         InstructionAccount::new(mm_event_state_pda.address(), false, false),
         InstructionAccount::new(mm_config_pda.address(), false, false),
      ];
      let get_quote_ix = InstructionView {
         program_id: mm_program_account.address(),
         accounts: &get_quote_ix_accounts,
         data: &get_quote_ix_buf,
      };
      let Ok(()) = invoke(
         &get_quote_ix,
         &[
            user.as_ref(),
            frontend_cpi.as_ref(),
            clock_sysvar.as_ref(),
            mm_market_data_pda.as_ref(),
            mm_event_state_pda.as_ref(),
            mm_config_pda.as_ref(),
         ],
      ) else {
         #[cfg(feature = "log")]
         log!("fill_bet: failed to invoke get quote ix");
         continue;
      };

      let mut max_amount = 0;
      let mut odds_scaled = 0;
      if let Some(parsed) = parse_quote_return_for_mm(mm_program_account) {
         (max_amount, odds_scaled) = parsed;
      }

      #[cfg(feature = "log")]
      log!(
         "fill_bet: max_amount: {}, odds_scaled: {}",
         max_amount,
         odds_scaled
      );

      if max_amount == 0 {
         continue;
      }

      if odds_scaled < min_odds_scaled {
         continue;
      }
      if let Some(fb) = stake.freebet {
         if !odds_in_freebet_range(odds_scaled, fb) {
            #[cfg(feature = "log")]
            log!("fill_bet: freebet odds out of range");
            continue;
         }
      }
      if let Some(b) = stake.boost {
         if !odds_in_boost_range(odds_scaled, b) {
            #[cfg(feature = "log")]
            log!("fill_bet: boost odds out of range");
            continue;
         }
      }

      mm_quotes[valid_quote_count].write(MMQuote {
         max_amount,
         odds_scaled,
         mm_address: mm_program_account.address(),
         mm_token_account,
         netting_pda_index: base + 7,
         mm_config_pda,
         mm_market_data_pda,
         mm_event_state_pda,
         encumbrance_pda_index: base + 4,
         encumbrance_pda_bump,
         mm_liability_token_account,
         mm_info_pda,
         mm_info_bump,
      });
      valid_quote_count += 1;
   }

   // SAFETY: the first `valid_quote_count` `MaybeUninit` slots were `write`n in the loop above.
   let valid_quotes = unsafe {
      core::slice::from_raw_parts_mut(mm_quotes.as_mut_ptr().cast::<MMQuote>(), valid_quote_count)
   };

   // Sort valid quotes best-odds first.
   for i in 1..valid_quotes.len() {
      let mut j = i;
      while j > 0 && valid_quotes[j].odds_scaled > valid_quotes[j - 1].odds_scaled {
         valid_quotes.swap(j, j - 1);
         j -= 1;
      }
   }

   // we now know that the quotes are sorted and valid so we can fill up the bet from the best to the worst

   let mut filled_amount: u64 = 0;
   let mut filled_payout: u64 = 0;
   let mut filler_count: usize = 0;
   let mut bet_fillers = [const { MaybeUninit::<BetFiller>::uninit() }; MAX_NUMBER_OF_MMS];
   for quote in valid_quotes.iter() {
      let remaining_amount = amount - filled_amount;
      #[cfg(feature = "log")]
      log!("fill_bet: remaining amount: {}", remaining_amount);
      if remaining_amount == 0 {
         #[cfg(feature = "log")]
         log!("fill_bet: remaining amount is 0, breaking out of loop");
         break;
      }
      let amount_to_fill = if quote.max_amount > remaining_amount {
         remaining_amount
      } else {
         quote.max_amount
      };
      if amount_to_fill < min_fill {
         continue;
      }

      #[cfg(feature = "log")]
      log!("fill_bet: amount to fill: {}", amount_to_fill);

      // amount_to_fill >= MIN_FILLER_AMOUNT; max_amount == 0 quotes are filtered earlier
      // and remaining_amount == 0 already broke out of the loop

      // check if the mm has the free liability to cover the bet
      let Ok(mm_liability_account_balance_before) =
         get_token_account_balance(quote.mm_liability_token_account)
      else {
         #[cfg(feature = "log")]
         log!("fill_bet: failed to get mm liability account balance before");
         continue;
      };

      let outstanding_liability = {
         let mm_encumbrance_pda = &mm_accounts[quote.encumbrance_pda_index];
         match get_encumbrance(mm_encumbrance_pda) {
            Ok(v) => v,
            Err(_) => {
               #[cfg(feature = "log")]
               log!("fill_bet: failed to get encumbrance");
               continue;
            }
         }
      };

      let Ok(gross_margin) = calc_potential_profit(amount_to_fill, quote.odds_scaled) else {
         #[cfg(feature = "log")]
         log!("fill_bet: failed to calc potential profit");
         continue;
      };
      if require_positive_reserved_profit(amount_to_fill, gross_margin).is_err() {
         #[cfg(feature = "log")]
         log!("fill_bet: zero reserved profit");
         continue;
      }

      let Some(gross_payout_u64) = amount_to_fill.checked_add(gross_margin) else {
         continue;
      };

      // Single-MM fills can mutate netting in one pass before CPI (atomic revert on failure);
      // multi-MM fills preview first so a soft-skipped MM never leaves dirty netting state.
      let single_pass_netting = valid_quote_count == 1;
      let netting_delta: Option<u64> = {
         let mm_netting_pda = &mut mm_accounts[quote.netting_pda_index];
         if address_eq(mm_netting_pda.address(), &SYSTEM_ID) {
            None
         } else if single_pass_netting {
            try_apply_fill_single_netting(
               mm_netting_pda,
               &market_id,
               side,
               amount_to_fill,
               gross_margin,
               rollback_deadline != 0,
               feepayer,
               rent_sysvar,
            )?
         } else {
            preview_single_netting(
               mm_netting_pda,
               &market_id,
               side,
               amount_to_fill,
               gross_margin,
               rollback_deadline != 0,
            )
         }
      };
      let portfolio_mode = get_portfolio_mode(&mm_accounts[quote.encumbrance_pda_index])?;
      let netting_route = if netting_delta.is_some() {
         NETTING_ROUTE_MODE0_NETTED
      } else if is_mode1_enabled(portfolio_mode) {
         NETTING_ROUTE_MODE1_STREAMING
      } else {
         NETTING_ROUTE_GROSS_ONLY
      };
      let delta = netting_delta.unwrap_or(gross_payout_u64);

      let Some(effective_liab_bal) = mm_liability_account_balance_before.checked_add(amount_to_fill) else {
         continue;
      };
      let Ok((amount_to_send, _new_total_enc)) = compute_liability_shortfall(
         effective_liab_bal,
         outstanding_liability,
         delta,
      ) else {
         continue;
      };

      if amount_to_send > 0 {
         let Ok(mm_tok_bal) = get_token_account_balance(quote.mm_token_account) else {
            continue;
         };
         if mm_tok_bal < amount_to_send {
            #[cfg(feature = "log")]
            log!("fill_bet: mm token balance below amount_to_send, skipping");
            continue;
         }
      }

      let fill_bet_quote_ix_data = FillBetQuoteIxData {
         instruction_discriminator: FILL_BET_QUOTE_IX_DISCRIMINATOR,
         side,
         event_state_sequence,
         amount_to_fill,
         odds_scaled: quote.odds_scaled,
         market_id,
         event_game_state,
         amount_to_send,
      };
      let mut fill_bet_quote_ix_buf = [0u8; FillBetQuoteIxData::WIRE_LEN];
      let Ok(()) = fill_bet_quote_ix_data.write_wire(&mut fill_bet_quote_ix_buf) else {
         continue;
      };

      let fill_bet_quote_ix_account_metas = [
         InstructionAccount::new(user.address(), false, false),
         InstructionAccount::new(quote.mm_info_pda.address(), false, true),
         InstructionAccount::new(quote.mm_market_data_pda.address(), true, false),
         InstructionAccount::new(quote.mm_event_state_pda.address(), true, false),
         InstructionAccount::new(quote.mm_config_pda.address(), true, false),
         InstructionAccount::new(quote.mm_token_account.address(), true, false),
         InstructionAccount::new(quote.mm_liability_token_account.address(), true, false),
         InstructionAccount::new(mint.address(), false, false),
         InstructionAccount::new(token_program.address(), false, false),
      ];

      let fill_bet_quote_invoke_accounts = [
         user.as_ref(),
         quote.mm_info_pda.as_ref(),
         quote.mm_market_data_pda.as_ref(),
         quote.mm_event_state_pda.as_ref(),
         quote.mm_config_pda.as_ref(),
         quote.mm_token_account.as_ref(),
         quote.mm_liability_token_account.as_ref(),
         mint.as_ref(),
         token_program.as_ref(),
      ];

      let fill_bet_quote_ix = InstructionView {
         program_id: quote.mm_address,
         accounts: &fill_bet_quote_ix_account_metas,
         data: &fill_bet_quote_ix_buf,
      };

      let mm_info_bump_seed = [quote.mm_info_bump];
      let seeds = [
         Seed::from(MM_INFO_SEED),
         Seed::from(quote.mm_address.as_ref()),
         Seed::from(&mm_info_bump_seed),
      ];
      if invoke_signed(
         &fill_bet_quote_ix,
         &fill_bet_quote_invoke_accounts,
         &[Signer::from(&seeds)],
      )
      .is_err()
      {
         #[cfg(feature = "log")]
         log!("fill_bet: mm fill CPI failed, skipping");
         continue;
      }

      if !try_auction_liability_deposit(
         quote.mm_liability_token_account,
         mm_liability_account_balance_before,
         amount_to_send,
         AuctionLiabilityRefund {
            mm_encumbrance_pda: &mut mm_accounts[quote.encumbrance_pda_index],
            encumbrance_bump: quote.encumbrance_pda_bump,
            mm_address: quote.mm_address,
            mint: mint.address(),
            mm_liability: quote.mm_liability_token_account,
            mm_token: quote.mm_token_account,
         },
      ) {
         #[cfg(feature = "log")]
         log!("fill_bet: mm deposit mismatch, skipping");
         continue;
      }

      transfer_stake(
         stake.token_account,
         quote.mm_liability_token_account,
         stake.authority,
         amount_to_fill,
         stake.issuer_sign,
      )?;

      filled_amount = match filled_amount.checked_add(amount_to_fill) {
         Some(v) => v,
         None => {
            log!("fill_bet: filled_amount overflow after deposit");
            return Err(ProgramError::ArithmeticOverflow);
         }
      };

      let Ok(addl_payout) = calc_potential_payout(amount_to_fill, quote.odds_scaled) else {
         log!("fill_bet: payout overflow after deposit");
         return Err(ProgramError::ArithmeticOverflow);
      };

      filled_payout = match filled_payout.checked_add(addl_payout) {
         Some(v) => v,
         None => {
            log!("fill_bet: filled_payout overflow after deposit");
            return Err(ProgramError::ArithmeticOverflow);
         }
      };

      if netting_route == NETTING_ROUTE_MODE0_NETTED && !single_pass_netting {
         // Deposit already confirmed. Resize (if inserting a new cut) and write netting;
         // fail the tx atomically rather than swallowing netting and freezing settle.
         apply_fill_single_netting(
            &mut mm_accounts[quote.netting_pda_index],
            &market_id,
            side,
            amount_to_fill,
            gross_margin,
            rollback_deadline != 0,
            feepayer,
            rent_sysvar,
         )?;
      }

      let enc_pda = &mut mm_accounts[quote.encumbrance_pda_index];
      let mode1_fill_seq = if netting_route == NETTING_ROUTE_MODE1_STREAMING {
         let next_enc_mode1 = get_encumbrance_mode1(enc_pda)?
            .checked_add(delta)
            .ok_or(ProgramError::ArithmeticOverflow)?;
         record_mode1_fill_single(
            config_pda,
            enc_pda,
            next_enc_mode1,
            &market_id,
            side,
            rollback_deadline,
            amount_to_fill,
            gross_margin,
         )?
      } else {
         let next_enc_mode0 = get_encumbrance_mode0(enc_pda)?
            .checked_add(delta)
            .ok_or(ProgramError::ArithmeticOverflow)?;
         let mut enc_data = enc_pda.try_borrow_mut()?;
         MmEncumbrancePdaData::write_encumbrance_mode0(enc_data.as_mut(), next_enc_mode0)?;
         0
      };

      bet_fillers[filler_count].write(BetFiller {
         mm_address: *quote.mm_address,
         amount: amount_to_fill,
         reserved_profit: gross_margin,
         odds_scaled: quote.odds_scaled,
         netting_route,
         mode1_fill_seq,
      });
      filler_count += 1;
   }

   if unlikely(filled_amount == 0) {
      log!("fill_bet: no quotes were filled");
      return Err(SpammError::NoQuotesAvailable.into());
   }
   if filled_amount != amount {
      if stake.freebet.is_some() {
         log!("fill_bet: freebet not fully filled");
         return Err(SpammError::FreebetAmountMismatch.into());
      }
      if stake.promo_type == PromoType::Boost {
         log!("fill_bet: boost not fully filled");
         return Err(SpammError::BoostAmountMismatch.into());
      }
   }

   let live_fillers = unsafe {
      core::slice::from_raw_parts(bet_fillers.as_ptr().cast::<BetFiller>(), filler_count)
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
      amount: filled_amount,
      payout: filled_payout,
      timestamp: now,
      rollback_deadline,
      mode0_live_cranked: false,
      promo_type: stake.promo_type,
      promo_account: stake.promo_account,
      event_state_sequence,
      event_game_state,
      result: BetResult::Pending,
      num_fillers: filler_count as u8,
      has_live_escrow: false,
   };
   create_single_bet_account(
      feepayer,
      user,
      bet_pda,
      rent_sysvar,
      &header,
      live_fillers,
      "fill_bet",
   )?;

   Ok(())
}
