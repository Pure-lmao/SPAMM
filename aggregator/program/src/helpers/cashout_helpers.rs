//! Shared cashout fill / claim / revert helpers.

use core::mem::MaybeUninit;

use pinocchio::{
   address::address_eq,
   cpi::{Seed, Signer},
   error::ProgramError,
   hint::unlikely,
   AccountView, Address, ProgramResult,
};
use pinocchio_associated_token_account::instructions::CreateIdempotent;
use pinocchio_log::log;
use pinocchio_token::instructions::Transfer;
use zeropod::Layout;

use super::account_verify::verify_parlay_pda;
use super::derive_pdas::{find_cashout_escrow_pda, find_cashout_parlay_pda, find_cashout_pda};
use super::fill_helpers::{mm_cpi_return_data, require_exact_token_increase};
use super::freebet_helpers::require_not_promo;
use crate::{
   constants::MAX_NUMBER_OF_MMS,
   errors::SpammError,
   helpers::{
      bump_open_cashout_tickets, calc_potential_payout, calc_potential_profit,
      close_pda_return_rent, create_pda_account, ensure_pda_unused, get_encumbrance, get_rent,
      get_token_account_balance, require_positive_reserved_profit, safe_close_ata,
      verify_associated_token_program, verify_clock_sysvar, verify_config_pda, verify_event_state,
      verify_mint, verify_mm_encumbrance_pda, verify_mm_market_data_pda, verify_rent_sysvar,
      verify_signal_signer, verify_signer, verify_system_program, verify_token_account,
      verify_token_program,
   },
   state::{
      account_bet::{
         bet_account_len, BetAccountHeader, BetFiller, BetResult, BET_ACCOUNT_HEADER_LEN,
         BET_ACCOUNT_SEED, BET_FILLER_LEN,
      },
      account_parlay_bet::{
         ParlayBetAccountData, ParlayBetAccountHeader, PARLAY_BET_ACCOUNT_SEED,
         PARLAY_BET_HEADER_LEN,
      },
      cashout_account_len, cashout_parlay_account_len,
      ix_fill_parlay_cashout::CashoutSnapshot,
      other::{EventGameState, MM_ENCUMBRANCE_PDA_SEED},
      CashoutAccountData, CashoutAccountHeader, CashoutEscrow, CashoutParlayAccountData,
      CashoutParlayHeader, CashoutParlayLeg, CashoutQuoteReturn, CASHOUT_ACCOUNT_DISCRIMINATOR,
      CASHOUT_ACCOUNT_SEED, CASHOUT_ESCROW_DISCRIMINATOR, CASHOUT_ESCROW_LEN, CASHOUT_ESCROW_SEED,
      CASHOUT_PARLAY_ACCOUNT_DISCRIMINATOR, CASHOUT_PARLAY_ACCOUNT_SEED,
   },
   ID,
};

#[inline(always)]
pub fn parse_cashout_quote_return_for_mm(mm_program_account: &AccountView) -> Option<u64> {
   let rd = mm_cpi_return_data(mm_program_account)?;
   CashoutQuoteReturn::read_max_payment(rd.as_slice())
}

/// Live delay when the original market was not pregame, or either sequence is live (`>= 2`).
#[inline(always)]
pub fn cashout_requires_delay(is_pregame: bool, orig_sequence: u16, quoted_sequence: u16) -> bool {
   !is_pregame || orig_sequence >= 2 || quoted_sequence >= 2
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
         is_potentially_netted: f.is_potentially_netted,
      });
      cashed[i].write(BetFiller {
         mm_address: f.mm_address,
         amount: cashed_i,
         reserved_profit: cashed_p,
         odds_scaled: f.odds_scaled,
         is_potentially_netted: f.is_potentially_netted,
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
   pub signal_signer: &'a AccountView,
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
   verify_signal_signer(args.signal_signer)?;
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
   pub timestamp: u32,
   pub amount: u64,
   pub payout_removed: u64,
   pub payment: u64,
   pub market_maker: &'a Address,
   pub is_parlay: bool,
}

/// Create the live cashout escrow PDA when delay is required; otherwise ensure no live escrow exists.
pub fn maybe_open_live_cashout_escrow(args: &mut OpenLiveCashoutEscrow<'_>) -> ProgramResult {
   if !args.delay {
      return require_no_live_cashout_escrow(
         args.escrow_pda,
         args.user.address(),
         args.orig_bet_id,
         args.is_parlay,
      );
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
   pub orig_timestamp: u32,
   pub orig_feepayer: Address,
   pub orig_filler: Address,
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
   bet_ata: &AccountView,
   mint: &AccountView,
   token_program: &AccountView,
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
   if header.result != BetResult::Pending || header.num_legs != num_legs {
      return Err(SpammError::InvalidCashout.into());
   }
   validate_cashout_size(header.amount, cashout_amount)?;
   verify_token_account(true, bet_ata, bet_pda, mint, token_program, true)?;

   out.payout_removed = 0;
   out.delay = false;
   out.orig_amount = header.amount;
   out.orig_payout = header.payout;
   out.orig_bet_id = header.bet_id;
   out.orig_bump = header.bump;
   out.orig_timestamp = header.timestamp;
   out.orig_feepayer = header.feepayer;
   out.orig_filler = header.filler_address;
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
         if !verify_event_state(
            &leg_accounts[2 * i + 1],
            mm_program,
            &leg.market_id.event_id.as_wire_bytes(),
            &snapshots[i].event_game_state,
            snapshots[i].event_state_sequence,
         ) {
            return Err(ProgramError::InvalidAccountData);
         }
      }
      require_cashout_sequence_at_least(
         snapshots[i].event_state_sequence,
         leg.event_state_sequence,
      )?;
      if cashout_requires_delay(
         leg.market_id.is_pregame(),
         leg.event_state_sequence,
         snapshots[i].event_state_sequence,
      ) {
         out.delay = true;
      }
   }
   drop(raw);

   out.payout_removed = proportional_payout(header.amount, header.payout, cashout_amount)?;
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
pub fn create_cashout_account(
   feepayer: &AccountView,
   filling_mm: &Address,
   cashout_pda: &mut AccountView,
   cashout_ata: &AccountView,
   mint: &AccountView,
   token_program: &AccountView,
   rent_sysvar: &AccountView,
   system_program: &AccountView,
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
   CreateIdempotent {
      funding_account: feepayer,
      account: cashout_ata,
      wallet: cashout_pda,
      mint,
      system_program,
      token_program,
   }
   .invoke()?;
   Ok(())
}

pub fn create_cashout_parlay_account<F>(
   feepayer: &AccountView,
   filling_mm: &Address,
   cashout_pda: &mut AccountView,
   cashout_ata: &AccountView,
   mint: &AccountView,
   token_program: &AccountView,
   rent_sysvar: &AccountView,
   system_program: &AccountView,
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
   CreateIdempotent {
      funding_account: feepayer,
      account: cashout_ata,
      wallet: cashout_pda,
      mint,
      system_program,
      token_program,
   }
   .invoke()?;
   Ok(())
}

pub fn create_cashout_escrow(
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

pub fn transfer_stake_to_cashout(
   bet_ata: &AccountView,
   cashout_ata: &AccountView,
   bet_pda: &AccountView,
   amount: u64,
   seed: &[u8],
   owner: &Address,
   id_le: &[u8],
   bump: u8,
) -> ProgramResult {
   if amount == 0 {
      return Ok(());
   }
   let bump_bytes = [bump];
   let signer_seed = [
      Seed::from(seed),
      Seed::from(owner.as_ref()),
      Seed::from(id_le),
      Seed::from(&bump_bytes),
   ];
   let signers = [Signer::from(&signer_seed)];
   Transfer::new(bet_ata, cashout_ata, bet_pda, amount).invoke_signed(&signers)?;
   Ok(())
}

/// Patch amount / payout / result / fillers in place (no re-decode).
pub fn patch_bet_amounts(
   bet_pda: &mut AccountView,
   amount: u64,
   payout: u64,
   fillers: &[BetFiller],
   num_fillers: u8,
   result: BetResult,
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
   for i in 0..n {
      let off = BET_ACCOUNT_HEADER_LEN + i * BET_FILLER_LEN;
      zeropod::write(&fillers[i], &mut data[off..off + BET_FILLER_LEN])?;
   }
   Ok(())
}

/// Patch parlay amount / payout / result in place (no leg decode).
pub fn patch_parlay_amounts(
   bet_pda: &mut AccountView,
   amount: u64,
   payout: u64,
   result: BetResult,
) -> ProgramResult {
   let mut data = bet_pda.try_borrow_mut()?;
   ParlayBetAccountData::patch_amount_payout_result(data.as_mut(), amount, payout, result)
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
pub fn cashout_header_from_bet(
   filling_mm: &Address,
   feepayer: Address,
   orig: &BetAccountHeader,
   cashout_id: u64,
   amount: u64,
   payout: u64,
   timestamp: u32,
   cashout_event_state_sequence: u16,
   cashout_event_game_state: EventGameState,
   num_fillers: u8,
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
      orig_event_state_sequence: orig.event_state_sequence,
      orig_event_game_state: orig.event_game_state,
      cashout_event_state_sequence,
      cashout_event_game_state,
      result: BetResult::Pending,
      num_fillers,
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
   if !verify_token_account(
      false,
      mm_liability_token_account,
      mm_encumbrance_pda,
      mint,
      token_program,
      true,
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
pub fn cashout_amount_to_send(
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
   let mm_liability_account_balance_before = get_token_account_balance(mm_liability_token_account)?;
   let outstanding_liability = get_encumbrance(mm_encumbrance_pda)?;
   let (amount_from_liability, amount_to_send) = cashout_amount_to_send(
      mm_liability_account_balance_before,
      outstanding_liability,
      cashout_payment,
   )?;
   #[cfg(feature = "log")]
   log!(
      "cashout: amount_from_liability: {}, amount_to_send: {}",
      amount_from_liability,
      amount_to_send
   );
   if amount_from_liability > 0 {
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
      .invoke_signed(&[encumbrance_pda_signer])?;
   }
   Ok(amount_to_send)
}

/// Accounts and values for [`finish_cashout_single`], bundled so the call passes one
/// pointer instead of spilling every argument onto the caller's SBF stack frame.
pub struct FinishCashoutSingle<'a> {
   pub feepayer: &'a AccountView,
   pub ticket_feepayer: &'a mut AccountView,
   pub user: &'a AccountView,
   pub user_ata: &'a mut AccountView,
   pub bet_pda: &'a mut AccountView,
   pub bet_ata: &'a mut AccountView,
   pub cashout_pda: &'a mut AccountView,
   pub cashout_ata: &'a AccountView,
   pub mint: &'a AccountView,
   pub token_program: &'a AccountView,
   pub rent_sysvar: &'a AccountView,
   pub system_program: &'a AccountView,
   pub filling_mm_encumbrance: &'a AccountView,
   pub filling_mm: &'a Address,
   pub orig: &'a BetAccountHeader,
   pub cashout_id: u64,
   pub amount: u64,
   pub payout_removed: u64,
   pub timestamp: u32,
   pub cashout_event_state_sequence: u16,
   pub cashout_event_game_state: EventGameState,
   pub remaining: &'a [BetFiller],
   pub cashed: &'a [BetFiller],
   pub delay: bool,
   pub escrow_ata: &'a AccountView,
   pub payment_before: u64,
   pub payment: u64,
   pub payment_verified: bool,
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
   let header = cashout_header_from_bet(
      args.filling_mm,
      *args.feepayer.address(),
      orig,
      args.cashout_id,
      args.amount,
      args.payout_removed,
      args.timestamp,
      args.cashout_event_state_sequence,
      args.cashout_event_game_state,
      orig.num_fillers,
   );
   create_cashout_account(
      args.feepayer,
      args.filling_mm,
      args.cashout_pda,
      args.cashout_ata,
      args.mint,
      args.token_program,
      args.rent_sysvar,
      args.system_program,
      &header,
      &args.cashed[..orig.num_fillers as usize],
   )?;
   bump_open_cashout_tickets(args.filling_mm_encumbrance, 1)?;
   let bet_id_bytes = orig.bet_id.to_le_bytes();
   transfer_stake_to_cashout(
      args.bet_ata,
      args.cashout_ata,
      args.bet_pda,
      args.amount,
      BET_ACCOUNT_SEED,
      args.user.address(),
      &bet_id_bytes,
      orig.bump,
   )?;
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
      )?;
   } else if is_full {
      let bump_bytes = [orig.bump];
      let signer_seed = [
         Seed::from(BET_ACCOUNT_SEED),
         Seed::from(args.user.address().as_ref()),
         Seed::from(&bet_id_bytes),
         Seed::from(&bump_bytes),
      ];
      let signers = [Signer::from(&signer_seed)];
      safe_close_ata(
         args.bet_ata,
         args.ticket_feepayer,
         args.user_ata,
         args.bet_pda,
         &signers,
      )?;
      close_pda_return_rent(args.bet_pda, args.ticket_feepayer)?;
   } else {
      patch_bet_amounts(
         args.bet_pda,
         remain_amount,
         remain_payout,
         args.remaining,
         orig.num_fillers,
         BetResult::Pending,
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
   bet_ata: &mut AccountView,
   cashout_pda: &mut AccountView,
   cashout_ata: &AccountView,
   mint: &AccountView,
   token_program: &AccountView,
   rent_sysvar: &AccountView,
   system_program: &AccountView,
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
   orig_bump: u8,
   _orig_feepayer: Address,
   orig_filler: Address,
   timestamp: u32,
   escrow_ata: &AccountView,
   payment_before: u64,
   payment: u64,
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
      result: BetResult::Pending,
      original_filler_address: orig_filler,
      num_legs,
   };
   {
      let raw = bet_pda.try_borrow()?;
      let bet_data = raw.as_ref();
      create_cashout_parlay_account(
         feepayer,
         filling_mm,
         cashout_pda,
         cashout_ata,
         mint,
         token_program,
         rent_sysvar,
         system_program,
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
   let bet_id_bytes = orig_bet_id.to_le_bytes();
   transfer_stake_to_cashout(
      bet_ata,
      cashout_ata,
      bet_pda,
      amount,
      PARLAY_BET_ACCOUNT_SEED,
      user.address(),
      &bet_id_bytes,
      orig_bump,
   )?;
   let remain_amount = orig_amount
      .checked_sub(amount)
      .ok_or(ProgramError::ArithmeticOverflow)?;
   let remain_payout = orig_payout
      .checked_sub(payout_removed)
      .ok_or(ProgramError::ArithmeticOverflow)?;
   let is_full = remain_amount == 0;
   if delay {
      patch_parlay_amounts(
         bet_pda,
         remain_amount,
         remain_payout,
         if is_full {
            BetResult::CashedOut
         } else {
            BetResult::Pending
         },
      )?;
   } else if is_full {
      let bump_bytes = [orig_bump];
      let signer_seed = [
         Seed::from(PARLAY_BET_ACCOUNT_SEED),
         Seed::from(user.address().as_ref()),
         Seed::from(&bet_id_bytes),
         Seed::from(&bump_bytes),
      ];
      let signers = [Signer::from(&signer_seed)];
      safe_close_ata(bet_ata, ticket_feepayer, user_ata, bet_pda, &signers)?;
      close_pda_return_rent(bet_pda, ticket_feepayer)?;
   } else {
      patch_parlay_amounts(bet_pda, remain_amount, remain_payout, BetResult::Pending)?;
   }
   Ok(())
}

#[inline(never)]
pub fn cpi_get_cashout_quote_parlay(
   num_legs: usize,
   data: &[u8],
   user: &AccountView,
   signal_signer: &AccountView,
   clock_sysvar: &AccountView,
   mm_program: &AccountView,
   mm_config: &AccountView,
   mm_buf: &AccountView,
   leg_accounts: &[AccountView],
) -> bool {
   use pinocchio::instruction::{InstructionAccount, InstructionView};
   let nmeta = 5 + 2 * num_legs;
   if nmeta > crate::constants::MAX_PARLAY_QUOTE_CPI_ACCOUNTS || leg_accounts.len() < 2 * num_legs {
      return false;
   }
   let mut metas = [const { MaybeUninit::<InstructionAccount>::uninit() };
      crate::constants::MAX_PARLAY_QUOTE_CPI_ACCOUNTS];
   metas[0].write(InstructionAccount::new(user.address(), false, false));
   metas[1].write(InstructionAccount::new(
      signal_signer.address(),
      false,
      false,
   ));
   metas[2].write(InstructionAccount::new(
      clock_sysvar.address(),
      false,
      false,
   ));
   metas[3].write(InstructionAccount::new(mm_config.address(), false, false));
   metas[4].write(InstructionAccount::new(mm_buf.address(), true, false));
   for i in 0..num_legs {
      metas[5 + 2 * i].write(InstructionAccount::new(
         leg_accounts[2 * i].address(),
         false,
         false,
      ));
      metas[6 + 2 * i].write(InstructionAccount::new(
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
   crate::helpers::invoke_parlay_quote_cpi(
      num_legs,
      &ix,
      user,
      signal_signer,
      clock_sysvar,
      mm_config,
      mm_buf,
      leg_accounts,
   )
}

#[cfg(test)]
mod tests {
   use super::*;
   use crate::constants::MAX_NUMBER_OF_MMS;
   use crate::errors::SpammError;
   use crate::helpers::calc_potential_profit;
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
         is_potentially_netted: false,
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
         is_potentially_netted: true,
      }; MAX_NUMBER_OF_MMS];
      let mut remaining = [const { MaybeUninit::<BetFiller>::uninit() }; MAX_NUMBER_OF_MMS];
      let mut cashed = [const { MaybeUninit::<BetFiller>::uninit() }; MAX_NUMBER_OF_MMS];
      assert_eq!(
         split_fillers(&orig, 1, 100_000, 5_000, &mut remaining, &mut cashed).unwrap_err(),
         ProgramError::Custom(SpammError::InvalidCashout as u32)
      );
   }
}
