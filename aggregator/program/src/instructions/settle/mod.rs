pub mod settle_bet;
pub mod settle_boosted_bet;
pub mod settle_boosted_parlay;
pub mod settle_freebet;
pub mod settle_freebet_parlay;
pub mod settle_parlay;

pub use settle_bet::SETTLE_BET_IX_DISCRIMINATOR;
pub use settle_boosted_bet::SETTLE_BOOSTED_BET_IX_DISCRIMINATOR;
pub use settle_boosted_parlay::SETTLE_BOOSTED_PARLAY_IX_DISCRIMINATOR;
pub use settle_freebet::SETTLE_FREEBET_IX_DISCRIMINATOR;
pub use settle_freebet_parlay::SETTLE_FREEBET_PARLAY_IX_DISCRIMINATOR;
pub use settle_parlay::SETTLE_PARLAY_IX_DISCRIMINATOR;
