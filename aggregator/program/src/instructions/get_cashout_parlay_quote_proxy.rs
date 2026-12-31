//! Soft-fail quote auction for cashout of an open parlay ticket (simulate only).
//!
//! Accounts: **5 + (3 + 2 × L) × N**
//!
//! **Fixed (5)**
//! 0. `user` (readonly)
//! 1. `frontend` (readonly; any account)
//! 2. `clock_sysvar` (readonly)
//! 3. `system_program` (readonly; CPI placeholder when `frontend` is not a signer)
//! 4. `original_parlay_pda` (readonly)
//!
//! **Per MM:** program, config, parlay quote buffer, then market (readonly)+event per leg.
//!
//! Data: [`FillParlayCashoutIxData`] (`cashout_id` unused).

use core::mem::MaybeUninit;

use pinocchio::{
   AccountView, ProgramResult, error::ProgramError,
   hint::unlikely,
};
use pinocchio_log::log;

use crate::{
   ID,
   constants::{MAX_NUMBER_OF_MMS_PROXY, MAX_PARLAY_LEGS},
   errors::SpammError,
   helpers::{
      set_proxy_cashout_return_data, verify_clock_sysvar, verify_event_state, verify_mm_config_pda,
      verify_mm_market_data_pda, verify_mm_program_executable, verify_parlay_quote_buffer,
      frontend_cpi_account, verify_system_program,
      cashout_helpers::{
         accept_cashout_payment, cpi_get_cashout_quote_parlay, parse_cashout_quote_return_for_mm,
         proportional_payout, require_cashout_sequence_at_least, validate_cashout_size,
      },
      freebet_helpers::require_not_promo,
      reject_duplicate_mm_programs, verify_parlay_pda,
   },
   state::{
      account_bet::BetResult,
      account_parlay_bet::ParlayBetAccountData,
      get_cashout_quote_parlay_ix_wire_len, write_cashout_quote_parlay_from_bet, EventId,
      FillParlayCashoutIxData, ProxyCashoutQuoteData, GET_CASHOUT_QUOTE_PARLAY_IX_HEADER_LEN,
      MARKET_ID_LEN, PARLAY_BET_HEADER_LEN, PARLAY_LEG_SEL_LEN, PARLAY_LEG_WIRE_LEN,
   },
};

const MM_FIXED: usize = 3;
const CASHOUT_PARLAY_IX_BUF: usize =
   GET_CASHOUT_QUOTE_PARLAY_IX_HEADER_LEN + MAX_PARLAY_LEGS * PARLAY_LEG_SEL_LEN;

pub const GET_PARLAY_CASHOUT_QUOTE_PROXY_IX_DISCRIMINATOR: u8 = 204;

#[inline(never)]
pub fn process(accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
   let [user, frontend, clock_sysvar, system_program, original_parlay_pda, mm_accounts @ ..] = accounts else {
      log!("get_parlay_cashout_quote_proxy: accounts mismatch");
      return Err(ProgramError::NotEnoughAccountKeys);
   };

   verify_system_program(system_program)?;
   let frontend = frontend_cpi_account(frontend, system_program);
   verify_clock_sysvar(clock_sysvar)?;
   let parsed = FillParlayCashoutIxData::decode(data)?;
   let num_legs = parsed.num_legs as usize;
   let per_mm = MM_FIXED + 2 * num_legs;
   if mm_accounts.len() < per_mm || mm_accounts.len() % per_mm != 0 {
      return Err(ProgramError::NotEnoughAccountKeys);
   }
   let number_of_mms = mm_accounts.len() / per_mm;
   if number_of_mms > MAX_NUMBER_OF_MMS_PROXY {
      return Err(ProgramError::NotEnoughAccountKeys);
   }
   reject_duplicate_mm_programs(mm_accounts, per_mm)?;

   if unlikely(!original_parlay_pda.owned_by(&ID)) {
      return Err(ProgramError::InvalidAccountData);
   }

   let payout_removed = decode_parlay_cashout_ticket(
      user,
      original_parlay_pda,
      &parsed,
      num_legs,
   )?;

   let wire_len = get_cashout_quote_parlay_ix_wire_len(num_legs);
   if wire_len > CASHOUT_PARLAY_IX_BUF {
      return Err(ProgramError::InvalidInstructionData);
   }
   let mut qbuf = [0u8; CASHOUT_PARLAY_IX_BUF];
   write_proxy_cashout_quote_ix(
      &mut qbuf[..wire_len],
      original_parlay_pda,
      &parsed,
      num_legs,
      payout_removed,
   )?;

   collect_parlay_cashout_proxy_quotes(
      user,
      frontend,
      clock_sysvar,
      original_parlay_pda,
      mm_accounts,
      per_mm,
      number_of_mms,
      num_legs,
      &parsed,
      payout_removed,
      &qbuf[..wire_len],
   )
}

/// Header plus one selection decoded from the open parlay.
#[inline(never)]
fn write_proxy_cashout_quote_ix(
   out: &mut [u8],
   original_parlay_pda: &AccountView,
   parsed: &FillParlayCashoutIxData,
   num_legs: usize,
   payout_removed: u64,
) -> Result<(), ProgramError> {
   let raw = original_parlay_pda.try_borrow()?;
   write_cashout_quote_parlay_from_bet(
      out,
      parsed.amount,
      payout_removed,
      parsed.min_payout,
      num_legs,
      raw.as_ref(),
      &parsed.snapshots[..num_legs],
   )
}

/// One decode of header + legs into `sels`. Returns `payout_removed`.
#[inline(never)]
fn decode_parlay_cashout_ticket(
   user: &AccountView,
   original_parlay_pda: &AccountView,
   parsed: &FillParlayCashoutIxData,
   num_legs: usize,
) -> Result<u64, ProgramError> {
   let raw = original_parlay_pda.try_borrow()?;
   let header = ParlayBetAccountData::decode_header(raw.as_ref())?;
   require_not_promo(header.promo_type)?;
   if header.bet_id != parsed.orig_bet_id
      || header.result != BetResult::Pending
      || header.num_legs != parsed.num_legs
   {
      return Err(SpammError::InvalidCashout.into());
   }
   verify_parlay_pda(
      original_parlay_pda,
      user.address(),
      header.bet_id,
      header.bump,
   )?;
   for i in 0..num_legs {
      let leg = ParlayBetAccountData::decode_leg(raw.as_ref(), i)?;
      if leg.result != BetResult::Pending {
         return Err(SpammError::InvalidCashout.into());
      }
      require_cashout_sequence_at_least(parsed.snapshots[i].event_state_sequence, leg.event_state_sequence)?;
   }
   validate_cashout_size(header.amount, parsed.amount)?;
   proportional_payout(header.amount, header.payout, parsed.amount)
}

/// Owns the quotes array only (no ticket re-decode in this frame).
#[inline(never)]
fn collect_parlay_cashout_proxy_quotes(
   user: &AccountView,
   frontend: &AccountView,
   clock_sysvar: &AccountView,
   original_parlay_pda: &AccountView,
   mm_accounts: &[AccountView],
   per_mm: usize,
   number_of_mms: usize,
   num_legs: usize,
   parsed: &FillParlayCashoutIxData,
   payout_removed: u64,
   qbuf: &[u8],
) -> ProgramResult {
   let mut quotes =
      [const { MaybeUninit::<ProxyCashoutQuoteData>::uninit() }; MAX_NUMBER_OF_MMS_PROXY];
   let mut valid = 0usize;

   for i in 0..number_of_mms {
      let base = i * per_mm;
      let mm_program = &mm_accounts[base];
      let mm_config = &mm_accounts[base + 1];
      let mm_buf = &mm_accounts[base + 2];
      let leg_accounts = &mm_accounts[base + MM_FIXED..base + per_mm];

      if verify_mm_program_executable(mm_program).is_err() {
         continue;
      }

      if !verify_mm_config_pda(mm_config, mm_program) {
         continue;
      }
      if !verify_parlay_quote_buffer(mm_buf, mm_program) {
         continue;
      }
      if !legs_ok_for_proxy(original_parlay_pda, parsed, num_legs, mm_program, leg_accounts) {
         continue;
      }

      if !cpi_get_cashout_quote_parlay(
         num_legs,
         qbuf,
         user,
         frontend,
         clock_sysvar,
         mm_program,
         mm_config,
         mm_buf,
         leg_accounts,
      ) {
         continue;
      }
      let Some(max_payment) = parse_cashout_quote_return_for_mm(mm_program) else {
         continue;
      };
      if !accept_cashout_payment(max_payment, parsed.min_payout, payout_removed) {
         continue;
      }
      quotes[valid].write(ProxyCashoutQuoteData {
         mm_address: *mm_program.address(),
         max_payment,
      });
      valid += 1;
   }

   if valid == 0 {
      return Err(SpammError::NoQuotesAvailable.into());
   }
   set_proxy_cashout_return_data(&quotes, valid);
   Ok(())
}

#[inline(never)]
fn legs_ok_for_proxy(
   original_parlay_pda: &AccountView,
   parsed: &FillParlayCashoutIxData,
   num_legs: usize,
   mm_program: &AccountView,
   leg_accounts: &[AccountView],
) -> bool {
   if leg_accounts.len() < 2 * num_legs {
      return false;
   }
   let Ok(raw) = original_parlay_pda.try_borrow() else {
      return false;
   };
   let data = raw.as_ref();
   for li in 0..num_legs {
      let off = PARLAY_BET_HEADER_LEN + li * PARLAY_LEG_WIRE_LEN;
      let Ok(market_wire) = <&[u8; MARKET_ID_LEN]>::try_from(
         &data[off..off + MARKET_ID_LEN],
      ) else {
         return false;
      };
      let Ok(event_wire) = <&[u8; EventId::WIRE_SIZE]>::try_from(
         &data[off..off + EventId::WIRE_SIZE],
      ) else {
         return false;
      };
      if !verify_mm_market_data_pda(&leg_accounts[2 * li], mm_program, market_wire)
         || !verify_event_state(
            &leg_accounts[2 * li + 1],
            mm_program,
            event_wire,
            &parsed.snapshots[li].event_game_state,
            parsed.snapshots[li].event_state_sequence,
         )
      {
         return false;
      }
   }
   true
}
