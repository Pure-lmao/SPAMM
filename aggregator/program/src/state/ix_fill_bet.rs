use pinocchio::error::ProgramError;
use zeropod::{Layout, ZeroPod};

use crate::assert_wire_fields;

use super::{
   ix_common::{
      split_freebet_id_prefix, validate_amount_over_min, validate_event_state_sequence,
      validate_odds_above_scale, validate_side_for_mkt,
   },
   ids::MarketId,
   other::EventGameState,
   MARKET_ID_LEN,
};

/// Fill-bet instruction payload (bytes after the router discriminator).
#[derive(Copy, Clone, ZeroPod)]
#[repr(C)]
pub struct FillBetIxData {
   pub bet_id: u64,
   pub market_id: MarketId,
   pub side: u8,
   pub amount: u64,
   pub min_odds_scaled: u32,
   pub event_state_sequence: u16,
   pub event_game_state: EventGameState,
}

assert_wire_fields!(FillBetIxData;
   bet_id: 8,
   market_id: MARKET_ID_LEN,
   side: 1,
   amount: 8,
   min_odds_scaled: 4,
   event_state_sequence: 2,
   event_game_state: 8,
);

pub const FILL_BET_IX_DATA_LEN: usize = match FillBetIxData::SIZE {
   Some(n) => n,
   None => panic!("FillBetIxData must be fixed-size"),
};

impl FillBetIxData {
   #[inline(always)]
   pub fn decode(data: &[u8]) -> Result<Self, ProgramError> {
      let fill_bet_view = Self::view(data).map_err(|_| ProgramError::InvalidInstructionData)?;
      let parsed = Self::own(fill_bet_view);
      const LABEL: &str = "fill_bet";
      validate_amount_over_min(parsed.amount, 1, LABEL)?;
      validate_odds_above_scale(parsed.min_odds_scaled, LABEL)?;
      validate_event_state_sequence(
         parsed.event_state_sequence,
         parsed.market_id.is_pregame(),
         LABEL,
      )?;
      validate_side_for_mkt(parsed.side, parsed.market_id.mkt, LABEL)?;
      Ok(parsed)
   }

   #[inline(always)]
   pub fn write_wire(&self, out: &mut [u8]) -> Result<(), ProgramError> {
      if out.len() != FILL_BET_IX_DATA_LEN {
         return Err(ProgramError::InvalidInstructionData);
      }
      zeropod::write(self, out)?;
      Ok(())
   }
}

/// `freebet_id: u32` prefix then [`FillBetIxData`].
#[derive(Copy, Clone)]
pub struct FreebetFillBetIxData {
   pub freebet_id: u32,
   pub fill: FillBetIxData,
}

impl FreebetFillBetIxData {
   #[inline(always)]
   pub fn decode(data: &[u8]) -> Result<Self, ProgramError> {
      let (freebet_id, rest) = split_freebet_id_prefix(data)?;
      Ok(Self {
         freebet_id,
         fill: FillBetIxData::decode(rest)?,
      })
   }
}
