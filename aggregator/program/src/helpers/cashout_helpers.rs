//! Shared cashout fill / claim / revert helpers.

use core::mem::MaybeUninit;

use pinocchio::{
   address::address_eq,
   cpi::{Seed, Signer},
   error::ProgramError,
   hint::unlikely,
   instruction::{InstructionAccount, InstructionView},
   AccountView, Address, ProgramResult,
};
use pinocchio_associated_token_account::instructions::CreateIdempotent;
use pinocchio_log::log;
use pinocchio_system::ID as SYSTEM_ID;
use pinocchio_token::instructions::Transfer;
use zeropod::Layout;

use super::account_verify::verify_parlay_pda;
use super::derive_pdas::{find_cashout_escrow_pda, find_cashout_parlay_pda, find_cashout_pda};
use super::fill_helpers::{mm_cpi_return_data, require_exact_token_increase};
use super::freebet_helpers::require_not_promo;
use super::parlay_helpers::{compute_parlay_tth_from_account, unwind_parlay_mode0_sgp};
use crate::{
   constants::{MAX_NUMBER_OF_MMS, MAX_PARLAY_QUOTE_CPI_ACCOUNTS},
   errors::SpammError,
   helpers::{
      bump_open_cashout_tickets, calc_potential_payout, calc_potential_profit,
      close_pda_return_rent, create_pda_account, ensure_pda_unused, get_encumbrance,
      get_rent, get_token_account_balance, invoke_parlay_quote_cpi,
      require_positive_reserved_profit, verify_associated_token_program, verify_clock_sysvar,
      verify_config_pda, verify_event_state, verify_mint, verify_mm_encumbrance_pda,
      verify_mm_market_data_pda, verify_netting_pda_for_address, verify_rent_sysvar, verify_signer,
      verify_system_program, verify_token_account, verify_token_program,
      verify_vault_liability_ata,
   },
   state::{
      account_bet::{
         bet_account_len, BetAccountHeader, BetFiller, BetResult, BET_ACCOUNT_HEADER_LEN,
         BET_FILLER_LEN, NETTING_ROUTE_MODE0_NETTED, NETTING_ROUTE_MODE1_STREAMING,
      },
      account_netting::{apply_settle_single_netting, preview_settle_single_netting},
      account_parlay_bet::{
         ParlayBetAccountData, ParlayBetAccountHeader, PARLAY_BET_HEADER_LEN,
      },
      account_portfolio::{
         compute_single_ticket_type_hash, preview_mode1_self_fill_drop, record_mode1_settle,
      },
      cashout_account_len, cashout_parlay_account_len,
      ix_fill_parlay_cashout::CashoutSnapshot,
      EventGameState, MarketId, MmEncumbrancePdaData, MM_ENCUMBRANCE_PDA_SEED,
      CashoutAccountData, CashoutAccountHeader, CashoutEscrow,
      CashoutParlayAccountData, CashoutParlayHeader, CashoutParlayLeg, CashoutQuoteReturn,
      CASHOUT_ACCOUNT_DISCRIMINATOR, CASHOUT_ACCOUNT_SEED, CASHOUT_ESCROW_DISCRIMINATOR,
      CASHOUT_ESCROW_LEN, CASHOUT_ESCROW_SEED, CASHOUT_PARLAY_ACCOUNT_DISCRIMINATOR,
      CASHOUT_PARLAY_ACCOUNT_SEED,
   },
   ID,
};

#[inline(always)]
pub fn parse_cashout_quote_return_for_mm(mm_program_account: &AccountView) -> Option<u64> {
   let rd = mm_cpi_return_data(mm_program_account)?;
   CashoutQuoteReturn::read_max_payment(rd.as_slice())
}

/// Live delay when either sequence is live (`>= 2`).
#[inline(always)]
pub fn cashout_requires_delay(orig_sequence: u16, quoted_sequence: u16) -> bool {
   orig_sequence >= 2 || quoted_sequence >= 2
}

/// Quoted event-state sequence must not be older than the ticket (or leg) sequence.
#[inline(always)]
pub fn require_cashout_sequence_at_least(quoted: u16, orig: u16) -> ProgramResult {
   if unlikely(quoted < orig) {
      log!("cashout: quoted event_state_sequence must be >= ticket sequence");
      return Err(ProgramError::InvalidInstructionData);
   }
   Ok(())
}

/// Refuse settle while a cashout escrow PDA for this ticket exists.
/// Accepts an unused system-owned account.
pub fn require_no_live_cashout_escrow(
   escrow_pda: &AccountView,
   owner: &Address,
   bet_id: u64,
   is_parlay: bool,
) -> ProgramResult {
   let (expected, _) = find_cashout_escrow_pda(owner, bet_id, is_parlay);
   if unlikely(!address_eq(escrow_pda.address(), &expected)) {
      log!("require_no_live_cashout_escrow: pda mismatch");
      return Err(ProgramError::InvalidSeeds);
   }
   if unlikely(escrow_pda.owned_by(&ID) || escrow_pda.data_len() > 0) {
      log!("require_no_live_cashout_escrow: live cashout escrow exists");
      return Err(SpammError::InvalidCashout.into());
   }
   Ok(())
}

/// Split `reserved_profit` so remaining + cashed always equal the original reservation.
/// Token payouts may still floor independently (1 atom unfair is accepted).
fn split_reserved_profit(
   reserved: u64,
   cashed_i: u64,
   remain_i: u64,
   odds_scaled: u32,
) -> Result<(u64, u64), ProgramError> {
   if remain_i == 0 {
      return Ok((reserved, 0));
   }
   if cashed_i == 0 {
      return Ok((0, reserved));
   }
   let cashed_p = calc_potential_profit(cashed_i, odds_scaled)?;
   let cashed_p = core::cmp::min(cashed_p, reserved);
   let remain_p = reserved
      .checked_sub(cashed_p)
      .ok_or(ProgramError::ArithmeticOverflow)?;
   // Reject dust slices that leave open stake with 0 reserved (untracked vs encumbrance/netting).
   require_positive_reserved_profit(cashed_i, cashed_p).map_err(|_| {
      log!("split_reserved_profit: cashed slice has zero reserved profit");
      SpammError::InvalidCashout
   })?;
   require_positive_reserved_profit(remain_i, remain_p).map_err(|_| {
      log!("split_reserved_profit: remaining slice has zero reserved profit");
      SpammError::InvalidCashout
   })?;
   Ok((cashed_p, remain_p))
}

/// Split original fillers into remaining vs cashed slices.
///
/// Non-last slots take `floor(orig_i × C / A)`. The last slot takes the remainder so
/// cashed amounts sum to `C`. If that remainder exceeds the last filler's stake,
/// extra is walked backward onto earlier fillers' unused capacity.
/// `reserved_profit` is split so remaining + cashed always sum to the original.
pub fn split_fillers(
   orig: &[BetFiller],
   num: usize,
   orig_amount: u64,
   cashout_amount: u64,
   remaining: &mut [MaybeUninit<BetFiller>],
   cashed: &mut [MaybeUninit<BetFiller>],
) -> Result<u64, ProgramError> {
   if unlikely(
      num < 1
         || num > MAX_NUMBER_OF_MMS
         || orig.len() < num
         || remaining.len() < num
         || cashed.len() < num,
   ) {
      return Err(ProgramError::InvalidAccountData);
   }
   if unlikely(orig_amount == 0 || cashout_amount == 0 || cashout_amount > orig_amount) {
      return Err(SpammError::InvalidCashout.into());
   }
   let mut cashed_amt = [0u64; MAX_NUMBER_OF_MMS];
   let mut cashed_assigned = 0u64;
   for i in 0..num {
      let f = orig[i];
      let cashed_i = if i + 1 == num {
         cashout_amount
            .checked_sub(cashed_assigned)
            .ok_or(ProgramError::ArithmeticOverflow)?
      } else {
         (f.amount as u128)
            .checked_mul(cashout_amount as u128)
            .ok_or(ProgramError::ArithmeticOverflow)?
            .checked_div(orig_amount as u128)
            .ok_or(ProgramError::ArithmeticOverflow)? as u64
      };
      cashed_amt[i] = cashed_i;
      cashed_assigned = cashed_assigned
         .checked_add(cashed_i)
         .ok_or(ProgramError::ArithmeticOverflow)?;
   }
   let last = num - 1;
   if cashed_amt[last] > orig[last].amount {
      let mut overflow = cashed_amt[last]
         .checked_sub(orig[last].amount)
         .ok_or(ProgramError::ArithmeticOverflow)?;
      cashed_amt[last] = orig[last].amount;
      let mut i = last;
      while overflow > 0 {
         if i == 0 {
            log!("split_fillers: cannot redistribute last-slot remainder");
            return Err(SpammError::InvalidCashout.into());
         }
         i -= 1;
         let cap = orig[i]
            .amount
            .checked_sub(cashed_amt[i])
            .ok_or(ProgramError::ArithmeticOverflow)?;
         let take = core::cmp::min(overflow, cap);
         cashed_amt[i] = cashed_amt[i]
            .checked_add(take)
            .ok_or(ProgramError::ArithmeticOverflow)?;
         overflow -= take;
      }
   }
   let mut remain_assigned = 0u64;
   let mut payout_removed = 0u64;
   for i in 0..num {
      let f = orig[i];
      let cashed_i = cashed_amt[i];
      let remain_i = f.amount.checked_sub(cashed_i).ok_or_else(|| {
         log!("split_fillers: cashed slice exceeds filler stake");
         SpammError::InvalidCashout
      })?;
      let (cashed_p, remain_p) =
         split_reserved_profit(f.reserved_profit, cashed_i, remain_i, f.odds_scaled)?;
      remaining[i].write(BetFiller {
         mm_address: f.mm_address,
         amount: remain_i,
         reserved_profit: remain_p,
         odds_scaled: f.odds_scaled,
         netting_route: f.netting_route,
         mode1_fill_seq: f.mode1_fill_seq,
      });
      cashed[i].write(BetFiller {
         mm_address: f.mm_address,
         amount: cashed_i,
         reserved_profit: cashed_p,
         odds_scaled: f.odds_scaled,
         netting_route: f.netting_route,
         mode1_fill_seq: f.mode1_fill_seq,
      });
      remain_assigned = remain_assigned
         .checked_add(remain_i)
         .ok_or(ProgramError::ArithmeticOverflow)?;
      if cashed_i > 0 {
         payout_removed = payout_removed
            .checked_add(calc_potential_payout(cashed_i, f.odds_scaled)?)
            .ok_or(ProgramError::ArithmeticOverflow)?;
      }
   }
   if unlikely(cashed_assigned != cashout_amount) {
      log!("split_fillers: cashed sum != cashout amount");
      return Err(SpammError::InvalidCashout.into());
   }
   let remain_header = orig_amount
      .checked_sub(cashout_amount)
      .ok_or(ProgramError::ArithmeticOverflow)?;
   if unlikely(remain_assigned != remain_header) {
      log!("split_fillers: remaining filler sum != remaining header amount");
      return Err(SpammError::InvalidCashout.into());
   }
   Ok(payout_removed)
}

/// Accounts and log label for [`verify_cashout_fill_preamble`], bundled so the call passes one
/// pointer instead of spilling every argument onto the caller's SBF stack frame.
pub struct CashoutFillPreamble<'a> {
   pub feepayer: &'a AccountView,
   pub user: &'a AccountView,
   pub user_ata: &'a AccountView,
   pub cashout_pda: &'a AccountView,
   pub config_pda: &'a AccountView,
   pub mint: &'a AccountView,
   pub token_program: &'a AccountView,
   pub associated_token_program: &'a AccountView,
   pub rent_sysvar: &'a AccountView,
   pub system_program: &'a AccountView,
   pub clock_sysvar: &'a AccountView,
   pub label: &'a str,
}

/// Shared account checks for the four cashout-fill instructions.
pub fn verify_cashout_fill_preamble(args: &CashoutFillPreamble<'_>) -> ProgramResult {
   verify_signer(args.feepayer)?;
   verify_signer(args.user)?;
   verify_token_program(args.token_program)?;
   verify_associated_token_program(args.associated_token_program)?;
   verify_rent_sysvar(args.rent_sysvar)?;
   verify_system_program(args.system_program)?;
   verify_clock_sysvar(args.clock_sysvar)?;
   verify_token_account(
      true,
      args.user_ata,
      args.user,
      args.mint,
      args.token_program,
      false,
   )?;
   verify_config_pda(args.config_pda, true)?;
   ensure_pda_unused(args.cashout_pda, args.label)?;
   Ok(())
}

/// Accounts and values for [`maybe_open_live_cashout_escrow`], bundled so the call passes one
/// pointer instead of spilling every argument onto the caller's SBF stack frame.
pub struct OpenLiveCashoutEscrow<'a> {
   pub delay: bool,
   pub feepayer: &'a AccountView,
   pub user: &'a AccountView,
   pub escrow_pda: &'a mut AccountView,
   pub escrow_ata: &'a AccountView,
   pub mint: &'a AccountView,
   pub token_program: &'a AccountView,
   pub rent_sysvar: &'a AccountView,
   pub system_program: &'a AccountView,
   pub orig_bet_id: u64,
   pub cashout_id: u64,
   pub timestamp: u64,
   pub amount: u64,
   pub payout_removed: u64,
   pub payment: u64,
   pub market_maker: &'a Address,
   pub is_parlay: bool,
}

/// Create the live cashout escrow PDA when delay is required.
/// Callers must have already rejected `orig.has_live_escrow`.
pub fn maybe_open_live_cashout_escrow(args: &mut OpenLiveCashoutEscrow<'_>) -> ProgramResult {
   if !args.delay {
      return Ok(());
   }
   let escrow = CashoutEscrow {
      discriminator: CASHOUT_ESCROW_DISCRIMINATOR,
      bump: 0,
      owner: *args.user.address(),
      feepayer: *args.feepayer.address(),
      orig_bet_id: args.orig_bet_id,
      mint: *args.mint.address(),
      cashout_id: args.cashout_id,
      timestamp: args.timestamp,
      amount: args.amount,
      payout_removed: args.payout_removed,
      payment: args.payment,
      market_maker: *args.market_maker,
      is_parlay: args.is_parlay,
      escrow_ata: *args.escrow_ata.address(),
   };
   create_cashout_escrow(
      args.feepayer,
      args.user.address(),
      args.escrow_pda,
      args.escrow_ata,
      args.mint,
      args.token_program,
      args.rent_sysvar,
      args.system_program,
      &escrow,
   )
}

#[inline(always)]
pub fn cashout_payment_dest<'a>(
   delay: bool,
   escrow_ata: &'a AccountView,
   user_ata: &'a AccountView,
) -> &'a AccountView {
   if delay {
      escrow_ata
   } else {
      user_ata
   }
}

/// Payout (stake + profit at the fill odds) attributable to the cashed stake slice:
/// `orig_payout × cashout_amount / orig_amount`. Known as `payout_removed` downstream:
/// it is the MM quote's `payout` numerator (fair = `payout × ODDS_SCALE / live odds`),
/// the cap on the accepted payment, the cashout slice's recorded `payout`, and the
/// amount subtracted from the ticket payout on novation. NOT a running total of prior
/// cashouts.
#[inline(always)]
pub fn proportional_payout(
   orig_amount: u64,
   orig_payout: u64,
   cashout_amount: u64,
) -> Result<u64, ProgramError> {
   if unlikely(orig_amount == 0) {
      return Err(SpammError::InvalidCashout.into());
   }
   (orig_payout as u128)
      .checked_mul(cashout_amount as u128)
      .ok_or(ProgramError::ArithmeticOverflow)?
      .checked_div(orig_amount as u128)
      .ok_or(ProgramError::ArithmeticOverflow)?
      .try_into()
      .map_err(|_| ProgramError::ArithmeticOverflow)
}

#[inline(always)]
pub fn validate_cashout_size(orig_amount: u64, cashout_amount: u64) -> Result<(), ProgramError> {
   if unlikely(cashout_amount == 0 || cashout_amount > orig_amount) {
      return Err(SpammError::InvalidCashout.into());
   }
   Ok(())
}

/// Original parlay ticket state validated for cashout (auction or RFQ).
pub struct ParlayCashoutOrigTicket {
   /// Face payout at the fill odds of the slice being cashed out (`proportional_payout`
   /// of the ticket): the MM quote's `payout` numerator, the cap on the accepted
   /// payment, the cashout/escrow slice's recorded `payout`, and the ticket payout
   /// delta on novation. NOT a running total of prior cashouts.
   pub payout_removed: u64,
   pub delay: bool,
   pub orig_amount: u64,
   pub orig_payout: u64,
   pub orig_bet_id: u64,
   pub orig_bump: u8,
   pub orig_timestamp: u64,
   pub orig_feepayer: Address,
   pub orig_filler: Address,
   pub is_negated: bool,
}

impl ParlayCashoutOrigTicket {
   #[inline(always)]
   pub fn blank() -> Self {
      Self {
         payout_removed: 0,
         delay: false,
         orig_amount: 0,
         orig_payout: 0,
         orig_bet_id: 0,
         orig_bump: 0,
         orig_timestamp: 0,
         orig_feepayer: Address::default(),
         orig_filler: Address::default(),
         is_negated: false,
      }
   }
}

/// Shared original parlay ticket validation for auction and RFQ parlay cashout.
/// When `leg_pda_check` is `Some`, verifies per-leg MM market/event PDAs (auction path).
///
/// Writes into `out` — do not return [`ParlayCashoutOrigTicket`] by value (~3944B; return slot
/// doubles past the 4096-byte SBF frame).
#[inline(never)]
pub fn validate_parlay_cashout_orig_ticket(
   user: &AccountView,
   bet_pda: &AccountView,
   mint: &AccountView,
   orig_bet_id: u64,
   cashout_amount: u64,
   num_legs: u8,
   snapshots: &[CashoutSnapshot],
   leg_pda_check: Option<(&AccountView, &[AccountView])>,
   out: &mut ParlayCashoutOrigTicket,
) -> Result<(), ProgramError> {
   if unlikely(!bet_pda.owned_by(&ID)) {
      return Err(ProgramError::InvalidAccountOwner);
   }
   let n = num_legs as usize;
   let raw = bet_pda.try_borrow()?;
   let header = ParlayBetAccountData::decode_header(raw.as_ref())?;
   let bet_mint = *ParlayBetAccountData::read_leg_mint(raw.as_ref(), 0)?;
   verify_mint(mint, &bet_mint)?;
   require_not_promo(header.promo_type)?;
   if unlikely(!address_eq(&header.owner, user.address()) || header.bet_id != orig_bet_id) {
      return Err(ProgramError::InvalidInstructionData);
   }
   verify_parlay_pda(bet_pda, user.address(), header.bet_id, header.bump)?;
   if header.result != BetResult::Pending || header.num_legs != num_legs || header.has_live_escrow {
      return Err(SpammError::InvalidCashout.into());
   }
   validate_cashout_size(header.amount, cashout_amount)?;

   out.payout_removed = 0;
   out.delay = false;
   out.orig_amount = header.amount;
   out.orig_payout = header.payout;
   out.orig_bet_id = header.bet_id;
   out.orig_bump = header.bump;
   out.orig_timestamp = header.timestamp;
   out.orig_feepayer = header.feepayer;
   out.orig_filler = header.filler_address;
   out.is_negated = header.is_negated;
   for i in 0..n {
      let leg = ParlayBetAccountData::decode_leg(raw.as_ref(), i)?;
      if leg.result != BetResult::Pending {
         return Err(SpammError::InvalidCashout.into());
      }
      if let Some((mm_program, leg_accounts)) = leg_pda_check {
         if !verify_mm_market_data_pda(&leg_accounts[2 * i], mm_program, &leg.market_id.as_bytes())
         {
            return Err(ProgramError::InvalidAccountData);
         }
         let es_pda = &leg_accounts[2 * i + 1];
         let snap_gs = snapshots[i].event_game_state;
         let snap_seq = snapshots[i].event_state_sequence;
         let mut already_verified = false;
         for prev_i in 0..i {
            if address_eq(es_pda.address(), leg_accounts[2 * prev_i + 1].address())
               && snapshots[prev_i].event_game_state == snap_gs
               && snapshots[prev_i].event_state_sequence == snap_seq
            {
               if let Ok(prev_leg) = ParlayBetAccountData::decode_leg(raw.as_ref(), prev_i) {
                  if prev_leg.market_id.event_id.eq(&leg.market_id.event_id) {
                     already_verified = true;
                     break;
                  }
               }
            }
         }
         if !already_verified {
            let event_wire = leg.market_id.event_id.as_wire_bytes();
            if !verify_event_state(es_pda, mm_program, &event_wire, &snap_gs, snap_seq) {
               return Err(ProgramError::InvalidAccountData);
            }
         }
      }
      require_cashout_sequence_at_least(
         snapshots[i].event_state_sequence,
         leg.event_state_sequence,
      )?;
      if cashout_requires_delay(
         leg.event_state_sequence,
         snapshots[i].event_state_sequence,
      ) {
         out.delay = true;
      }
   }
   drop(raw);

   out.payout_removed = proportional_payout(header.amount, header.payout, cashout_amount)?;
   let cashed_profit = out
      .payout_removed
      .checked_sub(cashout_amount)
      .ok_or(ProgramError::ArithmeticOverflow)?;
   require_positive_reserved_profit(cashout_amount, cashed_profit).map_err(|_| {
      log!("validate_parlay_cashout_orig_ticket: cashed slice has zero reserved profit");
      SpammError::InvalidCashout
   })?;
   let remain_amount = header
      .amount
      .checked_sub(cashout_amount)
      .ok_or(ProgramError::ArithmeticOverflow)?;
   if remain_amount > 0 {
      let remain_payout = header
         .payout
         .checked_sub(out.payout_removed)
         .ok_or(ProgramError::ArithmeticOverflow)?;
      let remain_profit = remain_payout
         .checked_sub(remain_amount)
         .ok_or(ProgramError::ArithmeticOverflow)?;
      require_positive_reserved_profit(remain_amount, remain_profit).map_err(|_| {
         log!("validate_parlay_cashout_orig_ticket: remaining slice has zero reserved profit");
         SpammError::InvalidCashout
      })?;
   }
   Ok(())
}

/// Accept a cashout quote only when it sits in `(0, payout_removed]` and meets `min_payout`.
#[inline(always)]
pub fn accept_cashout_payment(max_payment: u64, min_payout: u64, payout_removed: u64) -> bool {
   max_payment > 0 && max_payment >= min_payout && max_payment <= payout_removed
}

#[inline(always)]
pub fn verify_ticket_feepayer(ticket_feepayer: &AccountView, stored: &Address) -> ProgramResult {
   if unlikely(!address_eq(ticket_feepayer.address(), stored)) {
      log!("ticket_feepayer must match the original ticket feepayer");
      return Err(ProgramError::InvalidInstructionData);
   }
   Ok(())
}

/// `find_cashout_pda` once (new PDA, no stored bump). Cashout bump is this find, not the original ticket bump.
fn create_cashout_account(
   feepayer: &AccountView,
   filling_mm: &Address,
   cashout_pda: &mut AccountView,
   rent_sysvar: &AccountView,
   header: &CashoutAccountHeader,
   fillers: &[BetFiller],
) -> ProgramResult {
   let cashout_id_bytes = header.cashout_id.to_le_bytes();
   let (expected, bump) = find_cashout_pda(filling_mm, header.cashout_id);
   if !address_eq(cashout_pda.address(), &expected) {
      log!("create_cashout_account: pda mismatch");
      return Err(ProgramError::InvalidSeeds);
   }
   let bump_bytes = [bump];
   let signer_seed = [
      Seed::from(CASHOUT_ACCOUNT_SEED),
      Seed::from(filling_mm.as_ref()),
      Seed::from(&cashout_id_bytes),
      Seed::from(&bump_bytes),
   ];
   let signers = [Signer::from(&signer_seed)];
   let n = header.num_fillers as usize;
   let space = cashout_account_len(n) as u64;
   create_pda_account(
      feepayer,
      cashout_pda,
      get_rent(rent_sysvar, space)?,
      space,
      &ID,
      &signers,
   )?;
   {
      let mut data = cashout_pda.try_borrow_mut()?;
      let mut header = *header;
      header.bump = bump;
      CashoutAccountData::write_header_and_fillers(&mut data, &header, fillers)?;
   }
   Ok(())
}

fn create_cashout_parlay_account<F>(
   feepayer: &AccountView,
   filling_mm: &Address,
   cashout_pda: &mut AccountView,
   rent_sysvar: &AccountView,
   header: &CashoutParlayHeader,
   leg_at: F,
) -> ProgramResult
where
   F: FnMut(usize) -> Result<CashoutParlayLeg, ProgramError>,
{
   let cashout_id_bytes = header.cashout_id.to_le_bytes();
   let (expected, bump) = find_cashout_parlay_pda(filling_mm, header.cashout_id);
   if !address_eq(cashout_pda.address(), &expected) {
      log!("create_cashout_parlay_account: pda mismatch");
      return Err(ProgramError::InvalidSeeds);
   }
   let bump_bytes = [bump];
   let signer_seed = [
      Seed::from(CASHOUT_PARLAY_ACCOUNT_SEED),
      Seed::from(filling_mm.as_ref()),
      Seed::from(&cashout_id_bytes),
      Seed::from(&bump_bytes),
   ];
   let signers = [Signer::from(&signer_seed)];
   let n = header.num_legs as usize;
   let space = cashout_parlay_account_len(n) as u64;
   create_pda_account(
      feepayer,
      cashout_pda,
      get_rent(rent_sysvar, space)?,
      space,
      &ID,
      &signers,
   )?;
   {
      let mut data = cashout_pda.try_borrow_mut()?;
      let mut header = *header;
      header.bump = bump;
      CashoutParlayAccountData::write_header_and_legs_with(&mut data, &header, leg_at)?;
   }
   Ok(())
}

fn create_cashout_escrow(
   feepayer: &AccountView,
   owner: &Address,
   escrow_pda: &mut AccountView,
   escrow_ata: &AccountView,
   mint: &AccountView,
   token_program: &AccountView,
   rent_sysvar: &AccountView,
   system_program: &AccountView,
   escrow: &CashoutEscrow,
) -> ProgramResult {
   let orig_id_bytes = escrow.orig_bet_id.to_le_bytes();
   let is_parlay_seed = [u8::from(escrow.is_parlay)];
   let (expected, bump) = find_cashout_escrow_pda(owner, escrow.orig_bet_id, escrow.is_parlay);
   if !address_eq(escrow_pda.address(), &expected) {
      log!("create_cashout_escrow: pda mismatch");
      return Err(ProgramError::InvalidSeeds);
   }
   let bump_bytes = [bump];
   let signer_seed = [
      Seed::from(CASHOUT_ESCROW_SEED),
      Seed::from(owner.as_ref()),
      Seed::from(&orig_id_bytes),
      Seed::from(is_parlay_seed.as_slice()),
      Seed::from(&bump_bytes),
   ];
   let signers = [Signer::from(&signer_seed)];
   ensure_pda_unused(escrow_pda, "create_cashout_escrow")?;
   let space = CASHOUT_ESCROW_LEN as u64;
   create_pda_account(
      feepayer,
      escrow_pda,
      get_rent(rent_sysvar, space)?,
      space,
      &ID,
      &signers,
   )?;
   {
      let mut data = escrow_pda.try_borrow_mut()?;
      let mut escrow = *escrow;
      escrow.bump = bump;
      escrow.write_to_account(&mut data)?;
   }
   CreateIdempotent {
      funding_account: feepayer,
      account: escrow_ata,
      wallet: escrow_pda,
      mint,
      system_program,
      token_program,
   }
   .invoke()?;
   Ok(())
}

/// Patch amount / payout / result / fillers in place (no re-decode).
fn patch_bet_amounts(
   bet_pda: &mut AccountView,
   amount: u64,
   payout: u64,
   fillers: &[BetFiller],
   num_fillers: u8,
   result: BetResult,
   has_live_escrow: bool,
) -> ProgramResult {
   let n = num_fillers as usize;
   let expected = bet_account_len(n);
   if unlikely(bet_pda.data_len() != expected || n < 1 || fillers.len() < n) {
      return Err(ProgramError::InvalidAccountData);
   }
   let mut data = bet_pda.try_borrow_mut()?;
   // SAFETY: account length checked against header + fillers.
   let bet_view =
      unsafe { BetAccountHeader::view_unchecked_mut(&mut data[..BET_ACCOUNT_HEADER_LEN]) };
   bet_view.set_amount(amount)?;
   bet_view.set_payout(payout)?;
   bet_view.set_result(&result)?;
   bet_view.set_has_live_escrow(has_live_escrow)?;
   for i in 0..n {
      let off = BET_ACCOUNT_HEADER_LEN + i * BET_FILLER_LEN;
      zeropod::write(&fillers[i], &mut data[off..off + BET_FILLER_LEN])?;
   }
   Ok(())
}

/// Patch parlay amount / payout / result in place (no leg decode).
fn patch_parlay_amounts(
   bet_pda: &mut AccountView,
   amount: u64,
   payout: u64,
   netted_grid_profit: u64,
   result: BetResult,
   has_live_escrow: bool,
) -> ProgramResult {
   let mut data = bet_pda.try_borrow_mut()?;
   ParlayBetAccountData::patch_amount_payout_result(
      data.as_mut(),
      amount,
      payout,
      netted_grid_profit,
      result,
   )?;
   ParlayBetAccountData::write_has_live_escrow(data.as_mut(), has_live_escrow)
}

/// Add A'/P' onto a parlay header without decoding legs.
pub fn add_parlay_amounts(
   bet_pda: &mut AccountView,
   add_amount: u64,
   add_payout: u64,
   result: BetResult,
) -> ProgramResult {
   if unlikely(bet_pda.data_len() < PARLAY_BET_HEADER_LEN) {
      return Err(ProgramError::InvalidAccountData);
   }
   let mut data = bet_pda.try_borrow_mut()?;
   // SAFETY: header length checked.
   let parlay_view =
      unsafe { ParlayBetAccountHeader::view_unchecked_mut(&mut data[..PARLAY_BET_HEADER_LEN]) };
   let amount = parlay_view
      .amount()
      .checked_add(add_amount)
      .ok_or(ProgramError::ArithmeticOverflow)?;
   let payout = parlay_view
      .payout()
      .checked_add(add_payout)
      .ok_or(ProgramError::ArithmeticOverflow)?;
   parlay_view.set_amount(amount)?;
   parlay_view.set_payout(payout)?;
   parlay_view.set_result(&result)?;
   Ok(())
}

/// Cashout bump is filled by [`create_cashout_account`] (`find_cashout_pda` once).
fn cashout_header_from_bet(
   filling_mm: &Address,
   feepayer: Address,
   orig: &BetAccountHeader,
   cashout_id: u64,
   amount: u64,
   payout: u64,
   timestamp: u64,
   cashout_event_state_sequence: u16,
   cashout_event_game_state: EventGameState,
   num_fillers: u8,
   has_live_escrow: bool,
) -> CashoutAccountHeader {
   CashoutAccountHeader {
      discriminator: CASHOUT_ACCOUNT_DISCRIMINATOR,
      bump: 0,
      mm: *filling_mm,
      feepayer,
      orig_bet_id: orig.bet_id,
      orig_owner: orig.owner,
      cashout_id,
      market_id: orig.market_id,
      side: orig.side,
      amount,
      payout,
      timestamp,
      orig_timestamp: orig.timestamp,
      orig_event_state_sequence: orig.event_state_sequence,
      orig_event_game_state: orig.event_game_state,
      cashout_event_state_sequence,
      cashout_event_game_state,
      result: BetResult::Pending,
      num_fillers,
      rollback_deadline: orig.rollback_deadline,
      mode0_live_cranked: orig.mode0_live_cranked,
      has_live_escrow,
   }
}

/// Encumbrance PDA + liability ATA owned by it (registration). `None` = skip auction MM.
#[inline(always)]
pub fn verify_cashout_mm_encumbrance(
   mm_encumbrance_pda: &AccountView,
   mm_liability_token_account: &AccountView,
   mm_program: &AccountView,
   mint: &AccountView,
   token_program: &AccountView,
) -> Result<Option<u8>, ProgramError> {
   let Some(encumbrance_pda_bump) =
      verify_mm_encumbrance_pda(mm_encumbrance_pda, mm_program, mint.address())
   else {
      return Ok(None);
   };
   if !verify_vault_liability_ata(
      false,
      mm_liability_token_account,
      mm_encumbrance_pda,
      mint,
      token_program,
   )? {
      return Ok(None);
   }
   Ok(Some(encumbrance_pda_bump))
}

/// Free liability vs reserved profit. Returns `(amount_from_liability, amount_to_send)`.
/// Does not write encumbrance.
///
/// Saturating free balance: netted win-before-lose settlement can leave
/// `liability_ata < encumbrance` until opposing tickets settle. Treat as zero free so
/// cashout still routes the full payment via MM CPI instead of ArithmeticOverflow.
#[inline(always)]
fn cashout_amount_to_send(
   mm_liability_account_balance_before: u64,
   outstanding_liability: u64,
   cashout_payment: u64,
) -> Result<(u64, u64), ProgramError> {
   let free_balance = mm_liability_account_balance_before.saturating_sub(outstanding_liability);
   let amount_from_liability = core::cmp::min(cashout_payment, free_balance);
   let amount_to_send = cashout_payment
      .checked_sub(amount_from_liability)
      .ok_or(ProgramError::ArithmeticOverflow)?;
   Ok((amount_from_liability, amount_to_send))
}

/// Compute `(amount_from_liability, amount_to_send)` after an optional projected encumbrance drop.
#[inline(always)]
pub fn compute_cashout_payment_split(
   mm_liability_token_account: &AccountView,
   mm_encumbrance_pda: &AccountView,
   projected_drop: u64,
   cashout_payment: u64,
) -> Result<(u64, u64), ProgramError> {
   let mm_liability_account_balance_before = get_token_account_balance(mm_liability_token_account)?;
   let outstanding_liability = get_encumbrance(mm_encumbrance_pda)?.saturating_sub(projected_drop);
   cashout_amount_to_send(
      mm_liability_account_balance_before,
      outstanding_liability,
      cashout_payment,
   )
}

/// Transfer `amount_from_liability` out of the MM liability ATA signed by `mm_encumbrance_pda`.
#[inline(never)]
pub fn transfer_from_mm_liability(
   mm_encumbrance_pda: &AccountView,
   encumbrance_pda_bump: u8,
   mm_program: &Address,
   mint: &Address,
   mm_liability_token_account: &AccountView,
   payment_dest: &AccountView,
   amount_from_liability: u64,
) -> ProgramResult {
   if amount_from_liability == 0 {
      return Ok(());
   }
   let mm_encumbrance_pda_bump_seed = [encumbrance_pda_bump];
   let encumbrance_pda_seeds = [
      Seed::from(MM_ENCUMBRANCE_PDA_SEED),
      Seed::from(mm_program.as_ref()),
      Seed::from(mint.as_ref()),
      Seed::from(&mm_encumbrance_pda_bump_seed),
   ];
   let encumbrance_pda_signer = Signer::from(&encumbrance_pda_seeds);
   Transfer::new(
      mm_liability_token_account,
      payment_dest,
      mm_encumbrance_pda,
      amount_from_liability,
   )
   .invoke_signed(&[encumbrance_pda_signer])
}

/// Spend free collateral from the MM liability ATA toward `cashout_payment`.
/// Returns `amount_to_send` for the MM CPI (remainder; may be 0). Encumbrance i64 is not written.
#[inline(never)]
pub fn pay_cashout_from_free_liability(
   mm_encumbrance_pda: &AccountView,
   encumbrance_pda_bump: u8,
   mm_program: &Address,
   mint: &Address,
   mm_liability_token_account: &AccountView,
   payment_dest: &AccountView,
   cashout_payment: u64,
) -> Result<u64, ProgramError> {
   let (amount_from_liability, amount_to_send) = compute_cashout_payment_split(
      mm_liability_token_account,
      mm_encumbrance_pda,
      0,
      cashout_payment,
   )?;
   #[cfg(feature = "log")]
   log!(
      "cashout: amount_from_liability: {}, amount_to_send: {}",
      amount_from_liability,
      amount_to_send
   );
   transfer_from_mm_liability(
      mm_encumbrance_pda,
      encumbrance_pda_bump,
      mm_program,
      mint,
      mm_liability_token_account,
      payment_dest,
      amount_from_liability,
   )?;
   Ok(amount_to_send)
}

/// Find the filler slot matching `filling_mm` with non-zero stake or reserved profit.
#[inline(always)]
pub fn find_self_fill_filler(fillers: &[BetFiller], filling_mm: &Address) -> Option<usize> {
   for (i, f) in fillers.iter().enumerate() {
      if address_eq(&f.mm_address, filling_mm) && (f.amount > 0 || f.reserved_profit > 0) {
         return Some(i);
      }
   }
   None
}

/// True when every filler slot except `skip_idx` is zeroed (`amount == 0 && reserved_profit == 0`).
#[inline(always)]
pub fn all_other_fillers_zero(fillers: &[BetFiller], skip_idx: usize) -> bool {
   for (i, f) in fillers.iter().enumerate() {
      if i == skip_idx {
         continue;
      }
      if f.amount > 0 || f.reserved_profit > 0 {
         return false;
      }
   }
   true
}

/// Read-only preview of the encumbrance drop from unwinding a single self-filled slice.
/// Validates `mm_netting_pda` for Mode 0 netted / Mode 1 / unnetted.
#[inline(never)]
pub fn preview_single_self_fill_drop(
   mm_encumbrance_pda: &AccountView,
   mm_netting_pda: &AccountView,
   mm_address: &Address,
   market_id: &MarketId,
   side: u8,
   rollback_deadline: u64,
   mode0_live_cranked: bool,
   filler: &BetFiller,
) -> Result<u64, ProgramError> {
   if filler.netting_route == NETTING_ROUTE_MODE1_STREAMING {
      if unlikely(!address_eq(mm_netting_pda.address(), &SYSTEM_ID)) {
         log!("cashout self-fill: Mode 1 vault must pass system program as netting");
         return Err(SpammError::PortfolioModeMismatch.into());
      }
      return preview_mode1_self_fill_drop(
         mm_encumbrance_pda,
         filler.amount,
         filler.reserved_profit,
         filler.mode1_fill_seq,
      );
   }
   if filler.netting_route == NETTING_ROUTE_MODE0_NETTED {
      let event_id_wire = market_id.event_id.as_wire_bytes();
      if unlikely(!verify_netting_pda_for_address(
         mm_netting_pda,
         mm_address,
         &event_id_wire,
         market_id.period,
         &market_id.operator,
         &market_id.mint,
      )) {
         log!("cashout self-fill: invalid netting pda");
         return Err(ProgramError::InvalidAccountData);
      }
      preview_settle_single_netting(
         mm_netting_pda,
         market_id,
         side,
         filler.amount,
         filler.reserved_profit,
         rollback_deadline != 0 && !mode0_live_cranked,
      )
   } else {
      filler
         .amount
         .checked_add(filler.reserved_profit)
         .ok_or(ProgramError::ArithmeticOverflow)
   }
}

/// Commit unwinding a single self-filled slice across Mode 1, Mode 0 netted, or unnetted.
#[inline(never)]
pub fn unwind_single_self_fill(
   config_pda: &AccountView,
   mm_encumbrance_pda: &mut AccountView,
   mm_netting_pda: &mut AccountView,
   mm_address: &Address,
   market_id: &MarketId,
   side: u8,
   rollback_deadline: u64,
   mode0_live_cranked: bool,
   filler: &BetFiller,
) -> ProgramResult {
   if filler.netting_route == NETTING_ROUTE_MODE1_STREAMING {
      if unlikely(!address_eq(mm_netting_pda.address(), &SYSTEM_ID)) {
         log!("cashout self-fill: Mode 1 vault must pass system program as netting");
         return Err(SpammError::PortfolioModeMismatch.into());
      }
      let tth = compute_single_ticket_type_hash(market_id, side, rollback_deadline);
      return record_mode1_settle(
         config_pda,
         mm_encumbrance_pda,
         &tth,
         filler.amount,
         filler.reserved_profit,
         0,
         filler.mode1_fill_seq,
      );
   }
   let drop = if filler.netting_route == NETTING_ROUTE_MODE0_NETTED {
      let event_id_wire = market_id.event_id.as_wire_bytes();
      if unlikely(!verify_netting_pda_for_address(
         mm_netting_pda,
         mm_address,
         &event_id_wire,
         market_id.period,
         &market_id.operator,
         &market_id.mint,
      )) {
         log!("cashout self-fill: invalid netting pda");
         return Err(ProgramError::InvalidAccountData);
      }
      apply_settle_single_netting(
         mm_netting_pda,
         market_id,
         side,
         filler.amount,
         filler.reserved_profit,
         rollback_deadline != 0 && !mode0_live_cranked,
      )?
   } else {
      filler
         .amount
         .checked_add(filler.reserved_profit)
         .ok_or(ProgramError::ArithmeticOverflow)?
   };
   if drop != 0 {
      let mut enc_data = mm_encumbrance_pda.try_borrow_mut()?;
      let view = MmEncumbrancePdaData::view_checked_mut(enc_data.as_mut())?;
      let next = view
         .encumbrance_mode0()
         .checked_sub(drop)
         .ok_or(ProgramError::ArithmeticOverflow)?;
      view.set_encumbrance_mode0(next)?;
   }
   Ok(())
}

/// Split `orig_netted_grid_profit` between the cashed slice and remaining slice on a Mode 0 SGP parlay.
#[inline(always)]
fn split_parlay_grid_profit(
   orig_netting_flags: u8,
   orig_netted_grid_profit: u64,
   orig_amount: u64,
   amount: u64,
   payout_removed: u64,
   remain_amount: u64,
   remain_payout: u64,
   all_pregame: bool,
) -> Result<(u64, u64), ProgramError> {
   if orig_netting_flags != 1 || orig_netted_grid_profit == 0 {
      return Ok((0, 0));
   }
   if remain_amount == 0 {
      return Ok((orig_netted_grid_profit, 0));
   }
   let cashed_cap = if all_pregame {
      payout_removed
   } else {
      payout_removed
         .checked_sub(amount)
         .ok_or(ProgramError::ArithmeticOverflow)?
   };
   let remain_cap = if all_pregame {
      remain_payout
   } else {
      remain_payout
         .checked_sub(remain_amount)
         .ok_or(ProgramError::ArithmeticOverflow)?
   };
   let raw_cashed = ((orig_netted_grid_profit as u128)
      .checked_mul(amount as u128)
      .ok_or(ProgramError::ArithmeticOverflow)?
      / (orig_amount as u128)) as u64;
   let mut cg = core::cmp::min(
      raw_cashed,
      core::cmp::min(orig_netted_grid_profit, cashed_cap),
   );
   let mut rg = orig_netted_grid_profit - cg;
   if rg > remain_cap {
      let shift = rg - remain_cap;
      cg = cg
         .checked_add(shift)
         .ok_or(ProgramError::ArithmeticOverflow)?;
      rg = remain_cap;
   }
   if unlikely(cg > cashed_cap) {
      return Err(SpammError::InvalidCashout.into());
   }
   Ok((cg, rg))
}

/// Commit unwinding a self-filled parlay slice (from `ParlayBetAccountData` or `CashoutParlayAccountData`).
#[inline(never)]
pub fn unwind_parlay_self_fill(
   config_pda: &AccountView,
   mm_encumbrance_pda: &mut AccountView,
   mm_netting_pda: &mut AccountView,
   mm_address: &Address,
   bet_account: &AccountView,
   is_cashout: bool,
   num_legs: usize,
   is_negated: bool,
   amount: u64,
   payout_removed: u64,
   netting_mode_flags: u8,
   netted_grid_profit: u64,
   mode1_fill_seq: u64,
   rollback_deadline: u64,
   late_rolled_back_mask: u64,
) -> ProgramResult {
   if netting_mode_flags == NETTING_ROUTE_MODE1_STREAMING {
      if unlikely(!address_eq(mm_netting_pda.address(), &SYSTEM_ID)) {
         log!("cashout parlay self-fill: Mode 1 vault must pass system program as netting");
         return Err(SpammError::PortfolioModeMismatch.into());
      }
      let potential_profit = payout_removed
         .checked_sub(amount)
         .ok_or(ProgramError::ArithmeticOverflow)?;
      let tth = {
         let raw = bet_account.try_borrow()?;
         // SAFETY: layout validated by caller.
         unsafe {
            compute_parlay_tth_from_account(
               raw.as_ref(),
               is_cashout,
               num_legs,
               is_negated,
               rollback_deadline,
               late_rolled_back_mask,
            )?
         }
      };
      return record_mode1_settle(
         config_pda,
         mm_encumbrance_pda,
         &tth,
         amount,
         potential_profit,
         0,
         mode1_fill_seq,
      );
   }

   let encumbrance_drop = if netting_mode_flags == NETTING_ROUTE_MODE0_NETTED {
      let unnetted_part = payout_removed
         .checked_sub(netted_grid_profit)
         .ok_or(ProgramError::ArithmeticOverflow)?;
      let grid_drop = unwind_parlay_mode0_sgp(
         bet_account,
         is_cashout,
         num_legs,
         amount,
         mm_address,
         mm_netting_pda,
         netted_grid_profit,
      )?;
      unnetted_part
         .checked_add(grid_drop)
         .ok_or(ProgramError::ArithmeticOverflow)?
   } else {
      payout_removed
   };

   if encumbrance_drop != 0 {
      let mut enc_data = mm_encumbrance_pda.try_borrow_mut()?;
      let view = MmEncumbrancePdaData::view_checked_mut(enc_data.as_mut())?;
      let next = view
         .encumbrance_mode0()
         .checked_sub(encumbrance_drop)
         .ok_or(ProgramError::ArithmeticOverflow)?;
      view.set_encumbrance_mode0(next)?;
   }
   Ok(())
}

/// Split SGP grid profit and commit the pregame self-fill unwind on a parlay ticket.
/// Returns the `(cashed_grid_profit, remain_grid_profit)` pair to pass into `finish_cashout_parlay`.
#[inline(never)]
pub fn unwind_pregame_parlay_self_fill(
   config_pda: &AccountView,
   mm_encumbrance_pda: &mut AccountView,
   mm_netting_pda: &mut AccountView,
   mm_address: &Address,
   bet_pda: &AccountView,
   num_legs: usize,
   orig_amount: u64,
   orig_payout: u64,
   amount: u64,
   payout_removed: u64,
) -> Result<(u64, u64), ProgramError> {
   let remain_amount = orig_amount
      .checked_sub(amount)
      .ok_or(ProgramError::ArithmeticOverflow)?;
   let remain_payout = orig_payout
      .checked_sub(payout_removed)
      .ok_or(ProgramError::ArithmeticOverflow)?;
   let (
      orig_is_negated,
      orig_netting_flags,
      orig_netted_grid_profit,
      orig_mode1_fill_seq,
      orig_rollback_deadline,
      orig_late_rolled_back_mask,
      all_pregame,
   ) = {
      let raw = bet_pda.try_borrow()?;
      let data = raw.as_ref();
      let h = ParlayBetAccountData::header_view(data)?;
      let mut all_pre = true;
      for i in 0..num_legs {
         let leg = ParlayBetAccountData::decode_leg(data, i)?;
         if leg.event_state_sequence >= 2 {
            all_pre = false;
            break;
         }
      }
      (
         h.is_negated(),
         h.netting_mode_flags(),
         h.netted_grid_profit(),
         h.mode1_fill_seq(),
         h.rollback_deadline(),
         h.late_rolled_back_mask(),
         all_pre,
      )
   };
   let (cashed_grid_profit, remain_grid_profit) = split_parlay_grid_profit(
      orig_netting_flags,
      orig_netted_grid_profit,
      orig_amount,
      amount,
      payout_removed,
      remain_amount,
      remain_payout,
      all_pregame,
   )?;
   unwind_parlay_self_fill(
      config_pda,
      mm_encumbrance_pda,
      mm_netting_pda,
      mm_address,
      bet_pda,
      false,
      num_legs,
      orig_is_negated,
      amount,
      payout_removed,
      orig_netting_flags,
      cashed_grid_profit,
      orig_mode1_fill_seq,
      orig_rollback_deadline,
      orig_late_rolled_back_mask,
   )?;
   Ok((cashed_grid_profit, remain_grid_profit))
}

/// Accounts and values for [`finish_cashout_single`], bundled so the call passes one
/// pointer instead of spilling every argument onto the caller's SBF stack frame.
pub struct FinishCashoutSingle<'a> {
   pub feepayer: &'a AccountView,
   pub ticket_feepayer: &'a mut AccountView,
   pub user_ata: &'a mut AccountView,
   pub bet_pda: &'a mut AccountView,
   pub cashout_pda: &'a mut AccountView,
   pub rent_sysvar: &'a AccountView,
   pub filling_mm_encumbrance: &'a AccountView,
   pub filling_mm: &'a Address,
   pub orig: &'a BetAccountHeader,
   pub cashout_id: u64,
   pub amount: u64,
   pub payout_removed: u64,
   pub timestamp: u64,
   pub cashout_event_state_sequence: u16,
   pub cashout_event_game_state: EventGameState,
   pub remaining: &'a [BetFiller],
   pub cashed: &'a mut [BetFiller],
   pub delay: bool,
   pub escrow_ata: &'a AccountView,
   pub payment_before: u64,
   pub payment: u64,
   pub payment_verified: bool,
   /// When `Some(idx)` on a pregame cashout, `cashed[idx]` was already unwound as a self-fill:
   /// zero it in place, decrement `CashoutAccountHeader.{amount,payout}`, and skip creating
   /// `CashoutAccount` / bumping `open_cashout_tickets` if all other cashed slots are zero.
   pub self_fill_zero_idx: Option<usize>,
}

/// Dest must have risen by the full quoted payment; then novate the slice.
#[inline(never)]
pub fn finish_cashout_single(args: &mut FinishCashoutSingle<'_>) -> ProgramResult {
   if !args.payment_verified {
      if args.delay {
         require_exact_token_increase(args.escrow_ata, args.payment_before, args.payment)?;
      } else {
         require_exact_token_increase(args.user_ata, args.payment_before, args.payment)?;
      }
   }
   let orig = args.orig;
   let mut cashout_amount = args.amount;
   let mut cashout_payout = args.payout_removed;
   let mut skip_cashout_pda = false;
   if !args.delay {
      if let Some(idx) = args.self_fill_zero_idx {
         let sf = args.cashed[idx];
         let sf_payout = calc_potential_payout(sf.amount, sf.odds_scaled)?;
         cashout_amount = cashout_amount
            .checked_sub(sf.amount)
            .ok_or(ProgramError::ArithmeticOverflow)?;
         cashout_payout = cashout_payout
            .checked_sub(sf_payout)
            .ok_or(ProgramError::ArithmeticOverflow)?;
         args.cashed[idx].amount = 0;
         args.cashed[idx].reserved_profit = 0;
         if all_other_fillers_zero(&args.cashed[..orig.num_fillers as usize], idx) {
            skip_cashout_pda = true;
         }
      }
   }
   if !skip_cashout_pda {
      let header = cashout_header_from_bet(
         args.filling_mm,
         *args.feepayer.address(),
         orig,
         args.cashout_id,
         cashout_amount,
         cashout_payout,
         args.timestamp,
         args.cashout_event_state_sequence,
         args.cashout_event_game_state,
         orig.num_fillers,
         args.delay,
      );
      create_cashout_account(
         args.feepayer,
         args.filling_mm,
         args.cashout_pda,
         args.rent_sysvar,
         &header,
         &args.cashed[..orig.num_fillers as usize],
      )?;
      bump_open_cashout_tickets(args.filling_mm_encumbrance, 1)?;
   }
   let remain_amount = orig
      .amount
      .checked_sub(args.amount)
      .ok_or(ProgramError::ArithmeticOverflow)?;
   let remain_payout = orig
      .payout
      .checked_sub(args.payout_removed)
      .ok_or(ProgramError::ArithmeticOverflow)?;
   let is_full = remain_amount == 0;
   if args.delay {
      patch_bet_amounts(
         args.bet_pda,
         remain_amount,
         remain_payout,
         args.remaining,
         orig.num_fillers,
         if is_full {
            BetResult::CashedOut
         } else {
            BetResult::Pending
         },
         true,
      )?;
   } else if is_full {
      close_pda_return_rent(args.bet_pda, args.ticket_feepayer)?;
   } else {
      patch_bet_amounts(
         args.bet_pda,
         remain_amount,
         remain_payout,
         args.remaining,
         orig.num_fillers,
         BetResult::Pending,
         false,
      )?;
   }
   Ok(())
}

/// Dest must have risen by the full quoted payment; then novate.
#[inline(never)]
pub fn finish_cashout_parlay(
   feepayer: &AccountView,
   ticket_feepayer: &mut AccountView,
   user: &AccountView,
   user_ata: &mut AccountView,
   bet_pda: &mut AccountView,
   cashout_pda: &mut AccountView,
   rent_sysvar: &AccountView,
   filling_mm_encumbrance: &AccountView,
   filling_mm: &Address,
   cashout_id: u64,
   amount: u64,
   num_legs: u8,
   snapshots: &[CashoutSnapshot],
   payout_removed: u64,
   delay: bool,
   orig_amount: u64,
   orig_payout: u64,
   orig_bet_id: u64,
   _orig_feepayer: Address,
   orig_filler: Address,
   timestamp: u64,
   escrow_ata: &AccountView,
   payment_before: u64,
   payment: u64,
   self_fill_burned: bool,
   precomputed_grid_split: Option<(u64, u64)>,
) -> ProgramResult {
   if delay {
      require_exact_token_increase(escrow_ata, payment_before, payment)?;
   } else {
      require_exact_token_increase(user_ata, payment_before, payment)?;
   }
   let n = num_legs as usize;
   if unlikely(snapshots.len() < n) {
      return Err(ProgramError::InvalidInstructionData);
   }
   let remain_amount = orig_amount
      .checked_sub(amount)
      .ok_or(ProgramError::ArithmeticOverflow)?;
   let remain_payout = orig_payout
      .checked_sub(payout_removed)
      .ok_or(ProgramError::ArithmeticOverflow)?;
   let (
      orig_timestamp,
      orig_is_negated,
      orig_netting_flags,
      orig_netted_grid_profit,
      orig_mode1_fill_seq,
      orig_rollback_deadline,
      orig_late_rolled_back_mask,
      all_pregame,
   ) = {
      let raw = bet_pda.try_borrow()?;
      let data = raw.as_ref();
      let h = ParlayBetAccountData::header_view(data)?;
      let mut all_pre = true;
      for i in 0..n {
         let leg = ParlayBetAccountData::decode_leg(data, i)?;
         if leg.event_state_sequence >= 2 {
            all_pre = false;
            break;
         }
      }
      (
         h.timestamp(),
         h.is_negated(),
         h.netting_mode_flags(),
         h.netted_grid_profit(),
         h.mode1_fill_seq(),
         h.rollback_deadline(),
         h.late_rolled_back_mask(),
         all_pre,
      )
   };
   let (cashed_grid_profit, remain_grid_profit) = match precomputed_grid_split {
      Some(pair) => pair,
      None => split_parlay_grid_profit(
         orig_netting_flags,
         orig_netted_grid_profit,
         orig_amount,
         amount,
         payout_removed,
         remain_amount,
         remain_payout,
         all_pregame,
      )?,
   };

   if !self_fill_burned {
      let header = CashoutParlayHeader {
         discriminator: CASHOUT_PARLAY_ACCOUNT_DISCRIMINATOR,
         bump: 0,
         mm: *filling_mm,
         feepayer: *feepayer.address(),
         orig_owner: *user.address(),
         orig_bet_id,
         cashout_id,
         amount,
         payout: payout_removed,
         timestamp,
         orig_timestamp,
         result: BetResult::Pending,
         original_filler_address: orig_filler,
         num_legs,
         is_negated: orig_is_negated,
         netting_mode_flags: orig_netting_flags,
         netted_grid_profit: cashed_grid_profit,
         mode1_fill_seq: orig_mode1_fill_seq,
         rollback_deadline: orig_rollback_deadline,
         late_rolled_back_mask: orig_late_rolled_back_mask,
         has_live_escrow: delay,
      };
      {
         let raw = bet_pda.try_borrow()?;
         let bet_data = raw.as_ref();
         create_cashout_parlay_account(
            feepayer,
            filling_mm,
            cashout_pda,
            rent_sysvar,
            &header,
            |i| {
               let leg = ParlayBetAccountData::decode_leg(bet_data, i)?;
               let snap = snapshots
                  .get(i)
                  .ok_or(ProgramError::InvalidInstructionData)?;
               Ok(CashoutParlayLeg {
                  market_id: leg.market_id,
                  side: leg.side,
                  orig_event_state_sequence: leg.event_state_sequence,
                  orig_event_game_state: leg.event_game_state,
                  cashout_event_state_sequence: snap.event_state_sequence,
                  cashout_event_game_state: snap.event_game_state,
                  odds_scaled: leg.odds_scaled,
                  result: BetResult::Pending,
               })
            },
         )?;
      }
      bump_open_cashout_tickets(filling_mm_encumbrance, 1)?;
   }
   let is_full = remain_amount == 0;
   if delay {
      patch_parlay_amounts(
         bet_pda,
         remain_amount,
         remain_payout,
         remain_grid_profit,
         if is_full {
            BetResult::CashedOut
         } else {
            BetResult::Pending
         },
         true,
      )?;
   } else if is_full {
      close_pda_return_rent(bet_pda, ticket_feepayer)?;
   } else {
      patch_parlay_amounts(
         bet_pda,
         remain_amount,
         remain_payout,
         remain_grid_profit,
         BetResult::Pending,
         false,
      )?;
   }
   Ok(())
}

#[inline(never)]
pub fn cpi_get_cashout_quote_parlay(
   num_legs: usize,
   data: &[u8],
   user: &AccountView,
   frontend: &AccountView,
   clock_sysvar: &AccountView,
   mm_program: &AccountView,
   mm_config: &AccountView,
   leg_accounts: &[AccountView],
) -> bool {
   let nmeta = 4 + 2 * num_legs;
   if nmeta > MAX_PARLAY_QUOTE_CPI_ACCOUNTS || leg_accounts.len() < 2 * num_legs {
      return false;
   }
   let mut metas = [const { MaybeUninit::<InstructionAccount>::uninit() };
      MAX_PARLAY_QUOTE_CPI_ACCOUNTS];
   metas[0].write(InstructionAccount::new(user.address(), false, false));
   metas[1].write(InstructionAccount::new(
      frontend.address(),
      false,
      false,
   ));
   metas[2].write(InstructionAccount::new(
      clock_sysvar.address(),
      false,
      false,
   ));
   metas[3].write(InstructionAccount::new(mm_config.address(), false, false));
   for i in 0..num_legs {
      metas[4 + 2 * i].write(InstructionAccount::new(
         leg_accounts[2 * i].address(),
         false,
         false,
      ));
      metas[5 + 2 * i].write(InstructionAccount::new(
         leg_accounts[2 * i + 1].address(),
         false,
         false,
      ));
   }
   let metas_init =
      unsafe { core::slice::from_raw_parts(metas.as_ptr().cast::<InstructionAccount>(), nmeta) };
   let ix = InstructionView {
      program_id: mm_program.address(),
      accounts: metas_init,
      data,
   };
   invoke_parlay_quote_cpi(
      num_legs,
      &ix,
      user,
      frontend,
      clock_sysvar,
      mm_config,
      leg_accounts,
   )
}

#[cfg(test)]
mod tests {
   use super::*;
   use crate::constants::MAX_NUMBER_OF_MMS;
   use crate::errors::SpammError;
   use crate::helpers::calc_potential_profit;
   use crate::state::NETTING_ROUTE_GROSS_ONLY;
use crate::state::account_bet::BetFiller;
   use core::mem::MaybeUninit;
   use pinocchio::error::ProgramError;
   use pinocchio::Address;

   #[test]
   fn proportional_payout_exact_and_floor() {
      assert_eq!(proportional_payout(100, 190, 50).unwrap(), 95);
      assert_eq!(proportional_payout(3, 10, 1).unwrap(), 3);
   }

   #[test]
   fn validate_cashout_size_zero_and_over() {
      assert!(validate_cashout_size(10, 1).is_ok());
      assert!(validate_cashout_size(10, 10).is_ok());
      assert_eq!(
         validate_cashout_size(10, 0).unwrap_err(),
         ProgramError::Custom(SpammError::InvalidCashout as u32)
      );
      assert_eq!(
         validate_cashout_size(10, 11).unwrap_err(),
         ProgramError::Custom(SpammError::InvalidCashout as u32)
      );
   }

   #[test]
   fn accept_cashout_payment_bounds() {
      assert!(!accept_cashout_payment(0, 1, 10));
      assert!(accept_cashout_payment(5, 5, 10));
      assert!(accept_cashout_payment(10, 1, 10));
      assert!(!accept_cashout_payment(11, 1, 10));
      assert!(!accept_cashout_payment(4, 5, 10));
   }

   #[test]
   fn split_fillers_redistributes_last_slot_and_conserves_reserved() {
      let mm = Address::new_from_array([7u8; 32]);
      // Stakes large enough that every proportional slice keeps reserved > 0 at 1.3×.
      let amounts = [25_000u64, 25_000, 25_000, 25_000, 10_000];
      let orig_amount: u64 = 110_000;
      let cashout: u64 = 100_000;
      let mut orig = [BetFiller {
         mm_address: mm,
         amount: 0,
         reserved_profit: 0,
         odds_scaled: 13_000,
         netting_route: NETTING_ROUTE_GROSS_ONLY,
         mode1_fill_seq: 0,
      }; MAX_NUMBER_OF_MMS];
      let mut reserved_sum = 0u64;
      for i in 0..5 {
         let p = calc_potential_profit(amounts[i], 13_000).unwrap();
         assert!(p > 0);
         orig[i].amount = amounts[i];
         orig[i].reserved_profit = p;
         reserved_sum += p;
      }
      let mut remaining = [const { MaybeUninit::<BetFiller>::uninit() }; MAX_NUMBER_OF_MMS];
      let mut cashed = [const { MaybeUninit::<BetFiller>::uninit() }; MAX_NUMBER_OF_MMS];
      let payout = split_fillers(&orig, 5, orig_amount, cashout, &mut remaining, &mut cashed)
         .expect("split_fillers");
      assert!(payout > 0);
      let rem = unsafe { core::slice::from_raw_parts(remaining.as_ptr().cast::<BetFiller>(), 5) };
      let cas = unsafe { core::slice::from_raw_parts(cashed.as_ptr().cast::<BetFiller>(), 5) };
      assert_eq!(cas.iter().map(|f| f.amount).sum::<u64>(), cashout);
      assert_eq!(
         rem.iter().map(|f| f.amount).sum::<u64>(),
         orig_amount - cashout
      );
      assert_eq!(
         rem.iter().map(|f| f.reserved_profit).sum::<u64>()
            + cas.iter().map(|f| f.reserved_profit).sum::<u64>(),
         reserved_sum
      );
      for f in rem.iter().chain(cas.iter()) {
         if f.amount > 0 {
            assert!(f.reserved_profit > 0);
         }
      }
   }

   #[test]
   fn split_fillers_rejects_dust_zero_reserved_slice() {
      let mm = Address::new_from_array([7u8; 32]);
      // reserved = 10; cashing 5_000 floors cashed reserved to 0.
      let orig = [BetFiller {
         mm_address: mm,
         amount: 100_000,
         reserved_profit: 10,
         odds_scaled: 10_001,
         netting_route: NETTING_ROUTE_MODE0_NETTED,
         mode1_fill_seq: 0,
      }; MAX_NUMBER_OF_MMS];
      let mut remaining = [const { MaybeUninit::<BetFiller>::uninit() }; MAX_NUMBER_OF_MMS];
      let mut cashed = [const { MaybeUninit::<BetFiller>::uninit() }; MAX_NUMBER_OF_MMS];
      assert_eq!(
         split_fillers(&orig, 1, 100_000, 5_000, &mut remaining, &mut cashed).unwrap_err(),
         ProgramError::Custom(SpammError::InvalidCashout as u32)
      );
   }
}
