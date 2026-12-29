//! Shared fill / RFQ fill helpers (quote return parse, liability shortfall, parlay bet PDA create).

use core::mem::MaybeUninit;

use pinocchio::{
   AccountView, Address, ProgramResult, address::address_eq,
   cpi::{ReturnData, Seed, Signer, get_return_data, invoke_signed, invoke_with_bounds},
   error::ProgramError, hint::unlikely,
   instruction::{InstructionAccount, InstructionView},
};
use pinocchio_log::log;
use pinocchio_system::ID as SYSTEM_ID;
use pinocchio_token::instructions::Transfer;

use super::derive_pdas::{find_bet_pda, find_parlay_pda};
use super::{
   get_portfolio_mode, verify_event_state, verify_mm_market_data_pda,
   verify_netting_pda_or_placeholder,
};
use crate::{
   ID,
   constants::{MAX_PARLAY_LEGS, MAX_PARLAY_QUOTE_CPI_ACCOUNTS, MAX_RFQ_PARLAY_LEGS},
   errors::SpammError,
   helpers::{create_pda_account, get_rent, get_token_account_balance},
   state::{
      BET_ACCOUNT_SEED, BetAccountData, BetAccountHeader, BetFiller, EventId,
      FillRfqIxData, GET_QUOTE_PARLAY_IX_DISCRIMINATOR,
      GET_QUOTE_PARLAY_IX_HEADER_LEN, GetQuoteParlayIxData,
      GetQuoteParlayIxHeader, GridLegSpec, MM_INFO_SEED, MarketId, PARLAY_BET_ACCOUNT_DISCRIMINATOR,
      PARLAY_BET_ACCOUNT_SEED, PARLAY_LEG_SEL_LEN, PULL_LIABILITY_SHORTFALL_IX_DISCRIMINATOR,
      ParlayBetAccountData,
      account_bet::{NETTING_ROUTE_MODE0_NETTED, NETTING_ROUTE_MODE1_STREAMING},
      is_mode0_enabled, is_mode1_enabled,
      ParlayBetAccountHeader, ParlayLegSel, ParlayLegWire, PromoType, account_bet::BetResult,
      account_netting::try_apply_fill_sgp_netting,
      bet_account_len, mm_parlay_quote::decode_packed_leg,
      mm_quote::{GetParlayQuoteReturnWire, QuoteData},
      MM_ENCUMBRANCE_PDA_SEED, parlay_bet_account_len, sgp_live_rollback_mod_profit,
   },
};

/// CPI return from `mm_program` after a quote/fill CPI. `None` if missing or wrong owner.
/// Callers use `as_slice()` while this value is in scope (the slice cannot outlive it).
#[inline(always)]
pub fn mm_cpi_return_data(mm_program_account: &AccountView) -> Option<ReturnData> {
   let return_data = get_return_data()?;
   if unlikely(!address_eq(return_data.program_id(), mm_program_account.address())) {
      return None;
   }
   Some(return_data)
}

/// Parse CPI return data from a prior MM `get_quote` when the return program id matches.
#[inline(always)]
pub fn parse_quote_return_for_mm(mm_program_account: &AccountView) -> Option<(u64, u32)> {
   let rd = mm_cpi_return_data(mm_program_account)?;
   let slice = rd.as_slice();
   match QuoteData::read_max_amount_and_odds(slice) {
      Ok(parsed) => Some(parsed),
      Err(_) => {
         #[cfg(feature = "log")]
         log!("fill_helpers: parse_quote_return_for_mm: QuoteData peek failed len {}", slice.len());
         None
      }
   }
}

/// Parse parlay CPI return into `leg_odds_out` (live `num_legs` prefix only).
#[inline(always)]
pub fn parse_parlay_quote_return_for_mm(
   mm_program_account: &AccountView,
   leg_odds_out: &mut [u32],
) -> Option<(u64, u32, u8)> {
   let rd = mm_cpi_return_data(mm_program_account)?;
   GetParlayQuoteReturnWire::decode_into(rd.as_slice(), leg_odds_out).ok()
}

/// Liability ATA vs encumbrance. `delta` is Δpeak (netted) or full payout (unnetted).
/// Free balance uses saturating sub so fills still deposit full `delta` instead of underflowing
/// if liability sits below encumbrance; withdrawals enforce a strict checked sub.
#[inline(always)]
pub fn compute_liability_shortfall(
   liability_balance: u64,
   outstanding_liability: u64,
   delta: u64,
) -> Result<(u64, u64), ProgramError> {
   let free = liability_balance.saturating_sub(outstanding_liability);
   let amount_to_send = delta
      .checked_sub(core::cmp::min(delta, free))
      .ok_or(ProgramError::ArithmeticOverflow)?;
   let new_outstanding = outstanding_liability.checked_add(delta).ok_or_else(|| {
      log!("fill_helpers: outstanding liability overflow");
      ProgramError::InvalidInstructionData
   })?;
   Ok((amount_to_send, new_outstanding))
}

/// Require `dest` token balance increased by exactly `expected` since `before`.
#[inline(always)]
pub fn require_exact_token_increase(
   dest: &AccountView,
   before: u64,
   expected: u64,
) -> ProgramResult {
   let after = get_token_account_balance(dest)?;
   let increase = after.checked_sub(before).ok_or(ProgramError::ArithmeticOverflow)?;
   if unlikely(increase != expected) {
      return Err(SpammError::InsufficientMmLiquidity.into());
   }
   Ok(())
}

/// Auction `fill_bet` refund context when the MM deposit does not match `amount_to_send`.
pub struct AuctionLiabilityRefund<'a> {
   pub mm_encumbrance_pda: &'a mut AccountView,
   pub encumbrance_bump: u8,
   pub mm_address: &'a Address,
   pub mint: &'a Address,
   pub mm_liability: &'a AccountView,
   pub mm_token: &'a AccountView,
}

/// After fill CPI: exact liability ATA increase.
///
/// Auction path: returns `false` on mismatch (refunds unexpected deposit when possible).
#[inline(always)]
pub fn try_auction_liability_deposit(
   dest: &AccountView,
   before: u64,
   expected: u64,
   refund: AuctionLiabilityRefund<'_>,
) -> bool {
   if require_exact_token_increase(dest, before, expected).is_ok() {
      return true;
   }
   let Ok(after) = get_token_account_balance(dest) else {
      return false;
   };
   let Some(increase) = after.checked_sub(before) else {
      return false;
   };
   if refund_liability_deposit_mismatch(
      refund.mm_encumbrance_pda,
      refund.encumbrance_bump,
      refund.mm_address,
      refund.mint,
      refund.mm_liability,
      refund.mm_token,
      increase,
   )
   .is_err()
   {
      log!("fill_helpers: refund after deposit mismatch failed");
   }
   false
}

/// CPI `get_quote_parlay` / `cashout-parlay quote`: invoke using fixed header + 2×leg accounts.
#[inline(never)]
pub fn invoke_parlay_quote_cpi(
   num_legs: usize,
   ix: &InstructionView,
   user: &AccountView,
   frontend: &AccountView,
   clock_sysvar: &AccountView,
   mm_config: &AccountView,
   leg_accounts: &[AccountView],
) -> bool {
   let n = 4 + 2 * num_legs;
   if unlikely(
      leg_accounts.len() < 2 * num_legs
         || num_legs < 2
         || n > MAX_PARLAY_QUOTE_CPI_ACCOUNTS,
   ) {
      return false;
   }

   let mut accounts =
      [const { MaybeUninit::<&AccountView>::uninit() }; MAX_PARLAY_QUOTE_CPI_ACCOUNTS];
   accounts[0].write(user);
   accounts[1].write(frontend);
   accounts[2].write(clock_sysvar);
   accounts[3].write(mm_config);
   for i in 0..(2 * num_legs) {
      accounts[4 + i].write(&leg_accounts[i]);
   }
   let accounts = unsafe {
      core::slice::from_raw_parts(accounts.as_ptr().cast::<&AccountView>(), n)
   };

   invoke_with_bounds::<MAX_PARLAY_QUOTE_CPI_ACCOUNTS, _>(ix, accounts).is_ok()
}

/// Pack `get_quote_parlay` CPI wire + metas and invoke. Returns false on packing or CPI failure.
#[inline(never)]
pub fn invoke_mm_get_quote_parlay(
   num_legs: usize,
   amount: u64,
   min_odds_scaled: u32,
   is_negated: bool,
   leg_bytes: &[u8],
   user: &AccountView,
   frontend: &AccountView,
   clock_sysvar: &AccountView,
   mm_program_account: &AccountView,
   mm_config_pda: &AccountView,
   leg_accounts: &[AccountView],
) -> bool {
   let Some(legs_len) = num_legs.checked_mul(PARLAY_LEG_SEL_LEN) else {
      return false;
   };
   if unlikely(leg_bytes.len() < legs_len || num_legs < 2 || num_legs > MAX_PARLAY_LEGS) {
      return false;
   }
   if unlikely(leg_accounts.len() < 2 * num_legs) {
      return false;
   }

   let wire_len = GetQuoteParlayIxData::wire_len(num_legs);
   let mut get_quote_ix_buf = [0u8; GetQuoteParlayIxData::WIRE_LEN];
   {
      let header = GetQuoteParlayIxHeader {
         instruction_discriminator: GET_QUOTE_PARLAY_IX_DISCRIMINATOR,
         amount,
         odds_scaled: min_odds_scaled,
         is_negated,
         num_legs: num_legs as u8,
      };
      if zeropod::write(&header, &mut get_quote_ix_buf[..GET_QUOTE_PARLAY_IX_HEADER_LEN]).is_err() {
         return false;
      }
      get_quote_ix_buf[GET_QUOTE_PARLAY_IX_HEADER_LEN..wire_len]
         .copy_from_slice(&leg_bytes[..legs_len]);
   }

   let mut maybe_metas: [MaybeUninit<InstructionAccount>; MAX_PARLAY_QUOTE_CPI_ACCOUNTS] =
      [const { MaybeUninit::uninit() }; MAX_PARLAY_QUOTE_CPI_ACCOUNTS];
   maybe_metas[0].write(InstructionAccount::new(user.address(), false, false));
   maybe_metas[1].write(InstructionAccount::new(frontend.address(), false, false));
   maybe_metas[2].write(InstructionAccount::new(clock_sysvar.address(), false, false));
   maybe_metas[3].write(InstructionAccount::new(mm_config_pda.address(), false, false));

   for (leg_i, leg_pair) in leg_accounts.chunks_exact(2).enumerate().take(num_legs) {
      let market_data_pda = &leg_pair[0];
      let event_state_pda = &leg_pair[1];
      let md_index = 4 + leg_i * 2;
      let es_index = 5 + leg_i * 2;
      let Ok(leg) = decode_packed_leg::<ParlayLegSel>(leg_bytes, leg_i) else {
         return false;
      };
      let market_id = &leg.market_id;
      if !verify_mm_market_data_pda(market_data_pda, mm_program_account, &market_id.as_bytes()) {
         return false;
      }
      let mut already_verified = false;
      for prev_i in 0..leg_i {
         if address_eq(event_state_pda.address(), leg_accounts[prev_i * 2 + 1].address()) {
            if let Ok(prev_leg) = decode_packed_leg::<ParlayLegSel>(leg_bytes, prev_i) {
               if prev_leg.market_id.event_id.eq(&market_id.event_id)
                  && prev_leg.event_game_state == leg.event_game_state
                  && prev_leg.event_state_sequence == leg.event_state_sequence
               {
                  already_verified = true;
                  break;
               }
            }
         }
      }
      if !already_verified {
         let event_wire = market_id.event_id.as_wire_bytes();
         if !verify_event_state(
            event_state_pda,
            mm_program_account,
            &event_wire,
            &leg.event_game_state,
            leg.event_state_sequence,
         ) {
            return false;
         }
      }
      maybe_metas[md_index].write(InstructionAccount::new(market_data_pda.address(), false, false));
      maybe_metas[es_index].write(InstructionAccount::new(event_state_pda.address(), false, false));
   }

   let number_of_accounts: usize = 4 + 2 * num_legs;
   let metas_slice: &[InstructionAccount] = unsafe {
      core::slice::from_raw_parts(maybe_metas.as_ptr().cast::<InstructionAccount>(), number_of_accounts)
   };
   let ix = InstructionView {
      program_id: mm_program_account.address(),
      accounts: metas_slice,
      data: &get_quote_ix_buf[..wire_len],
   };

   invoke_parlay_quote_cpi(
      num_legs,
      &ix,
      user,
      frontend,
      clock_sysvar,
      mm_config_pda,
      leg_accounts,
   )
}

/// Sweep an unexpected liability ATA increase back to the MM token account.
/// Caller already observed `increase != amount_to_send` (multi-MM `fill_bet` soft-continue path).
#[inline(always)]
fn refund_liability_deposit_mismatch(
   mm_encumbrance_pda: &mut AccountView,
   encumbrance_bump: u8,
   mm_address: &Address,
   mint: &Address,
   mm_liability_token_account: &AccountView,
   mm_token_account: &AccountView,
   mm_liability_token_account_increase: u64,
) -> ProgramResult {
   let bump_seed = &[encumbrance_bump];
   let enc_seeds = [
      Seed::from(MM_ENCUMBRANCE_PDA_SEED),
      Seed::from(mm_address.as_ref()),
      Seed::from(mint.as_ref()),
      Seed::from(bump_seed),
   ];
   let signers = [Signer::from(&enc_seeds)];
   Transfer::new(
      mm_liability_token_account,
      mm_token_account,
      mm_encumbrance_pda,
      mm_liability_token_account_increase,
   )
   .invoke_signed(&signers)?;
   #[cfg(feature = "log")]
   log!("fill_helpers: refunded unexpected liability token movement");
   Ok(())
}

/// Mode 0 SGP netting plan computed before the MM fill CPI.
pub struct ParlayMode0NettingPlan {
   pub encumbrance_delta: u64,
   pub netting_mode_flags: u8,
   pub netted_grid_profit: u64,
   pub cancel_payout: u64,
   pub period: u8,
   pub num_legs: usize,
   pub legs: [GridLegSpec; MAX_RFQ_PARLAY_LEGS],
}

/// Validate `mm_netting_pda` vs vault `portfolio_mode` and preview Mode 0 SGP grid netting.
/// Falls back cleanly to unnetted (`netting_mode_flags = 0`) if multi-event/period/operator or
/// if no leg maps onto the netting grid.
#[inline(never)]
pub fn prepare_parlay_mode0_netting<F>(
   mm_encumbrance_pda: &AccountView,
   mm_netting_pda: &mut AccountView,
   mm_program_account: &AccountView,
   feepayer: &AccountView,
   rent_sysvar: &AccountView,
   amount: u64,
   gross_margin: u64,
   is_negated: bool,
   num_legs: usize,
   mut leg_at: F,
) -> Result<ParlayMode0NettingPlan, ProgramError>
where
   F: FnMut(usize) -> Result<(MarketId, u8, u32, u16), ProgramError>,
{
   let gross_payout = amount
      .checked_add(gross_margin)
      .ok_or(ProgramError::ArithmeticOverflow)?;
   let empty_leg = GridLegSpec {
      sport: 0,
      period: 0,
      player: 0,
      mkt: 0,
      side: 0,
      is_pregame: true,
      odds_scaled: 0,
   };
   let mut plan = ParlayMode0NettingPlan {
      encumbrance_delta: gross_payout,
      netting_mode_flags: 0,
      netted_grid_profit: 0,
      cancel_payout: 0,
      period: 0,
      num_legs,
      legs: [empty_leg; MAX_RFQ_PARLAY_LEGS],
   };

   let portfolio_mode = get_portfolio_mode(mm_encumbrance_pda)?;
   if is_mode1_enabled(portfolio_mode) {
      plan.netting_mode_flags = NETTING_ROUTE_MODE1_STREAMING;
   }
   if is_negated {
      // Negated parlays are never tracked in Mode 0 NettingPda (gross in Mode 0; Mode 1 in Mode 1/2).
      if unlikely(!address_eq(mm_netting_pda.address(), &SYSTEM_ID)) {
         log!("prepare_parlay_mode0_netting: negated parlay cannot pass Mode 0 netting pda");
         return Err(SpammError::PortfolioModeMismatch.into());
      }
      return Ok(plan);
   }
   if address_eq(mm_netting_pda.address(), &SYSTEM_ID) {
      return Ok(plan);
   }
   if unlikely(!is_mode0_enabled(portfolio_mode)) {
      log!("prepare_parlay_mode0_netting: Mode 1 vault cannot pass Mode 0 netting pda");
      return Err(SpammError::PortfolioModeMismatch.into());
   }
   if unlikely(num_legs == 0 || num_legs > MAX_RFQ_PARLAY_LEGS) {
      return Err(ProgramError::InvalidInstructionData);
   }

   let (first_mid, first_side, first_odds, first_seq) = leg_at(0)?;
   let first_event: EventId = first_mid.event_id;
   let first_period = first_mid.period;
   let first_op = first_mid.operator;
   let first_mint = first_mid.mint;
   let event_wire = first_event.as_wire_bytes();

   if unlikely(!verify_netting_pda_or_placeholder(
      mm_netting_pda,
      mm_program_account,
      &event_wire,
      first_period,
      &first_op,
      &first_mint,
   )) {
      log!("prepare_parlay_mode0_netting: invalid netting pda");
      return Err(ProgramError::InvalidAccountData);
   }

   let first_is_pregame = first_seq < 2;
   plan.period = first_period;
   plan.legs[0] = GridLegSpec {
      sport: first_mid.event_id.sport,
      period: first_mid.period,
      player: first_mid.player,
      mkt: first_mid.mkt,
      side: first_side,
      is_pregame: first_is_pregame,
      odds_scaled: first_odds,
   };
   let mut any_live = !first_is_pregame;

   for i in 1..num_legs {
      let (mid, side, odds, seq) = leg_at(i)?;
      if !mid.event_id.eq(&first_event)
         || mid.period != first_period
         || !address_eq(&mid.operator, &first_op)
         || !address_eq(&mid.mint, &first_mint)
      {
         return Ok(plan);
      }
      let is_pregame = seq < 2;
      if !is_pregame {
         any_live = true;
      }
      plan.legs[i] = GridLegSpec {
         sport: mid.event_id.sport,
         period: mid.period,
         player: mid.player,
         mkt: mid.mkt,
         side,
         is_pregame,
         odds_scaled: odds,
      };
   }

   let (unnetted, grid_payout, cancel_payout) = if !any_live {
      (0u64, gross_payout, amount)
   } else {
      let p_mod = sgp_live_rollback_mod_profit(amount, gross_margin, &plan.legs[..num_legs])?;
      let unnetted = amount
         .checked_add(p_mod)
         .ok_or(ProgramError::ArithmeticOverflow)?;
      let grid_payout = gross_margin
         .checked_sub(p_mod)
         .ok_or(ProgramError::ArithmeticOverflow)?;
      (unnetted, grid_payout, 0u64)
   };

   if let Some(grid_delta) = try_apply_fill_sgp_netting(
      mm_netting_pda,
      first_period,
      &plan.legs[..num_legs],
      grid_payout,
      cancel_payout,
      feepayer,
      rent_sysvar,
   )? {
      plan.encumbrance_delta = unnetted
         .checked_add(grid_delta)
         .ok_or(ProgramError::ArithmeticOverflow)?;
      plan.netting_mode_flags = NETTING_ROUTE_MODE0_NETTED;
      plan.netted_grid_profit = grid_payout;
      plan.cancel_payout = cancel_payout;
   }
   Ok(plan)
}

/// Create parlay bet PDA (stake is already pooled into MM's `liability_ata`).
#[inline(never)]
pub fn create_parlay_bet_account<F>(
   feepayer: &AccountView,
   frontend: &AccountView,
   user: &AccountView,
   bet_pda: &mut AccountView,
   rent_sysvar: &AccountView,
   bet_id: u64,
   amount: u64,
   payout: u64,
   timestamp: u64,
   rollback_deadline: u64,
   promo_type: PromoType,
   promo_account: &Address,
   is_negated: bool,
   num_legs: usize,
   netting_mode_flags: u8,
   netted_grid_profit: u64,
   mode1_fill_seq: u64,
   leg_at: F,
   filler_address: &Address,
   log_label: &str,
) -> ProgramResult
where
   F: FnMut(usize) -> Result<ParlayLegWire, ProgramError>,
{
   if unlikely(num_legs < 2 || num_legs > MAX_RFQ_PARLAY_LEGS) {
      return Err(ProgramError::InvalidInstructionData);
   }

   let bet_id_bytes = bet_id.to_le_bytes();
   let (expected_bet_pda, bet_bump) = find_parlay_pda(user.address(), bet_id);
   if !address_eq(bet_pda.address(), &expected_bet_pda) {
      log!("{}: bet pda mismatch", log_label);
      return Err(ProgramError::InvalidSeeds);
   }

   let bet_bump_bytes = [bet_bump];
   let bet_pda_signer_seed = [
      Seed::from(PARLAY_BET_ACCOUNT_SEED),
      Seed::from(user.address().as_ref()),
      Seed::from(&bet_id_bytes),
      Seed::from(&bet_bump_bytes),
   ];
   let bet_pda_signers = [Signer::from(&bet_pda_signer_seed)];

   let header = ParlayBetAccountHeader {
      discriminator: PARLAY_BET_ACCOUNT_DISCRIMINATOR,
      bump: bet_bump,
      owner: *user.address(),
      frontend: *frontend.address(),
      feepayer: *feepayer.address(),
      bet_id,
      amount,
      payout,
      timestamp,
      promo_type,
      promo_account: *promo_account,
      filler_address: *filler_address,
      result: BetResult::Pending,
      num_legs: num_legs as u8,
      is_negated,
      netting_mode_flags,
      netted_grid_profit,
      mode1_fill_seq,
      rollback_deadline,
      late_rolled_back_mask: 0,
      has_live_escrow: false,
   };

   let space = parlay_bet_account_len(num_legs) as u64;
   create_pda_account(
      feepayer,
      bet_pda,
      get_rent(rent_sysvar, space)?,
      space,
      &ID,
      &bet_pda_signers,
   )?;

   {
      let mut bet_pda_data = bet_pda.try_borrow_mut()?;
      ParlayBetAccountData::write_header_and_legs_with(&mut bet_pda_data, &header, leg_at)?;
   }

   Ok(())
}

/// Create single-bet PDA (stake is already pooled into each filler's `liability_ata`).
#[inline(never)]
pub fn create_single_bet_account(
   feepayer: &AccountView,
   user: &AccountView,
   bet_pda: &mut AccountView,
   rent_sysvar: &AccountView,
   header: &BetAccountHeader,
   fillers: &[BetFiller],
   log_label: &str,
) -> ProgramResult {
   let n = header.num_fillers as usize;
   if unlikely(n < 1 || fillers.len() < n) {
      return Err(ProgramError::InvalidInstructionData);
   }
   let bet_id_bytes = header.bet_id.to_le_bytes();
   let (expected_bet_pda, bet_bump) = find_bet_pda(user.address(), header.bet_id);
   if !address_eq(bet_pda.address(), &expected_bet_pda) {
      log!("{}: bet pda mismatch", log_label);
      return Err(ProgramError::InvalidSeeds);
   }

   let bet_bump_bytes = [bet_bump];
   let bet_pda_signer_seed = [
      Seed::from(BET_ACCOUNT_SEED),
      Seed::from(user.address().as_ref()),
      Seed::from(&bet_id_bytes),
      Seed::from(&bet_bump_bytes),
   ];
   let bet_pda_signers = [Signer::from(&bet_pda_signer_seed)];
   let space = bet_account_len(n) as u64;
   create_pda_account(
      feepayer,
      bet_pda,
      get_rent(rent_sysvar, space)?,
      space,
      &ID,
      &bet_pda_signers,
   )?;

   {
      let mut bet_pda_data = bet_pda.try_borrow_mut()?;
      let mut header = *header;
      header.bump = bet_bump;
      BetAccountData::write_header_and_fillers(&mut bet_pda_data, &header, &fillers[..n])?;
   }

   Ok(())
}

/// Pull any collateral shortfall (`required_enc - liab_bal`) from `mm_token_account` into
/// `mm_liability_token_account` via `PULL_LIABILITY_SHORTFALL_IX_DISCRIMINATOR` (`132`) signed by `mm_info_pda`.
#[inline(never)]
pub fn pull_mm_liability_shortfall(
   required_enc: u64,
   mm_program: &AccountView,
   mm_info_pda: &AccountView,
   mm_info_bump: u8,
   mm_config_pda: &AccountView,
   mm_token_account: &AccountView,
   mm_liability_token_account: &AccountView,
   mint: &AccountView,
   token_program: &AccountView,
   _system_program: &AccountView,
) -> ProgramResult {
   let liab_bal = get_token_account_balance(mm_liability_token_account)?;
   if required_enc <= liab_bal {
      return Ok(());
   }
   let shortfall = required_enc - liab_bal;
   let pull_ix_data = FillRfqIxData {
      instruction_discriminator: PULL_LIABILITY_SHORTFALL_IX_DISCRIMINATOR,
      amount_to_send: shortfall,
   };
   let mut pull_ix_buf = [0u8; FillRfqIxData::WIRE_LEN];
   pull_ix_data.write_wire(&mut pull_ix_buf)?;

   let cpi_metas = [
      InstructionAccount::new(mm_info_pda.address(), false, true),
      InstructionAccount::new(mm_config_pda.address(), true, false),
      InstructionAccount::new(mm_token_account.address(), true, false),
      InstructionAccount::new(mm_liability_token_account.address(), true, false),
      InstructionAccount::new(mint.address(), false, false),
      InstructionAccount::new(token_program.address(), false, false),
   ];
   let cpi_accounts = [
      mm_info_pda.as_ref(),
      mm_config_pda.as_ref(),
      mm_token_account.as_ref(),
      mm_liability_token_account.as_ref(),
      mint.as_ref(),
      token_program.as_ref(),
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
         accounts: &cpi_metas,
         data: &pull_ix_buf,
      },
      &cpi_accounts,
      &[Signer::from(&seeds)],
   )?;
   require_exact_token_increase(mm_liability_token_account, liab_bal, shortfall)
}

#[cfg(test)]
mod tests {
   use super::compute_liability_shortfall;

   #[test]
   fn shortfall_zero_when_free_covers_all() {
      let (send, outstanding) = compute_liability_shortfall(100, 40, 30).unwrap();
      assert_eq!(send, 0);
      assert_eq!(outstanding, 70);
   }

   #[test]
   fn shortfall_partial_when_free_covers_part() {
      let (send, outstanding) = compute_liability_shortfall(100, 40, 80).unwrap();
      assert_eq!(send, 20);
      assert_eq!(outstanding, 120);
   }

   #[test]
   fn shortfall_all_when_no_free() {
      let (send, outstanding) = compute_liability_shortfall(40, 40, 10).unwrap();
      assert_eq!(send, 10);
      assert_eq!(outstanding, 50);
   }

   #[test]
   fn shortfall_treats_underwater_as_zero_free() {
      // liability 30 < encumbrance 40 (e.g. netted win settled before losers).
      let (send, outstanding) = compute_liability_shortfall(30, 40, 10).unwrap();
      assert_eq!(send, 10);
      assert_eq!(outstanding, 50);
   }
}
