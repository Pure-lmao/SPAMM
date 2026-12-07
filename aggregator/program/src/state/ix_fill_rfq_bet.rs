use pinocchio::{error::ProgramError, hint::unlikely};
use pinocchio_log::log;
use zeropod::{Layout, ZeroPod};

use crate::{assert_wire_fields, errors::SpammError};

use super::{
   ids::{MarketId, MARKET_ID_LEN},
   ix_common::{
      split_freebet_id_prefix, validate_amount_over_min, validate_event_state_sequence,
      validate_odds_above_scale, validate_side_for_mkt, IX_ED25519_SIGNATURE_LEN,
   },
   other::EventGameState,
};

/// Router payload for `fill_rfq_bet` (quote fields; signature is trailing).
#[derive(Copy, Clone, ZeroPod)]
#[repr(C)]
pub struct FillRfqBetIxData {
   pub bet_id: u64,
   pub market_id: MarketId,
   pub side: u8,
   pub amount: u64,
   pub odds_scaled: u32,
   pub event_state_sequence: u16,
   pub event_game_state: EventGameState,
   pub max_stake: u64,
   pub offer_expiry: u32,
   pub maker_salt: u64,
}

assert_wire_fields!(FillRfqBetIxData;
   bet_id: 8,
   market_id: MARKET_ID_LEN,
   side: 1,
   amount: 8,
   odds_scaled: 4,
   event_state_sequence: 2,
   event_game_state: 8,
   max_stake: 8,
   offer_expiry: 4,
   maker_salt: 8,
);

pub const FILL_RFQ_BET_IX_BODY_LEN: usize = match FillRfqBetIxData::SIZE {
   Some(n) => n,
   None => panic!("FillRfqBetIxData must be fixed-size"),
};
pub const FILL_RFQ_BET_IX_DATA_LEN: usize = FILL_RFQ_BET_IX_BODY_LEN + IX_ED25519_SIGNATURE_LEN;

impl FillRfqBetIxData {
   #[inline(always)]
   pub fn decode_with_signature(
      data: &[u8],
   ) -> Result<(Self, [u8; IX_ED25519_SIGNATURE_LEN]), ProgramError> {
      if data.len() != FILL_RFQ_BET_IX_DATA_LEN {
         return Err(ProgramError::InvalidInstructionData);
      }
      let fill_rfq_bet_view = Self::view(&data[..FILL_RFQ_BET_IX_BODY_LEN])
         .map_err(|_| ProgramError::InvalidInstructionData)?;
      let parsed = Self::own(fill_rfq_bet_view);
      const LABEL: &str = "fill_rfq_bet";
      validate_amount_over_min(parsed.amount, 1, LABEL)?;
      if unlikely(parsed.amount > parsed.max_stake) {
         log!("{}: amount exceeds max_stake", LABEL);
         return Err(SpammError::StakeExceedsMaxStake.into());
      }
      validate_odds_above_scale(parsed.odds_scaled, LABEL)?;
      validate_event_state_sequence(
         parsed.event_state_sequence,
         parsed.market_id.is_pregame(),
         LABEL,
      )?;
      validate_side_for_mkt(parsed.side, parsed.market_id.mkt, LABEL)?;
      let mut sig = [0u8; IX_ED25519_SIGNATURE_LEN];
      sig.copy_from_slice(&data[FILL_RFQ_BET_IX_BODY_LEN..]);
      Ok((parsed, sig))
   }

   #[inline(always)]
   pub fn write_wire_with_signature(
      &self,
      signature: &[u8; IX_ED25519_SIGNATURE_LEN],
      out: &mut [u8],
   ) -> Result<(), ProgramError> {
      if out.len() != FILL_RFQ_BET_IX_DATA_LEN {
         return Err(ProgramError::InvalidInstructionData);
      }
      zeropod::write(self, &mut out[..FILL_RFQ_BET_IX_BODY_LEN])?;
      out[FILL_RFQ_BET_IX_BODY_LEN..].copy_from_slice(signature);
      Ok(())
   }
}

/// `freebet_id: u32` prefix then [`FillRfqBetIxData`] + signature.
#[derive(Copy, Clone)]
pub struct FreebetFillRfqBetIxData {
   pub freebet_id: u32,
   pub fill: FillRfqBetIxData,
   pub signature: [u8; IX_ED25519_SIGNATURE_LEN],
}

impl FreebetFillRfqBetIxData {
   #[inline(always)]
   pub fn decode(data: &[u8]) -> Result<Self, ProgramError> {
      let (freebet_id, rest) = split_freebet_id_prefix(data)?;
      let (fill, signature) = FillRfqBetIxData::decode_with_signature(rest)?;
      Ok(Self {
         freebet_id,
         fill,
         signature,
      })
   }
}
