# TypeScript SDK reference

`aggregator/sdk/ts` publishes **`spamm-aggregator-sdk`**, built on `@solana/kit` (peer
range `^8.2.0`). It is the supported client library for dashboards, bots, and market
maker backends. It never imports `@solana/web3.js`.

```bash
bun add spamm-aggregator-sdk @solana/kit
```

```ts
import {
   AGGREGATOR_PROGRAM_ID,
   getConfigPda,
   getFillBetIx,
   getBetData,
} from 'spamm-aggregator-sdk';
```

The package re-exports every module from `src/index.ts`:
`constants`, `network`, `display`, `errors`, `helpers`, `instructions`, `types`, `codex`,
`validate`, `readers`, `rfq_api`, and `rfq`.

## Networks

`Network` is `'mainnet' | 'devnet' | 'staging'`; `DEFAULT_NETWORK` is `'mainnet'`.
Every PDA helper, reader, and instruction builder takes an optional trailing
`networkOrProgramId?: NetworkOrProgramId` (`Network | Address`) — omit it for the default,
pass a `Network` to pick a deployment, or pass a program id to override it outright.

| Network | RPC cluster | Default RPC | Program id | RFQ domain |
| --- | --- | --- | --- | --- |
| `mainnet` | `mainnet-beta` | `https://api.mainnet-beta.solana.com` | `yanoV1…DU7k` | `1` |
| `devnet` | `devnet` | `https://api.devnet.solana.com` | `yanoV1…DU7k` | `2` |
| `staging` | `devnet` | `https://api.devnet.solana.com` | `yanoSt…kzXo3` | `2` |

```ts
import {
   getFillBetIx,
   getNetworkConfig,
   getRfqNetworkDomain,
   parseNetwork,
} from 'spamm-aggregator-sdk';

const network = parseNetwork(process.env.SPAMM_NETWORK); // 'mainnet' | 'devnet' | 'staging'
const cfg = getNetworkConfig(network); // rpcCluster, defaultRpcUrl, PDAs, rfqNetworkDomain
const domain = getRfqNetworkDomain(network);

const ix = await getFillBetIx(fill, feepayer, user, mmPrograms, hasActiveNetting, undefined, network);
```

`staging` runs on devnet RPCs with the staging program id and baked `config` / `mm_list`
PDAs (`254` bumps); its RFQ messages use the devnet domain.
`RFQ_NETWORK_DOMAIN` defaults to `1` (`mainnet`); use `getRfqNetworkDomain(network)` for `devnet` / `staging`.

## Constants

| Export | Value / meaning |
| --- | --- |
| `AGGREGATOR_PROGRAM_ID` | `yanoV1SiWVpRFErBBGZiYp6LeRPM1X4CrfFKQZ1DU7k` |
| `STAGING_AGGREGATOR_PROGRAM_ID` | `yanoStmikzCUsSNt5womtptWKsGTu2Cf6H1tugkzXo3` |
| `CONFIG_PDA`, `CONFIG_PDA_BUMP` | `DSTzg…UbL1A`, `253` |
| `STAGING_CONFIG_PDA`, `STAGING_CONFIG_PDA_BUMP` | `6wDnN…f5r7`, `254` |
| `MM_LIST_PDA`, `MM_LIST_BUMP` | `4AtCJ…Eiv1V`, `255` |
| `STAGING_MM_LIST_PDA`, `STAGING_MM_LIST_BUMP` | `C151Z…jHbR`, `254` |
| `ODDS_SCALE` | `10_000n` |
| `MAX_NUMBER_OF_MMS` | `5` |
| `MAX_NUMBER_OF_MMS_PROXY` | `20` |
| `MAX_PARLAY_LEGS` | `20` |
| `MAX_RFQ_PARLAY_LEGS` | `40` |
| `MAX_PROMO_ALLOWED_MMS` | `10` |
| `MAX_PROMO_ALLOWED_OPERATORS` | `5` |
| `RFQ_NETWORK_DOMAIN` | `1` (mainnet default; use `getRfqNetworkDomain(network)` for devnet/staging) |
| `RFQ_BET_MESSAGE_KIND` … `RFQ_CASHOUT_PARLAY_MESSAGE_KIND` | `1` … `4` |
| `DEFAULT_LIVE_CASHOUT_DELAY` | `30` (client default, **not** a Rust constant) |
| `MAX_LIVE_CASHOUT_DELAY` | `3600` |
| `DEFAULT_LIVE_ROLLBACK_BUCKET_SECS` | `300` |
| `MAX_LIVE_ROLLBACK_BUCKET_SECS` | `3600` |
| `RESULT_PDA_HOLD_OPEN_SECS` | `72 × 3600` |
| `MAX_APPROVED_NETTING_OPERATORS` | `32` |

> `DEFAULT_LIVE_CASHOUT_DELAY = 30` exists only in the TypeScript SDK. The Rust
> `constants.rs` defines the `MAX_LIVE_CASHOUT_DELAY` bound but no default; the value
> stored in `ConfigPda` is whatever the authority set. Read it from chain instead of
> assuming 30 seconds.

## PDA helpers

All helpers are async and return `[Address, bump]`:

```ts
getConfigPda()
getMmListPda()
getMmConfigPda(mmProgramId)
getMmEncumbrancePda(mmProgramId, mint)
getNettingPda(mmProgramId, eventId, period, operator, mint)
getEventStatePda(mmProgramId, eventId)
getMmMarketDataPda(mmProgramId, marketId)
getBetPda(user, betId)
getParlayBetPda(user, betId)
getCashoutPda(mmProgramId, cashoutId)
getCashoutParlayPda(mmProgramId, cashoutId)
getCashoutEscrowPda(owner, origBetId, isParlay)
getEventResultPda(operator, eventId, period)
getEventSeqPda(operator, eventId)
getParlayLiveEventSeqPdas(legs, earlyLossLegIdx?)
getMarketResultPda(operator, eventId, player, mkt, period)
getResultPdaForMarket(marketId)
getActiveBookRowsPda(mmProgramId, mint)
getActiveBookLegsPda(mmProgramId, mint)
getProofSessionPda(mmProgramId, mint)
getDeltaStagePda(mmProgramId, mint)
getMmInfoPda(mmProgramId)
getFreebetIssuerPda(auth)
getFreebetPda(auth, mint, freebetId)
getBoostPda(auth, mint, boostId)
getAta(owner, mint, tokenProgram?, ataProgram?)
```

`getResultPdaForMarket(marketId)` chooses `EventResultPda` for score-derived markets
and `MarketResultPda` for props and non-score markets. Use it rather than branching by
hand.

Wire helpers:

```ts
encodeEventIdWire(eventId)      // 11 bytes
encodeBetIdLe(betId)            // 8 bytes
encodeFreebetIdLe(freebetId)    // 4 bytes
marketIdPdaSeeds(marketId)      // [body, operator, mint] seed buffers
```

## Instruction builders

Every builder is `async` and returns a `@solana/kit` `Instruction`. The naming
convention is `get<InstructionName>Ix`.

### Fills

```ts
getFillBetIx(fill, feepayer, user, mmPrograms, hasActiveNetting, frontend?)
getFillParlayIx(fill, feepayer, user, mmProgram, frontend?, hasActiveNetting?)
getFillRfqBetIx(fill, feepayer, user, mmProgram, hasActiveNetting, frontend?)
getFillRfqParlayIx(fill, feepayer, user, mmProgram, frontend?, hasActiveNetting?)
getFreebetFillBetIx(...)
getFreebetFillParlayIx(...)
getFreebetFillRfqBetIx(...)
getFreebetFillRfqParlayIx(...)
getBoostedFillBetIx(...)
getBoostedFillParlayIx(...)
getBoostedFillRfqBetIx(...)
getBoostedFillRfqParlayIx(...)
```

`hasActiveNetting` selects between the real Mode 0 netting PDA and the system-program
placeholder. For Mode 1 vaults pass `false`; Mode 1 fills carry no netting account.
The builders derive the ticket PDA, ATAs, config, and MM config accounts themselves.

### Cashout and settlement

```ts
getFillCashoutIx(fill, feepayer, bet, marketId, fillingMm, mmPrograms, frontend?)
getFillParlayCashoutIx(fill, feepayer, parlay, marketIds, fillingMm, frontend?)
getFillRfqCashoutIx(...)
getFillRfqParlayCashoutIx(...)
getClaimCashoutEscrowIx(feepayer, escrow, ticket, mint)
getRevertCashoutIx(...)
getSettleBetIx(signer, betPda, bet)
getSettleParlayIx(signer, betPda, parlay, earlyLossLegIdx?)
getSettleCashoutIx(...)
getSettleCashoutParlayIx(...)
getSettleFreebetIx(...)
getSettleFreebetParlayIx(...)
getSettleBoostedBetIx(...)
getSettleBoostedParlayIx(...)
```

`getSettleBetIx` rejects `CashedOut` tickets and directs freebet/boost tickets to the
promo-specific builder.

### Quote proxies

```ts
getGetQuoteProxyIx(quote, user, mmPrograms, frontend?, networkOrProgramId?)
getGetMarketQuotesProxyIx(quote, user, mmPrograms, frontend?, networkOrProgramId?)
getGetParlayQuoteProxyIx(quote, user, mmPrograms, frontend?, networkOrProgramId?)
getGetCashoutQuoteProxyIx(quote, user, marketId, mmPrograms, frontend?, networkOrProgramId?)
getGetParlayCashoutQuoteProxyIx(quote, user, origLegs, mmPrograms, frontend?, networkOrProgramId?)
```

These are simulation helpers. Quote-only calls allow up to 20 MMs.

### MM CPI builders

For market maker programs written in TypeScript:

```ts
getMmGetQuoteIx(...)
getMmGetQuoteParlayIx(...)
getMmGetCashoutQuoteIx(...)
getMmFillCashoutQuoteIx(...)
getMmGetCashoutQuoteParlayIx(...)
getMmFillCashoutParlayQuoteIx(...)
```

### Admin, grading, netting, portfolio, promo

`getInitProgramIx`, `getChangeConfigStatusIx`, `getRegisterMmIx`,
`getInitMmMintVaultIx`, `getCloseMmMintVaultIx`, `getDeregisterMmIx`,
`getSetMmBlacklistIx`, `getSetLiveCashoutDelayIx`,
`getSetLiveRollbackBucketSecsIx`, `getTransferAuthorityIx`, `getWithdrawFromLiabilityAccountIx`,
`getPostEventResultIx`, `getPostMarketResultIx`, `getPostEventSeqIx`,
`getRollbackBetIx`, `getApplyResultsToParlayIx`, `getCloseOldResultIx`,
`getCreateNettingAccountIx`, `getCloseNettingAccountIx`,
`getCrankLiveNettingIx`, `getSetNettingRouteFreezeIx`,
`getSetNettingOperatorApprovedIx`, `getSetVaultPortfolioModeIx`,
`getMigrateBetMode0ToMode1Ix`, `getMigrateBetMode1ToMode0Ix`,
`getMigrateParlayMode0ToMode1Ix`, `getMigrateParlayMode1ToMode0Ix`,
`getGrowActiveBookIx`, `getCompactActiveBookIx`, `getCloseActiveBookIx`,
`getGrowMode1LogBufIx`, `getSnapshotPortfolioIx`, `getApplyLogDeltaIx`,
`getStageLogDeltaIx`, `getCommitStagedDeltasIx`, `getAbortDeltaStageIx`,
`getStartProofSessionIx`, `getStartIslandIx`, `getStepVerifyTreeIx`,
`getCarryCleanIslandsIx`, `getCacheLastIslandIx`,
`getFinalizeProofSessionIx`, `getAbortProofSessionIx`,
`getGrowProofSessionIx`, `getCloseProofSessionIx`,
`getInitFreebetIssuerIx`, `getRemoveFreebetIssuerIx`,
`getCreatePromoIssuerAtaIx`, `getClosePromoIssuerAtaIx`,
`getWithdrawFreebetFundsIx`, `getIssueFreebetIx`, `getRevokeFreebetIx`,
`getIssueBoostIx`, `getRevokeBoostIx`.

There is also a generic `getInstructionIx(input: AggregatorInstructionInput)` for
serializing an instruction from a tagged description.

## Account readers

Readers accept a `@solana/kit` `Rpc<SolanaRpcApi>`:

```ts
getAggregatorConfigData(rpc)
getMmListData(rpc)
getMmInfoData(rpc, mmProgramId)
getMmEncumbranceData(rpc, mmProgramId, mint)
getBetData(rpc, { user, betId })
getParlayData(rpc, { user, betId })
getBetsData(rpc, ...)
getParlaysData(rpc, ...)
getCashoutData(rpc, ...)
getCashoutParlayData(rpc, ...)
getCashoutEscrowData(rpc, ...)
getCashoutsData(rpc, ...)
getCashoutEscrowsData(rpc, ...)
getNettingAccountData(rpc, ...)
getEventStateData(rpc, ...)
getEventResultData(rpc, ...)
getMarketResultData(rpc, ...)
getActiveBookRowsData(rpc, ...)
getActiveBookLegsData(rpc, ...)
getProofSessionData(rpc, ...)
getFreebetIssuerData(rpc, ...)
getFreebetData(rpc, ...)
getFreebetsData(rpc, ...)
getBoostData(rpc, ...)
getBoostsData(rpc, ...)
getTokenAccountBalance(rpc, account)
getWalletUsdcTokenBalance(rpc, owner, mint)
getMmLiabilityAtaBalance(rpc, mmProgramId, mint)
getMmTokenAtaBalance(rpc, mmProgramId, mint)
getAndDecodeAccountData(rpc, address)
```

`getAndDecodeAccountData` returns a discriminated union with
`kind`/`data` fields; it is the simplest way to render an arbitrary account in a
debugger.

## RFQ helpers

```ts
import {
   encodeRfqBetMessageBytes,
   encodeRfqParlayMessageBytes,
   encodeRfqCashoutMessageBytes,
   encodeRfqCashoutParlayMessageBytes,
   signRfqBetQuote,
   signRfqParlayQuote,
   signRfqCashoutQuote,
   signRfqCashoutParlayQuote,
   verifyEd25519SignatureForAddress,
   verifyRfqCashoutQuote,
   verifyRfqCashoutParlayQuote,
   encodeRfqSignatureBase64,
   decodeRfqSignatureBase64,
   newRfqMakerSalt,
   productParlayOdds,
   marketIdFromJson,
   marketIdToJson,
   encodeMmHelloAuthMessage,
   signMmHelloAuth,
   RFQ_MM_WS_PATH,
   RFQ_COLLECT_TIMEOUT_MS,
   MM_HELLO_AUTH_DOMAIN,
   MM_HELLO_AUTH_MAX_AGE_SECS,
} from 'spamm-aggregator-sdk';
```

`marketIdFromJson` / `marketIdToJson` convert between the 86-byte wire form and the
API JSON shape (`eventId: { event, league, sport }`, `player`, `mkt`, `period`,
`operator`, `mint`).

`RFQ_COLLECT_TIMEOUT_MS = 2000`, `RFQ_MM_WS_PATH = '/ws/mm'`,
`MM_HELLO_AUTH_DOMAIN = 'spamm.rfq.mm.hello.v1'`,
`MM_HELLO_AUTH_MAX_AGE_SECS = 60`.

## Display and validation

`display.ts` formats odds (`formatOdds`), scores, and event phase labels.
`validate.ts` contains the runtime guards used inside builders: `validateEventId`,
`validateMarketId`, `validateU8`, `validatePositiveU64`, `validateFillBetIxData`,
`validateFillRfqBetIxData`, `validateFillParlayIxData`,
`validateFillParlayCashoutIxData`, and related helpers. Builders throw `RangeError`
before serializing invalid input.

## Minimal read example

```ts
import { createSolanaRpc, address } from '@solana/kit';
import {
   getAggregatorConfigData,
   getBetData,
   getMmEncumbranceData,
   getConfigPda,
} from 'spamm-aggregator-sdk';

const rpc = createSolanaRpc('https://api.devnet.solana.com');
const [configPda] = await getConfigPda();
const config = await getAggregatorConfigData(rpc);

console.log('paused:', config.status === 0);
console.log('live cashout delay:', config.liveCashoutDelay);

const bet = await getBetData(rpc, {
   user: address('...'),
   betId: 42n,
});
console.log('result:', bet.result, 'payout:', bet.payout);
```

## Related pages

- [RFQ signing spec](rfq-signing-spec.md)
- [Accounts](accounts.md)
- [Frontend first bet tutorial](../tutorials/frontend-first-bet.md)
