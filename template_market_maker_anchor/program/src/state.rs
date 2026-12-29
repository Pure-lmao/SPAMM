//! Anchor accounts whose Borsh layout is the SPAMM packed header.
//!
//! Byte 0 is the framework discriminator (`#[account(discriminator = …)]`).
//! The Borsh body is the header after that byte.

use anchor_lang::prelude::*;
use spamm_aggregator::state::{
   EventGameState, EventId, EVENT_STATE_DISCRIMINATOR, MARKET_ID_LEN,
   MM_ACCOUNT_CONFIG_DISCRIMINATOR, MM_MARKET_DATA_PDA_DISCRIMINATOR,
};

/// `u64` max amount, then `u32` odds. Borsh is 12 bytes, which is the quote return.
#[derive(AnchorSerialize, AnchorDeserialize, Clone, Copy, Default)]
pub struct SingleQuote {
   pub max_amount: u64,
   pub odds_scaled: u32,
}

impl SingleQuote {
   pub const ZERO: Self = Self {
      max_amount: 0,
      odds_scaled: 0,
   };
}

/// Packed `EventGameState`.
#[derive(AnchorSerialize, AnchorDeserialize, Clone, Copy, Default, PartialEq, Eq)]
pub struct GameStateWire {
   pub game_phase: [u8; 4],
   pub home_primary: u8,
   pub away_primary: u8,
   pub home_secondary: u8,
   pub away_secondary: u8,
}

impl GameStateWire {
   pub fn from_state(state: &EventGameState) -> Self {
      Self {
         game_phase: state.game_phase,
         home_primary: state.home_primary,
         away_primary: state.away_primary,
         home_secondary: state.home_secondary,
         away_secondary: state.away_secondary,
      }
   }

   pub fn same(&self, state: &EventGameState) -> bool {
      self == &Self::from_state(state)
   }
}

/// Config PDA. Aggregator reads bump at offset 1 and admin after that.
#[account(discriminator = [MM_ACCOUNT_CONFIG_DISCRIMINATOR])]
#[derive(Default)]
pub struct Config {
   pub bump: u8,
   pub admin: Pubkey,
   pub rfq_signer: Pubkey,
   pub allow_rfq_without_pdas: bool,
}

/// Event-state header. Bytes after this header are unused by the template.
#[account(discriminator = [EVENT_STATE_DISCRIMINATOR])]
#[derive(Default)]
pub struct EventState {
   pub bump: u8,
   pub event: u64,
   pub league: u16,
   pub sport: u8,
   pub sequence: u16,
   pub game_state: GameStateWire,
}

impl EventState {
   pub fn matches_id(&self, id: &EventId) -> bool {
      self.event == id.event && self.league == id.league && self.sport == id.sport
   }
}

/// Market PDA header + stored `market_id` wire bytes (eliminates per-quote PDA derivation).
#[account(discriminator = [MM_MARKET_DATA_PDA_DISCRIMINATOR])]
pub struct Market {
   pub bump: u8,
   pub market_id: [u8; MARKET_ID_LEN],
}

impl Default for Market {
   fn default() -> Self {
      Self {
         bump: 0,
         market_id: [0u8; MARKET_ID_LEN],
      }
   }
}

#[cfg(test)]
mod layout {
   use super::*;
   use anchor_lang::AnchorSerialize;
   use pinocchio::Address;
   use spamm_aggregator::state::{
      mm_quote::QUOTE_DATA_LEN, EventStateData, MarketId, MmAccountConfig,
      MmMarketDataPdaData, CASHOUT_QUOTE_RETURN_LEN, EVENT_STATE_HEADER_LEN,
      MM_CONFIG_PDA_HEADER_LEN, MM_MARKET_DATA_PDA_MIN_LEN,
   };
   use zeropod::ZeroPod;

   fn write_owned<T: ZeroPod + Copy>(value: &T, len: usize) -> Vec<u8> {
      let mut out = vec![0u8; len];
      zeropod::write(value, &mut out).unwrap();
      out
   }

   fn anchor_bytes<T: AccountSerialize>(value: &T) -> Vec<u8> {
      let mut out = Vec::new();
      value.try_serialize(&mut out).unwrap();
      out
   }

   fn sample_market() -> MarketId {
      MarketId {
         event_id: EventId {
            event: 9,
            league: 3,
            sport: 1,
         },
         player: 42,
         mkt: 7,
         period: 2,
         operator: Address::new_from_array([0x11; 32]),
         mint: Address::new_from_array([0x22; 32]),
      }
   }

   fn sample_game() -> EventGameState {
      EventGameState {
         game_phase: *b"T1\0\0",
         home_primary: 1,
         away_primary: 2,
         home_secondary: 3,
         away_secondary: 4,
      }
   }

   #[test]
   fn config_matches_packed_header() {
      let admin = Pubkey::new_from_array([0x22; 32]);
      let rfq = Pubkey::new_from_array([0x33; 32]);
      let owned = MmAccountConfig {
         discriminator: MM_ACCOUNT_CONFIG_DISCRIMINATOR,
         bump: 7,
         admin: Address::new_from_array(admin.to_bytes()),
         rfq_signer: Address::new_from_array(rfq.to_bytes()),
         allow_rfq_without_pdas: false,
      };
      let raw = write_owned(&owned, MM_CONFIG_PDA_HEADER_LEN);
      let anchor = anchor_bytes(&Config {
         bump: 7,
         admin,
         rfq_signer: rfq,
         allow_rfq_without_pdas: false,
      });
      assert_eq!(anchor, raw);
   }

   #[test]
   fn event_and_market_match_packed_headers() {
      let id = sample_market().event_id;
      let game = sample_game();
      let event_owned = EventStateData {
         discriminator: EVENT_STATE_DISCRIMINATOR,
         bump: 4,
         event_id: id,
         sequence: 8,
         game_state: game,
      };
      let event_raw = write_owned(&event_owned, EVENT_STATE_HEADER_LEN);
      let anchor_event = anchor_bytes(&EventState {
         bump: 4,
         event: id.event,
         league: id.league,
         sport: id.sport,
         sequence: 8,
         game_state: GameStateWire::from_state(&game),
      });
      assert_eq!(anchor_event, event_raw);

      let market_id = sample_market();
      let market_owned = MmMarketDataPdaData {
         discriminator: MM_MARKET_DATA_PDA_DISCRIMINATOR,
         bump: 3,
         market_id,
      };
      let market_raw = write_owned(&market_owned, MM_MARKET_DATA_PDA_MIN_LEN);
      let anchor_market = anchor_bytes(&Market {
         bump: 3,
         market_id: market_id.as_bytes(),
      });
      assert_eq!(anchor_market, market_raw);
   }

   #[test]
   fn returns_match_packed_wire() {
      let mut quote = Vec::new();
      SingleQuote {
         max_amount: 5,
         odds_scaled: 6,
      }
      .serialize(&mut quote)
      .unwrap();
      assert_eq!(quote.len(), QUOTE_DATA_LEN);
      assert_eq!(&quote[..8], &5u64.to_le_bytes());
      assert_eq!(&quote[8..], &6u32.to_le_bytes());

      let mut cashout = Vec::new();
      7u64.serialize(&mut cashout).unwrap();
      assert_eq!(cashout, 7u64.to_le_bytes());
      assert_eq!(cashout.len(), CASHOUT_QUOTE_RETURN_LEN);
   }
}
