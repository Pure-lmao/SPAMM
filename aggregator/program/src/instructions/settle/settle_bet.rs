//! Settle the graded bet and move funds from each filler's liability ATA, then close bet PDA to feepayer.
//!
//! One pipeline:
//! 1. Verify the bet is graded and the accounts match.
//! 2. For each filler MM: pay stake + profit (if any) from `mm_liability_token_account` (one SPL token batch CPI).
//! 3. Unwind each filler's encumbrance.
//! 4. Close the bet PDA; rent to the original feepayer.
//!
//! Accounts: **13** then **5 × N** (`N` = `num_fillers` on the bet)
//! 0. `signer` (signer)
//! 1. `bet_account` (writable)
//! 2. `bet_feepayer` (writable)
//! 3. `user` (readonly) — ticket owner; on a cashout ticket this is the filling MM program
//! 4. `user_ata` (writable) — user ATA, or filling-MM **liability** ATA on cashout settle
//! 5. `config_pda` (readonly)
//! 6. `aggregator_program` (readonly) — self-CPI target for Mode 1 `emit_mode1_log`
//! 7. `mint` (readonly)
//! 8. `token_program` (readonly)
//! 9. `cashout_escrow_pda` (readonly) — unused for this ticket (or system program)
//! 10. `dest_encumbrance` (writable on cashout) — filling MM encumbrance when settling a cashout; ignored otherwise
//! 11. `result_pda` (readonly) — `EventResultPda` / `MarketResultPda`, or system program if `RolledBack`
//! 12. `event_seq_pda` (readonly) — `EventSeqPDA` for live non-`RolledBack` bets, or system program for pregame / `RolledBack`
//!
//! Per filler:
//! 0. `mm_address` (readonly)
//! 1. `mm_config_pda` (readonly)
//! 2. `mm_encumbrance_pda` (writable)
//! 3. `mm_liability_token_account` (writable)
//! 4. `mm_netting_pda` (writable) — real netting PDA if the fill was netted, else system program
//!
//! No Data

use core::mem::MaybeUninit;

use pinocchio::{
   AccountView, Address, ProgramResult, address::address_eq,
   cpi::{CpiAccount, Seed, Signer},
   error::ProgramError, hint::unlikely, instruction::InstructionAccount,
};
use pinocchio_log::log;
use pinocchio_system::ID as SYSTEM_ID;
use pinocchio_token::instructions::{Batch, IntoBatch, Transfer};

use crate::{
   ID,
   constants::{
      MAX_NUMBER_OF_MMS, SETTLE_BET_TOKEN_BATCH_CPI_ACCOUNTS, SETTLE_BET_TOKEN_BATCH_IX_CAP,
      SETTLE_TOKEN_BATCH_MAX_INNER_DATA,
   },
   errors::SpammError,
   helpers::{
      bump_open_cashout_tickets, calc_potential_profit, close_pda_return_rent,
      freebet_helpers::require_not_promo, verify_bet_pda,
      verify_cashout_pda, verify_config_pda, verify_mint, verify_mm_config_pda,
      verify_mm_encumbrance_pda, verify_netting_pda, verify_self_program, verify_signer,
      verify_token_account, verify_token_program, verify_vault_liability_ata,
   },
   state::{
      BetAccountData, BetAccountHeader, BetFiller, CASHOUT_ACCOUNT_DISCRIMINATOR,
      CashoutAccountData, MM_ENCUMBRANCE_PDA_SEED, MarketId, MmEncumbrancePdaData,
      account_bet::{
         BetResult, NETTING_ROUTE_MODE0_NETTED, NETTING_ROUTE_MODE1_STREAMING,
      },
      account_netting::apply_settle_single_netting,
      account_portfolio::{compute_single_ticket_type_hash, record_mode1_settle},
      evaluate_result_account, verify_bet_valid_in_event_seq,
   },
};

pub const SETTLE_BET_IX_DISCRIMINATOR: u8 = 110;

pub(crate) const ACCOUNTS_PER_FILLER: usize = 5;

pub(crate) struct SettleBetTicket {
   pub header: BetAccountHeader,
   pub is_cashout: bool,
   pub escrow_owner: Address,
   pub escrow_bet_id: u64,
}

/// Decode a single-bet or cashout ticket header + live fillers for settle paths.
pub(crate) fn decode_settle_bet_ticket(
   bet_account: &AccountView,
   fillers_buf: &mut [MaybeUninit<BetFiller>],
   reject_cashout_err: Option<SpammError>,
) -> Result<SettleBetTicket, ProgramError> {
   if unlikely(!bet_account.owned_by(&ID)) {
      log!("settle_bet: bet account must be owned by this program");
      return Err(ProgramError::InvalidAccountOwner);
   }
   if unlikely(bet_account.is_data_empty()) {
      log!("settle_bet: bet account data is empty");
      return Err(ProgramError::InvalidAccountData);
   }
   let disc = unsafe { *bet_account.data_ptr() };
   let is_cashout = disc == CASHOUT_ACCOUNT_DISCRIMINATOR;
   if let Some(err) = reject_cashout_err {
      if is_cashout {
         log!("settle_bet: cashout tickets are not promo tickets");
         return Err(err.into());
      }
   }

   if is_cashout {
      let co = {
         let raw = bet_account.try_borrow()?;
         let h = CashoutAccountData::decode_header(raw.as_ref())?;
         let n = h.num_fillers as usize;
         CashoutAccountData::decode_fillers_into(raw.as_ref(), n, fillers_buf)?;
         h
      };
      verify_cashout_pda(bet_account, &co.mm, co.cashout_id, co.bump)?;
      let escrow_owner = co.orig_owner;
      let escrow_bet_id = co.orig_bet_id;
      let header = co.as_bet_header();
      Ok(SettleBetTicket {
         header,
         is_cashout: true,
         escrow_owner,
         escrow_bet_id,
      })
   } else {
      let bet_account_data = bet_account.try_borrow()?;
      let h = BetAccountData::decode_header(bet_account_data.as_ref())?;
      let n = h.num_fillers as usize;
      BetAccountData::decode_fillers_into(bet_account_data.as_ref(), n, fillers_buf)?;
      verify_bet_pda(bet_account, &h.owner, h.bet_id, h.bump)?;
      Ok(SettleBetTicket {
         escrow_owner: h.owner,
         escrow_bet_id: h.bet_id,
         header: h,
         is_cashout: false,
      })
   }
}

/// Resolve a single-bet (or cashout) ticket's outcome from either a live `RolledBack` stamp
/// or the immutable `EventResultPda` / `MarketResultPda`, enforcing `EventSeqPDA` as final check
/// for live non-`RolledBack` tickets.
pub(crate) fn resolve_single_settle_result(
   stored_result: BetResult,
   result_pda: &AccountView,
   event_seq_pda: &AccountView,
   market_id: &MarketId,
   side: u8,
   event_state_sequence: u16,
   timestamp: u64,
) -> Result<BetResult, ProgramError> {
   if unlikely(stored_result == BetResult::CashedOut) {
      log!("settle_bet: CashedOut is not settleable");
      return Err(SpammError::InvalidCashout.into());
   }
   if stored_result == BetResult::RolledBack {
      return Ok(BetResult::RolledBack);
   }
   if event_state_sequence >= 2 {
      verify_bet_valid_in_event_seq(
         event_seq_pda,
         &market_id.operator,
         &market_id.event_id,
         event_state_sequence,
         timestamp,
         true,
      )?;
   }
   evaluate_result_account(result_pda, market_id, side)
}

/// Shared graded-ticket + filler-account checks after decode.
pub(crate) fn validate_settle_bet_ticket(
   header: &BetAccountHeader,
   bet_feepayer: &AccountView,
   user: &AccountView,
   filler_accounts: &[AccountView],
) -> ProgramResult {
   let num_fillers = header.num_fillers as usize;
   if filler_accounts.len() < ACCOUNTS_PER_FILLER || filler_accounts.len() % ACCOUNTS_PER_FILLER != 0 {
      log!("settle_bet: mm accounts mismatch");
      return Err(ProgramError::NotEnoughAccountKeys);
   }
   if filler_accounts.len() / ACCOUNTS_PER_FILLER != num_fillers {
      log!("settle_bet: accounts mismatch");
      return Err(ProgramError::NotEnoughAccountKeys);
   }
   if unlikely(header.result == BetResult::Pending) {
      log!("settle_bet: bet is pending");
      return Err(SpammError::BetNotGraded.into());
   }
   if unlikely(header.result == BetResult::CashedOut) {
      log!("settle_bet: CashedOut is not settleable");
      return Err(SpammError::InvalidCashout.into());
   }
   if unlikely(!address_eq(&header.feepayer, bet_feepayer.address())) {
      log!("settle_bet: bet feepayer is invalid");
      return Err(ProgramError::InvalidAccountData);
   }
   if unlikely(!address_eq(&header.owner, user.address())) {
      log!("settle_bet: bet owner is invalid");
      return Err(ProgramError::InvalidAccountData);
   }
   Ok(())
}

pub fn process(accounts: &mut [AccountView]) -> ProgramResult {
   let [
      signer,
      bet_account,
      bet_feepayer,
      user,
      user_ata,
      our_config_pda,
      aggregator_program,
      mint,
      token_program,
      cashout_escrow_pda,
      dest_encumbrance,
      result_pda,
      event_seq_pda,
      filler_accounts @ ..,
   ] = accounts else {
      log!("settle_bet: accounts mismatch");
      return Err(ProgramError::NotEnoughAccountKeys);
   };
   verify_self_program(aggregator_program)?;

   verify_signer(&signer)?;
   verify_config_pda(&our_config_pda, true)?;
   verify_token_program(token_program)?;

   let mut fillers_buf = [const { MaybeUninit::<BetFiller>::uninit() }; MAX_NUMBER_OF_MMS];
   let SettleBetTicket {
      mut header,
      is_cashout,
      escrow_owner,
      escrow_bet_id,
   } = decode_settle_bet_ticket(bet_account, &mut fillers_buf, None)?;
   verify_mint(&mint, &header.market_id.mint)?;
   if unlikely(header.has_live_escrow) {
      log!("settle_bet: live cashout escrow exists");
      return Err(SpammError::InvalidCashout.into());
   }
   let _ = (cashout_escrow_pda, escrow_owner, escrow_bet_id);
   header.result = resolve_single_settle_result(
      header.result,
      result_pda,
      event_seq_pda,
      &header.market_id,
      header.side,
      header.event_state_sequence,
      header.timestamp,
   )?;
   let num_fillers = header.num_fillers as usize;
   let fillers = unsafe {
      core::slice::from_raw_parts(fillers_buf.as_ptr().cast::<BetFiller>(), num_fillers)
   };
   validate_settle_bet_ticket(&header, bet_feepayer, user, filler_accounts)?;

   if is_cashout {
      if verify_mm_encumbrance_pda(dest_encumbrance, user, mint.address()).is_none() {
         log!("settle_bet: cashout dest encumbrance invalid");
         return Err(ProgramError::InvalidAccountData);
      }
      verify_vault_liability_ata(true, &user_ata, dest_encumbrance, &mint, &token_program)?;
   } else {
      require_not_promo(header.promo_type)?;
      if header.result != BetResult::Lost {
         verify_token_account(true, &user_ata, &user, &mint, &token_program, false)?;
      }
   };

   let (_, per_filler_paid) = settle_fillers(
      &header,
      fillers,
      user_ata,
      user_ata,
      mint,
      token_program,
      filler_accounts,
   )?;

   unwind_fillers_encumbrance_after_settle(
      our_config_pda,
      &header,
      fillers,
      &per_filler_paid,
      filler_accounts,
   )?;

   if is_cashout {
      bump_open_cashout_tickets(dest_encumbrance, -1)?;
   }

   close_pda_return_rent(bet_account, bet_feepayer)?;
   Ok(())
}

/// Per-filler outgoing amounts from `mm_liability_token_account`: `(stake_back, profit_paid)`.
fn filler_payout_amounts(result: BetResult, filler: &BetFiller) -> Result<(u64, u64), ProgramError> {
   match result {
      BetResult::Won => {
         let user_profit = calc_potential_profit(filler.amount, filler.odds_scaled)?;
         Ok((filler.amount, user_profit))
      }
      BetResult::Lost => Ok((0, 0)),
      BetResult::HalfWon => {
         let half_amount = filler.amount / 2;
         let user_profit = calc_potential_profit(half_amount, filler.odds_scaled)?;
         Ok((filler.amount, user_profit))
      }
      BetResult::HalfLost => Ok((filler.amount / 2, 0)),
      BetResult::Push | BetResult::Cancelled | BetResult::RolledBack => Ok((filler.amount, 0)),
      BetResult::ModifiedWin => {
         log!("settle_bet: ModifiedWin is parlay-only");
         Err(ProgramError::InvalidAccountData)
      }
      _ => Err(ProgramError::InvalidAccountData),
   }
}

pub(crate) fn unwind_encumbrance(mm_encumbrance_pda: &mut AccountView, delta: u64) -> ProgramResult {
   if delta == 0 {
      return Ok(());
   }
   let mut enc_data = mm_encumbrance_pda.try_borrow_mut()?;
   let view = MmEncumbrancePdaData::view_checked_mut(enc_data.as_mut())?;
   let next = view
      .encumbrance_mode0()
      .checked_sub(delta)
      .ok_or(ProgramError::ArithmeticOverflow)?;
   view.set_encumbrance_mode0(next)?;
   Ok(())
}

/// After token CPI, unwind each filler's encumbrance / netting book (Mode 0 or Mode 1).
pub(crate) fn unwind_fillers_encumbrance_after_settle(
   our_config_pda: &AccountView,
   header: &BetAccountHeader,
   fillers: &[BetFiller],
   per_filler_paid: &[u64; MAX_NUMBER_OF_MMS],
   filler_accounts: &mut [AccountView],
) -> ProgramResult {
   let num_fillers = fillers.len();
   let event_id_wire = header.market_id.event_id.as_wire_bytes();
   for i in 0..num_fillers {
      let filler = fillers[i];
      if filler.amount == 0 && filler.reserved_profit == 0 {
         continue;
      }
      if unlikely(address_eq(&filler.mm_address, &SYSTEM_ID)) {
         log!("settle_bet: filler mm address is invalid");
         return Err(ProgramError::InvalidAccountData);
      }
      let profit = filler.reserved_profit;
      let base = i * ACCOUNTS_PER_FILLER;
      if filler.netting_route == NETTING_ROUTE_MODE1_STREAMING {
         if unlikely(!address_eq(filler_accounts[base + 4].address(), &SYSTEM_ID)) {
            log!("settle_bet: Mode 1 filler must pass system program as netting");
            return Err(SpammError::PortfolioModeMismatch.into());
         }
         let tth = compute_single_ticket_type_hash(
            &header.market_id,
            header.side,
            header.rollback_deadline,
         );
         record_mode1_settle(
            our_config_pda,
            &mut filler_accounts[base + 2],
            &tth,
            filler.amount,
            profit,
            per_filler_paid[i],
            filler.mode1_fill_seq,
         )?;
         continue;
      }
      let drop = if filler.netting_route == NETTING_ROUTE_MODE0_NETTED {
         if !verify_netting_pda(
            &filler_accounts[base + 4],
            &filler_accounts[base],
            &event_id_wire,
            header.market_id.period,
            &header.market_id.operator,
            &header.market_id.mint,
         ) {
            log!("settle_bet: invalid netting pda");
            return Err(ProgramError::InvalidAccountData);
         }
         apply_settle_single_netting(
            &mut filler_accounts[base + 4],
            &header.market_id,
            header.side,
            filler.amount,
            profit,
            header.event_state_sequence >= 2 && !header.mode0_live_cranked,
         )?
      } else {
         if unlikely(!address_eq(filler_accounts[base + 4].address(), &SYSTEM_ID)) {
            log!("settle_bet: unnetted filler must pass system program as netting");
            return Err(ProgramError::InvalidAccountData);
         }
         filler
            .amount
            .checked_add(profit)
            .ok_or(ProgramError::ArithmeticOverflow)?
      };
      unwind_encumbrance(&mut filler_accounts[base + 2], drop)?;
   }
   Ok(())
}

/// SPL token batch CPI paying stake + profit out of each filler's `mm_liability_token_account`.
#[inline(never)]
pub(crate) fn settle_fillers<'a>(
   header: &BetAccountHeader,
   fillers: &[BetFiller],
   stake_dest_ata: &'a AccountView,
   profit_dest_ata: &'a AccountView,
   mint: &'a AccountView,
   token_program: &'a AccountView,
   filler_accounts: &'a [AccountView],
) -> Result<(u64, [u64; MAX_NUMBER_OF_MMS]), ProgramError> {
   let mut enc_needed = [false; MAX_NUMBER_OF_MMS];
   let mut enc_bumps = [0u8; MAX_NUMBER_OF_MMS];
   let mut enc_seed_bufs = [const { MaybeUninit::<[Seed; 4]>::uninit() }; MAX_NUMBER_OF_MMS];

   let mut batch_data = [const { MaybeUninit::<u8>::uninit() };
      1 + SETTLE_BET_TOKEN_BATCH_IX_CAP * (2 + SETTLE_TOKEN_BATCH_MAX_INNER_DATA)];
   let mut batch_ix_accounts =
      [const { MaybeUninit::<InstructionAccount>::uninit() }; SETTLE_BET_TOKEN_BATCH_CPI_ACCOUNTS];
   let mut batch_accounts =
      [const { MaybeUninit::<CpiAccount>::uninit() }; SETTLE_BET_TOKEN_BATCH_CPI_ACCOUNTS];
   let mut batch = Batch::new(&mut batch_data, &mut batch_ix_accounts, &mut batch_accounts)?;

   let same_dest = address_eq(stake_dest_ata.address(), profit_dest_ata.address());
   let num_fillers = fillers.len();
   let mut total_mm_profit = 0u64;
   let mut per_filler_paid = [0u64; MAX_NUMBER_OF_MMS];
   let mut any_transfer = false;

   for i in 0..num_fillers {
      let filler = fillers[i];
      if filler.amount == 0 {
         continue;
      }
      if unlikely(address_eq(&filler.mm_address, &SYSTEM_ID)) {
         log!("settle_bet: filler mm address is invalid");
         return Err(ProgramError::InvalidAccountData);
      }

      let base = i * ACCOUNTS_PER_FILLER;
      let mm = &filler_accounts[base];
      let mm_config = &filler_accounts[base + 1];
      let mm_enc = &filler_accounts[base + 2];
      let mm_liab = &filler_accounts[base + 3];

      if unlikely(!address_eq(&filler.mm_address, &mm.address())) {
         log!("settle_bet: filler mm address is invalid");
         return Err(ProgramError::InvalidAccountData);
      }
      if unlikely(!verify_mm_config_pda(mm_config, mm)) {
         log!("settle_bet: invalid mm config pda");
         return Err(ProgramError::InvalidAccountData);
      }
      let Some(enc_bump) = verify_mm_encumbrance_pda(mm_enc, mm, mint.address()) else {
         return Err(ProgramError::InvalidAccountData);
      };
      verify_vault_liability_ata(true, mm_liab, mm_enc, mint, token_program)?;

      let (stake_back, profit_paid) = filler_payout_amounts(header.result, &filler)?;
      total_mm_profit = total_mm_profit
         .checked_add(profit_paid)
         .ok_or(ProgramError::ArithmeticOverflow)?;

      if same_dest {
         let total_out = stake_back
            .checked_add(profit_paid)
            .ok_or(ProgramError::ArithmeticOverflow)?;
         if total_out > 0 && !address_eq(mm_liab.address(), profit_dest_ata.address()) {
            Transfer::new(mm_liab, profit_dest_ata, mm_enc, total_out).into_batch(&mut batch)?;
            enc_needed[i] = true;
            enc_bumps[i] = enc_bump;
            per_filler_paid[i] = total_out;
            any_transfer = true;
         }
      } else {
         let mut paid_i = 0u64;
         if stake_back > 0 && !address_eq(mm_liab.address(), stake_dest_ata.address()) {
            Transfer::new(mm_liab, stake_dest_ata, mm_enc, stake_back).into_batch(&mut batch)?;
            enc_needed[i] = true;
            enc_bumps[i] = enc_bump;
            paid_i = paid_i
               .checked_add(stake_back)
               .ok_or(ProgramError::ArithmeticOverflow)?;
            any_transfer = true;
         }
         if profit_paid > 0 && !address_eq(mm_liab.address(), profit_dest_ata.address()) {
            Transfer::new(mm_liab, profit_dest_ata, mm_enc, profit_paid).into_batch(&mut batch)?;
            enc_needed[i] = true;
            enc_bumps[i] = enc_bump;
            paid_i = paid_i
               .checked_add(profit_paid)
               .ok_or(ProgramError::ArithmeticOverflow)?;
            any_transfer = true;
         }
         per_filler_paid[i] = paid_i;
      }
   }

   if any_transfer {
      for i in 0..num_fillers {
         if enc_needed[i] {
            let mm = &filler_accounts[i * ACCOUNTS_PER_FILLER];
            enc_seed_bufs[i].write([
               Seed::from(MM_ENCUMBRANCE_PDA_SEED),
               Seed::from(mm.address().as_ref()),
               Seed::from(header.market_id.mint.as_ref()),
               Seed::from(core::slice::from_ref(&enc_bumps[i])),
            ]);
         }
      }

      let mut signers = [const { MaybeUninit::<Signer>::uninit() }; MAX_NUMBER_OF_MMS];
      let mut n_signers = 0usize;
      for i in 0..num_fillers {
         if enc_needed[i] {
            signers[n_signers]
               .write(Signer::from(unsafe { enc_seed_bufs[i].assume_init_ref() }));
            n_signers += 1;
         }
      }
      // SAFETY: batch accounts/signers validated by settle path above.
      unsafe {
         batch.invoke_signed_unchecked(core::slice::from_raw_parts(
            signers.as_ptr().cast::<Signer>(),
            n_signers,
         ))?;
      }
   }

   Ok((total_mm_profit, per_filler_paid))
}
