pub mod wire_layout;
pub mod ids;
pub mod core;
pub mod tickets;
pub mod promo;
pub mod grading;
pub mod netting;
pub mod mm_cpi;
pub mod ix;

// Re-export submodules at `state::<name>` for ergonomic imports and downstream crate compatibility.
pub use core::{
   account_config, account_encumbrance, account_mm_info, account_mm_list, event_state,
};
pub use tickets::{
   account_bet, account_cashout, account_cashout_escrow, account_cashout_parlay,
   account_parlay_bet,
};
pub use promo::{account_boost, account_freebet, account_promo_issuer};
pub use grading::{account_result, ix_result};
pub use netting::{
   account_netting, account_portfolio, ix_netting, ix_portfolio, netting_grids, portfolio_verifier,
};
pub use mm_cpi::{
   mm_account_config, mm_cashout, mm_fill_bet_quote, mm_fill_rfq, mm_get_quote, mm_parlay_quote,
   mm_quote, rfq_message,
};
pub use ix::{
   ix_common, ix_fill_bet, ix_fill_cashout, ix_fill_parlay, ix_fill_parlay_cashout,
   ix_fill_rfq_bet, ix_fill_rfq_cashout, ix_fill_rfq_parlay, ix_fill_rfq_parlay_cashout,
   ix_issue_boost, ix_issue_freebet,
};

pub use core::*;
pub use grading::*;
pub use ids::{
   AMERICAN_FOOTBALL, BASEBALL, BASKETBALL, BOXING, CRICKET, ESPORTS_CS2, ESPORTS_DOTA2,
   ESPORTS_LOL, ESPORTS_VALORANT, EventId, GOLF, ICE_HOCKEY, INVALID_SPORT,
   MARKET_ID_LEN, MMA,
   MOTORSPORTS, MarketId, SOCCER, SportFamily, TENNIS, TENNIS_GAMES_PERIOD_MAX,
   TENNIS_GAMES_PERIOD_MIN, event_id_wire_from_market_wire, market_id_pda_seed_parts,
   sport_family,
};
pub use ix::*;
pub use mm_cpi::*;
pub use netting::*;
pub use promo::*;
pub use tickets::*;
