//! Auction cashout of a single bet: CPI `get_cashout_quote` across MMs, fill best payment, novate the slice.
//!
//! Accounts: **18** then **9 × N** (`N` ≤ 5).
//!
//! **Fixed (18)**
//! 0. `feepayer` (writable signer)
//! 1. `frontend` (readonly; any account)
//! 2. `ticket_feepayer` (writable) — original ticket `feepayer`; rent dest on full pregame close
//! 3. `user` (readonly signer)
//! 4. `user_ata` (writable)
//! 5. `bet_pda` (writable)
//! 6. `bet_ata` (writable)
//! 7. `cashout_pda` (writable)
//! 8. `cashout_ata` (writable)
//! 9. `escrow_pda` (writable) — unused pregame (may be system program)
//! 10. `escrow_ata` (writable) — unused pregame (may be system program)
//! 11. `config_pda` (readonly)
//! 12. `mint` (readonly)
//! 13. `token_program` (readonly)
//! 14. `associated_token_program` (readonly)
//! 15. `rent_sysvar` (readonly)
//! 16. `system_program` (readonly)
//! 17. `clock_sysvar` (readonly)
//!
//! **Per MM (9)**
//! 0. `mm_program` (readonly)
//! 1. `mm_config_pda` (writable)
//! 2. `mm_event_state` (writable)
//! 3. `mm_market_data` (writable)
//! 4. `mm_quote_buffer` (writable)
//! 5. `mm_encumbrance_pda` (writable)
//! 6. `mm_liability_token_account` (writable)
//! 7. `mm_token_account` (writable)
//! 8. `mm_info_pda` (writable) — checked `!blacklisted`, signs fill CPI, tracks `open_cashout_tickets`

use core::mem::MaybeUninit;

use pinocchio::{
   AccountView, Address, ProgramResult, address::address_eq,
   cpi::{Seed, Signer, invoke, invoke_signed}, error::ProgramError, hint::unlikely,
   instruction::{InstructionAccount, InstructionView},
};
use pinocchio_log::log;
use pinocchio_token::instructions::Transfer;

use crate::{
   ID, constants::MAX_NUMBER_OF_MMS, errors::SpammError, helpers::{
      clock_unix_timestamp_u32, close_pda_return_rent, get_token_account_balance,
      require_exact_token_increase, reject_duplicate_mm_programs, safe_close_ata, verify_bet_pda,
      verify_event_state, verify_mint, verify_mm_config_pda, verify_mm_info_pda,
      verify_mm_market_data_pda, verify_mm_program_executable, verify_quote_buffer,
      verify_token_account, frontend_cpi_account,
      cashout_helpers::{
         accept_cashout_payment, cashout_payment_dest, cashout_requires_delay, finish_cashout_single,
         CashoutFillPreamble, FinishCashoutSingle, maybe_open_live_cashout_escrow, OpenLiveCashoutEscrow,
         parse_cashout_quote_return_for_mm, pay_cashout_from_free_liability,
         require_cashout_sequence_at_least, require_no_live_cashout_escrow, split_fillers,
         validate_cashout_size, verify_cashout_fill_preamble, verify_cashout_mm_encumbrance,
         verify_ticket_feepayer,
      }, freebet_helpers::require_not_promo,
   }, state::{
      BetAccountData, CASHOUT_ESCROW_SEED, CashoutEscrow, EventGameState,
      FILL_CASHOUT_QUOTE_IX_DISCRIMINATOR, FillCashoutIxData, FillCashoutQuoteIxData,
      GET_CASHOUT_QUOTE_IX_DISCRIMINATOR, GetCashoutQuoteIxData, MM_INFO_SEED, MarketId,
      account_bet::{BetFiller, BetResult}, event_id_wire_from_market_wire,
   },
};

pub const FILL_CASHOUT_IX_DISCRIMINATOR: u8 = 90;
const MM_ACCOUNTS_PER_MM: usize = 9;

struct CashoutQuote<'a> {
   max_payment: u64,
   mm_address: &'a Address,
   mm_token_account: &'a AccountView,
   mm_quote_buffer: &'a AccountView,
   mm_config_pda: &'a AccountView,
   mm_market_data_pda: &'a AccountView,
   mm_event_state_pda: &'a AccountView,
   mm_encumbrance_pda: &'a AccountView,
   mm_liability_token_account: &'a AccountView,
   mm_info_pda: &'a AccountView,
   encumbrance_pda_bump: u8,
   mm_info_bump: u8,
}

#[inline(never)]
pub fn process(accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
   let [
      feepayer,
      frontend,
      ticket_feepayer,
      user,
      user_ata,
      bet_pda,
      bet_ata,
      cashout_pda,
      cashout_ata,
      escrow_pda,
      escrow_ata,
      config_pda,
      mint,
      token_program,
      associated_token_program,
      rent_sysvar,
      system_program,
      clock_sysvar,
      mm_accounts @ ..,
   ] = accounts else {
      log!("fill_cashout: accounts mismatch");
      return Err(ProgramError::NotEnoughAccountKeys);
   };

   reject_duplicate_mm_programs(mm_accounts, MM_ACCOUNTS_PER_MM)?;
   let number_of_mms = mm_accounts.len() / MM_ACCOUNTS_PER_MM;
   if number_of_mms > MAX_NUMBER_OF_MMS {
      return Err(ProgramError::NotEnoughAccountKeys);
   }

   verify_cashout_fill_preamble(&CashoutFillPreamble {
      feepayer,
      frontend,
      user,
      user_ata,
      cashout_pda,
      config_pda,
      mint,
      token_program,
      associated_token_program,
      rent_sysvar,
      system_program,
      clock_sysvar,
      label: "fill_cashout",
   })?;
   let frontend = frontend_cpi_account(frontend, system_program);

   let parsed = FillCashoutIxData::decode(data)?;
   let mut orig_fillers_buf = [const { MaybeUninit::<BetFiller>::uninit() }; MAX_NUMBER_OF_MMS];
   let orig = {
      let raw = bet_pda.try_borrow()?;
      let h = BetAccountData::decode_header(raw.as_ref())?;
      let n = h.num_fillers as usize;
      BetAccountData::decode_fillers_into(raw.as_ref(), n, &mut orig_fillers_buf)?;
      h
   };
   verify_mint(mint, &orig.market_id.mint)?;
   require_not_promo(orig.promo_type)?;
   verify_ticket_feepayer(ticket_feepayer, &orig.feepayer)?;
   if unlikely(!address_eq(&orig.owner, user.address())) {
      log!("fill_cashout: user is not owner");
      return Err(ProgramError::InvalidInstructionData);
   }
   if unlikely(orig.bet_id != parsed.orig_bet_id) {
      log!("fill_cashout: orig_bet_id mismatch");
      return Err(ProgramError::InvalidInstructionData);
   }
   if unlikely(orig.result != BetResult::Pending) {
      return Err(SpammError::InvalidCashout.into());
   }
   validate_cashout_size(orig.amount, parsed.amount)?;
   require_cashout_sequence_at_least(parsed.event_state_sequence, orig.event_state_sequence)?;
   verify_token_account(true, bet_ata, bet_pda, mint, token_program, true)?;

   verify_bet_pda(bet_pda, user.address(), orig.bet_id, orig.bump)?;

   let num = orig.num_fillers as usize;
   let orig_fillers = unsafe {
      core::slice::from_raw_parts(orig_fillers_buf.as_ptr().cast::<BetFiller>(), num)
   };
   let mut remaining_buf = [const { MaybeUninit::<BetFiller>::uninit() }; MAX_NUMBER_OF_MMS];
   let mut cashed_buf = [const { MaybeUninit::<BetFiller>::uninit() }; MAX_NUMBER_OF_MMS];
   let payout_removed = split_fillers(
      orig_fillers,
      num,
      orig.amount,
      parsed.amount,
      &mut remaining_buf,
      &mut cashed_buf,
   )?;
   let remaining = unsafe {
      core::slice::from_raw_parts(remaining_buf.as_ptr().cast::<BetFiller>(), num)
   };
   let cashed = unsafe {
      core::slice::from_raw_parts(cashed_buf.as_ptr().cast::<BetFiller>(), num)
   };

   let market_id = orig.market_id;
   let side = orig.side;
   let event_state_sequence = parsed.event_state_sequence;
   let event_game_state = parsed.event_game_state;
   let market_wire = market_id.as_bytes();
   let event_id_wire = event_id_wire_from_market_wire(&market_wire);

   let get_cashout_ix = GetCashoutQuoteIxData {
      instruction_discriminator: GET_CASHOUT_QUOTE_IX_DISCRIMINATOR,
      amount: parsed.amount,
      payout: payout_removed,
      min_payout: parsed.min_payout,
      market_id,
      side,
      event_game_state,
      event_state_sequence,
   };
   let mut get_cashout_buf = [0u8; GetCashoutQuoteIxData::WIRE_LEN];
   get_cashout_ix.write_wire(&mut get_cashout_buf)?;

   let mut quotes = [const { MaybeUninit::<CashoutQuote>::uninit() }; MAX_NUMBER_OF_MMS];
   let mut valid = 0usize;

   for i in 0..number_of_mms {
      let base = i * MM_ACCOUNTS_PER_MM;
      let mm_program_account = &mm_accounts[base];
      let mm_config_pda = &mm_accounts[base + 1];
      let mm_event_state_pda = &mm_accounts[base + 2];
      let mm_market_data_pda = &mm_accounts[base + 3];
      let mm_quote_buffer = &mm_accounts[base + 4];
      let mm_encumbrance_pda = &mm_accounts[base + 5];
      let mm_liability_token_account = &mm_accounts[base + 6];
      let mm_token_account = &mm_accounts[base + 7];
      let mm_info_pda = &mm_accounts[base + 8];

      if verify_mm_program_executable(mm_program_account).is_err() {
         continue;
      }
      let Ok(mm_info_bump) = verify_mm_info_pda(mm_info_pda, mm_program_account, true) else {
         continue;
      };
      if !verify_mm_config_pda(mm_config_pda, mm_program_account) {
         continue;
      }
      if !verify_quote_buffer(mm_quote_buffer, mm_program_account) {
         continue;
      }
      if !verify_mm_market_data_pda(mm_market_data_pda, mm_program_account, &market_wire) {
         continue;
      }
      if !verify_event_state(mm_event_state_pda, mm_program_account, event_id_wire, &event_game_state, event_state_sequence) {
         continue;
      }
      if !verify_token_account(false, mm_token_account, mm_config_pda, mint, token_program, true)? {
         continue;
      }
      let Some(encumbrance_pda_bump) = verify_cashout_mm_encumbrance(
         mm_encumbrance_pda,
         mm_liability_token_account,
         mm_program_account,
         mint,
         token_program,
      )? else {
         continue;
      };

      let metas = [
         InstructionAccount::new(user.address(), false, false),
         InstructionAccount::new(frontend.address(), false, false),
         InstructionAccount::new(clock_sysvar.address(), false, false),
         InstructionAccount::new(mm_market_data_pda.address(), false, false),
         InstructionAccount::new(mm_event_state_pda.address(), false, false),
         InstructionAccount::new(mm_config_pda.address(), false, false),
         InstructionAccount::new(mm_quote_buffer.address(), true, false),
      ];
      let view = InstructionView {
         program_id: mm_program_account.address(),
         accounts: &metas,
         data: &get_cashout_buf,
      };
      if invoke(
         &view,
         &[
            user.as_ref(),
            frontend.as_ref(),
            clock_sysvar.as_ref(),
            mm_market_data_pda.as_ref(),
            mm_event_state_pda.as_ref(),
            mm_config_pda.as_ref(),
            mm_quote_buffer.as_ref(),
         ],
      )
      .is_err()
      {
         continue;
      }
      let Some(max_payment) = parse_cashout_quote_return_for_mm(mm_program_account) else {
         continue;
      };
      if !accept_cashout_payment(max_payment, parsed.min_payout, payout_removed) {
         continue;
      }
      quotes[valid].write(CashoutQuote {
         max_payment,
         mm_address: mm_program_account.address(),
         mm_token_account,
         mm_quote_buffer,
         mm_config_pda,
         mm_market_data_pda,
         mm_event_state_pda,
         mm_encumbrance_pda,
         mm_liability_token_account,
         mm_info_pda,
         encumbrance_pda_bump,
         mm_info_bump,
      });
      valid += 1;
   }

   if valid == 0 {
      return Err(SpammError::NoQuotesAvailable.into());
   }

   // SAFETY: the first `valid` `MaybeUninit` slots were `write`n in the loop above.
   let valid_quotes = unsafe {
      core::slice::from_raw_parts_mut(quotes.as_mut_ptr().cast::<CashoutQuote>(), valid)
   };
   valid_quotes.sort_unstable_by(|a, b| b.max_payment.cmp(&a.max_payment));

   let delay = cashout_requires_delay(
      market_id.is_pregame(),
      orig.event_state_sequence,
      event_state_sequence,
   );
   let timestamp = clock_unix_timestamp_u32(clock_sysvar)?;

   if !delay {
      require_no_live_cashout_escrow(escrow_pda, user.address(), orig.bet_id, false)?;
   }

   for winner in valid_quotes.iter() {
      if delay {
         maybe_open_live_cashout_escrow(&mut OpenLiveCashoutEscrow {
            delay,
            feepayer,
            user,
            escrow_pda,
            escrow_ata,
            mint,
            token_program,
            rent_sysvar,
            system_program,
            orig_bet_id: orig.bet_id,
            cashout_id: parsed.cashout_id,
            timestamp,
            amount: parsed.amount,
            payout_removed,
            payment: winner.max_payment,
            market_maker: winner.mm_address,
            is_parlay: false,
         })?;
      }

      let mut payment_before = 0u64;
      let attempt_ok = (|| {
         let payment_dest: &AccountView = cashout_payment_dest(delay, escrow_ata, user_ata);
         let before = get_token_account_balance(payment_dest).ok()?;
         payment_before = before;
         let amount_to_send = pay_cashout_from_free_liability(
            winner.mm_encumbrance_pda,
            winner.encumbrance_pda_bump,
            winner.mm_address,
            mint.address(),
            winner.mm_liability_token_account,
            payment_dest,
            winner.max_payment,
         )
         .ok()?;
         invoke_fill_cashout_quote(
            winner,
            user,
            payment_dest,
            mint,
            token_program,
            parsed.amount,
            amount_to_send,
            &market_id,
            side,
            &event_game_state,
            event_state_sequence,
         )
         .ok()?;
         require_exact_token_increase(payment_dest, payment_before, winner.max_payment).ok()?;
         Some(())
      })()
      .is_some();

      if !attempt_ok {
         abandon_failed_cashout_mm(
            delay,
            payment_before,
            user,
            feepayer,
            user_ata,
            escrow_pda,
            escrow_ata,
            winner,
            orig.bet_id,
         )?;
         continue;
      }

      return finish_cashout_single(&mut FinishCashoutSingle {
         feepayer,
         ticket_feepayer,
         user,
         user_ata,
         bet_pda,
         bet_ata,
         cashout_pda,
         cashout_ata,
         mint,
         token_program,
         rent_sysvar,
         system_program,
         filling_mm_encumbrance: winner.mm_encumbrance_pda,
         filling_mm: winner.mm_address,
         orig: &orig,
         cashout_id: parsed.cashout_id,
         amount: parsed.amount,
         payout_removed,
         timestamp,
         cashout_event_state_sequence: event_state_sequence,
         cashout_event_game_state: event_game_state,
         remaining: &remaining,
         cashed: &cashed,
         delay,
         escrow_ata,
         payment_before,
         payment: winner.max_payment,
         payment_verified: true,
      });
   }

   Err(SpammError::InsufficientMmLiquidity.into())
}

/// Refund payment-dest delta to the MM liability ATA; when live, close escrow so another MM can retry.
#[inline(never)]
fn abandon_failed_cashout_mm(
   delay: bool,
   payment_before: u64,
   user: &AccountView,
   feepayer: &mut AccountView,
   user_ata: &mut AccountView,
   escrow_pda: &mut AccountView,
   escrow_ata: &mut AccountView,
   winner: &CashoutQuote<'_>,
   orig_bet_id: u64,
) -> ProgramResult {
   if delay {
      if !escrow_pda.owned_by(&ID) {
         return Ok(());
      }
      let bump = {
         let raw = escrow_pda.try_borrow()?;
         CashoutEscrow::decode(raw.as_ref())?.bump
      };
      let after = get_token_account_balance(escrow_ata).unwrap_or(payment_before);
      let extra = after.saturating_sub(payment_before);
      let orig_id_bytes = orig_bet_id.to_le_bytes();
      let is_parlay_seed = [0u8];
      let bump_bytes = [bump];
      let seeds = [
         Seed::from(CASHOUT_ESCROW_SEED),
         Seed::from(user.address().as_ref()),
         Seed::from(&orig_id_bytes),
         Seed::from(is_parlay_seed.as_slice()),
         Seed::from(&bump_bytes),
      ];
      let signers = [Signer::from(&seeds)];
      if extra > 0 {
         Transfer::new(
            escrow_ata,
            winner.mm_liability_token_account,
            escrow_pda,
            extra,
         )
         .invoke_signed(&signers)?;
      }
      safe_close_ata(escrow_ata, feepayer, user_ata, escrow_pda, &signers)?;
      close_pda_return_rent(escrow_pda, feepayer)?;
      Ok(())
   } else {
      let after = get_token_account_balance(user_ata).unwrap_or(payment_before);
      let extra = after.saturating_sub(payment_before);
      if extra > 0 {
         Transfer::new(
            user_ata,
            winner.mm_liability_token_account,
            user,
            extra,
         )
         .invoke()?;
      }
      Ok(())
   }
}

#[inline(never)]
fn invoke_fill_cashout_quote(
   winner: &CashoutQuote,
   user: &AccountView,
   payment_dest: &AccountView,
   mint: &AccountView,
   token_program: &AccountView,
   amount: u64,
   amount_to_send: u64,
   market_id: &MarketId,
   side: u8,
   event_game_state: &EventGameState,
   event_state_sequence: u16,
) -> ProgramResult {
   let fill_ix = FillCashoutQuoteIxData {
      instruction_discriminator: FILL_CASHOUT_QUOTE_IX_DISCRIMINATOR,
      amount,
      amount_to_send,
      market_id: *market_id,
      side,
      event_game_state: *event_game_state,
      event_state_sequence,
   };
   let mut fill_buf = [0u8; FillCashoutQuoteIxData::WIRE_LEN];
   fill_ix.write_wire(&mut fill_buf)?;
   let fill_metas = [
      InstructionAccount::new(user.address(), false, false),
      InstructionAccount::new(winner.mm_info_pda.address(), false, true),
      InstructionAccount::new(winner.mm_market_data_pda.address(), true, false),
      InstructionAccount::new(winner.mm_event_state_pda.address(), true, false),
      InstructionAccount::new(winner.mm_config_pda.address(), false, false),
      InstructionAccount::new(winner.mm_quote_buffer.address(), true, false),
      InstructionAccount::new(winner.mm_token_account.address(), true, false),
      InstructionAccount::new(payment_dest.address(), true, false),
      InstructionAccount::new(mint.address(), false, false),
      InstructionAccount::new(token_program.address(), false, false),
   ];
   let fill_view = InstructionView {
      program_id: winner.mm_address,
      accounts: &fill_metas,
      data: &fill_buf,
   };
   let mm_info_bump_seed = [winner.mm_info_bump];
   let seeds = [
      Seed::from(MM_INFO_SEED),
      Seed::from(winner.mm_address.as_ref()),
      Seed::from(&mm_info_bump_seed),
   ];
   invoke_signed(
      &fill_view,
      &[
         user.as_ref(),
         winner.mm_info_pda.as_ref(),
         winner.mm_market_data_pda.as_ref(),
         winner.mm_event_state_pda.as_ref(),
         winner.mm_config_pda.as_ref(),
         winner.mm_quote_buffer.as_ref(),
         winner.mm_token_account.as_ref(),
         payment_dest.as_ref(),
         mint.as_ref(),
         token_program.as_ref(),
      ],
      &[Signer::from(&seeds)],
   )
}

