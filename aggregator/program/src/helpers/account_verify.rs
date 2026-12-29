use core::mem::MaybeUninit;

use pinocchio::{
   address::address_eq,
   error::ProgramError,
   hint::unlikely,
   sysvars::{clock::CLOCK_ID, rent::RENT_ID},
   AccountView, Address, ProgramResult,
};
use pinocchio_associated_token_account::ID as ASSOCIATED_TOKEN_PROGRAM_ID;
use pinocchio_log::log;
use pinocchio_system::ID as SYSTEM_ID;
use pinocchio_token::ID as TOKEN_PROGRAM_ID;
use zeropod::Layout;

use super::derive_pdas::{
   derive_active_book_legs_pda, derive_active_book_rows_pda, derive_bet_pda,
   derive_cashout_parlay_pda, derive_cashout_pda, derive_delta_stage_pda, derive_encumbrance_pda,
   derive_mm_config_pda, derive_mm_info_pda, derive_netting_pda,
   derive_parlay_pda, derive_proof_session_pda, find_event_state_pda, find_mm_market_data_pda,
};
use crate::{
   constants::{
      ADDRESS_LEN, CONFIG_PDA, MAX_MINT_DECIMALS, MAX_NUMBER_OF_MMS_PROXY, MIN_MINT_DECIMALS,
      MM_LIST_PDA,
   },
   errors::SpammError,
   readers::{read_address_ref_unchecked, read_u8_unchecked},
   state::{
      ACTIVE_BOOK_HEADER_LEN, ACTIVE_BOOK_LEGS_DISCRIMINATOR, ACTIVE_BOOK_LEGS_HEADER_LEN,
      ACTIVE_BOOK_ROWS_DISCRIMINATOR, DELTA_STAGE_DISCRIMINATOR, DELTA_STAGE_HEADER_LEN,
      EVENT_STATE_DISCRIMINATOR, EVENT_STATE_HEADER_LEN,
      EventGameState, EventId, MARKET_ID_LEN, MM_ACCOUNT_CONFIG_DISCRIMINATOR,
      MM_CONFIG_PDA_HEADER_LEN, MM_ENCUMBRANCE_PDA_DISCRIMINATOR, MM_INFO_DISCRIMINATOR,
      MM_INFO_HEADER_LEN, MM_INFO_LEN, MM_MARKET_DATA_PDA_DISCRIMINATOR,
      MmAccountConfig, MmInfoHeader,
      NETTING_PDA_DISCRIMINATOR, NETTING_PDA_MIN_LEN, PROOF_SESSION_BASE_LEN,
      PROOF_SESSION_DISCRIMINATOR, ConfigPdaData, EventStateData, MmEncumbrancePdaData,
      MmMarketDataPdaData, MM_ENCUMBRANCE_PDA_LEN, MM_MARKET_DATA_PDA_MIN_LEN,
   },
   ID,
};

#[inline(always)]
pub fn verify_signer(signer: &AccountView) -> ProgramResult {
   if unlikely(!signer.is_signer()) {
      log!("verify_signer: signer must be a signer");
      return Err(ProgramError::MissingRequiredSignature);
   }
   Ok(())
}

/// CPI view for the frontend slot: the real account if it signed the outer tx, else the
/// system program placeholder.
#[inline(always)]
pub fn frontend_cpi_account<'a>(
   frontend: &'a AccountView,
   system_program: &'a AccountView,
) -> &'a AccountView {
   if frontend.is_signer() {
      frontend
   } else {
      system_program
   }
}

/// Unused means empty data and owned by the system program (lamports may be non-zero).
#[inline(always)]
pub fn ensure_pda_unused(pda: &AccountView, label: &str) -> ProgramResult {
   if unlikely(pda.data_len() != 0 || !pda.owned_by(&SYSTEM_ID)) {
      log!("{}: pda already initialized", label);
      return Err(SpammError::AccountAlreadyExists.into());
   }
   Ok(())
}

/// Single-bet ticket PDA seeds, verified against a raw account address.
///
/// Only reads the address, so it can be called while the account's data is
/// (mutably) borrowed.
#[inline(always)]
pub fn verify_bet_pda_address(
   address: &Address,
   owner: &Address,
   bet_id: u64,
   bump: u8,
) -> ProgramResult {
   if unlikely(!address_eq(address, &derive_bet_pda(owner, bet_id, bump))) {
      return Err(ProgramError::InvalidSeeds);
   }
   Ok(())
}

/// Existing single-bet ticket PDA: one `derive_bet_pda` with the stored bump.
#[inline(always)]
pub fn verify_bet_pda(
   pda: &AccountView,
   owner: &Address,
   bet_id: u64,
   bump: u8,
) -> ProgramResult {
   verify_bet_pda_address(pda.address(), owner, bet_id, bump)
}

/// Parlay ticket PDA seeds, verified against a raw address (usable while data is borrowed).
#[inline(always)]
pub fn verify_parlay_pda_address(
   address: &Address,
   owner: &Address,
   bet_id: u64,
   bump: u8,
) -> ProgramResult {
   if unlikely(!address_eq(
      address,
      &derive_parlay_pda(owner, bet_id, bump),
   )) {
      return Err(ProgramError::InvalidSeeds);
   }
   Ok(())
}

/// Existing parlay ticket PDA: one `derive_parlay_pda` with the stored bump.
#[inline(always)]
pub fn verify_parlay_pda(
   pda: &AccountView,
   owner: &Address,
   bet_id: u64,
   bump: u8,
) -> ProgramResult {
   verify_parlay_pda_address(pda.address(), owner, bet_id, bump)
}

/// Cashout ticket PDA seeds, verified against a raw address (usable while data is borrowed).
#[inline(always)]
pub fn verify_cashout_pda_address(
   address: &Address,
   mm: &Address,
   cashout_id: u64,
   bump: u8,
) -> ProgramResult {
   if unlikely(!address_eq(
      address,
      &derive_cashout_pda(mm, cashout_id, bump),
   )) {
      return Err(ProgramError::InvalidSeeds);
   }
   Ok(())
}

/// Existing cashout ticket PDA: one `derive_cashout_pda` with the stored bump.
#[inline(always)]
pub fn verify_cashout_pda(
   pda: &AccountView,
   mm: &Address,
   cashout_id: u64,
   bump: u8,
) -> ProgramResult {
   verify_cashout_pda_address(pda.address(), mm, cashout_id, bump)
}

/// Cashout-parlay ticket PDA seeds, verified against a raw address (usable while data is borrowed).
#[inline(always)]
pub fn verify_cashout_parlay_pda_address(
   address: &Address,
   mm: &Address,
   cashout_id: u64,
   bump: u8,
) -> ProgramResult {
   if unlikely(!address_eq(
      address,
      &derive_cashout_parlay_pda(mm, cashout_id, bump),
   )) {
      return Err(ProgramError::InvalidSeeds);
   }
   Ok(())
}

/// Existing cashout-parlay ticket PDA: one `derive_cashout_parlay_pda` with the stored bump.
#[inline(always)]
pub fn verify_cashout_parlay_pda(
   pda: &AccountView,
   mm: &Address,
   cashout_id: u64,
   bump: u8,
) -> ProgramResult {
   verify_cashout_parlay_pda_address(pda.address(), mm, cashout_id, bump)
}

pub fn verify_token_program(token_program: &AccountView) -> ProgramResult {
   if unlikely(!address_eq(token_program.address(), &TOKEN_PROGRAM_ID)) {
      log!("verify_token_program: token program must be the token program");
      return Err(ProgramError::IncorrectProgramId);
   }
   Ok(())
}

const SPL_MINT_LEN: usize = 82;
const SPL_MINT_DECIMALS_OFFSET: usize = 44;
const SPL_MINT_INITIALIZED_OFFSET: usize = 45;

/// Real classic-SPL mint whose address is `expected`. Returns decimals in `1..=10`.
#[inline(always)]
pub fn verify_mint(mint: &AccountView, expected: &Address) -> Result<u8, ProgramError> {
   if unlikely(!address_eq(mint.address(), expected)) {
      log!("verify_mint: mint address mismatch");
      return Err(ProgramError::InvalidAccountData);
   }
   if unlikely(!mint.owned_by(&TOKEN_PROGRAM_ID)) {
      log!("verify_mint: mint owner");
      return Err(ProgramError::InvalidAccountOwner);
   }
   if unlikely(mint.data_len() != SPL_MINT_LEN) {
      log!("verify_mint: mint len");
      return Err(ProgramError::InvalidAccountData);
   }
   let decimals = unsafe { read_u8_unchecked(mint.data_ptr(), SPL_MINT_DECIMALS_OFFSET) };
   let initialized = unsafe { read_u8_unchecked(mint.data_ptr(), SPL_MINT_INITIALIZED_OFFSET) };
   if unlikely(initialized != 1) {
      log!("verify_mint: mint not initialized");
      return Err(ProgramError::InvalidAccountData);
   }
   if unlikely(decimals < MIN_MINT_DECIMALS || decimals > MAX_MINT_DECIMALS) {
      log!("verify_mint: decimals out of range");
      return Err(ProgramError::InvalidAccountData);
   }
   Ok(decimals)
}

/// `10^(decimals - 1)` for `decimals` in `MIN_MINT_DECIMALS..=MAX_MINT_DECIMALS`.
const MIN_AMOUNT_BY_DECIMALS: [u64; MAX_MINT_DECIMALS as usize] = [
   1,
   10,
   100,
   1_000,
   10_000,
   100_000,
   1_000_000,
   10_000_000,
   100_000_000,
   1_000_000_000,
];

/// Minimum stake or filler slice: 0.1 of the mint (`10^(decimals - 1)`).
/// `decimals` is the value `verify_mint` already returned.
#[inline(always)]
pub fn min_amount_for_decimals(decimals: u8) -> u64 {
   MIN_AMOUNT_BY_DECIMALS[(decimals - 1) as usize]
}

pub fn verify_associated_token_program(associated_token_program: &AccountView) -> ProgramResult {
   if unlikely(!address_eq(
      associated_token_program.address(),
      &ASSOCIATED_TOKEN_PROGRAM_ID,
   )) {
      log!("verify_associated_token_program: associated token program must be the associated token program");
      return Err(ProgramError::IncorrectProgramId);
   }
   Ok(())
}

#[inline(always)]
pub fn verify_self_program(aggregator_program: &AccountView) -> ProgramResult {
   if unlikely(!address_eq(aggregator_program.address(), &ID)) {
      log!("verify_self_program: must be the aggregator program");
      return Err(ProgramError::IncorrectProgramId);
   }
   Ok(())
}

#[inline(always)]
pub fn verify_system_program(system_program: &AccountView) -> ProgramResult {
   if unlikely(!address_eq(system_program.address(), &SYSTEM_ID)) {
      log!("verify_system_program: system program must be the system program");
      return Err(ProgramError::IncorrectProgramId);
   }
   Ok(())
}

#[inline(always)]
pub fn verify_rent_sysvar(rent_acc: &AccountView) -> ProgramResult {
   if unlikely(!address_eq(rent_acc.address(), &RENT_ID)) {
      log!("verify_rent: rent account must be the rent account");
      return Err(ProgramError::UnsupportedSysvar);
   }
   Ok(())
}

#[inline(always)]
pub fn verify_clock_sysvar(clock_sysvar: &AccountView) -> ProgramResult {
   if unlikely(!address_eq(clock_sysvar.address(), &CLOCK_ID)) {
      log!("verify_clock_sysvar: clock sysvar must be the clock sysvar");
      return Err(ProgramError::UnsupportedSysvar);
   }
   Ok(())
}

/// Executable MM program account owned by the upgradeable BPF loader. Add other loaders if you need them.
#[inline(always)]
pub fn verify_mm_program_executable(mm_program: &AccountView) -> ProgramResult {
   if unlikely(!mm_program.executable()) {
      log!("verify_mm_program_executable: mm_program must be executable");
      return Err(ProgramError::IncorrectProgramId);
   }
   Ok(())
}

pub fn verify_mm_market_data_pda(
   mm_market_data_pda: &AccountView,
   mm_program_account: &AccountView,
   market_wire: &[u8; MARKET_ID_LEN],
) -> bool {
   if unlikely(!mm_market_data_pda.owned_by(mm_program_account.address())) {
      return false;
   }

   if unlikely(mm_market_data_pda.data_len() < MM_MARKET_DATA_PDA_MIN_LEN) {
      return false;
   }

   let data = unsafe {
      core::slice::from_raw_parts(mm_market_data_pda.data_ptr(), MM_MARKET_DATA_PDA_MIN_LEN)
   };
   if unlikely(data[0] != MM_MARKET_DATA_PDA_DISCRIMINATOR) {
      return false;
   }
   MmMarketDataPdaData::market_id_matches(data, market_wire)
}

/// Allows either `SYSTEM_ID` placeholder or the market data PDA (which need not exist).
pub fn verify_mm_market_data_pda_or_placeholder(
   mm_market_data_pda: &AccountView,
   mm_program_account: &AccountView,
   market_wire: &[u8; MARKET_ID_LEN],
) -> bool {
   if address_eq(mm_market_data_pda.address(), &SYSTEM_ID) {
      return true;
   }
   if mm_market_data_pda.owned_by(mm_program_account.address())
      && mm_market_data_pda.data_len() >= MM_MARKET_DATA_PDA_MIN_LEN
   {
      let data = unsafe {
         core::slice::from_raw_parts(mm_market_data_pda.data_ptr(), MM_MARKET_DATA_PDA_MIN_LEN)
      };
      if data[0] == MM_MARKET_DATA_PDA_DISCRIMINATOR {
         return MmMarketDataPdaData::market_id_matches(data, market_wire);
      }
   }
   let (expected_pda, _) = find_mm_market_data_pda(mm_program_account.address(), market_wire);
   address_eq(mm_market_data_pda.address(), &expected_pda)
}

pub fn verify_token_account(
   throw_error: bool,
   token_account: &AccountView,
   owner: &AccountView,
   mint: &AccountView,
   token_program: &AccountView,
   must_be_ata: bool,
) -> Result<bool, ProgramError> {
   const TOKEN_ACCOUNT_LEN: usize = 165;
   const TOKEN_ACCOUNT_MINT_OFFSET: usize = 0;
   const TOKEN_ACCOUNT_OWNER_OFFSET: usize = ADDRESS_LEN;

   if unlikely(!token_account.owned_by(token_program.address())) {
      if throw_error {
         log!("verify_token_account: token account must be owned by the token program");
         return Err(ProgramError::InvalidAccountOwner);
      }
      return Ok(false);
   }

   if unlikely(token_account.data_len() != TOKEN_ACCOUNT_LEN) {
      if throw_error {
         log!("verify_token_account: token account data length is invalid");
         return Err(ProgramError::InvalidAccountData);
      }
      return Ok(false);
   }

   let token_account_mint =
      unsafe { read_address_ref_unchecked(token_account.data_ptr(), TOKEN_ACCOUNT_MINT_OFFSET) };
   let token_account_owner =
      unsafe { read_address_ref_unchecked(token_account.data_ptr(), TOKEN_ACCOUNT_OWNER_OFFSET) };

   if unlikely(!address_eq(token_account_mint, mint.address())) {
      if throw_error {
         log!("verify_token_account: token account mint must match mint account");
         return Err(ProgramError::InvalidAccountData);
      }
      return Ok(false);
   }
   if unlikely(!address_eq(token_account_owner, owner.address())) {
      if throw_error {
         log!("verify_token_account: token account owner must match owner account");
         return Err(ProgramError::IncorrectAuthority);
      }
      return Ok(false);
   }
   if must_be_ata {
      let (expected, _) = Address::find_program_address(
         &[
            owner.address().as_ref(),
            token_program.address().as_ref(),
            mint.address().as_ref(),
         ],
         &ASSOCIATED_TOKEN_PROGRAM_ID,
      );
      if unlikely(!address_eq(token_account.address(), &expected)) {
         if throw_error {
            log!("verify_token_account: token account is not the canonical ata");
            return Err(ProgramError::InvalidAccountData);
         }
         return Ok(false);
      }
   }
   Ok(true)
}

/// Same SPL checks as `verify_token_account`, but verifies canonical ATA via `address_eq` against
/// a pre-verified `expected_ata` stored on a program-owned PDA (saves ~3,000 CU vs `find_program_address`).
#[inline(always)]
pub fn verify_token_account_expected_ata(
   throw_error: bool,
   token_account: &AccountView,
   owner: &AccountView,
   mint: &AccountView,
   token_program: &AccountView,
   expected_ata: &Address,
) -> Result<bool, ProgramError> {
   if !verify_token_account(throw_error, token_account, owner, mint, token_program, false)? {
      return Ok(false);
   }
   if unlikely(!address_eq(token_account.address(), expected_ata)) {
      if throw_error {
         log!("verify_token_account_expected_ata: token account is not the canonical ata");
         return Err(ProgramError::InvalidAccountData);
      }
      return Ok(false);
   }
   Ok(true)
}

/// Verify `mm_token_account` against the canonical ATA cached on `mm_encumbrance_pda`.
/// Caller must have already verified `mm_encumbrance_pda`.
#[inline(always)]
pub fn verify_vault_mm_token_account(
   throw_error: bool,
   mm_token_account: &AccountView,
   mm_config_pda: &AccountView,
   mm_encumbrance_pda: &AccountView,
   mint: &AccountView,
   token_program: &AccountView,
) -> Result<bool, ProgramError> {
   let expected = {
      let raw = mm_encumbrance_pda.try_borrow()?;
      *MmEncumbrancePdaData::view_checked(raw.as_ref())?.mm_token_account()
   };
   verify_token_account_expected_ata(
      throw_error,
      mm_token_account,
      mm_config_pda,
      mint,
      token_program,
      &expected,
   )
}

/// Verify `mm_liability_token_account` against the canonical ATA cached on `mm_encumbrance_pda`.
/// Caller must have already verified `mm_encumbrance_pda`.
#[inline(always)]
pub fn verify_vault_liability_ata(
   throw_error: bool,
   mm_liability_token_account: &AccountView,
   mm_encumbrance_pda: &AccountView,
   mint: &AccountView,
   token_program: &AccountView,
) -> Result<bool, ProgramError> {
   let expected = {
      let raw = mm_encumbrance_pda.try_borrow()?;
      *MmEncumbrancePdaData::view_checked(raw.as_ref())?.mm_liability_ata()
   };
   verify_token_account_expected_ata(
      throw_error,
      mm_liability_token_account,
      mm_encumbrance_pda,
      mint,
      token_program,
      &expected,
   )
}

/// Verify a canonical SPL Token ATA against a known `mint` address (no `mint` or `token_program` account needed).
pub fn verify_canonical_ata_by_mint(
   token_account: &AccountView,
   owner: &AccountView,
   mint: &Address,
) -> ProgramResult {
   const TOKEN_ACCOUNT_LEN: usize = 165;
   const TOKEN_ACCOUNT_MINT_OFFSET: usize = 0;
   const TOKEN_ACCOUNT_OWNER_OFFSET: usize = ADDRESS_LEN;

   if unlikely(!token_account.owned_by(&TOKEN_PROGRAM_ID)) {
      log!("verify_canonical_ata_by_mint: invalid token program owner");
      return Err(ProgramError::InvalidAccountOwner);
   }
   if unlikely(token_account.data_len() != TOKEN_ACCOUNT_LEN) {
      log!("verify_canonical_ata_by_mint: invalid token account data len");
      return Err(ProgramError::InvalidAccountData);
   }
   let ta_mint =
      unsafe { read_address_ref_unchecked(token_account.data_ptr(), TOKEN_ACCOUNT_MINT_OFFSET) };
   let ta_owner =
      unsafe { read_address_ref_unchecked(token_account.data_ptr(), TOKEN_ACCOUNT_OWNER_OFFSET) };
   if unlikely(!address_eq(ta_mint, mint)) {
      log!("verify_canonical_ata_by_mint: mint mismatch");
      return Err(ProgramError::InvalidAccountData);
   }
   if unlikely(!address_eq(ta_owner, owner.address())) {
      log!("verify_canonical_ata_by_mint: owner mismatch");
      return Err(ProgramError::IncorrectAuthority);
   }
   let (expected, _) = Address::find_program_address(
      &[owner.address().as_ref(), TOKEN_PROGRAM_ID.as_ref(), mint.as_ref()],
      &ASSOCIATED_TOKEN_PROGRAM_ID,
   );
   if unlikely(!address_eq(token_account.address(), &expected)) {
      log!("verify_canonical_ata_by_mint: non-canonical ata");
      return Err(ProgramError::InvalidSeeds);
   }
   Ok(())
}

/// Verify `mm_info` PDA ownership, layout, discriminator, seeds, and optionally `!blacklisted`.
/// Returns the stored bump on success.
pub fn verify_mm_info_pda(
   mm_info_pda: &AccountView,
   mm_program_account: &AccountView,
   require_not_blacklisted: bool,
) -> Result<u8, ProgramError> {
   if unlikely(!mm_info_pda.owned_by(&ID)) {
      return Err(ProgramError::InvalidAccountOwner);
   }
   if unlikely(mm_info_pda.data_len() != MM_INFO_LEN) {
      return Err(ProgramError::InvalidAccountData);
   }
   let data =
      unsafe { core::slice::from_raw_parts(mm_info_pda.data_ptr(), mm_info_pda.data_len()) };
   if unlikely(data[0] != MM_INFO_DISCRIMINATOR) {
      return Err(ProgramError::InvalidAccountData);
   }
   let header = unsafe { MmInfoHeader::view_unchecked(&data[..MM_INFO_HEADER_LEN]) };
   let bump = header.bump();
   let expected = derive_mm_info_pda(mm_program_account.address(), bump);
   if unlikely(!address_eq(mm_info_pda.address(), &expected)) {
      return Err(ProgramError::InvalidSeeds);
   }
   if require_not_blacklisted && unlikely(header.blacklisted() != 0) {
      return Err(SpammError::MmBlacklisted.into());
   }
   Ok(bump)
}

pub fn verify_netting_pda_for_address(
   netting_pda: &AccountView,
   mm_address: &Address,
   event_id_wire: &[u8; EventId::WIRE_SIZE],
   period: u8,
   operator: &Address,
   mint: &Address,
) -> bool {
   if unlikely(!netting_pda.owned_by(&ID)) {
      return false;
   }
   if unlikely(netting_pda.data_len() < NETTING_PDA_MIN_LEN) {
      return false;
   }
   let disc = unsafe { read_u8_unchecked(netting_pda.data_ptr(), 0) };
   if unlikely(disc != NETTING_PDA_DISCRIMINATOR) {
      return false;
   }
   let bump = unsafe { read_u8_unchecked(netting_pda.data_ptr(), 1) };
   let stored_period = unsafe { read_u8_unchecked(netting_pda.data_ptr(), 3) };
   if unlikely(stored_period != period) {
      return false;
   }
   let expected_pda = derive_netting_pda(mm_address, event_id_wire, period, operator, mint, bump);
   address_eq(netting_pda.address(), &expected_pda)
}

pub fn verify_netting_pda(
   netting_pda: &AccountView,
   mm_program_account: &AccountView,
   event_id_wire: &[u8; EventId::WIRE_SIZE],
   period: u8,
   operator: &Address,
   mint: &Address,
) -> bool {
   verify_netting_pda_for_address(
      netting_pda,
      mm_program_account.address(),
      event_id_wire,
      period,
      operator,
      mint,
   )
}

/// Fill netting slot: either the real netting PDA for this `(mm, event, period, operator, mint)`,
/// or the system program id as a placeholder when no netting account is used.
#[inline]
pub fn verify_netting_pda_or_placeholder(
   netting_pda: &AccountView,
   mm_program_account: &AccountView,
   event_id_wire: &[u8; EventId::WIRE_SIZE],
   period: u8,
   operator: &Address,
   mint: &Address,
) -> bool {
   if address_eq(netting_pda.address(), &SYSTEM_ID) {
      return true;
   }
   verify_netting_pda(
      netting_pda,
      mm_program_account,
      event_id_wire,
      period,
      operator,
      mint,
   )
}

pub fn verify_config_pda(config_pda: &AccountView, check_status: bool) -> ProgramResult {
   if unlikely(!address_eq(config_pda.address(), &CONFIG_PDA)) {
      log!("verify_config_pda: config pda must be as defined in the program");
      return Err(ProgramError::InvalidSeeds);
   }

   if check_status {
      let data =
         unsafe { core::slice::from_raw_parts(config_pda.data_ptr(), config_pda.data_len()) };
      let config_status = ConfigPdaData::read_status(data)?;
      if unlikely(config_status == 0) {
         log!("verify_config_pda: config pda status must not be PAUSED");
         return Err(SpammError::ProgramPaused.into());
      }
   }

   Ok(())
}

/// `mm_list_pda` address must equal the baked [`MM_LIST_PDA`].
#[inline(always)]
pub fn verify_mm_list_pda(mm_list_pda: &AccountView) -> ProgramResult {
   if unlikely(!address_eq(mm_list_pda.address(), &MM_LIST_PDA)) {
      log!("verify_mm_list_pda: mm list pda must be as defined in the program");
      return Err(ProgramError::InvalidSeeds);
   }
   Ok(())
}

pub fn verify_authority(authority: &AccountView, config_pda: &AccountView) -> ProgramResult {
   // config pda data must already be verified as the real config pda
   let data = unsafe { core::slice::from_raw_parts(config_pda.data_ptr(), config_pda.data_len()) };
   let config_auth = ConfigPdaData::read_authority(data)?;

   if unlikely(!address_eq(authority.address(), &config_auth)) {
      log!("verify_authority: authority must be the config pda authority");
      return Err(ProgramError::IncorrectAuthority);
   }
   Ok(())
}

#[inline(always)]
pub fn verify_event_state(
   event_state_pda: &AccountView,
   mm_program_account: &AccountView,
   event_id_wire: &[u8; EventId::WIRE_SIZE],
   event_game_state: &EventGameState,
   event_state_sequence: u16,
) -> bool {
   if unlikely(!event_state_pda.owned_by(mm_program_account.address())) {
      #[cfg(feature = "log")]
      log!("verify_event_state: fail owner (event_state owner != mm program id)");
      return false;
   }

   if unlikely(event_state_pda.data_len() < EVENT_STATE_HEADER_LEN) {
      #[cfg(feature = "log")]
      log!(
         "verify_event_state: fail data_len got={} want>={}",
         event_state_pda.data_len() as u64,
         EVENT_STATE_HEADER_LEN as u64
      );
      return false;
   }

   let ptr = event_state_pda.data_ptr();
   let disc = unsafe { read_u8_unchecked(ptr, 0) };
   if unlikely(disc != EVENT_STATE_DISCRIMINATOR) {
      #[cfg(feature = "log")]
      log!(
         "verify_event_state: fail discriminator got={} want={}",
         disc as u64,
         EVENT_STATE_DISCRIMINATOR as u64
      );
      return false;
   }
   let data = unsafe { core::slice::from_raw_parts(ptr, EVENT_STATE_HEADER_LEN) };
   if unlikely(!EventStateData::event_id_matches(data, event_id_wire)) {
      #[cfg(feature = "log")]
      log!("verify_event_state: fail event_id mismatch");
      return false;
   }
   let Ok(stored_sequence) = EventStateData::read_sequence(data) else {
      return false;
   };
   let Ok(stored_game) = EventStateData::read_game_state_u64(data) else {
      return false;
   };

   if unlikely(stored_sequence != event_state_sequence) {
      #[cfg(feature = "log")]
      log!(
         "verify_event_state: fail sequence acct={} ix={}",
         stored_sequence as u64,
         event_state_sequence as u64
      );
      return false;
   }

   if unlikely(stored_game != event_game_state.as_u64()) {
      #[cfg(feature = "log")]
      log!(
         "verify_event_state: fail game_state acct_u64={} ix_u64={}",
         stored_game,
         event_game_state.as_u64()
      );
      return false;
   }

   true
}

/// Allows either `SYSTEM_ID` placeholder or the derived event state PDA (which need not exist).
pub fn verify_event_state_or_placeholder(
   event_state_pda: &AccountView,
   mm_program_account: &AccountView,
   event_id_wire: &[u8; EventId::WIRE_SIZE],
) -> bool {
   if address_eq(event_state_pda.address(), &SYSTEM_ID) {
      return true;
   }
   if event_state_pda.owned_by(mm_program_account.address())
      && event_state_pda.data_len() >= EVENT_STATE_HEADER_LEN
   {
      let ptr = event_state_pda.data_ptr();
      let disc = unsafe { read_u8_unchecked(ptr, 0) };
      if disc == EVENT_STATE_DISCRIMINATOR {
         let data = unsafe { core::slice::from_raw_parts(ptr, EVENT_STATE_HEADER_LEN) };
         return EventStateData::event_id_matches(data, event_id_wire);
      }
   }
   let (expected_pda, _) = find_event_state_pda(mm_program_account.address(), event_id_wire);
   address_eq(event_state_pda.address(), &expected_pda)
}

pub fn verify_mm_config_pda(mm_config_pda: &AccountView, mm_program_account: &AccountView) -> bool {
   if unlikely(!mm_config_pda.owned_by(mm_program_account.address())) {
      return false;
   }

   if unlikely(mm_config_pda.data_len() < MM_CONFIG_PDA_HEADER_LEN) {
      return false;
   }

   let data =
      unsafe { core::slice::from_raw_parts(mm_config_pda.data_ptr(), mm_config_pda.data_len()) };
   if unlikely(data[0] != MM_ACCOUNT_CONFIG_DISCRIMINATOR) {
      return false;
   }
   let Ok(stored_bump) = MmAccountConfig::read_bump(data) else {
      return false;
   };

   let expected_address = derive_mm_config_pda(mm_program_account.address(), stored_bump);

   if unlikely(!address_eq(mm_config_pda.address(), &expected_address)) {
      return false;
   }

   true
}

#[inline(always)]
pub fn verify_mm_admin(
   admin: &AccountView,
   mm_program_account: &AccountView,
   config_pda: &AccountView,
) -> ProgramResult {
   if unlikely(!config_pda.owned_by(mm_program_account.address())) {
      log!("verify_mm_admin: config pda must be owned by the mm program");
      return Err(ProgramError::InvalidAccountOwner);
   }

   if unlikely(config_pda.data_len() < MM_CONFIG_PDA_HEADER_LEN) {
      log!("verify_mm_admin: config pda data length is invalid");
      return Err(ProgramError::InvalidAccountData);
   }

   let data = unsafe { core::slice::from_raw_parts(config_pda.data_ptr(), config_pda.data_len()) };
   if unlikely(data[0] != MM_ACCOUNT_CONFIG_DISCRIMINATOR) {
      log!("verify_mm_admin: invalid config pda discriminator");
      return Err(ProgramError::InvalidAccountData);
   }
   let stored_bump = MmAccountConfig::read_bump(data)?;
   let stored_admin = MmAccountConfig::read_admin(data)?;

   let expected_address = derive_mm_config_pda(mm_program_account.address(), stored_bump);

   if unlikely(!address_eq(config_pda.address(), &expected_address)) {
      log!("verify_mm_admin: config pda address does not match seeds");
      return Err(ProgramError::InvalidSeeds);
   }

   if unlikely(!address_eq(admin.address(), &stored_admin)) {
      log!("verify_mm_admin: signer does not match config admin");
      return Err(ProgramError::IncorrectAuthority);
   }

   Ok(())
}

pub fn verify_mm_encumbrance_pda_for_address(
   mm_encumbrance_pda: &AccountView,
   mm_address: &Address,
   mint: &Address,
) -> Option<u8> {
   if unlikely(!mm_encumbrance_pda.owned_by(&ID)) {
      #[cfg(feature = "log")]
      log!("verify_mm_encumbrance_pda: encumbrance pda must be owned by the program");
      return None;
   }

   if unlikely(mm_encumbrance_pda.data_len() < MM_ENCUMBRANCE_PDA_LEN) {
      #[cfg(feature = "log")]
      log!("verify_mm_encumbrance_pda: encumbrance pda data length is invalid");
      return None;
   }

   let data = unsafe {
      core::slice::from_raw_parts(mm_encumbrance_pda.data_ptr(), mm_encumbrance_pda.data_len())
   };
   if unlikely(data[0] != MM_ENCUMBRANCE_PDA_DISCRIMINATOR) {
      return None;
   }
   let Ok(stored_bump) = MmEncumbrancePdaData::read_bump(data) else {
      return None;
   };
   let expected_address = derive_encumbrance_pda(mm_address, mint, stored_bump);

   if unlikely(!address_eq(mm_encumbrance_pda.address(), &expected_address)) {
      #[cfg(feature = "log")]
      log!("verify_mm_encumbrance_pda: encumbrance pda address does not match seeds");
      return None;
   }
   Some(stored_bump)
}

pub fn verify_mm_encumbrance_pda(
   mm_encumbrance_pda: &AccountView,
   mm_program_account: &AccountView,
   mint: &Address,
) -> Option<u8> {
   verify_mm_encumbrance_pda_for_address(mm_encumbrance_pda, mm_program_account.address(), mint)
}

/// Reject the same MM program id appearing twice in a strided remaining-accounts tail.
pub fn reject_duplicate_mm_programs(mm_accounts: &[AccountView], stride: usize) -> ProgramResult {
   if stride == 0 || mm_accounts.len() < stride || mm_accounts.len() % stride != 0 {
      return Err(ProgramError::NotEnoughAccountKeys);
   }
   let n = mm_accounts.len() / stride;
   if unlikely(n > MAX_NUMBER_OF_MMS_PROXY) {
      return Err(ProgramError::NotEnoughAccountKeys);
   }
   let mut keys = [const { MaybeUninit::<&Address>::uninit() }; MAX_NUMBER_OF_MMS_PROXY];
   for i in 0..n {
      let cur = mm_accounts[i * stride].address();
      keys[i].write(cur);
      for j in 0..i {
         if unlikely(address_eq(cur, unsafe { keys[j].assume_init() })) {
            log!("reject_duplicate_mm_programs: duplicate mm program account");
            return Err(ProgramError::InvalidInstructionData);
         }
      }
   }
   Ok(())
}

/// Verify an initialized `ActiveBookRowsPda` for `(mm_program, mint)`.
pub fn verify_active_book_rows_pda(
   book_pda: &AccountView,
   mm_program: &AccountView,
   mint: &Address,
) -> Result<u8, ProgramError> {
   if unlikely(!book_pda.owned_by(&ID)) {
      return Err(ProgramError::InvalidAccountOwner);
   }
   if unlikely(book_pda.data_len() < ACTIVE_BOOK_HEADER_LEN) {
      return Err(ProgramError::InvalidAccountData);
   }
   let ptr = book_pda.data_ptr();
   if unlikely(unsafe { read_u8_unchecked(ptr, 0) } != ACTIVE_BOOK_ROWS_DISCRIMINATOR) {
      return Err(ProgramError::InvalidAccountData);
   }
   let bump = unsafe { read_u8_unchecked(ptr, 1) };
   let expected = derive_active_book_rows_pda(mm_program.address(), mint, bump);
   if unlikely(!address_eq(book_pda.address(), &expected)) {
      return Err(ProgramError::InvalidSeeds);
   }
   Ok(bump)
}

/// Verify an initialized `ActiveBookLegsPda` for `(mm_program, mint)`.
pub fn verify_active_book_legs_pda(
   legs_pda: &AccountView,
   mm_program: &AccountView,
   mint: &Address,
) -> Result<u8, ProgramError> {
   if unlikely(!legs_pda.owned_by(&ID)) {
      return Err(ProgramError::InvalidAccountOwner);
   }
   if unlikely(legs_pda.data_len() < ACTIVE_BOOK_LEGS_HEADER_LEN) {
      return Err(ProgramError::InvalidAccountData);
   }
   let ptr = legs_pda.data_ptr();
   if unlikely(unsafe { read_u8_unchecked(ptr, 0) } != ACTIVE_BOOK_LEGS_DISCRIMINATOR) {
      return Err(ProgramError::InvalidAccountData);
   }
   let bump = unsafe { read_u8_unchecked(ptr, 1) };
   let expected = derive_active_book_legs_pda(mm_program.address(), mint, bump);
   if unlikely(!address_eq(legs_pda.address(), &expected)) {
      return Err(ProgramError::InvalidSeeds);
   }
   Ok(bump)
}

/// Verify an initialized `ProofSessionPda` for `(mm_program, mint)`.
pub fn verify_proof_session_pda(
   session_pda: &AccountView,
   mm_program: &AccountView,
   mint: &Address,
) -> Result<u8, ProgramError> {
   if unlikely(!session_pda.owned_by(&ID)) {
      return Err(ProgramError::InvalidAccountOwner);
   }
   if unlikely(session_pda.data_len() < PROOF_SESSION_BASE_LEN) {
      return Err(ProgramError::InvalidAccountData);
   }
   let ptr = session_pda.data_ptr();
   if unlikely(unsafe { read_u8_unchecked(ptr, 0) } != PROOF_SESSION_DISCRIMINATOR) {
      return Err(ProgramError::InvalidAccountData);
   }
   let bump = unsafe { read_u8_unchecked(ptr, 1) };
   let expected = derive_proof_session_pda(mm_program.address(), mint, bump);
   if unlikely(!address_eq(session_pda.address(), &expected)) {
      return Err(ProgramError::InvalidSeeds);
   }
   Ok(bump)
}

/// Verify an initialized `DeltaStagePda` for `(mm_program, mint)`.
pub fn verify_delta_stage_pda(
   stage_pda: &AccountView,
   mm_program: &AccountView,
   mint: &Address,
) -> Result<u8, ProgramError> {
   if unlikely(!stage_pda.owned_by(&ID)) {
      return Err(ProgramError::InvalidAccountOwner);
   }
   if unlikely(stage_pda.data_len() < DELTA_STAGE_HEADER_LEN) {
      return Err(ProgramError::InvalidAccountData);
   }
   let ptr = stage_pda.data_ptr();
   if unlikely(unsafe { read_u8_unchecked(ptr, 0) } != DELTA_STAGE_DISCRIMINATOR) {
      return Err(ProgramError::InvalidAccountData);
   }
   let bump = unsafe { read_u8_unchecked(ptr, 1) };
   let expected = derive_delta_stage_pda(mm_program.address(), mint, bump);
   if unlikely(!address_eq(stage_pda.address(), &expected)) {
      return Err(ProgramError::InvalidSeeds);
   }
   Ok(bump)
}

/// Mode 1 proving authorization: strictly gated to `config.authority` or `mm_admin`.
pub fn verify_mode1_prover_auth(
   authority: &AccountView,
   config_pda: &AccountView,
   mm_program: &AccountView,
   mm_config_pda: &AccountView,
) -> ProgramResult {
   verify_signer(authority)?;
   let data = unsafe { core::slice::from_raw_parts(config_pda.data_ptr(), config_pda.data_len()) };
   let config_auth = ConfigPdaData::read_authority(data)?;
   if address_eq(authority.address(), &config_auth) {
      return Ok(());
   }
   verify_mm_admin(authority, mm_program, mm_config_pda)
}

/// Shared Mode 1 vault preamble: validates config, MM program, mint, clock, encumbrance PDA,
/// and prover authorization (`config.authority` or `mm_admin`).
pub fn verify_mode1_vault_accounts(
   authority: &AccountView,
   config_pda: &AccountView,
   mm_program: &AccountView,
   mm_config_pda: &AccountView,
   mm_encumbrance_pda: &AccountView,
   mint: &AccountView,
   clock_sysvar: &AccountView,
) -> ProgramResult {
   verify_config_pda(config_pda, true)?;
   verify_mm_program_executable(mm_program)?;
   verify_mint(mint, mint.address())?;
   verify_clock_sysvar(clock_sysvar)?;
   if verify_mm_encumbrance_pda(mm_encumbrance_pda, mm_program, mint.address()).is_none() {
      return Err(ProgramError::InvalidAccountOwner);
   }
   verify_mode1_prover_auth(authority, config_pda, mm_program, mm_config_pda)
}
