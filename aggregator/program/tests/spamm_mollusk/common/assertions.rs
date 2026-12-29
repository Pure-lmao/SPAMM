//! Decode account state after Mollusk runs for stronger assertions.

use core::mem::MaybeUninit;
use std::ops::Deref;

use solana_account::Account;
use solana_pubkey::Pubkey;
use solana_program_pack::Pack;
use spl_token_interface::state::Account as TokenAccount;

use spamm_aggregator::constants::{ADDRESS_LEN, MAX_NUMBER_OF_MMS, MAX_RFQ_PARLAY_LEGS, ODDS_SCALE};
use spamm_aggregator::helpers::{calc_potential_profit, calc_potential_payout};
use spamm_aggregator::state::account_bet::{
   BetAccountData, BetAccountHeader, BetFiller, BetResult,
};
use spamm_aggregator::state::account_netting::{
   DYN2D_PEAK_OFFSET, FIGHT_GRID_PEAK_OFFSET, FIXED_GRID_PEAK_OFFSET, NETTING_CANCEL_PAYOUT_OFFSET,
   NETTING_COMMON_HEADER_LEN, NETTING_PDA_DISCRIMINATOR, SEP1D_M_PEAK_OFFSET, SEP1D_T_PEAK_OFFSET,
   initial_netting_alloc_len,
};
use spamm_aggregator::state::account_parlay_bet::{
   ParlayBetAccountData, ParlayBetAccountHeader, PARLAY_BET_ACCOUNT_DISCRIMINATOR,
};
use spamm_aggregator::state::{
   CONFIG_PDA_DISCRIMINATOR, CONFIG_PDA_LEN, ConfigPdaData, MM_ENCUMBRANCE_PDA_DISCRIMINATOR,
   MM_ENCUMBRANCE_PDA_LEN, MM_LIST_HEADER_LEN, MM_LIST_PDA_DISCRIMINATOR, MM_LIST_ENTRY_LEN,
   MmEncumbrancePdaData, MmListPdaData,
};
use spamm_aggregator::state::{
   CashoutAccountData, CashoutAccountHeader, EventId, MarketId, NettingKind, ParlayLegWire,
};

use super::env::Env;
use super::fixtures::{
   agg_program_id, encumbrance_pda, liability_token_ata, mm_program_id, user_collateral_ata,
};

fn take_live<T: Copy>(buf: &[MaybeUninit<T>], n: usize) -> Vec<T> {
   let mut out = Vec::with_capacity(n);
   for slot in buf.iter().take(n) {
      out.push(unsafe { slot.assume_init() });
   }
   out
}

/// Header + live fillers only (no unused-slot zeros).
#[derive(Clone)]
pub struct DecodedBet {
   pub header: BetAccountHeader,
   pub fillers: Vec<BetFiller>,
}

impl Deref for DecodedBet {
   type Target = BetAccountHeader;
   fn deref(&self) -> &Self::Target {
      &self.header
   }
}

/// Header + live legs only.
#[derive(Clone)]
pub struct DecodedParlayBet {
   pub header: ParlayBetAccountHeader,
   pub legs: Vec<ParlayLegWire>,
}

impl Deref for DecodedParlayBet {
   type Target = ParlayBetAccountHeader;
   fn deref(&self) -> &Self::Target {
      &self.header
   }
}

pub fn decode_bet(env: &Env, bet_pda: &Pubkey) -> DecodedBet {
   let acct = env.get_account(bet_pda).unwrap_or_else(|| panic!("missing bet account {bet_pda}"));
   let header = BetAccountData::decode_header(&acct.data).expect("decode BetAccountHeader");
   let n = header.num_fillers as usize;
   let mut buf = [const { MaybeUninit::<BetFiller>::uninit() }; MAX_NUMBER_OF_MMS];
   BetAccountData::decode_fillers_into(&acct.data, n, &mut buf).expect("decode bet fillers");
   DecodedBet {
      header,
      fillers: take_live(&buf, n),
   }
}

pub fn decode_parlay_bet(env: &Env, bet_pda: &Pubkey) -> DecodedParlayBet {
   let acct = env
      .get_account(bet_pda)
      .unwrap_or_else(|| panic!("missing parlay bet account {bet_pda}"));
   let header = ParlayBetAccountData::decode_header(&acct.data).expect("decode ParlayBetAccountHeader");
   let n = header.num_legs as usize;
   let mut buf = [const { MaybeUninit::<ParlayLegWire>::uninit() }; MAX_RFQ_PARLAY_LEGS];
   ParlayBetAccountData::decode_legs_into(&acct.data, n, &mut buf).expect("decode parlay legs");
   DecodedParlayBet {
      header,
      legs: take_live(&buf, n),
   }
}

pub fn decode_cashout(env: &Env, cashout_pda: &Pubkey) -> CashoutAccountHeader {
   let acct = env
      .get_account(cashout_pda)
      .unwrap_or_else(|| panic!("missing cashout account {cashout_pda}"));
   CashoutAccountData::decode_header(&acct.data).expect("decode CashoutAccountHeader")
}

pub fn read_encumbrance(env: &Env, enc_pda: &Pubkey) -> i64 {
   let acct = env.get_account(enc_pda).unwrap_or_else(|| panic!("missing encumbrance {enc_pda}"));
   assert!(
      acct.data.len() >= MM_ENCUMBRANCE_PDA_LEN,
      "encumbrance data len"
   );
   MmEncumbrancePdaData::read_total_encumbrance(&acct.data).expect("read encumbrance") as i64
}

pub fn read_token_balance(env: &Env, ata: &Pubkey) -> u64 {
   let acct = env.get_account(ata).unwrap_or_else(|| panic!("missing token account {ata}"));
   TokenAccount::unpack_from_slice(&acct.data)
      .expect("unpack token account")
      .amount
}

pub fn assert_account_closed_or_system_empty(env: &Env, pk: &Pubkey) {
   let acct = env.get_account(pk).unwrap_or_else(|| panic!("missing account {pk}"));
   assert!(
      acct.data.is_empty() && acct.owner == solana_sdk_ids::system_program::ID,
      "expected closed/system-empty account {pk}: owner={:?} data_len={}",
      acct.owner,
      acct.data.len()
   );
}

/// Config PDA must exist and match initialisation layout.
pub fn read_config_authority_status(env: &Env, config_pda: &Pubkey) -> (Pubkey, u8) {
   let acct = env.get_account(config_pda).unwrap_or_else(|| panic!("missing config {config_pda}"));
   assert_eq!(acct.data.len(), CONFIG_PDA_LEN);
   assert_eq!(acct.data[0], CONFIG_PDA_DISCRIMINATOR);
   let status = ConfigPdaData::read_status(&acct.data).expect("read config status");
   let authority = Pubkey::new_from_array(
      ConfigPdaData::read_authority(&acct.data)
         .expect("read config authority")
         .to_bytes(),
   );
   (authority, status)
}

/// Overwrite `mm_list` body with `entries` (header + pubkeys); for swap-remove tests.
pub fn patch_mm_list_entries(env: &mut Env, mm_list_key: &Pubkey, entries: &[Pubkey]) {
   use spamm_aggregator::state::{MM_LIST_HEADER_LEN, MM_LIST_PDA_DISCRIMINATOR};

   let len = MM_LIST_HEADER_LEN + entries.len() * MM_LIST_ENTRY_LEN;
   let mut acct = env
      .get_account(mm_list_key)
      .unwrap_or_else(|| panic!("missing mm_list {mm_list_key}"))
      .clone();
   acct.data.resize(len, 0);
   acct.data[0] = MM_LIST_PDA_DISCRIMINATOR;
   MmListPdaData::write_number_of_mms(&mut acct.data, entries.len() as u16)
      .expect("write mm_list count");
   for (i, pk) in entries.iter().enumerate() {
      let off = MM_LIST_HEADER_LEN + i * MM_LIST_ENTRY_LEN;
      acct.data[off..off + MM_LIST_ENTRY_LEN].copy_from_slice(pk.as_ref());
   }
   env.upsert(*mm_list_key, acct);
}

pub fn read_mm_list_tail(env: &Env, mm_list_pda: &Pubkey) -> (u16, Vec<Pubkey>) {
   let acct = env
      .get_account(mm_list_pda)
      .unwrap_or_else(|| panic!("missing mm_list {mm_list_pda}"));
   assert!(acct.data.len() >= MM_LIST_HEADER_LEN);
   assert_eq!(acct.data[0], MM_LIST_PDA_DISCRIMINATOR);
   let n = MmListPdaData::read_number_of_mms(&acct.data).expect("read mm_list count");
   let expected_len = MM_LIST_HEADER_LEN + (n as usize) * MM_LIST_ENTRY_LEN;
   assert_eq!(
      acct.data.len(),
      expected_len,
      "mm_list length mismatch"
   );
   let mut addrs = Vec::with_capacity(n as usize);
   for i in 0..(n as usize) {
      let off = MM_LIST_HEADER_LEN + i * MM_LIST_ENTRY_LEN;
      addrs.push(Pubkey::new_from_array(acct.data[off..off + MM_LIST_ENTRY_LEN].try_into().unwrap()));
   }
   (n, addrs)
}

pub fn assert_encumbrance_discriminator(env: &Env, enc: &Pubkey) {
   let acct = env.get_account(enc).unwrap_or_else(|| panic!("missing enc {enc}"));
   assert!(acct.data.len() >= MM_ENCUMBRANCE_PDA_LEN);
   assert_eq!(acct.owner, agg_program_id());
   assert_eq!(acct.data[0], MM_ENCUMBRANCE_PDA_DISCRIMINATOR);
}

pub fn read_encumbrance_mode(env: &Env, enc_pda: &Pubkey) -> u8 {
   let acct = env.get_account(enc_pda).unwrap_or_else(|| panic!("missing encumbrance {enc_pda}"));
   assert!(acct.data.len() >= MM_ENCUMBRANCE_PDA_LEN);
   MmEncumbrancePdaData::read_portfolio_mode(&acct.data).expect("read portfolio_mode")
}

/// Mode 1 open_total_payout: sum of (stake + reserved_profit) over every open filler.
pub fn read_open_total_payout(env: &Env, enc_pda: &Pubkey) -> u64 {
   let acct = env.get_account(enc_pda).unwrap_or_else(|| panic!("missing encumbrance {enc_pda}"));
   assert!(acct.data.len() >= MM_ENCUMBRANCE_PDA_LEN);
   MmEncumbrancePdaData::read_open_total_payout_mode1(&acct.data).expect("read open_total_payout")
}

fn read_u64_le(data: &[u8], off: usize) -> u64 {
   u64::from_le_bytes(data[off..off + 8].try_into().unwrap())
}

pub fn read_netting_peak_bytes(data: &[u8]) -> u64 {
   let kind = NettingKind::from_u8(data[2]).expect("netting kind");
   match kind {
      NettingKind::FixedScorelineGrid => read_u64_le(data, FIXED_GRID_PEAK_OFFSET),
      NettingKind::Dynamic2DStaircase => read_u64_le(data, DYN2D_PEAK_OFFSET),
      NettingKind::Separate1DStaircases => {
         read_u64_le(data, SEP1D_M_PEAK_OFFSET) + read_u64_le(data, SEP1D_T_PEAK_OFFSET)
      }
      NettingKind::FightGrid => read_u64_le(data, FIGHT_GRID_PEAK_OFFSET),
   }
}

/// Event-cancel bucket (sum of refundable stakes) stored in the netting header.
pub fn read_netting_cancel_payout(env: &Env, netting_pda: &Pubkey) -> u64 {
   let acct = env
      .get_account(netting_pda)
      .unwrap_or_else(|| panic!("missing netting {netting_pda}"));
   read_u64_le(&acct.data, NETTING_CANCEL_PAYOUT_OFFSET)
}

/// Effective Mode 0 reservation: `max(grid peak, event-cancel payout)`.
pub fn read_netting_effective_peak(env: &Env, netting_pda: &Pubkey) -> u64 {
   let (_, peak) = read_netting_kind_and_peak(env, netting_pda);
   peak.max(read_netting_cancel_payout(env, netting_pda))
}

pub fn read_netting_kind_and_peak(env: &Env, netting_pda: &Pubkey) -> (NettingKind, u64) {
   let acct = env
      .get_account(netting_pda)
      .unwrap_or_else(|| panic!("missing netting {netting_pda}"));
   assert!(acct.data.len() >= NETTING_COMMON_HEADER_LEN);
   assert_eq!(acct.data[0], NETTING_PDA_DISCRIMINATOR);
   let kind = NettingKind::from_u8(acct.data[2]).expect("netting kind");
   let peak = read_netting_peak_bytes(&acct.data);
   (kind, peak)
}

pub fn assert_netting_pda_initialized(
   env: &Env,
   netting_pda: &Pubkey,
   expected_event_id: &EventId,
   expected_period: u8,
   expected_kind: NettingKind,
) {
   let acct = env
      .get_account(netting_pda)
      .unwrap_or_else(|| panic!("missing netting {netting_pda}"));
   assert_eq!(acct.owner, agg_program_id(), "netting owner");
   assert_eq!(
      acct.data.len(),
      initial_netting_alloc_len(expected_kind, expected_event_id.sport),
      "netting space"
   );
   assert_eq!(acct.data[0], NETTING_PDA_DISCRIMINATOR);
   assert_eq!(acct.data[2], expected_kind as u8, "netting kind");
   assert_eq!(acct.data[3], expected_period, "netting period");
   let wire = expected_event_id.as_wire_bytes();
   assert_eq!(&acct.data[4..4 + EventId::WIRE_SIZE], wire.as_slice(), "netting event_id");
   assert_eq!(read_netting_peak_bytes(&acct.data), 0);
}

/// Token + encumbrance checks after a single-MM `fill_bet` with full fill from one quote.
pub fn assert_fill_bet_single_mm_economics(
   env: &Env,
   bet_pda: &Pubkey,
   expected_market: MarketId,
   user_collateral_pre: u64,
   enc_pre: i64,
   odds_scaled: u32,
) {
   let b = decode_bet(env, bet_pda);
   assert!(b.market_id.eq(&expected_market));
   assert_eq!(b.num_fillers, 1);
   let exp_payout = calc_potential_payout(b.amount, odds_scaled).expect("payout calc");
   assert_eq!(b.payout, exp_payout);
   assert_eq!(b.fillers[0].amount, b.amount);
   assert_eq!(b.fillers[0].odds_scaled, odds_scaled);
   assert!(b.fillers[0].netting_route != 1);
   let exp_profit = calc_potential_profit(b.amount, odds_scaled).expect("profit calc");

   assert_eq!(
      read_token_balance(env, &user_collateral_ata()),
      user_collateral_pre.saturating_sub(b.amount)
   );
   // Unnetted fill: encumbrance grows by the full total payout (stake + profit); the stake itself
   // is pooled straight into the MM liability ATA.
   let enc_post = read_encumbrance(env, &encumbrance_pda());
   assert_eq!(enc_post, enc_pre + (b.amount + exp_profit) as i64);
   let liab = read_token_balance(env, &liability_token_ata());
   assert!(
      liab as i64 >= enc_post,
      "liability ATA {liab} must cover encumbrance {enc_post} (stake pooled + MM top-up)"
   );
}

pub fn assert_bet_after_fill(
   env: &Env,
   bet_pda: &Pubkey,
   expected_amount: u64,
   expected_side: u8,
) {
   let b = decode_bet(env, bet_pda);
   assert!(matches!(b.result, BetResult::Pending));
   assert_eq!(b.amount, expected_amount);
   assert_eq!(b.side, expected_side);
   let mut mmaddr = [0u8; ADDRESS_LEN];
   mmaddr.copy_from_slice(b.fillers[0].mm_address.as_ref());
   assert_eq!(Pubkey::new_from_array(mmaddr), mm_program_id());
}

/// Uniform per-leg `odds_scaled` (e.g. 20_000) combined for `n` legs.
pub fn uniform_parlay_combined_odds(leg_odds: u32, n: usize) -> u32 {
   let mut p: u128 = ODDS_SCALE;
   for _ in 0..n {
      p = p
         .saturating_mul(leg_odds as u128)
         .saturating_div(ODDS_SCALE);
   }
   p.min(u32::MAX as u128) as u32
}

/// After a successful `fill_parlay`, check parlay bet fields, MM filler, and encumbrance delta.
pub fn assert_parlay_after_fill(
   env: &Env,
   bet_pda: &Pubkey,
   enc_pda: &Pubkey,
   enc_before: i64,
   expected_amount: u64,
   num_legs: u8,
   combined_odds_scaled: u32,
) {
   let p = decode_parlay_bet(env, bet_pda);
   assert_eq!(p.discriminator, PARLAY_BET_ACCOUNT_DISCRIMINATOR);
   assert!(matches!(p.result, BetResult::Pending));
   assert_eq!(p.amount, expected_amount);
   assert_eq!(p.num_legs, num_legs);
   let exp_payout = calc_potential_payout(expected_amount, combined_odds_scaled).expect("payout");
   let exp_profit = calc_potential_profit(expected_amount, combined_odds_scaled).expect("profit");
   assert_eq!(p.payout, exp_payout);
   let mut fa = [0u8; ADDRESS_LEN];
   fa.copy_from_slice(p.filler_address.as_ref());
   assert_eq!(Pubkey::new_from_array(fa), mm_program_id());
   // Unnetted parlay: encumbrance reserves the full payout (stake pooled + MM profit).
   let enc_after = read_encumbrance(env, enc_pda);
   assert_eq!(enc_after, enc_before + exp_payout as i64);
   assert!(
      read_token_balance(env, &liability_token_ata()) >= enc_after as u64,
      "liability ATA below encumbrance after fill_parlay"
   );
   assert!(exp_payout >= exp_profit);
}

pub fn clone_account_stub() -> Account {
   Account {
      lamports: 1,
      data: vec![],
      owner: solana_sdk_ids::bpf_loader_upgradeable::id(),
      executable: true,
      rent_epoch: 0,
   }
}
