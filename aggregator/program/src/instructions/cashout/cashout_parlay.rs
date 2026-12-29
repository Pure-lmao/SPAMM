//! Single-MM cashout of a parlay ticket.
//!
//! Accounts: **17** then **7 + 2 × L** (`L` = `num_legs`, 2..=20).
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
//! **MM (7 + 2 × L)**
//! 0. `mm_program` (readonly)
//! 1. `mm_config_pda` (writable)
//! 2. `mm_encumbrance_pda` (writable)
//! 3. `mm_liability_token_account` (writable)
//! 4. `mm_token_account` (writable)
//! 5. `mm_info_pda` (writable) — checked `!blacklisted`, signs fill CPI (`open_cashout_tickets` lives on `mm_encumbrance_pda`)
//! 6. `mm_netting_pda` (writable) — Mode 0 SGP netting PDA if netted self-fill, else system program
//! 7+2*i. `mm_market_data` (readonly),
//!    `mm_event_state` (readonly) per leg *i*

use pinocchio::{
   address::address_eq, AccountView, ProgramResult, cpi::{Seed, Signer, invoke_signed},
   error::ProgramError, instruction::{InstructionAccount, InstructionView},
};
use pinocchio_log::log;

use crate::{
   constants::MAX_PARLAY_LEGS,
   errors::SpammError,
   helpers::{frontend_cpi_account, 
      clock_unix_timestamp_u64, get_token_account_balance, verify_mm_config_pda, verify_mm_info_pda,
      verify_mm_program_executable, verify_self_program, verify_vault_mm_token_account,
      cashout_helpers::{
         accept_cashout_payment, cashout_payment_dest, cpi_get_cashout_quote_parlay, finish_cashout_parlay,
         maybe_open_live_cashout_escrow, OpenLiveCashoutEscrow, parse_cashout_quote_return_for_mm, pay_cashout_from_free_liability,
         unwind_pregame_parlay_self_fill, validate_parlay_cashout_orig_ticket, verify_cashout_fill_preamble, CashoutFillPreamble, verify_cashout_mm_encumbrance,
         verify_ticket_feepayer, ParlayCashoutOrigTicket,
      },
   },
   state::{
      CashoutSnapshot, FillCashoutParlayQuoteIxData, FillParlayCashoutIxData,
      FILL_CASHOUT_PARLAY_QUOTE_IX_DISCRIMINATOR, GET_CASHOUT_QUOTE_PARLAY_IX_HEADER_LEN,
      MM_INFO_SEED, PARLAY_LEG_SEL_LEN, get_cashout_quote_parlay_ix_wire_len,
      write_cashout_quote_parlay_from_bet,
   },
};

pub const FILL_PARLAY_CASHOUT_IX_DISCRIMINATOR: u8 = 91;

/// Scalars needed after ticket validation — keeps the fat ix decode off the ticket frame.
#[derive(Clone, Copy)]
struct ParlayCashoutIxMeta {
   cashout_id: u64,
   amount: u64,
   min_payout: u64,
   num_legs: u8,
}

#[inline(never)]
pub fn process(accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
   // Fixed prefix is 17; MM accounts follow (checked later).
   if accounts.len() < 17 {
      log!("fill_parlay_cashout: accounts mismatch");
      return Err(ProgramError::NotEnoughAccountKeys);
   }
   verify_self_program(&accounts[10])?;
   verify_cashout_fill_preamble(&CashoutFillPreamble {
      feepayer: &accounts[0],
      user: &accounts[3],
      user_ata: &accounts[4],
      cashout_pda: &accounts[6],
      config_pda: &accounts[9],
      mint: &accounts[11],
      token_program: &accounts[12],
      associated_token_program: &accounts[13],
      rent_sysvar: &accounts[14],
      system_program: &accounts[15],
      clock_sysvar: &accounts[16],
      label: "fill_parlay_cashout",
   })?;
   run_fill_parlay_cashout(accounts, data)
}

/// Owns the fat ticket (~3944B). Takes the accounts slice (not 20 pointer args) so the frame fits.
#[inline(never)]
fn run_fill_parlay_cashout(accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
   let mut ticket = ParlayCashoutOrigTicket::blank();
   let mut snapshots = [CashoutSnapshot::zeroed(); MAX_PARLAY_LEGS];
   let (encumbrance_pda_bump, mm_info_bump, meta) =
      validate_mm_and_ticket_for_parlay_cashout(accounts, data, &mut ticket, &mut snapshots)?;
   finish_fill_parlay_cashout_after_ticket(
      accounts,
      &ticket,
      encumbrance_pda_bump,
      mm_info_bump,
      meta,
      &snapshots[..meta.num_legs as usize],
   )
}

/// Owns decoded ix (~240B); writes ticket + snapshots via out-params (caller's frame).
#[inline(never)]
fn validate_mm_and_ticket_for_parlay_cashout(
   accounts: &mut [AccountView],
   data: &[u8],
   ticket: &mut ParlayCashoutOrigTicket,
   snapshots_out: &mut [CashoutSnapshot; MAX_PARLAY_LEGS],
) -> Result<(u8, u8, ParlayCashoutIxMeta), ProgramError> {
   let (fixed, mm_accounts) = accounts.split_at_mut(17);
   let ticket_feepayer = &fixed[2];
   let user = &fixed[3];
   let bet_pda = &fixed[5];
   let mint = &fixed[11];
   let token_program = &fixed[12];

   let parsed = FillParlayCashoutIxData::decode(data)?;
   let ix_data_meta = ParlayCashoutIxMeta {
      cashout_id: parsed.cashout_id,
      amount: parsed.amount,
      min_payout: parsed.min_payout,
      num_legs: parsed.num_legs,
   };
   let num_legs = ix_data_meta.num_legs as usize;
   snapshots_out[..num_legs].copy_from_slice(&parsed.snapshots[..num_legs]);
   let mm_fixed = 7;
   if mm_accounts.len() != mm_fixed + 2 * num_legs {
      return Err(ProgramError::NotEnoughAccountKeys);
   }
   let mm_program = &mm_accounts[0];
   let mm_config = &mm_accounts[1];
   let mm_encumbrance_pda = &mm_accounts[2];
   let mm_liability_token_account = &mm_accounts[3];
   let mm_token_account = &mm_accounts[4];
   let mm_info_pda = &mm_accounts[5];
   let leg_accounts = &mm_accounts[mm_fixed..];

   validate_parlay_cashout_orig_ticket(
      user,
      bet_pda,
      mint,
      parsed.orig_bet_id,
      parsed.amount,
      parsed.num_legs,
      &parsed.snapshots,
      Some((mm_program, leg_accounts)),
      ticket,
   )?;
   verify_ticket_feepayer(ticket_feepayer, &ticket.orig_feepayer)?;
   verify_mm_program_executable(mm_program)?;
   let mm_info_bump = verify_mm_info_pda(mm_info_pda, mm_program, true)?;
   if !verify_mm_config_pda(mm_config, mm_program) {
      return Err(SpammError::MmNotRegistered.into());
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
   Ok((encumbrance_pda_bump, mm_info_bump, ix_data_meta))
}

/// Owns `legs_buf`. Ticket is borrowed (lives on `run_fill_parlay_cashout`).
#[inline(never)]
fn finish_fill_parlay_cashout_after_ticket(
   accounts: &mut [AccountView],
   ticket: &ParlayCashoutOrigTicket,
   encumbrance_pda_bump: u8,
   mm_info_bump: u8,
   ix_data_meta: ParlayCashoutIxMeta,
   snapshots: &[CashoutSnapshot],
) -> ProgramResult {
   let (fixed, mm_accounts) = accounts.split_at_mut(17);
   // Exact fixed layout (17). `config_pda` / `associated_token_program` already checked in preamble.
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
      _aggregator_program,
      mint,
      token_program,
      _associated_token_program,
      rent_sysvar,
      system_program,
      clock_sysvar,
   ] = fixed else {
      return Err(ProgramError::NotEnoughAccountKeys);
   };
   let frontend = frontend_cpi_account(frontend, system_program);

   let num_legs = ix_data_meta.num_legs as usize;
   let mm_fixed = 7;
   let (mm_head, leg_accounts) = mm_accounts.split_at_mut(mm_fixed);
   let [
      mm_program,
      mm_config,
      mm_encumbrance_pda,
      mm_liability_token_account,
      mm_token_account,
      mm_info_pda,
      mm_netting_pda,
   ] = mm_head
   else {
      return Err(ProgramError::NotEnoughAccountKeys);
   };

   let max_payment = quote_parlay_cashout_mm(
      user,
      frontend,
      clock_sysvar,
      mm_program,
      mm_config,
      leg_accounts,
      bet_pda,
      ix_data_meta.amount,
      ix_data_meta.min_payout,
      num_legs,
      snapshots,
      ticket.payout_removed,
   )?;
   let timestamp = clock_unix_timestamp_u64(clock_sysvar)?;
   maybe_open_live_cashout_escrow(&mut OpenLiveCashoutEscrow {
      delay: ticket.delay,
      feepayer,
      user,
      escrow_pda,
      escrow_ata,
      mint,
      token_program,
      rent_sysvar,
      system_program,
      orig_bet_id: ticket.orig_bet_id,
      cashout_id: ix_data_meta.cashout_id,
      timestamp: timestamp,
      amount: ix_data_meta.amount,
      payout_removed: ticket.payout_removed,
      payment: max_payment,
      market_maker: mm_program.address(),
      is_parlay: true,
   })?;

   let self_fill_burned = !ticket.delay && address_eq(&ticket.orig_filler, mm_program.address());
   let precomputed_grid_split = if self_fill_burned {
      Some(unwind_pregame_parlay_self_fill(
         config_pda,
         mm_encumbrance_pda,
         mm_netting_pda,
         mm_program.address(),
         bet_pda,
         num_legs,
         ticket.orig_amount,
         ticket.orig_payout,
         ix_data_meta.amount,
         ticket.payout_removed,
      )?)
   } else {
      None
   };

   let payment_dest: &AccountView = cashout_payment_dest(ticket.delay, escrow_ata, user_ata);
   let payment_before = get_token_account_balance(payment_dest)?;
   let amount_to_send = pay_cashout_from_free_liability(
      mm_encumbrance_pda,
      encumbrance_pda_bump,
      mm_program.address(),
      mint.address(),
      mm_liability_token_account,
      payment_dest,
      max_payment,
   )?;
   let _ = config_pda;
   invoke_fill_cashout_parlay_quote(
      user,
      mm_program,
      mm_config,
      mm_token_account,
      payment_dest,
      mint,
      token_program,
      mm_info_pda,
      mm_info_bump,
      ix_data_meta.amount,
      amount_to_send,
   )?;

   finish_cashout_parlay(
      feepayer,
      ticket_feepayer,
      user,
      user_ata,
      bet_pda,
      cashout_pda,
      rent_sysvar,
      mm_encumbrance_pda,
      mm_program.address(),
      ix_data_meta.cashout_id,
      ix_data_meta.amount,
      ix_data_meta.num_legs,
      snapshots,
      ticket.payout_removed,
      ticket.delay,
      ticket.orig_amount,
      ticket.orig_payout,
      ticket.orig_bet_id,
      ticket.orig_feepayer,
      ticket.orig_filler,
      timestamp,
      escrow_ata,
      payment_before,
      max_payment,
      self_fill_burned,
      precomputed_grid_split,
   )
}

#[inline(never)]
fn quote_parlay_cashout_mm(
   user: &AccountView,
   frontend: &AccountView,
   clock_sysvar: &AccountView,
   mm_program: &AccountView,
   mm_config: &AccountView,
   leg_accounts: &[AccountView],
   bet_pda: &AccountView,
   amount: u64,
   min_payout: u64,
   num_legs: usize,
   snapshots: &[CashoutSnapshot],
   payout_removed: u64,
) -> Result<u64, ProgramError> {
   let wire_len = get_cashout_quote_parlay_ix_wire_len(num_legs);
   let mut qbuf = [0u8; GET_CASHOUT_QUOTE_PARLAY_IX_HEADER_LEN + MAX_PARLAY_LEGS * PARLAY_LEG_SEL_LEN];
   if wire_len > qbuf.len() {
      return Err(ProgramError::InvalidInstructionData);
   }
   pack_cashout_quote_parlay_ix(
      &mut qbuf[..wire_len],
      amount,
      payout_removed,
      min_payout,
      num_legs,
      bet_pda,
      snapshots,
   )?;

   if !cpi_get_cashout_quote_parlay(
      num_legs,
      &qbuf[..wire_len],
      user,
      frontend,
      clock_sysvar,
      mm_program,
      mm_config,
      leg_accounts,
   ) {
      return Err(SpammError::NoQuotesAvailable.into());
   }
   let Some(max_payment) = parse_cashout_quote_return_for_mm(mm_program) else {
      return Err(SpammError::NoQuotesAvailable.into());
   };
   if !accept_cashout_payment(max_payment, min_payout, payout_removed) {
      return Err(SpammError::SlippageExceeded.into());
   }
   Ok(max_payment)
}

#[inline(never)]
fn pack_cashout_quote_parlay_ix(
   out: &mut [u8],
   amount: u64,
   payout_removed: u64,
   min_payout: u64,
   num_legs: usize,
   bet_pda: &AccountView,
   snapshots: &[CashoutSnapshot],
) -> Result<(), ProgramError> {
   let raw = bet_pda.try_borrow()?;
   write_cashout_quote_parlay_from_bet(
      out,
      amount,
      payout_removed,
      min_payout,
      num_legs,
      raw.as_ref(),
      snapshots,
   )
}

#[inline(never)]
fn invoke_fill_cashout_parlay_quote(
   user: &AccountView,
   mm_program: &AccountView,
   mm_config: &AccountView,
   mm_token_account: &AccountView,
   payment_dest: &AccountView,
   mint: &AccountView,
   token_program: &AccountView,
   mm_info_pda: &AccountView,
   mm_info_bump: u8,
   amount: u64,
   amount_to_send: u64,
) -> ProgramResult {
   let fill_ix = FillCashoutParlayQuoteIxData {
      instruction_discriminator: FILL_CASHOUT_PARLAY_QUOTE_IX_DISCRIMINATOR,
      amount,
      amount_to_send,
   };
   let mut fill_buf = [0u8; FillCashoutParlayQuoteIxData::WIRE_LEN];
   fill_ix.write_wire(&mut fill_buf)?;
   let fill_metas = [
      InstructionAccount::new(user.address(), false, false),
      InstructionAccount::new(mm_info_pda.address(), false, true),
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
         accounts: &fill_metas,
         data: &fill_buf,
      },
      &[
         user.as_ref(),
         mm_info_pda.as_ref(),
         mm_config.as_ref(),
         mm_token_account.as_ref(),
         payment_dest.as_ref(),
         mint.as_ref(),
         token_program.as_ref(),
      ],
      &[Signer::from(&seeds)],
   )
}
