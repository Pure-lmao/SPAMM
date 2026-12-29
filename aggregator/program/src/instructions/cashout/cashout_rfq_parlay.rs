//! RFQ cashout of a parlay ticket.
//!
//! Accounts: **17** fixed + **7** MM.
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
//! **MM (7)**
//! 0. `mm_program` (readonly)
//! 1. `mm_config_pda` (writable)
//! 2. `mm_encumbrance_pda` (writable)
//! 3. `mm_liability_token_account` (writable)
//! 4. `mm_token_account` (writable)
//! 5. `mm_info_pda` (writable)
//! 6. `mm_netting_pda` (writable) — Mode 0 SGP netting PDA if netted self-fill, else system program
//!
//! Data: [`FillRfqParlayCashoutIxData`] + ed25519 signature.

use pinocchio::{
   address::address_eq, AccountView, ProgramResult, cpi::{Seed, Signer, invoke_signed},
   error::ProgramError, instruction::{InstructionAccount, InstructionView},
};
use pinocchio_log::log;

use crate::{
   constants::{MAX_RFQ_PARLAY_LEGS, RFQ_NETWORK_DOMAIN},
   errors::SpammError,
   helpers::{frontend_cpi_account, 
      cashout_helpers::{
         CashoutFillPreamble, OpenLiveCashoutEscrow, ParlayCashoutOrigTicket, accept_cashout_payment,
         cashout_payment_dest, finish_cashout_parlay, maybe_open_live_cashout_escrow,
         pay_cashout_from_free_liability, unwind_pregame_parlay_self_fill,
         validate_parlay_cashout_orig_ticket,
         verify_cashout_fill_preamble, verify_cashout_mm_encumbrance, verify_ticket_feepayer,
      },
      clock_unix_timestamp_u64, get_token_account_balance, verify_mm_config_pda, verify_mm_info_pda,
      verify_mm_program_executable, verify_self_program, verify_vault_mm_token_account,
   },
   rfq_verify::verify_rfq_ed25519_signature_parts,
   state::{
      account_mm_info::consume_rfq_maker_salt, CashoutSnapshot, FillRfqIxData,
      FillRfqParlayCashoutIxData, MM_INFO_SEED, MmAccountConfig, ParlayBetAccountData,
      ParlayLegQuoted, RfqCashoutParlayMessageHeader, FILL_CASHOUT_PARLAY_RFQ_IX_DISCRIMINATOR,
      PARLAY_LEG_QUOTED_LEN, RFQ_CASHOUT_PARLAY_MESSAGE_HEADER_LEN, RFQ_CASHOUT_PARLAY_MESSAGE_KIND,
      write_parlay_leg_quoted,
   },
};

pub const FILL_RFQ_PARLAY_CASHOUT_IX_DISCRIMINATOR: u8 = 93;

/// Scalars needed after ticket validation — avoids a second ix decode on the finish frame.
#[derive(Clone, Copy)]
struct RfqParlayCashoutIxMeta {
   cashout_id: u64,
   amount: u64,
   max_payment: u64,
   num_legs: u8,
}

#[inline(never)]
pub fn process(accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
   if accounts.len() < 17 {
      log!("fill_rfq_parlay_cashout: accounts mismatch");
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
      label: "fill_rfq_parlay_cashout",
   })?;
   run_fill_rfq_parlay_cashout(accounts, data)
}

/// Owns ticket (~3944B). Slice args keep the frame under 4KiB.
#[inline(never)]
fn run_fill_rfq_parlay_cashout(accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
   let now = {
      let clock_sysvar = accounts.get(16).ok_or(ProgramError::NotEnoughAccountKeys)?;
      clock_unix_timestamp_u64(clock_sysvar)?
   };
   let mut ticket = ParlayCashoutOrigTicket::blank();
   let mut snapshots = [CashoutSnapshot::zeroed(); MAX_RFQ_PARLAY_LEGS];
   let (encumbrance_pda_bump, mm_info_bump, meta) =
      decode_validate_rfq_parlay_cashout(accounts, data, now, &mut ticket, &mut snapshots)?;
   finish_rfq_parlay_cashout_after_ticket(
      accounts,
      now,
      &ticket,
      encumbrance_pda_bump,
      mm_info_bump,
      meta,
      &snapshots[..meta.num_legs as usize],
   )
}

/// Owns decoded RFQ ix (~448B) + verifies ed25519 on a deeper frame; writes ticket + snapshots via out-params.
#[inline(never)]
fn decode_validate_rfq_parlay_cashout(
   accounts: &mut [AccountView],
   data: &[u8],
   now: u64,
   ticket: &mut ParlayCashoutOrigTicket,
   snapshots_out: &mut [CashoutSnapshot; MAX_RFQ_PARLAY_LEGS],
) -> Result<(u8, u8, RfqParlayCashoutIxMeta), ProgramError> {
   let (fixed, mm_rest) = accounts.split_at_mut(17);
   let ticket_feepayer = &fixed[2];
   let user = &fixed[3];
   let bet_pda = &fixed[5];
   let mint = &fixed[11];
   let token_program = &fixed[12];

   let (parsed, sig) = FillRfqParlayCashoutIxData::decode_with_signature(data)?;
   let ix_data_meta = RfqParlayCashoutIxMeta {
      cashout_id: parsed.cashout_id,
      amount: parsed.amount,
      max_payment: parsed.max_payment,
      num_legs: parsed.num_legs,
   };
   let num_legs = ix_data_meta.num_legs as usize;
   snapshots_out[..num_legs].copy_from_slice(&parsed.snapshots[..num_legs]);
   let [
      mm_program,
      mm_config,
      mm_encumbrance_pda,
      mm_liability_token_account,
      mm_token_account,
      mm_info_pda,
      _mm_netting_pda,
   ] = mm_rest else {
      return Err(ProgramError::NotEnoughAccountKeys);
   };

   validate_parlay_cashout_orig_ticket(
      user,
      bet_pda,
      mint,
      parsed.orig_bet_id,
      parsed.amount,
      parsed.num_legs,
      &parsed.snapshots,
      None,
      ticket,
   )?;
   verify_ticket_feepayer(ticket_feepayer, &ticket.orig_feepayer)?;
   verify_mm_program_executable(mm_program)?;
   if !verify_mm_config_pda(mm_config, mm_program) {
      return Err(SpammError::MmNotRegistered.into());
   }
   let mm_info_bump = verify_mm_info_pda(mm_info_pda, mm_program, true)?;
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
   if parsed.offer_expiry < now {
      return Err(SpammError::QuoteExpired.into());
   }
   if !accept_cashout_payment(parsed.max_payment, parsed.min_payout, ticket.payout_removed) {
      return Err(SpammError::SlippageExceeded.into());
   }
   verify_rfq_parlay_cashout_sig(
      user.address(),
      mm_program.address(),
      mm_config,
      bet_pda,
      ticket,
      &parsed,
      &sig,
   )?;
   consume_rfq_maker_salt(
      mm_info_pda,
      now,
      parsed.offer_expiry,
      parsed.maker_salt,
   )?;
   Ok((encumbrance_pda_bump, mm_info_bump, ix_data_meta))
}

/// Ticket borrowed from `run_fill_rfq_parlay_cashout`; ix scalars from `meta` (no second decode).
#[inline(never)]
fn finish_rfq_parlay_cashout_after_ticket(
   accounts: &mut [AccountView],
   now: u64,
   ticket: &ParlayCashoutOrigTicket,
   encumbrance_pda_bump: u8,
   mm_info_bump: u8,
   meta: RfqParlayCashoutIxMeta,
   snapshots: &[CashoutSnapshot],
) -> ProgramResult {
   let (fixed, mm_rest) = accounts.split_at_mut(17);
   // Exact fixed layout (17). Prefixed slots already checked in preamble / unused on this path.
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
      _clock_sysvar,
   ] = fixed else {
      return Err(ProgramError::NotEnoughAccountKeys);
   };
   let frontend = frontend_cpi_account(frontend, system_program);

   let [
      mm_program,
      mm_config,
      mm_encumbrance_pda,
      mm_liability_token_account,
      mm_token_account,
      mm_info_pda,
      mm_netting_pda,
   ] = mm_rest
   else {
      return Err(ProgramError::NotEnoughAccountKeys);
   };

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
      cashout_id: meta.cashout_id,
      timestamp: now,
      amount: meta.amount,
      payout_removed: ticket.payout_removed,
      payment: meta.max_payment,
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
         meta.num_legs as usize,
         ticket.orig_amount,
         ticket.orig_payout,
         meta.amount,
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
      meta.max_payment,
   )?;
   invoke_fill_rfq_parlay_cashout_mm(
      user,
      frontend,
      mm_program,
      mm_config,
      mm_token_account,
      payment_dest,
      mint,
      token_program,
      mm_info_pda,
      mm_info_bump,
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
      meta.cashout_id,
      meta.amount,
      meta.num_legs,
      snapshots,
      ticket.payout_removed,
      ticket.delay,
      ticket.orig_amount,
      ticket.orig_payout,
      ticket.orig_bet_id,
      ticket.orig_feepayer,
      ticket.orig_filler,
      now,
      escrow_ata,
      payment_before,
      meta.max_payment,
      self_fill_burned,
      precomputed_grid_split,
   )
}

#[inline(never)]
fn invoke_fill_rfq_parlay_cashout_mm(
   user: &AccountView,
   frontend: &AccountView,
   mm_program: &AccountView,
   mm_config: &AccountView,
   mm_token_account: &AccountView,
   payment_dest: &AccountView,
   mint: &AccountView,
   token_program: &AccountView,
   mm_info_pda: &AccountView,
   mm_info_bump: u8,
   amount_to_send: u64,
) -> ProgramResult {
   let cpi = FillRfqIxData {
      instruction_discriminator: FILL_CASHOUT_PARLAY_RFQ_IX_DISCRIMINATOR,
      amount_to_send,
   };
   let mut cpi_buf = [0u8; FillRfqIxData::WIRE_LEN];
   cpi.write_wire(&mut cpi_buf)?;
   let metas = [
      InstructionAccount::new(user.address(), false, false),
      InstructionAccount::new(frontend.address(), false, false),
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
         accounts: &metas,
         data: &cpi_buf,
      },
      &[
         user.as_ref(),
         frontend.as_ref(),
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

const RFQ_CASHOUT_PARLAY_LEGS_BUF_LEN: usize = MAX_RFQ_PARLAY_LEGS * PARLAY_LEG_QUOTED_LEN;

/// Legs wire lives on the program heap (Solana) / caller-owned buffer (host) so the SBF frame stays under 4KiB.
#[inline(always)]
fn rfq_cashout_parlay_legs_scratch<'a>(
   #[cfg_attr(target_os = "solana", allow(unused_variables))] host_buf: &'a mut [u8],
) -> &'a mut [u8] {
   #[cfg(target_os = "solana")]
   {
      // Program heap base (`no_allocator!` / bump region). Safe: verify finishes before any CPI.
      const HEAP: usize = 0x300000000;
      unsafe { core::slice::from_raw_parts_mut(HEAP as *mut u8, RFQ_CASHOUT_PARLAY_LEGS_BUF_LEN) }
   }
   #[cfg(not(target_os = "solana"))]
   {
      host_buf
   }
}

/// Header on stack + legs on heap; verify via parts (same pattern as `fill_rfq_parlay`).
#[inline(never)]
fn verify_rfq_parlay_cashout_sig(
   user: &pinocchio::Address,
   mm_program: &pinocchio::Address,
   mm_config: &AccountView,
   bet_pda: &AccountView,
   ticket: &ParlayCashoutOrigTicket,
   parsed: &FillRfqParlayCashoutIxData,
   sig: &[u8; 64],
) -> ProgramResult {
   let n = parsed.num_legs as usize;
   let mut header = [0u8; RFQ_CASHOUT_PARLAY_MESSAGE_HEADER_LEN];
   RfqCashoutParlayMessageHeader {
      network_domain: RFQ_NETWORK_DOMAIN,
      kind: RFQ_CASHOUT_PARLAY_MESSAGE_KIND,
      user: *user,
      orig_bet_id: parsed.orig_bet_id,
      cashout_id: parsed.cashout_id,
      amount: parsed.amount,
      max_payment: parsed.max_payment,
      offer_expiry: parsed.offer_expiry,
      maker_salt: parsed.maker_salt,
      filler_address: ticket.orig_filler,
      orig_amount: ticket.orig_amount,
      orig_payout: ticket.orig_payout,
      orig_timestamp: ticket.orig_timestamp,
      mm_program_id: *mm_program,
      is_negated: ticket.is_negated,
      num_legs: parsed.num_legs,
   }
   .write_header(&mut header)?;

   #[cfg(target_os = "solana")]
   let mut host_buf = [];
   #[cfg(not(target_os = "solana"))]
   let mut host_buf = [0u8; RFQ_CASHOUT_PARLAY_LEGS_BUF_LEN];
   let legs_out = rfq_cashout_parlay_legs_scratch(&mut host_buf);
   {
      let raw = bet_pda.try_borrow()?;
      for i in 0..n {
         let leg = ParlayBetAccountData::decode_leg(raw.as_ref(), i)?;
         let quoted = ParlayLegQuoted {
            market_id: leg.market_id,
            side: leg.side,
            event_state_sequence: parsed.snapshots[i].event_state_sequence,
            event_game_state: parsed.snapshots[i].event_game_state,
            odds_scaled: leg.odds_scaled,
         };
         let off = i * PARLAY_LEG_QUOTED_LEN;
         write_parlay_leg_quoted(
            &mut legs_out[off..off + PARLAY_LEG_QUOTED_LEN],
            core::slice::from_ref(&quoted),
         )?;
      }
   }

   let rfq_signer = MmAccountConfig::read_rfq_signer(mm_config.try_borrow()?.as_ref())?;
   verify_rfq_ed25519_signature_parts(
      &rfq_signer,
      sig,
      &[&header, &legs_out[..n * PARLAY_LEG_QUOTED_LEN]],
   )
}
