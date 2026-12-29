# Errors

The aggregator returns `ProgramError::Custom(code)` for the `SpammError` variants
below. Codes are stable and mirrored in `aggregator/sdk/ts/src/errors.ts`. Structural
faults (wrong account count, malformed instruction data, bad seeds, arithmetic
overflow) keep their built-in `ProgramError` variants; the client response is to fix
the transaction, not to retry.

## `SpammError` table

| Code | Name | Trigger | Recovery |
| ---: | --- | --- | --- |
| `1` | `ProgramPaused` | Aggregator config `status` is paused. | Wait for the authority to unpause; do not retry in a loop. |
| `2` | `MmNotRegistered` | Supplied MM config PDA is not a valid PDA of the MM program. | Re-derive the MM `["config"]` PDA and re-check registration. |
| `3` | `AccountAlreadyExists` | Bet/cashout PDA for this seed already exists. | Pick a new `bet_id` / `cashout_id`. |
| `4` | `BetNotGraded` | Settle ran before the ticket was graded. | Post or apply result PDAs first. |
| `5` | `NoQuotesAvailable` | No MM returned a usable quote, or nothing filled. | Requote; widen the MM set or retry later. |
| `6` | `SlippageExceeded` | Quoted odds fell below `min_odds_scaled`. | Recompute `min_odds_scaled` from the fresh quote. |
| `7` | `InsufficientMmLiquidity` | MM cannot cover potential payout, or its liability ATA moved unexpectedly. | Reduce stake or choose another MM. |
| `8` | `StakeExceedsMaxStake` | `amount > max_stake` in the signed quote. | Cap the stake at the quote's `max_stake`. |
| `9` | `QuoteExpired` | RFQ `offer_expiry` is in the past. | Request a new quote; never reuse an expired signature. |
| `10` | `InvalidRfqSignature` | Ed25519 signature does not verify against `MmAccountConfig.rfq_signer`. | Re-sign with the registered key and the correct network domain. |
| `11` | `InvalidParlayLegCount` | `num_legs` outside the allowed range. | Use 2–20 for auction fills, 2–40 for RFQ. |
| `12` | `ParlayOddsMismatch` | Product of leg odds ≠ signed combined odds. | Recompute combined odds with `productParlayOdds`. |
| `13` | `ParlayEventRuleViolation` | An event group has no positive-odds leg. | Add a positive-odds leg for that event or drop the group. |
| `14` | `CashoutDelayNotElapsed` | Escrow claim before `live_cashout_delay`. | Wait until `escrow.timestamp + delay`. |
| `15` | `InvalidCashout` | Cashout amount, payout floor, state, or escrow is invalid. | Re-read the ticket and rebuild the cashout. |
| `16` | `CashoutMustRevert` | Escrow or original ticket is `RolledBack`. | Call `revert_cashout` instead of claiming. |
| `17` | `FreebetExpired` | Freebet `expiry` passed. | Do not use; issue a new promo. |
| `18` | `FreebetNotAvailable` | Freebet is `Used` or not `Available`. | Refresh promo state; use a different freebet. |
| `19` | `FreebetAmountMismatch` | Fill amount ≠ freebet amount, or auction under-filled. | Fill the exact freebet amount or request a new promo. |
| `20` | `FreebetOddsOutOfRange` | Odds outside the freebet `[min, max]`. | Pick a market inside the allowed odds band. |
| `21` | `FreebetLegCount` | Leg count below freebet `min_legs`. | Add legs to reach `min_legs`. |
| `22` | `FreebetMmNotAllowed` | Filling MM not on `allowed_mms`. | Use an allowed MM or issue a broader promo. |
| `23` | `InvalidFreebet` | Wrong settle/cashout path, or freebet/issuer accounts mismatch. | Use `settle_freebet*` and the ticket's promo account. |
| `24` | `FreebetOperatorNotAllowed` | Market operator not on `allowed_operators`. | Choose a market from an allowed operator. |
| `25` | `BoostExpired` | Boost `expiry` passed. | Issue a new boost. |
| `26` | `BoostNotAvailable` | Boost is `Used` or not `Available`. | Refresh promo state. |
| `27` | `BoostAmountMismatch` | Stake above boost `max_stake`, or auction under-filled. | Cap stake or fill fully. |
| `28` | `BoostOddsOutOfRange` | Odds outside the boost `[min, max]`. | Choose a market in range. |
| `29` | `BoostLegCount` | Leg count below boost `min_legs`. | Add legs. |
| `30` | `BoostMmNotAllowed` | Filling MM not on `allowed_mms`. | Use an allowed MM. |
| `31` | `InvalidBoost` | Wrong settle path, or boost/issuer accounts mismatch. | Use `settle_boosted*` and the ticket's boost account. |
| `32` | `BoostOperatorNotAllowed` | Market operator not on `allowed_operators`. | Choose an allowed operator. |
| `33` | `RfqMakerIdAlreadyUsed` | `maker_salt` already in the MM RFQ register. | Generate a fresh random salt. |
| `34` | `RfqRegisterFull` | All 20 RFQ lines are unexpired. | Wait for expiry or prune via an RFQ fill/registration flow. |
| `35` | `MmBlacklisted` | MM is blacklisted on `mm_info`. | Aggregator admin must clear the blacklist. |
| `36` | `LiabilityUnderwater` | Liability ATA balance < encumbrance. | Stop settling winners until opposing losers settle, or top up the vault. |
| `37` | `ResultAlreadyPosted` | Event/market result PDA already exists. | Read the existing result; do not repost. |
| `38` | `ResultNotPosted` | Expected result PDA is missing. | Wait for the operator to post, or use the rollback path if eligible. |
| `39` | `OperatorNotNettingApproved` | Operator is not on the config approved list. | Aggregator admin calls `set_netting_operator_approved`. |
| `40` | `PortfolioModeMismatch` | Vault `portfolio_mode` does not allow this netting/proof instruction. | Switch mode (only when empty) or call the matching instruction set. |
| `41` | `PortfolioBookNotEmpty` | Vault or active book must be empty for this action. | Settle/compact rows, then retry. |
| `42` | `ProofSessionActive` | A proof session currently locks the book. | Finalize or abort the session first. |
| `43` | `ProofSessionMismatch` | Session snapshot/island state does not match the vault or book. | Restart from `snapshot_portfolio`. |
| `44` | `ProofLeafCapExceeded` | Leaf evaluation exceeded `island_cap_c`. | Increase the island cap or repartition the island. |
| `45` | `ProofLogHashMismatch` | Replayed delta does not match the snapshot `log_hash`. | Re-index from the snapshot sequence. |
| `46` | `ProofCoverageIncomplete` | Not every live row was covered by an island. | Add islands until `live_rows` are covered. |
| `47` | `ProofStackOverflow` | DFS stack exceeded `MAX_STACK_DEPTH` (48) or underflowed. | Emit fewer nested `SplitMarket` ops or flatten the tree. |
| `48` | `MarketNotSplittable` | Target market cannot be split with `SplitMarket`. | Emit a leaf op for that market instead. |
| `49` | `LateRollbackInsufficientBuffer` | Late rollback would push encumbrance above the liability ATA balance. | Top up the vault before the late rollback, or accept the earlier on-time rollback. |
| `50` | `BetOutsideValidSeqRange` | Live bet timestamp exceeds `max_valid_ts` for its `event_state_sequence` (or `seq` was skipped) in `EventSeqPda`. | Roll back the live ticket with `rollback_bet` before settling. |

## Reading errors in TypeScript

`spamm-aggregator-sdk` exports the mirrored enum and a decoder. Match on the numeric
code rather than on message text:

```ts
import { SpammErrorCode, parseSpammErrorCode } from 'spamm-aggregator-sdk';

try {
   await sendTransaction();
} catch (err) {
   const code = parseSpammErrorCode(err);
   if (code === SpammErrorCode.QuoteExpired) {
      // request a fresh RFQ quote
   }
}
```

`SpammErrorCode` is a numeric enum in `aggregator/sdk/ts/src/errors.ts`; use
`SpammErrorCode.ProgramPaused` and friends for readable branches.

## Common multi-error situations

- **`NoQuotesAvailable` then `SlippageExceeded`.** The first call found no usable
  quote; after requoting, the best price was still below the client's floor. Always
  rebuild `min_odds_scaled` from the returned quote.
- **`InsufficientMmLiquidity` on a winning settle.** The MM's liability ATA is below
  encumbrance because a netted winner settled before the opposing losers.
- **`ProofLogHashMismatch` during delta sync.** The prover's delta chunk did not match
  `snap_log_hash` (single-tx `apply_log_delta` reverts atomically; multi-tx `stage_log_delta`
  leaves `ActiveBookRowsPda` untouched and can be cancelled with `abort_delta_stage`). Re-run
  `snapshot_portfolio` and replay from `synced_seq`.

## Related pages

- [Instruction reference](instructions.md)
- [Limits and budgets](limits-and-budgets.md)
- [Mode 1 wire spec](mode1-wire-spec.md)
