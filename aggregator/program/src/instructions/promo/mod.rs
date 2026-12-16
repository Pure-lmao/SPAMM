pub mod issue_boost;
pub mod issue_freebet;
pub mod promo_issuer;
pub mod revoke_boost;
pub mod revoke_freebet;

pub use issue_boost::ISSUE_BOOST_IX_DISCRIMINATOR;
pub use issue_freebet::ISSUE_FREEBET_IX_DISCRIMINATOR;
pub use promo_issuer::{
   CLOSE_PROMO_ISSUER_ATA_IX_DISCRIMINATOR, CREATE_PROMO_ISSUER_ATA_IX_DISCRIMINATOR,
   INIT_PROMO_ISSUER_IX_DISCRIMINATOR, REMOVE_PROMO_ISSUER_IX_DISCRIMINATOR,
   WITHDRAW_FREEBET_FUNDS_IX_DISCRIMINATOR,
};
pub use revoke_boost::REVOKE_BOOST_IX_DISCRIMINATOR;
pub use revoke_freebet::REVOKE_FREEBET_IX_DISCRIMINATOR;
