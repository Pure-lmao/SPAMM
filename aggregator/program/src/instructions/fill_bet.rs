//! Loop over the MMs and get their quotes for the bet then fill the bet from best to worst
//! CPI into the fill_bet_quote function and update the outstanding liability amount for each MM and create the bet PDA
//!
//! Accounts: **13** then **10 × N** per MM (`N` = number of market makers).
//!
//! **(13)**
//! 0. `feepayer` (writable signer) — pays netting PDA rent if a fill inserts a new line
//! 1. `signal_signer` (readonly; outer signer unless system program)
//! 2. `user` (readonly signer)
//! 3. `user_ata` (writable)
//! 4. `bet_pda` (writable)
//! 5. `bet_ata` (writable)
//! 6. `config_pda` (readonly)
//! 7. `mint` (readonly)
//! 8. `token_program` (readonly)
//! 9. `associated_token_program` (readonly)
//! 10. `rent_sysvar` (readonly)
//! 11. `system_program` (readonly)
//! 12. `clock_sysvar` (readonly)
//!
//! **Per MM (10 each)**
//! 0. `mm_program` (readonly)
//! 1. `mm_config_pda` (writable)
//! 2. `mm_event_state_pda` (writable on fill)
//! 3. `mm_market_data_pda` (writable on fill)
//! 4. `mm_quote_buffer` (writable)
//! 5. `mm_encumbrance_pda` (writable)
//! 6. `mm_liability_token_account` (writable)
//! 7. `mm_token_account` (writable)
//! 8. `mm_netting_pda` (writable) — real netting PDA, or **system program** if no netting account exists;
//! 9. `mm_info_pda` (readonly) — aggregator `["mm_info", mm_program]` PDA; checked `!blacklisted` and signs fill CPI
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
      calc_potential_payout, calc_potential_profit, clock_unix_timestamp_u32, ensure_pda_unused,
      fill_helpers::{
         compute_liability_shortfall, create_single_bet_account, parse_quote_return_for_mm,
         try_auction_liability_deposit, AuctionLiabilityRefund,
      },
      freebet_helpers::{
         odds_in_freebet_range, require_freebet_operator_allowed, verify_freebet_for_fill,
      },
      get_encumbrance, get_token_account_balance, min_amount_for_decimals,
      reject_duplicate_mm_programs, require_positive_reserved_profit,
      verify_associated_token_program, verify_clock_sysvar, verify_config_pda, verify_event_state,
      verify_mint, verify_mm_config_pda, verify_mm_encumbrance_pda, verify_mm_info_pda,
      verify_mm_market_data_pda, verify_mm_program_executable, verify_netting_pda_or_placeholder,
      verify_quote_buffer, verify_rent_sysvar, verify_signal_signer, verify_signer,
      verify_system_program, verify_token_account, verify_token_program,
   },
   state::{
      account_bet::BetResult,
      account_netting::{apply_netting, calculate_netting, NettingCalc},
      event_id_wire_from_market_wire,
      other::MmEncumbrancePdaData,
      validate_amount_over_min, BetAccountHeader, BetFiller, FillBetIxData, FillBetQuoteIxData,
      FreebetAccountData, GetQuoteIxData, MMQuote, PromoType, BET_ACCOUNT_DISCRIMINATOR,
      FILL_BET_QUOTE_IX_DISCRIMINATOR, GET_QUOTE_IX_DISCRIMINATOR, MM_INFO_SEED,
   },
};
use pinocchio::{
   cpi::{invoke, invoke_signed, Seed, Signer},
   error::ProgramError,
   hint::unlikely,
   instruction::{InstructionAccount, InstructionView},
   AccountView, Address, ProgramResult,
};
use pinocchio_log::log;
const MM_ACCOUNTS_PER_MM: usize = 10;

pub const FILL_BET_IX_DISCRIMINATOR: u8 = 10;

pub struct FillBetStake<'a> {
   pub token_account: &'a AccountView,
   pub authority: &'a AccountView,
   pub issuer_sign: Option<(u8, Address)>,
   pub promo_type: PromoType,
   pub promo_account: Address,
   pub freebet: Option<&'a FreebetAccountData>,
}

#[inline(never)]
pub fn process(accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
   let [feepayer, signal_signer, user, user_ata, bet_pda, bet_ata, config_pda, mint, token_program, associated_token_program, rent_sysvar, system_program, clock_sysvar, mm_accounts @ ..] =
      accounts
   else {
      log!("fill_bet: accounts mismatch");
      return Err(ProgramError::NotEnoughAccountKeys);
   };
   let parsed = FillBetIxData::decode(data)?;
   run_fill_bet(
      feepayer,
      signal_signer,
      user,
      bet_pda,
      bet_ata,
      config_pda,
      mint,
      token_program,
      associated_token_program,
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
      },
   )
}

#[inline(never)]
pub(crate) fn run_fill_bet(
   feepayer: &AccountView,
   signal_signer: &AccountView,
   user: &AccountView,
   bet_pda: &mut AccountView,
   bet_ata: &AccountView,
   config_pda: &AccountView,
   mint: &AccountView,
   token_program: &AccountView,
   associated_token_program: &AccountView,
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
   verify_signal_signer(signal_signer)?;
   verify_token_program(token_program)?;
   verify_associated_token_program(associated_token_program)?;
   verify_rent_sysvar(rent_sysvar)?;
   verify_system_program(system_program)?;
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

   let now = clock_unix_timestamp_u32(clock_sysvar)?;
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
      // 0. mm_program (readonly) — `verify_mm_program_executable`
      // 1. mm_config_pda (writable) — `verify_mm_config_pda`
      // 2. mm_event_state_pda (writable on fill) — `verify_event_state` before quote; readonly on quote CPI
      // 3. mm_market_data_pda (writable on fill) — `verify_mm_market_data_pda` before quote; readonly on quote CPI
      // 4. mm_quote_buffer (writable) — `verify_quote_buffer`
      // 5. mm_encumbrance_pda (writable) — `verify_mm_encumbrance_pda`
      // 6. mm_liability_token_account (writable) — `verify_token_account` (authority = encumbrance PDA)
      // 7. mm_token_account (writable) — `verify_token_account` (authority = mm config PDA)
      // 8. mm_netting_pda (writable) — `verify_netting_pda_or_placeholder`

      let base = i * MM_ACCOUNTS_PER_MM;
      let mm_program_account = &mm_accounts[base];
      let mm_config_pda = &mm_accounts[base + 1];
      let mm_event_state_pda = &mm_accounts[base + 2];
      let mm_market_data_pda = &mm_accounts[base + 3];
      let mm_quote_buffer = &mm_accounts[base + 4];
      let mm_encumbrance_pda = &mm_accounts[base + 5];
      let mm_liability_token_account = &mm_accounts[base + 6];
      let mm_token_account = &mm_accounts[base + 7];
      let mm_netting_pda = &mm_accounts[base + 8];
      let mm_info_pda = &mm_accounts[base + 9];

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

      let is_valid_mm_config_pda = verify_mm_config_pda(mm_config_pda, &mm_program_account);
      if !is_valid_mm_config_pda {
         #[cfg(feature = "log")]
         log!("fill_bet: invalid mm config pda");
         continue;
      }

      let is_valid_quote_buffer = verify_quote_buffer(mm_quote_buffer, mm_program_account);
      if !is_valid_quote_buffer {
         #[cfg(feature = "log")]
         log!("fill_bet: invalid quote buffer");
         continue;
      }

      let is_valid_market_data_pda =
         verify_mm_market_data_pda(mm_market_data_pda, mm_program_account, &market_wire);
      if !is_valid_market_data_pda {
         #[cfg(feature = "log")]
         log!("fill_bet: invalid market data pda");
         continue;
      }

      let is_valid_mm_token_account = verify_token_account(
         false,
         &mm_token_account,
         &mm_config_pda,
         mint,
         token_program,
         true,
      )?;
      if !is_valid_mm_token_account {
         #[cfg(feature = "log")]
         log!("fill_bet: invalid mm token account");
         continue;
      }

      let Some(encumbrance_pda_bump) =
         verify_mm_encumbrance_pda(mm_encumbrance_pda, &mm_program_account, mint.address())
      else {
         #[cfg(feature = "log")]
         log!("fill_bet: invalid encumbrance pda");
         continue;
      };

      let is_valid_mm_liability_token_account = verify_token_account(
         false,
         &mm_liability_token_account,
         &mm_encumbrance_pda,
         mint,
         token_program,
         true,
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

      let is_valid_mm_netting_pda = verify_netting_pda_or_placeholder(
         mm_netting_pda,
         mm_program_account,
         event_id_wire,
         &market_id.operator,
         &market_id.mint,
      );
      if !is_valid_mm_netting_pda {
         #[cfg(feature = "log")]
         log!("fill_bet: invalid mm netting pda");
         continue;
      }

      // Get the quote via a CPI to the MM program and they will return the quote data from the ix
      let get_quote_ix_accounts = [
         InstructionAccount::new(user.address(), false, false),
         InstructionAccount::new(signal_signer.address(), false, false),
         InstructionAccount::new(clock_sysvar.address(), false, false),
         InstructionAccount::new(mm_market_data_pda.address(), false, false),
         InstructionAccount::new(mm_event_state_pda.address(), false, false),
         InstructionAccount::new(mm_config_pda.address(), false, false),
         InstructionAccount::new(mm_quote_buffer.address(), true, false),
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
            signal_signer.as_ref(),
            clock_sysvar.as_ref(),
            mm_market_data_pda.as_ref(),
            mm_event_state_pda.as_ref(),
            mm_config_pda.as_ref(),
            mm_quote_buffer.as_ref(),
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

      mm_quotes[valid_quote_count].write(MMQuote {
         max_amount,
         odds_scaled,
         mm_address: mm_program_account.address(),
         mm_token_account,
         netting_pda_index: base + 8,
         mm_quote_buffer,
         mm_config_pda,
         mm_market_data_pda,
         mm_event_state_pda,
         encumbrance_pda_index: base + 5,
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

   // TODO: add actual routing system
   valid_quotes.sort_unstable_by(|a, b| b.odds_scaled.cmp(&a.odds_scaled));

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

      let Ok(gross_margin_u64) = calc_potential_profit(amount_to_fill, quote.odds_scaled) else {
         #[cfg(feature = "log")]
         log!("fill_bet: failed to calc potential profit");
         continue;
      };
      if require_positive_reserved_profit(amount_to_fill, gross_margin_u64).is_err() {
         #[cfg(feature = "log")]
         log!("fill_bet: zero reserved profit");
         continue;
      }

      // Compute Δpeak without writing or resizing; apply_netting resizes & writes after deposit.
      let netting_calc: Option<NettingCalc> = {
         let mm_netting_pda = &mm_accounts[quote.netting_pda_index];
         if mm_netting_pda.is_data_empty() {
            None
         } else {
            calculate_netting(mm_netting_pda, &market_id, side, gross_margin_u64)
         }
      };
      let is_potentially_netted = netting_calc.is_some();
      let delta = if is_potentially_netted {
         match u64::try_from(netting_calc.map(|c| c.delta).unwrap_or(0)) {
            Ok(v) => v,
            Err(_) => continue,
         }
      } else {
         gross_margin_u64
      };

      let Ok((amount_to_send, new_outstanding_liability)) = compute_liability_shortfall(
         mm_liability_account_balance_before,
         outstanding_liability,
         delta,
      ) else {
         continue;
      };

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
         InstructionAccount::new(quote.mm_quote_buffer.address(), true, false),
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
         quote.mm_quote_buffer.as_ref(),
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
      let Ok(()) = invoke_signed(
         &fill_bet_quote_ix,
         &fill_bet_quote_invoke_accounts,
         &[Signer::from(&seeds)],
      ) else {
         continue;
      };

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
         continue;
      }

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

      if let Some(NettingCalc {
         write: netting_write,
         ..
      }) = netting_calc
      {
         // Deposit already confirmed. Resize (if inserting a new line) and write netting;
         // fail the tx atomically rather than swallowing netting and freezing settle.
         apply_netting(
            &mut mm_accounts[quote.netting_pda_index],
            &netting_write,
            feepayer,
            rent_sysvar,
         )?;
      }

      {
         let mut enc_data = mm_accounts[quote.encumbrance_pda_index].try_borrow_mut()?;
         MmEncumbrancePdaData::write_encumbrance(enc_data.as_mut(), new_outstanding_liability)?;
      }

      bet_fillers[filler_count].write(BetFiller {
         mm_address: *quote.mm_address,
         amount: amount_to_fill,
         reserved_profit: gross_margin_u64,
         odds_scaled: quote.odds_scaled,
         is_potentially_netted,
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
      signal_signer: *signal_signer.address(),
      feepayer: *feepayer.address(),
      bet_id,
      market_id,
      side,
      amount: filled_amount,
      payout: filled_payout,
      timestamp: now,
      promo_type: stake.promo_type,
      promo_account: stake.promo_account,
      event_state_sequence,
      event_game_state,
      result: BetResult::Pending,
      num_fillers: filler_count as u8,
   };
   create_single_bet_account(
      feepayer,
      user,
      stake.token_account,
      stake.authority,
      bet_pda,
      bet_ata,
      mint,
      token_program,
      rent_sysvar,
      system_program,
      &header,
      live_fillers,
      stake.issuer_sign,
      "fill_bet",
   )?;

   Ok(())
}
