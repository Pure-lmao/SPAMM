//! Custom program errors (`ProgramError::Custom`).
//!
//! Only failures a client would branch on in production get a code here. Structural faults
//! (bad account count, malformed ix data, seed mismatch, overflow) keep their built-in
//! [`ProgramError`] variant, since the only sane client response is "fix the transaction".
//!
//! The TS SDK mirrors this list in `sdk/ts/src/errors.ts`.

use pinocchio::error::ProgramError;

#[repr(u32)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SpammError {
   /// Aggregator config status is PAUSED; retry later.
   ProgramPaused = 1,
   /// The supplied MM config PDA is not a valid PDA of the supplied MM program.
   MmNotRegistered = 2,
   /// Bet / cashout PDA for this seed already exists; pick a new id.
   AccountAlreadyExists = 3,
   /// Settle attempted before the bet (or parlay ticket) was graded.
   BetNotGraded = 4,
   /// No MM returned a usable quote, or nothing could be filled; requote and retry.
   NoQuotesAvailable = 5,
   /// Quoted odds came back below `min_odds_scaled`; requote and retry.
   SlippageExceeded = 6,
   /// MM could not cover the potential payout, or its liability ATA moved by an unexpected amount.
   InsufficientMmLiquidity = 7,
   /// `amount` exceeds the `max_stake` the MM signed for.
   StakeExceedsMaxStake = 8,
   /// RFQ `offer_expiry` is in the past; request a fresh quote.
   QuoteExpired = 9,
   /// RFQ ed25519 signature did not verify against the MM's registered RFQ signer.
   InvalidRfqSignature = 10,
   /// `num_legs` outside the allowed range for this instruction.
   InvalidParlayLegCount = 11,
   /// Product of per-leg odds does not equal the signed ticket odds.
   ParlayOddsMismatch = 12,
   /// Every event group in a parlay needs at least one positive-odds leg.
   ParlayEventRuleViolation = 13,
   /// Live cashout escrow claim before `LIVE_CASHOUT_DELAY` has elapsed.
   CashoutDelayNotElapsed = 14,
   /// Cashout amount, payout floor, ticket state, or escrow is invalid.
   InvalidCashout = 15,
   /// Escrow is RolledBack (or original ticket is); use `revert_cashout`.
   CashoutMustRevert = 16,
   /// Freebet `expiry` is in the past.
   FreebetExpired = 17,
   /// Freebet is `Used` (or not `Available`) for this action.
   FreebetNotAvailable = 18,
   /// Fill `amount` does not equal the freebet PDA amount, or the auction did not fill it all.
   FreebetAmountMismatch = 19,
   /// Quoted / filled odds are outside the freebet `[min_odds, max_odds]` range.
   FreebetOddsOutOfRange = 20,
   /// Ticket leg count is below the freebet `min_legs`.
   FreebetLegCount = 21,
   /// Filling MM is not on the freebet `allowed_mms` list.
   FreebetMmNotAllowed = 22,
   /// Wrong settle/cashout path, or freebet PDA / issuer accounts do not match the ticket.
   InvalidFreebet = 23,
   /// Market `operator` is not on the freebet `allowed_operators` list.
   FreebetOperatorNotAllowed = 24,
   /// Boost `expiry` is in the past.
   BoostExpired = 25,
   /// Boost is `Used` (or not `Available`) for this action.
   BoostNotAvailable = 26,
   /// Fill stake is above the boost `max_stake`, or the auction filled less than requested.
   BoostAmountMismatch = 27,
   /// Quoted / filled odds are outside the boost `[min_odds, max_odds]` range.
   BoostOddsOutOfRange = 28,
   /// Ticket leg count is below the boost `min_legs`.
   BoostLegCount = 29,
   /// Filling MM is not on the boost `allowed_mms` list.
   BoostMmNotAllowed = 30,
   /// Wrong settle path, or boost PDA / issuer accounts do not match the ticket.
   InvalidBoost = 31,
   /// Market `operator` is not on the boost `allowed_operators` list.
   BoostOperatorNotAllowed = 32,
   /// RFQ `maker_salt` is already recorded in the MM's RFQ register.
   RfqMakerIdAlreadyUsed = 33,
   /// MM RFQ register has no free slots (all lines unexpired).
   RfqRegisterFull = 34,
   /// MM is blacklisted on its `mm_info` PDA.
   MmBlacklisted = 35,
   /// MM liability ATA balance is below encumbrance (netted win settled before opposing losers).
   LiabilityUnderwater = 36,
   /// Event or market result PDA was already posted (write-once).
   ResultAlreadyPosted = 37,
   /// Expected event or market result PDA has not been posted yet.
   ResultNotPosted = 38,
   /// Market operator is not on the config approved-netting-operators list.
   OperatorNotNettingApproved = 39,
   /// Vault `portfolio_mode` does not permit this netting/proof instruction.
   PortfolioModeMismatch = 40,
   /// Vault or active book must be empty before changing mode or closing.
   PortfolioBookNotEmpty = 41,
   /// A Mode 1 proof session is currently active and locks the book.
   ProofSessionActive = 42,
   /// Proof session snapshot or island state does not match the current vault/book.
   ProofSessionMismatch = 43,
   /// Leaf evaluation exceeded the claimed `island_cap_c`.
   ProofLeafCapExceeded = 44,
   /// Replayed log delta does not match the vault snapshot `log_hash`.
   ProofLogHashMismatch = 45,
   /// Not every live row in `ActiveBookRowsPda` was covered by an island.
   ProofCoverageIncomplete = 46,
   /// DFS proof stack exceeded `MAX_STACK_DEPTH` or underflowed.
   ProofStackOverflow = 47,
   /// Target market cannot be split with `SplitMarket`.
   MarketNotSplittable = 48,
   /// Late rollback after `rollback_deadline` requires vault buffer covering the new encumbrance.
   LateRollbackInsufficientBuffer = 49,
   /// Live bet timestamp exceeds the final valid timestamp for its `event_state_sequence` in `EventSeqPDA`.
   BetOutsideValidSeqRange = 50,
}

impl From<SpammError> for ProgramError {
   #[inline]
   fn from(e: SpammError) -> Self {
      ProgramError::Custom(e as u32)
   }
}
