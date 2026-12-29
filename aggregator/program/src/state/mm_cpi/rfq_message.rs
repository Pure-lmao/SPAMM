//! Canonical RFQ signed-message wire layouts (shared by on-chain verify + off-chain SDK).
//! Packed [`ZeroPod`] structs, same as instruction / account wires.

use pinocchio::{Address, error::ProgramError};
use zeropod::ZeroPod;

use crate::{
   assert_wire_fields,
   constants::{ADDRESS_LEN, MAX_RFQ_PARLAY_LEGS, RFQ_NETWORK_DOMAIN},
   state::MARKET_ID_LEN,
};

use crate::state::{
   ids::MarketId,
   mm_parlay_quote::{write_parlay_leg_quoted, ParlayLegQuoted, PARLAY_LEG_QUOTED_LEN},
   EventGameState,
};

/// RFQ signed-message kind (byte after `network_domain`).
pub const RFQ_BET_MESSAGE_KIND: u8 = 1;
pub const RFQ_PARLAY_MESSAGE_KIND: u8 = 2;
pub const RFQ_CASHOUT_MESSAGE_KIND: u8 = 3;
pub const RFQ_CASHOUT_PARLAY_MESSAGE_KIND: u8 = 4;

/// Single-bet RFQ signed message (`network_domain` … `mm_program_id`).
#[derive(Copy, Clone, ZeroPod)]
#[repr(C)]
pub struct RfqBetMessage {
   pub network_domain: u8,
   pub kind: u8,
   pub user: Address,
   pub bet_id: u64,
   pub market_id: MarketId,
   pub event_game_state: EventGameState,
   pub event_state_sequence: u16,
   pub side: u8,
   pub max_stake: u64,
   pub odds_scaled: u32,
   pub offer_expiry: u64,
   pub maker_salt: u64,
   pub mm_program_id: Address,
}

assert_wire_fields!(RfqBetMessage;
   network_domain: 1,
   kind: 1,
   user: ADDRESS_LEN,
   bet_id: 8,
   market_id: MARKET_ID_LEN,
   event_game_state: 8,
   event_state_sequence: 2,
   side: 1,
   max_stake: 8,
   odds_scaled: 4,
   offer_expiry: 8,
   maker_salt: 8,
   mm_program_id: ADDRESS_LEN,
);

pub const RFQ_BET_MESSAGE_LEN: usize = match RfqBetMessage::SIZE {
   Some(n) => n,
   None => panic!("RfqBetMessage must be fixed-size"),
};

impl RfqBetMessage {
   #[inline(always)]
   pub fn write_wire(&self, out: &mut [u8]) -> Result<(), ProgramError> {
      if out.len() != RFQ_BET_MESSAGE_LEN {
         return Err(ProgramError::InvalidInstructionData);
      }
      zeropod::write(self, out)?;
      Ok(())
   }
}

/// Parlay RFQ prefix; `num_legs` is last so live legs start immediately after the header.
#[derive(Copy, Clone, ZeroPod)]
#[repr(C)]
pub struct RfqParlayMessageHeader {
   pub network_domain: u8,
   pub kind: u8,
   pub user: Address,
   pub bet_id: u64,
   pub max_stake: u64,
   pub odds_scaled: u32,
   pub offer_expiry: u64,
   pub maker_salt: u64,
   pub mm_program_id: Address,
   pub is_negated: bool,
   pub num_legs: u8,
}

assert_wire_fields!(RfqParlayMessageHeader;
   network_domain: 1,
   kind: 1,
   user: ADDRESS_LEN,
   bet_id: 8,
   max_stake: 8,
   odds_scaled: 4,
   offer_expiry: 8,
   maker_salt: 8,
   mm_program_id: ADDRESS_LEN,
   is_negated: 1,
   num_legs: 1,
);

pub const RFQ_PARLAY_MESSAGE_HEADER_LEN: usize = match RfqParlayMessageHeader::SIZE {
   Some(n) => n,
   None => panic!("RfqParlayMessageHeader must be fixed-size"),
};

impl RfqParlayMessageHeader {
   #[inline(always)]
   pub fn write_header(&self, out: &mut [u8]) -> Result<(), ProgramError> {
      if out.len() != RFQ_PARLAY_MESSAGE_HEADER_LEN {
         return Err(ProgramError::InvalidInstructionData);
      }
      zeropod::write(self, out)?;
      Ok(())
   }

   #[inline(always)]
   pub fn write_wire(&self, out: &mut [u8], legs: &[ParlayLegQuoted]) -> Result<(), ProgramError> {
      let n = self.num_legs as usize;
      let expected = rfq_parlay_message_len(n);
      if out.len() != expected || legs.len() != n {
         return Err(ProgramError::InvalidInstructionData);
      }
      zeropod::write(self, &mut out[..RFQ_PARLAY_MESSAGE_HEADER_LEN])?;
      write_parlay_leg_quoted(&mut out[RFQ_PARLAY_MESSAGE_HEADER_LEN..], legs)
   }
}

#[inline(always)]
pub const fn rfq_parlay_message_len(num_legs: usize) -> usize {
   RFQ_PARLAY_MESSAGE_HEADER_LEN + num_legs * PARLAY_LEG_QUOTED_LEN
}

pub const RFQ_PARLAY_MESSAGE_LEN: usize = rfq_parlay_message_len(MAX_RFQ_PARLAY_LEGS);

/// Single-bet cashout RFQ signed message (binds ticket economics + quote terms).
#[derive(Copy, Clone, ZeroPod)]
#[repr(C)]
pub struct RfqCashoutMessage {
   pub network_domain: u8,
   pub kind: u8,
   pub user: Address,
   pub orig_bet_id: u64,
   pub cashout_id: u64,
   pub amount: u64,
   pub max_payment: u64,
   pub offer_expiry: u64,
   pub maker_salt: u64,
   pub event_state_sequence: u16,
   pub event_game_state: EventGameState,
   pub market_id: MarketId,
   pub side: u8,
   pub orig_amount: u64,
   pub orig_payout: u64,
   pub orig_timestamp: u64,
   pub mm_program_id: Address,
}

assert_wire_fields!(RfqCashoutMessage;
   network_domain: 1,
   kind: 1,
   user: ADDRESS_LEN,
   orig_bet_id: 8,
   cashout_id: 8,
   amount: 8,
   max_payment: 8,
   offer_expiry: 8,
   maker_salt: 8,
   event_state_sequence: 2,
   event_game_state: 8,
   market_id: MARKET_ID_LEN,
   side: 1,
   orig_amount: 8,
   orig_payout: 8,
   orig_timestamp: 8,
   mm_program_id: ADDRESS_LEN,
);

pub const RFQ_CASHOUT_MESSAGE_LEN: usize = match RfqCashoutMessage::SIZE {
   Some(n) => n,
   None => panic!("RfqCashoutMessage must be fixed-size"),
};

impl RfqCashoutMessage {
   #[inline(always)]
   pub fn write_wire(&self, out: &mut [u8]) -> Result<(), ProgramError> {
      if out.len() != RFQ_CASHOUT_MESSAGE_LEN {
         return Err(ProgramError::InvalidInstructionData);
      }
      zeropod::write(self, out)?;
      Ok(())
   }
}

/// Parlay cashout RFQ prefix; trailing bytes are [`ParlayLegQuoted`] × `num_legs`
/// (ticket market/side/odds + live cashout snapshot event state).
#[derive(Copy, Clone, ZeroPod)]
#[repr(C)]
pub struct RfqCashoutParlayMessageHeader {
   pub network_domain: u8,
   pub kind: u8,
   pub user: Address,
   pub orig_bet_id: u64,
   pub cashout_id: u64,
   pub amount: u64,
   pub max_payment: u64,
   pub offer_expiry: u64,
   pub maker_salt: u64,
   pub filler_address: Address,
   pub orig_amount: u64,
   pub orig_payout: u64,
   pub orig_timestamp: u64,
   pub mm_program_id: Address,
   pub is_negated: bool,
   pub num_legs: u8,
}

assert_wire_fields!(RfqCashoutParlayMessageHeader;
   network_domain: 1,
   kind: 1,
   user: ADDRESS_LEN,
   orig_bet_id: 8,
   cashout_id: 8,
   amount: 8,
   max_payment: 8,
   offer_expiry: 8,
   maker_salt: 8,
   filler_address: ADDRESS_LEN,
   orig_amount: 8,
   orig_payout: 8,
   orig_timestamp: 8,
   mm_program_id: ADDRESS_LEN,
   is_negated: 1,
   num_legs: 1,
);

pub const RFQ_CASHOUT_PARLAY_MESSAGE_HEADER_LEN: usize =
   match RfqCashoutParlayMessageHeader::SIZE {
   Some(n) => n,
   None => panic!("RfqCashoutParlayMessageHeader must be fixed-size"),
};

impl RfqCashoutParlayMessageHeader {
   #[inline(always)]
   pub fn write_header(&self, out: &mut [u8]) -> Result<(), ProgramError> {
      if out.len() != RFQ_CASHOUT_PARLAY_MESSAGE_HEADER_LEN {
         return Err(ProgramError::InvalidInstructionData);
      }
      zeropod::write(self, out)?;
      Ok(())
   }

   #[inline(always)]
   pub fn write_wire(&self, out: &mut [u8], legs: &[ParlayLegQuoted]) -> Result<(), ProgramError> {
      let n = self.num_legs as usize;
      let expected = rfq_cashout_parlay_message_len(n);
      if out.len() != expected || legs.len() != n {
         return Err(ProgramError::InvalidInstructionData);
      }
      self.write_header(&mut out[..RFQ_CASHOUT_PARLAY_MESSAGE_HEADER_LEN])?;
      write_parlay_leg_quoted(&mut out[RFQ_CASHOUT_PARLAY_MESSAGE_HEADER_LEN..], legs)
   }
}

#[inline(always)]
pub const fn rfq_cashout_parlay_message_len(num_legs: usize) -> usize {
   RFQ_CASHOUT_PARLAY_MESSAGE_HEADER_LEN + num_legs * PARLAY_LEG_QUOTED_LEN
}

pub const RFQ_CASHOUT_PARLAY_MESSAGE_LEN: usize =
   rfq_cashout_parlay_message_len(MAX_RFQ_PARLAY_LEGS);

/// Build the canonical single-bet RFQ message bytes for ed25519 verification.
#[inline(never)]
pub fn build_rfq_bet_message(
   out: &mut [u8],
   user: &Address,
   bet_id: u64,
   market_id: &MarketId,
   event_game_state: &EventGameState,
   event_state_sequence: u16,
   side: u8,
   max_stake: u64,
   odds_scaled: u32,
   offer_expiry: u64,
   maker_salt: u64,
   mm_program_id: &Address,
) -> Result<(), ProgramError> {
   RfqBetMessage {
      network_domain: RFQ_NETWORK_DOMAIN,
      kind: RFQ_BET_MESSAGE_KIND,
      user: *user,
      bet_id,
      market_id: *market_id,
      event_game_state: *event_game_state,
      event_state_sequence,
      side,
      max_stake,
      odds_scaled,
      offer_expiry,
      maker_salt,
      mm_program_id: *mm_program_id,
   }
   .write_wire(out)
}

/// Build the canonical parlay RFQ message bytes.
#[inline(never)]
pub fn build_rfq_parlay_message(
   out: &mut [u8],
   user: &Address,
   bet_id: u64,
   is_negated: bool,
   num_legs: u8,
   legs: &[ParlayLegQuoted],
   max_stake: u64,
   odds_scaled: u32,
   offer_expiry: u64,
   maker_salt: u64,
   mm_program_id: &Address,
) -> Result<(), ProgramError> {
   let n = num_legs as usize;
   if n < 2 || n > MAX_RFQ_PARLAY_LEGS || legs.len() < n {
      return Err(ProgramError::InvalidInstructionData);
   }
   RfqParlayMessageHeader {
      network_domain: RFQ_NETWORK_DOMAIN,
      kind: RFQ_PARLAY_MESSAGE_KIND,
      user: *user,
      bet_id,
      max_stake,
      odds_scaled,
      offer_expiry,
      maker_salt,
      mm_program_id: *mm_program_id,
      is_negated,
      num_legs,
   }
   .write_wire(out, &legs[..n])
}

/// Build the canonical single-bet cashout RFQ message.
#[inline(never)]
pub fn build_rfq_cashout_message(
   out: &mut [u8],
   user: &Address,
   orig_bet_id: u64,
   cashout_id: u64,
   amount: u64,
   max_payment: u64,
   offer_expiry: u64,
   maker_salt: u64,
   event_state_sequence: u16,
   event_game_state: &EventGameState,
   market_id: &MarketId,
   side: u8,
   orig_amount: u64,
   orig_payout: u64,
   orig_timestamp: u64,
   mm_program_id: &Address,
) -> Result<(), ProgramError> {
   RfqCashoutMessage {
      network_domain: RFQ_NETWORK_DOMAIN,
      kind: RFQ_CASHOUT_MESSAGE_KIND,
      user: *user,
      orig_bet_id,
      cashout_id,
      amount,
      max_payment,
      offer_expiry,
      maker_salt,
      event_state_sequence,
      event_game_state: *event_game_state,
      market_id: *market_id,
      side,
      orig_amount,
      orig_payout,
      orig_timestamp,
      mm_program_id: *mm_program_id,
   }
   .write_wire(out)
}

/// Build the canonical parlay cashout RFQ message.
///
/// `legs` must already merge ticket identity (`market_id` / `side` / `odds_scaled`) with the
/// live cashout snapshots' event state fields.
#[inline(never)]
pub fn build_rfq_cashout_parlay_message(
   out: &mut [u8],
   user: &Address,
   orig_bet_id: u64,
   cashout_id: u64,
   amount: u64,
   max_payment: u64,
   offer_expiry: u64,
   maker_salt: u64,
   filler_address: &Address,
   orig_amount: u64,
   orig_payout: u64,
   orig_timestamp: u64,
   mm_program_id: &Address,
   is_negated: bool,
   num_legs: u8,
   legs: &[ParlayLegQuoted],
) -> Result<(), ProgramError> {
   let n = num_legs as usize;
   if n < 2 || n > MAX_RFQ_PARLAY_LEGS || legs.len() < n {
      return Err(ProgramError::InvalidInstructionData);
   }
   RfqCashoutParlayMessageHeader {
      network_domain: RFQ_NETWORK_DOMAIN,
      kind: RFQ_CASHOUT_PARLAY_MESSAGE_KIND,
      user: *user,
      orig_bet_id,
      cashout_id,
      amount,
      max_payment,
      offer_expiry,
      maker_salt,
      filler_address: *filler_address,
      orig_amount,
      orig_payout,
      orig_timestamp,
      mm_program_id: *mm_program_id,
      is_negated,
      num_legs,
   }
   .write_wire(out, &legs[..n])
}
