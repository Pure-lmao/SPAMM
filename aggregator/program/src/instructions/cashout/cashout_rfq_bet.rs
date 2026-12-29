//! RFQ cashout of a single bet.
//!
//! Accounts: **17** fixed + **9** MM.
//!
//! **Fixed (17)**
//! 0. `feepayer` (writable signer)
//! 1. `frontend` (readonly; any account)
//! 2. `ticket_feepayer` (writable) — original ticket `feepayer`; rent dest on full pregame close
//! 3. `user` (readonly signer)
//! 4. `user_ata` (writable)
//! 5. `bet_pda` (writable)
//! 6. `cashout_pda` (writable)
//! 7. `escrow_pda` (writable) — unused pregame (may be system program)
//! 8. `escrow_ata` (writable) — unused pregame (may be system program)
//! 9. `config_pda` (readonly)
//! 10. `aggregator_program` (readonly) — self-CPI target for Mode 1 `emit_mode1_log`
//! 11. `mint` (readonly)
//! 12. `token_program` (readonly)
//! 13. `associated_token_program` (readonly)
//! 14. `rent_sysvar` (readonly)
//! 15. `system_program` (readonly)
//! 16. `clock_sysvar` (readonly)
//!
//! **MM (9)**
//! 0. `mm_program` (readonly)
//! 1. `mm_config_pda` (writable)
//! 2. `mm_event_state` (writable)
//! 3. `mm_market_data` (writable)
//! 4. `mm_encumbrance_pda` (writable)
//! 5. `mm_liability_token_account` (writable)
//! 6. `mm_token_account` (writable)
//! 7. `mm_info_pda` (writable)
//! 8. `mm_netting_pda` (writable) — Mode 0 netting PDA if netted self-fill, else system program
//!
//! Data: [`FillRfqCashoutIxData`] + ed25519 signature.

use core::mem::MaybeUninit;

use pinocchio::{
   AccountView, ProgramResult, address::address_eq, cpi::{Seed, Signer, invoke_signed},
   error::ProgramError, hint::unlikely, instruction::{InstructionAccount, InstructionView},
};
use pinocchio_log::log;
use pinocchio_system::ID as SYSTEM_ID;

use crate::{
   constants::MAX_NUMBER_OF_MMS, errors::SpammError, helpers::{frontend_cpi_account, 
      cashout_helpers::{
         CashoutFillPreamble, FinishCashoutSingle, OpenLiveCashoutEscrow, accept_cashout_payment, cashout_payment_dest, cashout_requires_delay, compute_cashout_payment_split, find_self_fill_filler, finish_cashout_single, maybe_open_live_cashout_escrow, preview_single_self_fill_drop, require_cashout_sequence_at_least, split_fillers, transfer_from_mm_liability, unwind_single_self_fill, validate_cashout_size, verify_cashout_fill_preamble, verify_cashout_mm_encumbrance, verify_ticket_feepayer,
      }, clock_unix_timestamp_u64, freebet_helpers::require_not_promo, get_token_account_balance, require_exact_token_increase, verify_bet_pda, verify_event_state, verify_event_state_or_placeholder, verify_mint, verify_mm_config_pda, verify_mm_info_pda, verify_mm_market_data_pda, verify_mm_market_data_pda_or_placeholder, verify_mm_program_executable, verify_self_program, verify_vault_mm_token_account,
   }, rfq_verify::verify_rfq_ed25519_signature, state::{
      BetAccountData, BetAccountHeader, FILL_CASHOUT_RFQ_IX_DISCRIMINATOR, FillRfqCashoutIxData, FillRfqIxData, MM_INFO_SEED, MmAccountConfig, RFQ_CASHOUT_MESSAGE_LEN, account_bet::{BetFiller, BetResult}, account_mm_info::consume_rfq_maker_salt, build_rfq_cashout_message,
   },
};

pub const FILL_RFQ_CASHOUT_IX_DISCRIMINATOR: u8 = 92;

#[inline(never)]
pub fn process(accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
   let [
      feepayer,
      frontend,
      ticket_feepayer,
      user,
      user_ata,
      bet_pda,
      cashout_pda,
      escrow_pda,
      escrow_ata,
      config_pda,
      aggregator_program,
      mint,
      token_program,
      associated_token_program,
      rent_sysvar,
      system_program,
      clock_sysvar,
      mm_program,
      mm_config,
      mm_event,
      mm_market,
      mm_encumbrance_pda,
      mm_liability_token_account,
      mm_token_account,
      mm_info_pda,
      mm_netting_pda,
   ] = accounts else {
      log!("fill_rfq_cashout: accounts mismatch");
      return Err(ProgramError::NotEnoughAccountKeys);
   };

   verify_self_program(aggregator_program)?;
   verify_cashout_fill_preamble(&CashoutFillPreamble {
      feepayer,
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
      label: "fill_rfq_cashout",
   })?;
   let frontend = frontend_cpi_account(frontend, system_program);

   let (parsed, sig) = FillRfqCashoutIxData::decode_with_signature(data)?;
   let mut orig_fillers_buf = [const { MaybeUninit::<BetFiller>::uninit() }; MAX_NUMBER_OF_MMS];
   let orig = {
      let raw = bet_pda.try_borrow()?;
      let h = BetAccountData::decode_header(raw.as_ref())?;
      let n = h.num_fillers as usize;
      BetAccountData::decode_fillers_into(raw.as_ref(), n, &mut orig_fillers_buf)?;
      h
   };
   require_not_promo(orig.promo_type)?;
   verify_mint(mint, &orig.market_id.mint)?;
   verify_ticket_feepayer(ticket_feepayer, &orig.feepayer)?;
   if unlikely(!address_eq(&orig.owner, user.address()) || orig.bet_id != parsed.orig_bet_id) {
      return Err(ProgramError::InvalidInstructionData);
   }
   if orig.result != BetResult::Pending || orig.has_live_escrow {
      return Err(SpammError::InvalidCashout.into());
   }
   validate_cashout_size(orig.amount, parsed.amount)?;
   require_cashout_sequence_at_least(parsed.event_state_sequence, orig.event_state_sequence)?;
   verify_bet_pda(bet_pda, user.address(), orig.bet_id, orig.bump)?;
   verify_mm_program_executable(mm_program)?;
   if !verify_mm_config_pda(mm_config, mm_program) {
      return Err(SpammError::MmNotRegistered.into());
   }
   let mm_info_bump = verify_mm_info_pda(mm_info_pda, mm_program, true)?;
   let allow_rfq_without_pdas =
      verify_rfq_cashout_sig(user.address(), mm_program.address(), mm_config, &parsed, &orig, &sig)?;
   let market_valid = if allow_rfq_without_pdas {
      verify_mm_market_data_pda_or_placeholder(
         mm_market,
         mm_program,
         &orig.market_id.as_bytes(),
      )
   } else {
      verify_mm_market_data_pda(mm_market, mm_program, &orig.market_id.as_bytes())
   };
   if !market_valid {
      return Err(ProgramError::InvalidAccountData);
   }
   let event_valid = if allow_rfq_without_pdas {
      verify_event_state_or_placeholder(
         mm_event,
         mm_program,
         &orig.market_id.event_id.as_wire_bytes(),
      )
   } else {
      verify_event_state(
         mm_event,
         mm_program,
         &orig.market_id.event_id.as_wire_bytes(),
         &parsed.event_game_state,
         parsed.event_state_sequence,
      )
   };
   if !event_valid {
      return Err(ProgramError::InvalidAccountData);
   }
   let Some(encumbrance_pda_bump) = verify_cashout_mm_encumbrance(
      mm_encumbrance_pda,
      mm_liability_token_account,
      mm_program,
      mint,
      token_program,
   )? else {
      return Err(ProgramError::InvalidAccountData);
   };
   if !verify_vault_mm_token_account(
      false,
      mm_token_account,
      mm_config,
      mm_encumbrance_pda,
      mint,
      token_program,
   )? {
      return Err(ProgramError::InvalidAccountData);
   }

   let now = clock_unix_timestamp_u64(clock_sysvar)?;
   if parsed.offer_expiry < now {
      return Err(SpammError::QuoteExpired.into());
   }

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
      core::slice::from_raw_parts_mut(cashed_buf.as_mut_ptr().cast::<BetFiller>(), num)
   };
   if !accept_cashout_payment(parsed.max_payment, parsed.min_payout, payout_removed) {
      return Err(SpammError::SlippageExceeded.into());
   }
   consume_rfq_maker_salt(
      mm_info_pda,
      now,
      parsed.offer_expiry,
      parsed.maker_salt,
   )?;
   let delay = cashout_requires_delay(
      orig.event_state_sequence,
      parsed.event_state_sequence,
   );
   let filling_mm = *mm_program.address();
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
      timestamp: now,
      amount: parsed.amount,
      payout_removed: payout_removed,
      payment: parsed.max_payment,
      market_maker: &filling_mm,
      is_parlay: false,
   })?;
   {
      let payment_dest: &AccountView = cashout_payment_dest(delay, escrow_ata, user_ata);
      let payment_before = get_token_account_balance(payment_dest)?;
      let self_fill_idx = if !delay {
         find_self_fill_filler(cashed, &filling_mm)
      } else {
         None
      };
      let projected_drop = match self_fill_idx {
         Some(idx) => preview_single_self_fill_drop(
            mm_encumbrance_pda,
            mm_netting_pda,
            &filling_mm,
            &orig.market_id,
            orig.side,
            orig.rollback_deadline,
            orig.mode0_live_cranked,
            &cashed[idx],
         )?,
         None => 0,
      };
      let (amount_from_liability, amount_to_send) = compute_cashout_payment_split(
         mm_liability_token_account,
         mm_encumbrance_pda,
         projected_drop,
         parsed.max_payment,
      )?;
      let cpi = FillRfqIxData {
         instruction_discriminator: FILL_CASHOUT_RFQ_IX_DISCRIMINATOR,
         amount_to_send,
      };
      let mut cpi_buf = [0u8; FillRfqIxData::WIRE_LEN];
      cpi.write_wire(&mut cpi_buf)?;
      let market_writable = if allow_rfq_without_pdas {
         !address_eq(mm_market.address(), &SYSTEM_ID) && mm_market.is_writable()
      } else {
         true
      };
      let event_writable = if allow_rfq_without_pdas {
         !address_eq(mm_event.address(), &SYSTEM_ID) && mm_event.is_writable()
      } else {
         true
      };
      let metas = [
         InstructionAccount::new(user.address(), false, false),
         InstructionAccount::new(frontend.address(), false, false),
         InstructionAccount::new(mm_info_pda.address(), false, true),
         InstructionAccount::new(mm_market.address(), market_writable, false),
         InstructionAccount::new(mm_event.address(), event_writable, false),
         InstructionAccount::new(mm_config.address(), true, false),
         InstructionAccount::new(mm_token_account.address(), true, false),
         InstructionAccount::new(payment_dest.address(), true, false),
         InstructionAccount::new(mint.address(), false, false),
         InstructionAccount::new(token_program.address(), false, false),
      ];
      let mm_info_bump_seed = [mm_info_bump];
      let seeds = [
         Seed::from(MM_INFO_SEED),
         Seed::from(mm_program.address().as_ref()),
         Seed::from(&mm_info_bump_seed),
      ];
      invoke_signed(
         &InstructionView {
            program_id: mm_program.address(),
            accounts: &metas,
            data: &cpi_buf,
         },
         &[
            user.as_ref(),
            frontend.as_ref(),
            mm_info_pda.as_ref(),
            mm_market.as_ref(),
            mm_event.as_ref(),
            mm_config.as_ref(),
            mm_token_account.as_ref(),
            payment_dest.as_ref(),
            mint.as_ref(),
            token_program.as_ref(),
         ],
         &[Signer::from(&seeds)],
      )?;
      require_exact_token_increase(payment_dest, payment_before, amount_to_send)?;
      if let Some(idx) = self_fill_idx {
         unwind_single_self_fill(
            config_pda,
            mm_encumbrance_pda,
            mm_netting_pda,
            &filling_mm,
            &orig.market_id,
            orig.side,
            orig.rollback_deadline,
            orig.mode0_live_cranked,
            &cashed[idx],
         )?;
      }
      transfer_from_mm_liability(
         mm_encumbrance_pda,
         encumbrance_pda_bump,
         mm_program.address(),
         mint.address(),
         mm_liability_token_account,
         payment_dest,
         amount_from_liability,
      )?;
      require_exact_token_increase(payment_dest, payment_before, parsed.max_payment)?;
      finish_cashout_single(&mut FinishCashoutSingle {
         feepayer,
         ticket_feepayer,
         user_ata,
         bet_pda,
         cashout_pda,
         rent_sysvar,
         filling_mm_encumbrance: mm_encumbrance_pda,
         filling_mm: &filling_mm,
         orig: &orig,
         cashout_id: parsed.cashout_id,
         amount: parsed.amount,
         payout_removed,
         timestamp: now,
         cashout_event_state_sequence: parsed.event_state_sequence,
         cashout_event_game_state: parsed.event_game_state,
         remaining: &remaining,
         cashed,
         delay,
         escrow_ata,
         payment_before,
         payment: parsed.max_payment,
         payment_verified: true,
         self_fill_zero_idx: self_fill_idx,
      })?;
   }
   Ok(())
}

#[inline(never)]
fn verify_rfq_cashout_sig(
   user: &pinocchio::Address,
   mm_program: &pinocchio::Address,
   mm_config: &AccountView,
   parsed: &FillRfqCashoutIxData,
   orig: &BetAccountHeader,
   sig: &[u8; 64],
) -> Result<bool, ProgramError> {
   let mut msg = [0u8; RFQ_CASHOUT_MESSAGE_LEN];
   build_rfq_cashout_message(
      &mut msg,
      user,
      parsed.orig_bet_id,
      parsed.cashout_id,
      parsed.amount,
      parsed.max_payment,
      parsed.offer_expiry,
      parsed.maker_salt,
      parsed.event_state_sequence,
      &parsed.event_game_state,
      &orig.market_id,
      orig.side,
      orig.amount,
      orig.payout,
      orig.timestamp,
      mm_program,
   )?;
   let (rfq_signer, allow_rfq_without_pdas) =
      MmAccountConfig::read_rfq_config(mm_config.try_borrow()?.as_ref())?;
   verify_rfq_ed25519_signature(&rfq_signer, sig, &msg)?;
   Ok(allow_rfq_without_pdas)
}
