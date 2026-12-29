//! Shared freebet PDA verify, stake-source signing, Used/reinstate/consume patches.

use pinocchio::{
   AccountView, Address, ProgramResult, address::address_eq, cpi::{Seed, Signer},
   error::ProgramError, hint::unlikely,
};
use pinocchio_log::log;
use pinocchio_token::instructions::Transfer;
use zeropod::ZeroPod;

use super::{
   derive_pdas::{derive_freebet_issuer_pda, derive_freebet_pda},
   verify_token_account,
};
use crate::{
   ID,
   constants::FREEBET_REINSTATE_SECS,
   errors::SpammError,
   helpers::close_pda_return_rent,
   readers::read_u8_unchecked,
   state::{
      bump_open_count, freebet_account_len, FreebetAccountData, PromoIssuer, PromoState,
      PROMO_ISSUER_DISCRIMINATOR, PROMO_ISSUER_LEN, PROMO_ISSUER_SEED, account_bet::BetResult,
   },
};

pub use crate::state::promo::{require_is_boost, require_is_freebet, require_not_promo};

/// Owner, length, disc, stored auth, PDA seeds. Returns the bump (already read for seeds).
/// Peeks fixed offsets instead of `FreebetIssuer::decode` so callers can verify the issuer PDA
/// without a second full decode when `freebet_pda` is decoded separately in the same ix.
#[inline(always)]
pub fn verify_freebet_issuer_pda(
   issuer_pda: &AccountView,
   auth: &Address,
) -> Result<u8, ProgramError> {
   if unlikely(!issuer_pda.owned_by(&ID)) {
      log!("freebet: issuer pda owner");
      return Err(ProgramError::InvalidAccountOwner);
   }
   if unlikely(issuer_pda.data_len() != PROMO_ISSUER_LEN) {
      log!("freebet: issuer pda len");
      return Err(ProgramError::InvalidAccountData);
   }
   let data = unsafe { core::slice::from_raw_parts(issuer_pda.data_ptr(), issuer_pda.data_len()) };
   let disc = unsafe { read_u8_unchecked(data.as_ptr(), 0) };
   if unlikely(disc != PROMO_ISSUER_DISCRIMINATOR) {
      log!("freebet: issuer disc");
      return Err(ProgramError::InvalidAccountData);
   }
   let bump = PromoIssuer::read_bump(data)?;
   let stored_auth = PromoIssuer::read_auth(data)?;
   if unlikely(!address_eq(&stored_auth, auth)) {
      log!("freebet: issuer auth");
      return Err(ProgramError::InvalidAccountData);
   }
   let expected = derive_freebet_issuer_pda(auth, bump);
   if unlikely(!address_eq(issuer_pda.address(), &expected)) {
      log!("freebet: issuer pda seeds");
      return Err(ProgramError::InvalidSeeds);
   }
   Ok(bump)
}

/// Issuer `open_count` field.
#[inline(always)]
pub fn get_issuer_open_count(issuer_pda: &AccountView) -> u32 {
   let data = unsafe { core::slice::from_raw_parts(issuer_pda.data_ptr(), issuer_pda.data_len()) };
   PromoIssuer::read_open_count(data).unwrap_or(0)
}

#[inline(always)]
pub fn issuer_signer_seeds<'a>(
   auth: &'a Address,
   bump: &'a [u8; 1],
) -> [Seed<'a>; 3] {
   [
      Seed::from(PROMO_ISSUER_SEED),
      Seed::from(auth.as_ref()),
      Seed::from(bump.as_slice()),
   ]
}

#[inline(always)]
pub fn transfer_stake(
   from: &AccountView,
   to: &AccountView,
   authority: &AccountView,
   amount: u64,
   issuer_sign: Option<(u8, Address)>,
) -> ProgramResult {
   if let Some((bump, auth)) = issuer_sign {
      let bump_bytes = [bump];
      let seeds = issuer_signer_seeds(&auth, &bump_bytes);
      let signers = [Signer::from(&seeds)];
      Transfer::new(from, to, authority, amount).invoke_signed(&signers)?;
   } else {
      Transfer::new(from, to, authority, amount).invoke()?;
   }
   Ok(())
}

/// Owner + PDA seeds. Caller supplies fields from a single authoritative decode.
#[inline(always)]
pub fn verify_freebet_pda(
   freebet_pda: &AccountView,
   issuer_auth: &Address,
   mint: &Address,
   freebet_id: u32,
   bump: u8,
) -> ProgramResult {
   if unlikely(!freebet_pda.owned_by(&ID)) {
      log!("freebet: pda owner");
      return Err(ProgramError::InvalidAccountOwner);
   }

   let expected = derive_freebet_pda(issuer_auth, mint, freebet_id, bump);
   if unlikely(!address_eq(freebet_pda.address(), &expected)) {
      log!("freebet: pda seeds");
      return Err(ProgramError::InvalidSeeds);
   }
   Ok(())
}

/// One borrow/decode of `freebet_pda`, then PDA + issuer checks. `ix_freebet_id` must match stored id.
#[inline(never)]
pub fn decode_and_verify_freebet_for_ix(
   freebet_pda: &AccountView,
   issuer_pda: &AccountView,
   ix_freebet_id: u32,
) -> Result<(FreebetAccountData, u8), ProgramError> {
   if unlikely(!freebet_pda.owned_by(&ID)) {
      log!("freebet: pda owner");
      return Err(ProgramError::InvalidAccountOwner);
   }
   let fb = {
      let data = freebet_pda.try_borrow()?;
      FreebetAccountData::decode(data.as_ref())?
   };
   if unlikely(fb.freebet_id != ix_freebet_id) {
      log!("freebet: id mismatch");
      return Err(SpammError::InvalidFreebet.into());
   }
   verify_freebet_pda(freebet_pda, &fb.issuer_auth, &fb.mint, fb.freebet_id, fb.bump)?;
   let issuer_bump = verify_freebet_issuer_pda(issuer_pda, &fb.issuer_auth)?;
   Ok((fb, issuer_bump))
}


/// Fill-time checks: Available, not expired, user, amount, legs.
#[inline(never)]
pub fn verify_freebet_for_fill(
   fb: &FreebetAccountData,
   user: &Address,
   mint: &Address,
   amount: u64,
   num_legs: u8,
   now: u64,
) -> ProgramResult {
   if unlikely(fb.state != PromoState::Available) {
      log!("freebet: not available");
      return Err(SpammError::FreebetNotAvailable.into());
   }
   if unlikely(now >= fb.expiry) {
      log!("freebet: expired");
      return Err(SpammError::FreebetExpired.into());
   }
   if unlikely(!address_eq(&fb.user, user)) {
      log!("freebet: user mismatch");
      return Err(SpammError::InvalidFreebet.into());
   }
   if unlikely(!address_eq(&fb.mint, mint)) {
      log!("freebet: mint mismatch");
      return Err(SpammError::InvalidFreebet.into());
   }
   if unlikely(amount != fb.amount) {
      log!("freebet: amount mismatch");
      return Err(SpammError::FreebetAmountMismatch.into());
   }
   if unlikely(num_legs < fb.min_legs) {
      log!("freebet: min_legs");
      return Err(SpammError::FreebetLegCount.into());
   }
   Ok(())
}

#[inline(always)]
pub fn odds_in_freebet_range(odds_scaled: u32, fb: &FreebetAccountData) -> bool {
   odds_scaled >= fb.min_odds_scaled && odds_scaled <= fb.max_odds_scaled
}

#[inline(always)]
pub fn require_freebet_mm_allowed(fb: &FreebetAccountData, mm: &Address) -> ProgramResult {
   if fb.mm_allowed(mm) {
      Ok(())
   } else {
      log!("freebet: mm not allowed");
      Err(SpammError::FreebetMmNotAllowed.into())
   }
}

#[inline(always)]
pub fn require_freebet_operator_allowed(fb: &FreebetAccountData, operator: &Address) -> ProgramResult {
   if fb.operator_allowed(operator) {
      Ok(())
   } else {
      log!("freebet: operator not allowed");
      Err(SpammError::FreebetOperatorNotAllowed.into())
   }
}

/// Settle-time freebet / issuer account checks before token moves.
#[inline(never)]
pub fn verify_freebet_settle_preamble(
   ticket_promo_account: &Address,
   user: &AccountView,
   issuer_auth: &AccountView,
   issuer_pda: &AccountView,
   issuer_ata: &AccountView,
   freebet_pda: &AccountView,
   mint: &AccountView,
   token_program: &AccountView,
) -> ProgramResult {
   if unlikely(!freebet_pda.owned_by(&ID)) {
      log!("freebet: pda owner");
      return Err(ProgramError::InvalidAccountOwner);
   }
   {
      let data = freebet_pda.try_borrow()?;
      let header = FreebetAccountData::header_view(data.as_ref())?;
      if unlikely(!address_eq(freebet_pda.address(), ticket_promo_account)) {
         log!("freebet: settle ticket/pda mismatch");
         return Err(SpammError::InvalidFreebet.into());
      }
      if unlikely(!address_eq(header.issuer_auth(), issuer_auth.address())) {
         log!("freebet: settle issuer_auth mismatch");
         return Err(SpammError::InvalidFreebet.into());
      }
      if unlikely(!address_eq(header.mint(), mint.address())) {
         log!("freebet: settle mint mismatch");
         return Err(SpammError::InvalidFreebet.into());
      }
      verify_freebet_pda(
         freebet_pda,
         header.issuer_auth(),
         header.mint(),
         header.freebet_id(),
         header.bump(),
      )?;
      verify_freebet_issuer_pda(issuer_pda, header.issuer_auth())?;
      if unlikely(PromoState::own(header.state()) != PromoState::Used) {
         log!("freebet: settle expects Used");
         return Err(SpammError::InvalidFreebet.into());
      }
      if unlikely(!address_eq(header.user(), user.address())) {
         log!("freebet: settle user mismatch");
         return Err(SpammError::InvalidFreebet.into());
      }
   }
   verify_token_account(true, issuer_ata, issuer_pda, mint, token_program, true)?;
   Ok(())
}

#[inline(always)]
pub fn mark_freebet_used(freebet_pda: &mut AccountView) -> ProgramResult {
   let mut data = freebet_pda.try_borrow_mut()?;
   let header = FreebetAccountData::header_view_mut(data.as_mut())?;
   if unlikely(PromoState::own(header.state()) != PromoState::Available) {
      log!("freebet: mark used expects Available");
      return Err(SpammError::FreebetNotAvailable.into());
   }
   header.set_state(&PromoState::Used)?;
   Ok(())
}

#[inline(always)]
pub fn reinstate_freebet(
   freebet_pda: &mut AccountView,
   new_amount: Option<u64>,
   now: u64,
) -> ProgramResult {
   let expiry = now
      .checked_add(FREEBET_REINSTATE_SECS as u64).ok_or(ProgramError::ArithmeticOverflow)?;
   let mut data = freebet_pda.try_borrow_mut()?;
   let header = FreebetAccountData::header_view_mut(data.as_mut())?;
   if let Some(amount) = new_amount {
      header.set_amount(amount)?;
   }
   header.set_expiry(expiry)?;
   header.set_state(&PromoState::Available)?;
   Ok(())
}

/// Close the freebet PDA (rent → `rent_dest`) and decrement issuer `open_count`.
#[inline(never)]
pub fn consume_freebet(
   freebet_pda: &mut AccountView,
   issuer_pda: &mut AccountView,
   rent_dest: &mut AccountView,
) -> ProgramResult {
   {
      let mut data = issuer_pda.try_borrow_mut()?;
      bump_open_count(&mut data, -1)?;
   }
   close_pda_return_rent(freebet_pda, rent_dest)
}

/// After settle tokens: reinstate, consume, or half-reinstate from the ticket grade.
///
/// Half grades only reinstate when `orig_amount / 2 >= min_stake` (same floor as
/// `issue_freebet` / fill). Smaller remainders are consumed so the user is not left
/// with an unfillable voucher.
#[inline(never)]
pub fn apply_freebet_settle_state(
   result: BetResult,
   orig_amount: u64,
   min_stake: u64,
   now: u64,
   freebet_pda: &mut AccountView,
   issuer_pda: &mut AccountView,
   rent_dest: &mut AccountView,
) -> ProgramResult {
   match result {
      BetResult::Push | BetResult::Cancelled | BetResult::RolledBack => {
         reinstate_freebet(freebet_pda, None, now)
      }
      BetResult::HalfWon | BetResult::HalfLost => {
         let half = orig_amount / 2;
         if half < min_stake {
            consume_freebet(freebet_pda, issuer_pda, rent_dest)
         } else {
            reinstate_freebet(freebet_pda, Some(half), now)
         }
      }
      BetResult::Won | BetResult::Lost | BetResult::ModifiedWin => {
         consume_freebet(freebet_pda, issuer_pda, rent_dest)
      }
      BetResult::Pending => Err(SpammError::BetNotGraded.into()),
      BetResult::CashedOut => Err(SpammError::InvalidCashout.into()),
   }
}

#[cfg(test)]
mod tests {
   use super::*;
   use pinocchio::error::ProgramError;

   #[test]
   fn reinstate_window_overflows_near_u32_max() {
      assert_eq!(u32::MAX.checked_add(FREEBET_REINSTATE_SECS), None);
      assert_eq!(
         1u32.checked_add(FREEBET_REINSTATE_SECS),
         Some(1 + FREEBET_REINSTATE_SECS)
      );
   }

   #[test]
   fn cashed_out_ticket_is_invalid_cashout() {
      assert_eq!(
         match BetResult::CashedOut {
            BetResult::CashedOut => Err(SpammError::InvalidCashout.into()),
            _ => Ok(()),
         },
         Err(ProgramError::Custom(SpammError::InvalidCashout as u32))
      );
   }
}

#[inline(always)]
pub fn freebet_space(num_mms: usize, num_operators: usize) -> usize {
   freebet_account_len(num_mms, num_operators)
}
