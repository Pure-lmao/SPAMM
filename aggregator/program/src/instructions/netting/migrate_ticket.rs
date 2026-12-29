//! Bidirectional Mode 0 <-> Mode 1 ticket migration instructions for Mode 2 (Hybrid) vaults:
//! - `migrate_bet_mode0_to_mode1` (disc `156`)
//! - `migrate_bet_mode1_to_mode0` (disc `157`)
//! - `migrate_parlay_mode0_to_mode1` (disc `158`)
//! - `migrate_parlay_mode1_to_mode0` (disc `159`)
//!
//! Accepts all `PromoType` variants on `Bet`/`Parlay` PDAs as well as novated
//! `Cashout`/`CashoutParlay` tickets once their `CashoutEscrow` is closed.
//! `migrate_*_mode1_to_mode0` bypasses `NettingCommonHeader.route_new_to_mode1`.

use pinocchio::{
   AccountView, Address, ProgramResult, address::address_eq, error::ProgramError, hint::unlikely,
};
use pinocchio_log::log;
use zeropod::{Layout, ZeroPod};

use crate::{
   ID,
   constants::MAX_RFQ_PARLAY_LEGS,
   errors::SpammError,
   helpers::{
      compute_parlay_tth_from_account, get_encumbrance, get_encumbrance_mode0,
      get_encumbrance_mode1, get_portfolio_mode, is_netting_operator_approved,
      pull_mm_liability_shortfall, read_parlay_leg_tuple, require_no_live_cashout_escrow,
      unwind_parlay_mode0_sgp, verify_bet_pda_address,
      verify_cashout_parlay_pda_address, verify_cashout_pda_address, verify_config_pda,
      verify_mint, verify_mm_config_pda, verify_mm_encumbrance_pda, verify_mm_info_pda,
      verify_mm_program_executable, verify_mode1_prover_auth, verify_netting_pda,
      verify_parlay_pda_address, verify_rent_sysvar, verify_self_program, verify_system_program,
      verify_token_account, verify_token_program,
   },
   state::{
      BET_ACCOUNT_DISCRIMINATOR, BetAccountData, CASHOUT_ACCOUNT_DISCRIMINATOR,
      CASHOUT_PARLAY_ACCOUNT_DISCRIMINATOR, CASHOUT_PARLAY_HEADER_LEN, CashoutAccountData,
      CashoutParlayAccountData, CashoutParlayHeader, GridLegSpec, MarketId, MmEncumbrancePdaData,
      NETTING_ROUTE_MODE0_NETTED, NETTING_ROUTE_MODE1_STREAMING,
      PARLAY_BET_ACCOUNT_DISCRIMINATOR, PARLAY_BET_HEADER_LEN, PORTFOLIO_MODE_HYBRID,
      ParlayBetAccountData, ParlayBetAccountHeader,
      account_bet::{BetFiller, BetResult},
      account_netting::{
         apply_fill_single_netting, apply_fill_sgp_netting, apply_settle_single_netting,
         preview_sgp_netting_ignore_freeze, preview_single_netting_ignore_freeze,
      },
      account_parlay_bet::parlay_leg_rollback_deadline,
      account_portfolio::{
         compute_single_ticket_type_hash, record_mode1_fill_parlay_with, record_mode1_fill_single,
         record_mode1_settle,
      },
      sgp_live_rollback_mod_profit,
   },
};

pub const MIGRATE_BET_MODE0_TO_MODE1_IX_DISCRIMINATOR: u8 = 156;
pub const MIGRATE_BET_MODE1_TO_MODE0_IX_DISCRIMINATOR: u8 = 157;
pub const MIGRATE_PARLAY_MODE0_TO_MODE1_IX_DISCRIMINATOR: u8 = 158;
pub const MIGRATE_PARLAY_MODE1_TO_MODE0_IX_DISCRIMINATOR: u8 = 159;

struct VaultCtx<'a> {
   mm_program: &'a AccountView,
   mm_info_pda: &'a AccountView,
   mm_info_bump: u8,
   mm_config_pda: &'a AccountView,
   mm_encumbrance_pda: &'a mut AccountView,
   mm_token_account: &'a AccountView,
   mm_liability_token_account: &'a AccountView,
   mint: &'a AccountView,
   token_program: &'a AccountView,
   system_program: &'a AccountView,
}

fn verify_common_accounts(
   authority: &AccountView,
   config_pda: &AccountView,
   aggregator_program: &AccountView,
   mm_program: &AccountView,
   mm_info_pda: &AccountView,
   mm_config_pda: &AccountView,
   mm_encumbrance_pda: &AccountView,
   mm_token_account: &AccountView,
   mm_liability_token_account: &AccountView,
   mint: &AccountView,
   token_program: &AccountView,
   system_program: &AccountView,
) -> Result<u8, ProgramError> {
   verify_self_program(aggregator_program)?;
   verify_config_pda(config_pda, true)?;
   verify_mm_program_executable(mm_program)?;
   if unlikely(!verify_mm_config_pda(mm_config_pda, mm_program)) {
      log!("migrate_ticket: invalid mm config pda");
      return Err(ProgramError::InvalidAccountData);
   }
   let mm_info_bump = verify_mm_info_pda(mm_info_pda, mm_program, false)?;
   verify_mode1_prover_auth(authority, config_pda, mm_program, mm_config_pda)?;
   verify_mint(mint, mint.address())?;
   verify_token_program(token_program)?;
   verify_system_program(system_program)?;
   if verify_mm_encumbrance_pda(mm_encumbrance_pda, mm_program, mint.address()).is_none() {
      log!("migrate_ticket: invalid mm encumbrance pda");
      return Err(ProgramError::InvalidAccountOwner);
   }
   if unlikely(get_portfolio_mode(mm_encumbrance_pda)? != PORTFOLIO_MODE_HYBRID) {
      log!("migrate_ticket: vault is not in Mode 2 (Hybrid)");
      return Err(SpammError::PortfolioModeMismatch.into());
   }
   verify_token_account(
      true,
      mm_token_account,
      mm_config_pda,
      mint,
      token_program,
      true,
   )?;
   verify_token_account(
      true,
      mm_liability_token_account,
      mm_encumbrance_pda,
      mint,
      token_program,
      true,
   )?;
   Ok(mm_info_bump)
}

fn dec_encumbrance_mode0(mm_encumbrance_pda: &mut AccountView, drop: u64) -> ProgramResult {
   if drop == 0 {
      return Ok(());
   }
   let mut raw = mm_encumbrance_pda.try_borrow_mut()?;
   let view = MmEncumbrancePdaData::view_checked_mut(raw.as_mut())?;
   let next = view
      .encumbrance_mode0()
      .checked_sub(drop)
      .ok_or(ProgramError::ArithmeticOverflow)?;
   view.set_encumbrance_mode0(next)?;
   Ok(())
}

fn inc_encumbrance_mode0(mm_encumbrance_pda: &mut AccountView, delta: u64) -> ProgramResult {
   if delta == 0 {
      return Ok(());
   }
   let next = get_encumbrance_mode0(mm_encumbrance_pda)?
      .checked_add(delta)
      .ok_or(ProgramError::ArithmeticOverflow)?;
   let mut raw = mm_encumbrance_pda.try_borrow_mut()?;
   let view = MmEncumbrancePdaData::view_checked_mut(raw.as_mut())?;
   view.set_encumbrance_mode0(next)?;
   Ok(())
}

fn pull_shortfall_if_needed(ctx: &VaultCtx<'_>) -> ProgramResult {
   let required = get_encumbrance(ctx.mm_encumbrance_pda)?;
   pull_mm_liability_shortfall(
      required,
      ctx.mm_program,
      ctx.mm_info_pda,
      ctx.mm_info_bump,
      ctx.mm_config_pda,
      ctx.mm_token_account,
      ctx.mm_liability_token_account,
      ctx.mint,
      ctx.token_program,
      ctx.system_program,
   )
}

struct SingleMeta {
   market_id: MarketId,
   side: u8,
   rollback_deadline: u64,
   mode0_live_cranked: bool,
   filler: BetFiller,
}

fn read_single_ticket_meta(
   ticket_account: &AccountView,
   cashout_escrow_pda: &AccountView,
   mm_program: &Address,
   mint: &Address,
   filler_idx: usize,
) -> Result<(bool, SingleMeta), ProgramError> {
   if unlikely(!ticket_account.owned_by(&ID)) {
      log!("migrate_bet: ticket account not owned by program");
      return Err(ProgramError::InvalidAccountOwner);
   }
   let raw = ticket_account.try_borrow()?;
   let data = raw.as_ref();
   if unlikely(data.is_empty()) {
      return Err(ProgramError::InvalidAccountData);
   }
   let disc = data[0];
   let is_cashout = match disc {
      BET_ACCOUNT_DISCRIMINATOR => false,
      CASHOUT_ACCOUNT_DISCRIMINATOR => true,
      _ => {
         log!("migrate_bet: unexpected ticket discriminator");
         return Err(ProgramError::InvalidAccountData);
      }
   };

   let (result, market_id, side, rollback_deadline, mode0_live_cranked, filler) = if is_cashout {
      let header = CashoutAccountData::header_view(data)?;
      verify_cashout_pda_address(
         ticket_account.address(),
         header.mm(),
         header.cashout_id(),
         header.bump(),
      )?;
      require_no_live_cashout_escrow(
         cashout_escrow_pda,
         header.orig_owner(),
         header.orig_bet_id(),
         false,
      )?;
      let f = CashoutAccountData::decode_filler(data, filler_idx)?;
      (
         BetResult::own(header.result()),
         MarketId::own(header.market_id()),
         header.side(),
         header.rollback_deadline(),
         header.mode0_live_cranked(),
         f,
      )
   } else {
      let header = BetAccountData::header_view(data)?;
      verify_bet_pda_address(
         ticket_account.address(),
         header.owner(),
         header.bet_id(),
         header.bump(),
      )?;
      require_no_live_cashout_escrow(
         cashout_escrow_pda,
         header.owner(),
         header.bet_id(),
         false,
      )?;
      let f = BetAccountData::decode_filler(data, filler_idx)?;
      (
         BetResult::own(header.result()),
         MarketId::own(header.market_id()),
         header.side(),
         header.rollback_deadline(),
         header.mode0_live_cranked(),
         f,
      )
   };

   if unlikely(result != BetResult::Pending) {
      log!("migrate_bet: ticket is not pending");
      return Err(ProgramError::InvalidAccountData);
   }
   if unlikely(!address_eq(&market_id.mint, mint)) {
      log!("migrate_bet: mint mismatch");
      return Err(ProgramError::InvalidAccountData);
   }
   if unlikely(filler.amount == 0 || !address_eq(&filler.mm_address, mm_program)) {
      log!("migrate_bet: invalid filler");
      return Err(ProgramError::InvalidAccountData);
   }

   Ok((
      is_cashout,
      SingleMeta {
         market_id,
         side,
         rollback_deadline,
         mode0_live_cranked,
         filler,
      },
   ))
}

fn patch_single_filler(
   ticket_account: &mut AccountView,
   is_cashout: bool,
   filler_idx: usize,
   netting_route: u8,
   mode1_fill_seq: u64,
) -> ProgramResult {
   let mut raw = ticket_account.try_borrow_mut()?;
   let data = raw.as_mut();
   if is_cashout {
      let mut f = CashoutAccountData::decode_filler(data, filler_idx)?;
      f.netting_route = netting_route;
      f.mode1_fill_seq = mode1_fill_seq;
      CashoutAccountData::write_filler(data, filler_idx, &f)
   } else {
      let mut f = BetAccountData::decode_filler(data, filler_idx)?;
      f.netting_route = netting_route;
      f.mode1_fill_seq = mode1_fill_seq;
      BetAccountData::write_filler(data, filler_idx, &f)
   }
}

/// Disc `156`: migrate a single filler from Mode 0 (`NettingPda`) to Mode 1 (`ActiveBook`).
pub fn process_bet_mode0_to_mode1(accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
   let [
      authority,
      config_pda,
      aggregator_program,
      ticket_account,
      cashout_escrow_pda,
      mm_program,
      mm_info_pda,
      mm_config_pda,
      mm_encumbrance_pda,
      mm_token_account,
      mm_liability_token_account,
      mm_netting_pda,
      mint,
      token_program,
      system_program,
   ] = accounts else {
      log!("migrate_bet_mode0_to_mode1: accounts mismatch");
      return Err(ProgramError::NotEnoughAccountKeys);
   };
   if unlikely(data.len() != 1) {
      log!("migrate_bet_mode0_to_mode1: data len mismatch");
      return Err(ProgramError::InvalidInstructionData);
   }
   let filler_idx = data[0] as usize;

   let mm_info_bump = verify_common_accounts(
      authority,
      config_pda,
      aggregator_program,
      mm_program,
      mm_info_pda,
      mm_config_pda,
      mm_encumbrance_pda,
      mm_token_account,
      mm_liability_token_account,
      mint,
      token_program,
      system_program,
   )?;

   let (is_cashout, meta) = read_single_ticket_meta(
      ticket_account,
      cashout_escrow_pda,
      mm_program.address(),
      mint.address(),
      filler_idx,
   )?;
   if unlikely(meta.filler.netting_route != NETTING_ROUTE_MODE0_NETTED) {
      log!("migrate_bet_mode0_to_mode1: filler is not in Mode 0");
      return Err(SpammError::PortfolioModeMismatch.into());
   }

   let event_wire = meta.market_id.event_id.as_wire_bytes();
   if unlikely(!verify_netting_pda(
      mm_netting_pda,
      mm_program,
      &event_wire,
      meta.market_id.period,
      &meta.market_id.operator,
      &meta.market_id.mint,
   )) {
      log!("migrate_bet_mode0_to_mode1: invalid netting pda");
      return Err(ProgramError::InvalidAccountData);
   }

   let is_live_rb = meta.rollback_deadline != 0 && !meta.mode0_live_cranked;
   let mode0_drop = apply_settle_single_netting(
      mm_netting_pda,
      &meta.market_id,
      meta.side,
      meta.filler.amount,
      meta.filler.reserved_profit,
      is_live_rb,
   )?;
   dec_encumbrance_mode0(mm_encumbrance_pda, mode0_drop)?;

   let total_payout = meta
      .filler
      .amount
      .checked_add(meta.filler.reserved_profit)
      .ok_or(ProgramError::ArithmeticOverflow)?;
   let next_enc_mode1 = get_encumbrance_mode1(mm_encumbrance_pda)?
      .checked_add(total_payout)
      .ok_or(ProgramError::ArithmeticOverflow)?;
   let seq = record_mode1_fill_single(
      config_pda,
      mm_encumbrance_pda,
      next_enc_mode1,
      &meta.market_id,
      meta.side,
      meta.rollback_deadline,
      meta.filler.amount,
      meta.filler.reserved_profit,
   )?;

   patch_single_filler(
      ticket_account,
      is_cashout,
      filler_idx,
      NETTING_ROUTE_MODE1_STREAMING,
      seq,
   )?;

   let ctx = VaultCtx {
      mm_program,
      mm_info_pda,
      mm_info_bump,
      mm_config_pda,
      mm_encumbrance_pda,
      mm_token_account,
      mm_liability_token_account,
      mint,
      token_program,
      system_program,
   };
   pull_shortfall_if_needed(&ctx)
}

/// Disc `157`: migrate a single filler from Mode 1 (`ActiveBook`) to Mode 0 (`NettingPda`).
/// Bypasses `route_new_to_mode1` freeze flag.
pub fn process_bet_mode1_to_mode0(accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
   let [
      authority,
      config_pda,
      aggregator_program,
      ticket_account,
      cashout_escrow_pda,
      mm_program,
      mm_info_pda,
      mm_config_pda,
      mm_encumbrance_pda,
      mm_token_account,
      mm_liability_token_account,
      mm_netting_pda,
      mint,
      token_program,
      system_program,
      rent_sysvar,
   ] = accounts else {
      log!("migrate_bet_mode1_to_mode0: accounts mismatch");
      return Err(ProgramError::NotEnoughAccountKeys);
   };
   if unlikely(data.len() != 1) {
      log!("migrate_bet_mode1_to_mode0: data len mismatch");
      return Err(ProgramError::InvalidInstructionData);
   }
   let filler_idx = data[0] as usize;

   verify_rent_sysvar(rent_sysvar)?;
   let mm_info_bump = verify_common_accounts(
      authority,
      config_pda,
      aggregator_program,
      mm_program,
      mm_info_pda,
      mm_config_pda,
      mm_encumbrance_pda,
      mm_token_account,
      mm_liability_token_account,
      mint,
      token_program,
      system_program,
   )?;

   let (is_cashout, meta) = read_single_ticket_meta(
      ticket_account,
      cashout_escrow_pda,
      mm_program.address(),
      mint.address(),
      filler_idx,
   )?;
   if unlikely(meta.filler.netting_route != NETTING_ROUTE_MODE1_STREAMING) {
      log!("migrate_bet_mode1_to_mode0: filler is not in Mode 1");
      return Err(SpammError::PortfolioModeMismatch.into());
   }
   if unlikely(!is_netting_operator_approved(config_pda, &meta.market_id.operator)?) {
      log!("migrate_bet_mode1_to_mode0: operator not approved for netting");
      return Err(SpammError::OperatorNotNettingApproved.into());
   }

   let event_wire = meta.market_id.event_id.as_wire_bytes();
   if unlikely(!verify_netting_pda(
      mm_netting_pda,
      mm_program,
      &event_wire,
      meta.market_id.period,
      &meta.market_id.operator,
      &meta.market_id.mint,
   )) {
      log!("migrate_bet_mode1_to_mode0: invalid netting pda");
      return Err(ProgramError::InvalidAccountData);
   }

   let is_live_rb = meta.rollback_deadline != 0 && !meta.mode0_live_cranked;
   if preview_single_netting_ignore_freeze(
      mm_netting_pda,
      &meta.market_id,
      meta.side,
      meta.filler.amount,
      meta.filler.reserved_profit,
      is_live_rb,
   )
   .is_none()
   {
      log!("migrate_bet_mode1_to_mode0: ineligible for Mode 0 netting");
      return Err(ProgramError::InvalidInstructionData);
   }

   let mode0_delta = apply_fill_single_netting(
      mm_netting_pda,
      &meta.market_id,
      meta.side,
      meta.filler.amount,
      meta.filler.reserved_profit,
      is_live_rb,
      authority,
      rent_sysvar,
   )?;
   inc_encumbrance_mode0(mm_encumbrance_pda, mode0_delta)?;

   let tth = compute_single_ticket_type_hash(
      &meta.market_id,
      meta.side,
      meta.rollback_deadline,
   );
   record_mode1_settle(
      config_pda,
      mm_encumbrance_pda,
      &tth,
      meta.filler.amount,
      meta.filler.reserved_profit,
      0,
      meta.filler.mode1_fill_seq,
   )?;

   patch_single_filler(
      ticket_account,
      is_cashout,
      filler_idx,
      NETTING_ROUTE_MODE0_NETTED,
      0,
   )?;

   let ctx = VaultCtx {
      mm_program,
      mm_info_pda,
      mm_info_bump,
      mm_config_pda,
      mm_encumbrance_pda,
      mm_token_account,
      mm_liability_token_account,
      mint,
      token_program,
      system_program,
   };
   pull_shortfall_if_needed(&ctx)
}

struct ParlayMeta {
   num_legs: usize,
   is_negated: bool,
   amount: u64,
   payout: u64,
   rollback_deadline: u64,
   netting_mode_flags: u8,
   netted_grid_profit: u64,
   mode1_fill_seq: u64,
}

fn read_parlay_ticket_meta(
   ticket_account: &AccountView,
   cashout_escrow_pda: &AccountView,
   mm_program: &Address,
   mint: &Address,
) -> Result<(bool, ParlayMeta), ProgramError> {
   if unlikely(!ticket_account.owned_by(&ID)) {
      log!("migrate_parlay: ticket account not owned by program");
      return Err(ProgramError::InvalidAccountOwner);
   }
   let raw = ticket_account.try_borrow()?;
   let data = raw.as_ref();
   if unlikely(data.is_empty()) {
      return Err(ProgramError::InvalidAccountData);
   }
   let is_cashout = match data[0] {
      PARLAY_BET_ACCOUNT_DISCRIMINATOR => false,
      CASHOUT_PARLAY_ACCOUNT_DISCRIMINATOR => true,
      _ => {
         log!("migrate_parlay: unexpected ticket discriminator");
         return Err(ProgramError::InvalidAccountData);
      }
   };

   let (
      result,
      late_mask,
      filler,
      num_legs,
      is_negated,
      amount,
      payout,
      rollback_deadline,
      netting_mode_flags,
      netted_grid_profit,
      mode1_fill_seq,
      leg0_mint,
   ) = if is_cashout {
      let h = CashoutParlayAccountData::header_view(data)?;
      verify_cashout_parlay_pda_address(
         ticket_account.address(),
         h.mm(),
         h.cashout_id(),
         h.bump(),
      )?;
      require_no_live_cashout_escrow(
         cashout_escrow_pda,
         h.orig_owner(),
         h.orig_bet_id(),
         true,
      )?;
      let m0 = *CashoutParlayAccountData::read_leg_mint(data, 0)?;
      (
         BetResult::own(h.result()),
         h.late_rolled_back_mask(),
         *h.original_filler_address(),
         h.num_legs() as usize,
         h.is_negated(),
         h.amount(),
         h.payout(),
         h.rollback_deadline(),
         h.netting_mode_flags(),
         h.netted_grid_profit(),
         h.mode1_fill_seq(),
         m0,
      )
   } else {
      let h = ParlayBetAccountData::header_view(data)?;
      verify_parlay_pda_address(
         ticket_account.address(),
         h.owner(),
         h.bet_id(),
         h.bump(),
      )?;
      require_no_live_cashout_escrow(
         cashout_escrow_pda,
         h.owner(),
         h.bet_id(),
         true,
      )?;
      let m0 = *ParlayBetAccountData::read_leg_mint(data, 0)?;
      (
         BetResult::own(h.result()),
         h.late_rolled_back_mask(),
         *h.filler_address(),
         h.num_legs() as usize,
         h.is_negated(),
         h.amount(),
         h.payout(),
         h.rollback_deadline(),
         h.netting_mode_flags(),
         h.netted_grid_profit(),
         h.mode1_fill_seq(),
         m0,
      )
   };

   if unlikely(result != BetResult::Pending || late_mask != 0) {
      log!("migrate_parlay: ticket must be pending with no late rollbacks");
      return Err(ProgramError::InvalidAccountData);
   }
   if unlikely(amount == 0 || payout < amount) {
      log!("migrate_parlay: invalid amount/payout");
      return Err(ProgramError::InvalidAccountData);
   }
   if unlikely(!address_eq(&filler, mm_program) || !address_eq(&leg0_mint, mint)) {
      log!("migrate_parlay: filler or mint mismatch");
      return Err(ProgramError::InvalidAccountData);
   }
   for i in 0..num_legs {
      let leg_res = if is_cashout {
         CashoutParlayAccountData::decode_leg(data, i)?.result
      } else {
         ParlayBetAccountData::decode_leg(data, i)?.result
      };
      if unlikely(leg_res != BetResult::Pending) {
         log!("migrate_parlay: all legs must be pending");
         return Err(ProgramError::InvalidAccountData);
      }
   }

   Ok((
      is_cashout,
      ParlayMeta {
         num_legs,
         is_negated,
         amount,
         payout,
         rollback_deadline,
         netting_mode_flags,
         netted_grid_profit,
         mode1_fill_seq,
      },
   ))
}

fn patch_parlay_header(
   ticket_account: &mut AccountView,
   is_cashout: bool,
   netting_mode_flags: u8,
   netted_grid_profit: u64,
   mode1_fill_seq: u64,
) -> ProgramResult {
   let mut raw = ticket_account.try_borrow_mut()?;
   let data = raw.as_mut();
   if is_cashout {
      let h = unsafe {
         CashoutParlayHeader::view_unchecked_mut(&mut data[..CASHOUT_PARLAY_HEADER_LEN])
      };
      h.set_netting_mode_flags(netting_mode_flags)?;
      h.set_netted_grid_profit(netted_grid_profit)?;
      h.set_mode1_fill_seq(mode1_fill_seq)?;
      Ok(())
   } else {
      let h = unsafe {
         ParlayBetAccountHeader::view_unchecked_mut(&mut data[..PARLAY_BET_HEADER_LEN])
      };
      h.set_netting_mode_flags(netting_mode_flags)?;
      h.set_netted_grid_profit(netted_grid_profit)?;
      h.set_mode1_fill_seq(mode1_fill_seq)?;
      Ok(())
   }
}

/// Disc `158`: migrate a parlay/SGP from Mode 0 (`NettingPda`) to Mode 1 (`ActiveBook`).
pub fn process_parlay_mode0_to_mode1(accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
   let [
      authority,
      config_pda,
      aggregator_program,
      ticket_account,
      cashout_escrow_pda,
      mm_program,
      mm_info_pda,
      mm_config_pda,
      mm_encumbrance_pda,
      mm_token_account,
      mm_liability_token_account,
      mm_netting_pda,
      mint,
      token_program,
      system_program,
   ] = accounts else {
      log!("migrate_parlay_mode0_to_mode1: accounts mismatch");
      return Err(ProgramError::NotEnoughAccountKeys);
   };
   if unlikely(!data.is_empty()) {
      return Err(ProgramError::InvalidInstructionData);
   }

   let mm_info_bump = verify_common_accounts(
      authority,
      config_pda,
      aggregator_program,
      mm_program,
      mm_info_pda,
      mm_config_pda,
      mm_encumbrance_pda,
      mm_token_account,
      mm_liability_token_account,
      mint,
      token_program,
      system_program,
   )?;

   let (is_cashout, meta) = read_parlay_ticket_meta(
      ticket_account,
      cashout_escrow_pda,
      mm_program.address(),
      mint.address(),
   )?;
   if unlikely(meta.netting_mode_flags != NETTING_ROUTE_MODE0_NETTED) {
      log!("migrate_parlay_mode0_to_mode1: parlay is not in Mode 0");
      return Err(SpammError::PortfolioModeMismatch.into());
   }

   let unnetted_part = meta
      .payout
      .checked_sub(meta.netted_grid_profit)
      .ok_or(ProgramError::ArithmeticOverflow)?;
   let grid_drop = unwind_parlay_mode0_sgp(
      ticket_account,
      is_cashout,
      meta.num_legs,
      meta.amount,
      mm_program.address(),
      mm_netting_pda,
      meta.netted_grid_profit,
   )?;
   let mode0_drop = unnetted_part
      .checked_add(grid_drop)
      .ok_or(ProgramError::ArithmeticOverflow)?;
   dec_encumbrance_mode0(mm_encumbrance_pda, mode0_drop)?;

   let reserved_profit = meta
      .payout
      .checked_sub(meta.amount)
      .ok_or(ProgramError::ArithmeticOverflow)?;
   let next_enc_mode1 = get_encumbrance_mode1(mm_encumbrance_pda)?
      .checked_add(meta.payout)
      .ok_or(ProgramError::ArithmeticOverflow)?;
   let seq = {
      let raw = ticket_account.try_borrow()?;
      let acc_data = raw.as_ref();
      record_mode1_fill_parlay_with(
         config_pda,
         mm_encumbrance_pda,
         next_enc_mode1,
         meta.amount,
         reserved_profit,
         meta.is_negated,
         meta.num_legs,
         |i| {
            let (mid, side, odds, seq) = unsafe { read_parlay_leg_tuple(acc_data, is_cashout, i) };
            let leg_dl =
               parlay_leg_rollback_deadline(seq, meta.rollback_deadline, 0, i);
            Ok((mid, side, leg_dl, odds))
         },
      )?
   };

   patch_parlay_header(
      ticket_account,
      is_cashout,
      NETTING_ROUTE_MODE1_STREAMING,
      0,
      seq,
   )?;

   let ctx = VaultCtx {
      mm_program,
      mm_info_pda,
      mm_info_bump,
      mm_config_pda,
      mm_encumbrance_pda,
      mm_token_account,
      mm_liability_token_account,
      mint,
      token_program,
      system_program,
   };
   pull_shortfall_if_needed(&ctx)
}

/// Disc `159`: migrate a grid-eligible SGP from Mode 1 (`ActiveBook`) to Mode 0 (`NettingPda`).
/// Bypasses `route_new_to_mode1` freeze flag.
pub fn process_parlay_mode1_to_mode0(accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
   let [
      authority,
      config_pda,
      aggregator_program,
      ticket_account,
      cashout_escrow_pda,
      mm_program,
      mm_info_pda,
      mm_config_pda,
      mm_encumbrance_pda,
      mm_token_account,
      mm_liability_token_account,
      mm_netting_pda,
      mint,
      token_program,
      system_program,
      rent_sysvar,
   ] = accounts else {
      log!("migrate_parlay_mode1_to_mode0: accounts mismatch");
      return Err(ProgramError::NotEnoughAccountKeys);
   };
   if unlikely(!data.is_empty()) {
      return Err(ProgramError::InvalidInstructionData);
   }

   verify_rent_sysvar(rent_sysvar)?;
   let mm_info_bump = verify_common_accounts(
      authority,
      config_pda,
      aggregator_program,
      mm_program,
      mm_info_pda,
      mm_config_pda,
      mm_encumbrance_pda,
      mm_token_account,
      mm_liability_token_account,
      mint,
      token_program,
      system_program,
   )?;

   let (is_cashout, meta) = read_parlay_ticket_meta(
      ticket_account,
      cashout_escrow_pda,
      mm_program.address(),
      mint.address(),
   )?;
   if unlikely(meta.netting_mode_flags != NETTING_ROUTE_MODE1_STREAMING) {
      log!("migrate_parlay_mode1_to_mode0: parlay is not in Mode 1");
      return Err(SpammError::PortfolioModeMismatch.into());
   }
   if unlikely(meta.is_negated) {
      log!("migrate_parlay_mode1_to_mode0: negated parlay cannot migrate to Mode 0");
      return Err(SpammError::PortfolioModeMismatch.into());
   }
   if unlikely(meta.num_legs == 0 || meta.num_legs > MAX_RFQ_PARLAY_LEGS) {
      log!("migrate_parlay_mode1_to_mode0: invalid leg count for Mode 0 SGP");
      return Err(ProgramError::InvalidInstructionData);
   }

   let empty_leg = GridLegSpec {
      sport: 0,
      period: 0,
      player: 0,
      mkt: 0,
      side: 0,
      is_pregame: true,
      odds_scaled: 0,
   };
   let mut legs = [empty_leg; MAX_RFQ_PARLAY_LEGS];
   let (first_event, first_period, first_op, first_mint, any_live) = {
      let raw = ticket_account.try_borrow()?;
      let acc_data = raw.as_ref();
      let (first_mid, first_side, first_odds, first_seq) =
         unsafe { read_parlay_leg_tuple(acc_data, is_cashout, 0) };
      let first_event = first_mid.event_id;
      let first_period = first_mid.period;
      let first_op = first_mid.operator;
      let first_mint = first_mid.mint;
      let first_is_pregame = first_seq < 2;
      let mut any_live = !first_is_pregame;
      legs[0] = GridLegSpec {
         sport: first_event.sport,
         period: first_period,
         player: first_mid.player,
         mkt: first_mid.mkt,
         side: first_side,
         is_pregame: first_is_pregame,
         odds_scaled: first_odds,
      };
      for i in 1..meta.num_legs {
         let (mid, side, odds, seq) = unsafe { read_parlay_leg_tuple(acc_data, is_cashout, i) };
         if !mid.event_id.eq(&first_event)
            || mid.period != first_period
            || !address_eq(&mid.operator, &first_op)
            || !address_eq(&mid.mint, &first_mint)
         {
            log!("migrate_parlay_mode1_to_mode0: parlay is not a single-event SGP");
            return Err(ProgramError::InvalidInstructionData);
         }
         let is_pregame = seq < 2;
         if !is_pregame {
            any_live = true;
         }
         legs[i] = GridLegSpec {
            sport: mid.event_id.sport,
            period: mid.period,
            player: mid.player,
            mkt: mid.mkt,
            side,
            is_pregame,
            odds_scaled: odds,
         };
      }
      (first_event, first_period, first_op, first_mint, any_live)
   };

   if unlikely(!is_netting_operator_approved(config_pda, &first_op)?) {
      log!("migrate_parlay_mode1_to_mode0: operator not approved for netting");
      return Err(SpammError::OperatorNotNettingApproved.into());
   }
   let event_wire = first_event.as_wire_bytes();
   if unlikely(!verify_netting_pda(
      mm_netting_pda,
      mm_program,
      &event_wire,
      first_period,
      &first_op,
      &first_mint,
   )) {
      log!("migrate_parlay_mode1_to_mode0: invalid netting pda");
      return Err(ProgramError::InvalidAccountData);
   }

   let gross_margin = meta
      .payout
      .checked_sub(meta.amount)
      .ok_or(ProgramError::ArithmeticOverflow)?;
   let (unnetted, grid_payout, cancel_payout) = if !any_live {
      (0u64, meta.payout, meta.amount)
   } else {
      let p_mod = sgp_live_rollback_mod_profit(meta.amount, gross_margin, &legs[..meta.num_legs])?;
      let unnetted = meta
         .amount
         .checked_add(p_mod)
         .ok_or(ProgramError::ArithmeticOverflow)?;
      let grid_payout = gross_margin
         .checked_sub(p_mod)
         .ok_or(ProgramError::ArithmeticOverflow)?;
      (unnetted, grid_payout, 0u64)
   };

   if preview_sgp_netting_ignore_freeze(
      mm_netting_pda,
      first_period,
      &legs[..meta.num_legs],
      grid_payout,
      cancel_payout,
   )
   .is_none()
   {
      log!("migrate_parlay_mode1_to_mode0: SGP ineligible for Mode 0 netting");
      return Err(ProgramError::InvalidInstructionData);
   }
   let grid_delta = apply_fill_sgp_netting(
      mm_netting_pda,
      first_period,
      &legs[..meta.num_legs],
      grid_payout,
      cancel_payout,
      authority,
      rent_sysvar,
   )?;
   let mode0_delta = unnetted
      .checked_add(grid_delta)
      .ok_or(ProgramError::ArithmeticOverflow)?;
   inc_encumbrance_mode0(mm_encumbrance_pda, mode0_delta)?;

   let tth = {
      let raw = ticket_account.try_borrow()?;
      unsafe {
         compute_parlay_tth_from_account(
            raw.as_ref(),
            is_cashout,
            meta.num_legs,
            meta.is_negated,
            meta.rollback_deadline,
            0,
         )?
      }
   };
   record_mode1_settle(
      config_pda,
      mm_encumbrance_pda,
      &tth,
      meta.amount,
      gross_margin,
      0,
      meta.mode1_fill_seq,
   )?;

   patch_parlay_header(
      ticket_account,
      is_cashout,
      NETTING_ROUTE_MODE0_NETTED,
      grid_payout,
      0,
   )?;

   let ctx = VaultCtx {
      mm_program,
      mm_info_pda,
      mm_info_bump,
      mm_config_pda,
      mm_encumbrance_pda,
      mm_token_account,
      mm_liability_token_account,
      mint,
      token_program,
      system_program,
   };
   pull_shortfall_if_needed(&ctx)
}
