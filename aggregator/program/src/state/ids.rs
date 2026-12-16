//! Wire `EventId` / `MarketId` via [zeropod](https://github.com/blueshift-gg/zeropod) (alignment-1 packed layouts).

use pinocchio::Address;
use zeropod::{Layout, ZeroPod};

use crate::{
   assert_wire_fields,
   constants::ADDRESS_LEN,
};

pub const INVALID_SPORT: u8 = 0;
pub const SOCCER: u8 = 1;
pub const AMERICAN_FOOTBALL: u8 = 2;
pub const BASEBALL: u8 = 3;
pub const BASKETBALL: u8 = 4;
pub const ICE_HOCKEY: u8 = 5;
pub const TENNIS: u8 = 6;
pub const GOLF: u8 = 7;
pub const MOTORSPORTS: u8 = 8;
pub const CRICKET: u8 = 9;
pub const MMA: u8 = 10;
pub const BOXING: u8 = 11;
pub const ESPORTS_CS2: u8 = 101;
pub const ESPORTS_DOTA2: u8 = 102;
pub const ESPORTS_LOL: u8 = 103;
pub const ESPORTS_VALORANT: u8 = 104;

pub const TENNIS_GAMES_PERIOD_MIN: u8 = 30;
pub const TENNIS_GAMES_PERIOD_MAX: u8 = 39;

/// Sport-level netting and grading family enforced by the aggregator.
#[repr(u8)]
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum SportFamily {
   /// Low-scoring team/set/map sports (Soccer, Baseball, Ice Hockey, Tennis sets, Esports).
   ScorelineLow = 1,
   /// High-scoring margin/total sports (American Football, Basketball, Tennis games).
   ScorelineHigh = 2,
   /// Combat sports (MMA, Boxing) at full-fight period 0.
   Combat = 3,
   /// All other sports: `MarketResultPda` + per-market netting only.
   Generic = 4,
}

#[inline(always)]
pub fn sport_family(sport: u8, period: u8) -> SportFamily {
   match sport {
      SOCCER | BASEBALL | ICE_HOCKEY | ESPORTS_CS2 | ESPORTS_DOTA2 | ESPORTS_LOL
      | ESPORTS_VALORANT => SportFamily::ScorelineLow,
      AMERICAN_FOOTBALL | BASKETBALL => SportFamily::ScorelineHigh,
      TENNIS => {
         if (TENNIS_GAMES_PERIOD_MIN..=TENNIS_GAMES_PERIOD_MAX).contains(&period) {
            SportFamily::ScorelineHigh
         } else {
            SportFamily::ScorelineLow
         }
      }
      MMA | BOXING => {
         if period == 0 {
            SportFamily::Combat
         } else {
            SportFamily::Generic
         }
      }
      _ => SportFamily::Generic,
   }
}

#[derive(Copy, Clone, ZeroPod)]
#[repr(C)]
pub struct EventId {
   pub event: u64,
   pub league: u16,
   pub sport: u8,
}

assert_wire_fields!(EventId;
   event: 8,
   league: 2,
   sport: 1,
);

impl EventId {
   pub const WIRE_SIZE: usize = match Self::SIZE {
      Some(n) => n,
      None => panic!("EventId must be fixed-size"),
   };

   #[inline(always)]
   pub fn eq(&self, other: &Self) -> bool {
      self.event == other.event
         && self.league == other.league
         && self.sport == other.sport
   }

   /// Packed wire bytes for PDA seeds and hashing.
   #[inline(always)]
   pub fn as_wire_bytes(&self) -> [u8; Self::WIRE_SIZE] {
      let mut out = [0u8; Self::WIRE_SIZE];
      let _ = zeropod::write(self, &mut out);
      out
   }

   #[inline(always)]
   pub fn decode(data: &[u8]) -> Option<Self> {
      if data.len() != Self::WIRE_SIZE {
         return None;
      }
      // SAFETY: length matches fixed wire size.
      let event_id_view = unsafe { Self::view_unchecked(data) };
      Some(Self::own(event_id_view))
   }
}

#[derive(Copy, Clone, ZeroPod)]
#[repr(C)]
pub struct MarketId {
   pub event_id: EventId,
   pub player: u64,
   pub mkt: u16,
   pub period: u8,
   pub is_pregame: bool,
   /// Address responsible for grading bets on this market.
   pub operator: Address,
   /// SPL mint this market settles in.
   pub mint: Address,
}

assert_wire_fields!(MarketId;
   event_id: EventId::WIRE_SIZE,
   player: 8,
   mkt: 2,
   period: 1,
   is_pregame: 1,
   operator: ADDRESS_LEN,
   mint: ADDRESS_LEN,
);

pub const MARKET_ID_LEN: usize = match MarketId::SIZE {
   Some(n) => n,
   None => panic!("MarketId must be fixed-size"),
};

/// `MarketId` wire bytes before `operator` and `mint`.
pub const MARKET_ID_BODY_WIRE_LEN: usize = MARKET_ID_LEN - 2 * ADDRESS_LEN;
pub const MARKET_ID_OPERATOR_OFFSET: usize = MARKET_ID_BODY_WIRE_LEN;
pub const MARKET_ID_MINT_OFFSET: usize = MARKET_ID_OPERATOR_OFFSET + ADDRESS_LEN;
pub const MARKET_ID_OPERATOR_WIRE_LEN: usize = ADDRESS_LEN;

/// PDA seeds: `["market_data", body, operator, mint]`. Body excludes the two trailing addresses.
#[inline(always)]
pub fn market_id_pda_seed_parts(wire: &[u8; MARKET_ID_LEN]) -> (&[u8], &[u8], &[u8]) {
   let (body, tail) = wire.split_at(MARKET_ID_BODY_WIRE_LEN);
   let (operator, mint) = tail.split_at(ADDRESS_LEN);
   (body, operator, mint)
}

/// `EventId` is the leading packed field of `MarketId` wire — no extra encode.
#[inline(always)]
pub fn event_id_wire_from_market_wire(wire: &[u8; MARKET_ID_LEN]) -> &[u8; EventId::WIRE_SIZE] {
   unsafe { &*wire.as_ptr().cast::<[u8; EventId::WIRE_SIZE]>() }
}

/// Side count for a market type (`mkt`), per `id-system.md`.
#[inline(always)]
pub fn num_sides_for_mkt(mkt: u16) -> Option<u8> {
   match mkt {
      0 | 4 => Some(2),
      1 | 5 => Some(3),
      6 => Some(6),
      7 => Some(9),
      9 => Some(1),
      10..=50 => Some(2),
      51..=99 => Some(2),
      100..=299 => Some(2),
      300..=499 => Some(2),
      600 => Some(2),
      601 => Some(4),
      602 => Some(9),
      603 => Some(13),
      604 => Some(27),
      1000..=1999 => Some(2),
      2000..=2999 => Some(2),
      3000..=3999 => Some(2),
      4000..=4999 => Some(4),
      5000..=5999 => Some(6),
      10000..=10909 => Some(1),
      11000.. => Some(2),
      _ => None,
   }
}

impl MarketId {
   pub const WIRE_SIZE: usize = match Self::SIZE {
      Some(n) => n,
      None => panic!("MarketId must be fixed-size"),
   };

   #[inline(always)]
   pub fn num_sides(&self) -> Option<u8> {
      num_sides_for_mkt(self.mkt)
   }

   #[inline(always)]
   pub fn is_pregame(&self) -> bool {
      self.is_pregame
   }

   #[inline(always)]
   pub fn eq(&self, other: &Self) -> bool {
      self.event_id.eq(&other.event_id)
         && self.player == other.player
         && self.mkt == other.mkt
         && self.period == other.period
         && self.is_pregame == other.is_pregame
         && self.operator == other.operator
         && self.mint == other.mint
   }

   #[inline(always)]
   pub fn decode(data: &[u8]) -> Option<Self> {
      let market_id_view = Self::view(data).ok()?;
      Some(Self::own(market_id_view))
   }

   #[inline(always)]
   pub fn as_bytes(&self) -> [u8; Self::WIRE_SIZE] {
      let mut out = [0u8; Self::WIRE_SIZE];
      let _ = zeropod::write(self, &mut out);
      out
   }

   /// Soccer FT = period 1; other sports FT = period 0 (incl. overtime).
   #[inline(always)]
   pub fn is_full_time_period(sport: u8, period: u8) -> bool {
      match sport {
         SOCCER => period == 1,
         _ => period == 0,
      }
   }

   /// Line mkts stored on the netting PDA (not header 1X2/ML). Any period.
   /// Soccer: BTTS (4), OU x.25 (51–99), AH x.25 (300–499).
   /// Other: AH x.5 (100–299), OU x.5 (1000–1999).
   #[inline(always)]
   pub fn is_netting_line_mkt(sport: u8, mkt: u16) -> bool {
      match sport {
         SOCCER => {
            mkt == 4 || mkt.wrapping_sub(51) <= 48 || mkt.wrapping_sub(300) <= 199
         }
         _ => mkt.wrapping_sub(100) <= 199 || mkt.wrapping_sub(1000) <= 999,
      }
   }

   /// Soccer half-time 1X2 (`period` 2, `mkt` 1): 3-way, cannot use two-outcome line slots.
   #[inline(always)]
   pub fn is_soccer_ht_1x2(sport: u8, period: u8, mkt: u16) -> bool {
      sport == SOCCER && period == 2 && mkt == 1
   }

   /// Extra `(period, mkt)` line rows (not FT header). Period is unrestricted.
   #[inline(always)]
   pub fn allow_add_netting_line(sport: u8, _period: u8, mkt: u16) -> bool {
      Self::is_netting_line_mkt(sport, mkt)
   }
}
