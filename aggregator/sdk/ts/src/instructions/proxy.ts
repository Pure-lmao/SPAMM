import {
   type Address,
   AccountRole,
   type Instruction
} from '@solana/kit';
import {
   MAX_NUMBER_OF_MMS_PROXY,
   MAX_PARLAY_LEGS,
   SYSTEM_PROGRAM_ID,
   CLOCK_ID,
} from '../constants';
import { resolveAggregatorProgramId, type NetworkOrProgramId } from '../network';
import {
   getBetPda,
   getEventStatePda,
   getMmConfigPda,
   getMmMarketDataPda,
   getParlayBetPda,
   maxProxyMmsForMarketQuotes,
   numSidesForMkt,
} from '../helpers/index';
import {
   type FillBetIxData,
   type FillCashoutIxData,
   type FillParlayCashoutIxData,
   type FillParlayIxData,
   type MarketId,
} from '../types';
import {
   validateFillBetIxData,
   validateFillCashoutIxData,
   validateFillParlayCashoutIxData,
   validateFillParlayIxData,
   validateMarketId,
} from '../validate';

import {
   encodeAggregatorInstructionData,
   frontendMeta,
   ro,
   type FrontendAccount,
} from './shared';


export async function getGetCashoutQuoteProxyIx(
   quote: FillCashoutIxData,
   user: Address,
   marketId: MarketId,
   mmPrograms: readonly Address[],
   frontend: FrontendAccount = { address: SYSTEM_PROGRAM_ID },
   networkOrProgramId?: NetworkOrProgramId,
): Promise<Instruction> {
   validateFillCashoutIxData(quote, 'quote');
   validateMarketId(marketId, 'marketId');
   if (mmPrograms.length === 0 || mmPrograms.length > MAX_NUMBER_OF_MMS_PROXY) {
      throw new RangeError(`mmPrograms.length must be in [1, ${MAX_NUMBER_OF_MMS_PROXY}]`);
   }
   const programAddress = resolveAggregatorProgramId(networkOrProgramId);
   const [originalBetPda] = await getBetPda(user, quote.origBetId, programAddress);
   const perMarketMakerAccounts: { address: Address; role: AccountRole }[] = [];
   for (const mmProgram of mmPrograms) {
      const [mmConfigPda] = await getMmConfigPda(mmProgram);
      const [eventStatePda] = await getEventStatePda(mmProgram, marketId.eventId);
      const [marketDataPda] = await getMmMarketDataPda(mmProgram, marketId);
      perMarketMakerAccounts.push(
         ro(mmProgram),
         ro(mmConfigPda),
         ro(eventStatePda),
         ro(marketDataPda),
      );
   }
   return {
      programAddress,
      accounts: [ro(user), frontendMeta(frontend), ro(CLOCK_ID), ro(SYSTEM_PROGRAM_ID), ro(originalBetPda), ...perMarketMakerAccounts],
      data: encodeAggregatorInstructionData({ kind: 'getCashoutQuoteProxy', data: quote }),
   };
}

/**
 * **`get_parlay_cashout_quote_proxy`** — soft-fail parlay cashout quote auction.
 */
export async function getGetParlayCashoutQuoteProxyIx(
   quote: FillParlayCashoutIxData,
   user: Address,
   origLegs: readonly { marketId: MarketId }[],
   mmPrograms: readonly Address[],
   frontend: FrontendAccount = { address: SYSTEM_PROGRAM_ID },
   networkOrProgramId?: NetworkOrProgramId,
): Promise<Instruction> {
   validateFillParlayCashoutIxData(quote, 'quote');
   if (origLegs.length !== quote.numLegs) {
      throw new RangeError('origLegs.length must equal quote.numLegs');
   }
   if (mmPrograms.length === 0 || mmPrograms.length > MAX_NUMBER_OF_MMS_PROXY) {
      throw new RangeError(`mmPrograms.length must be in [1, ${MAX_NUMBER_OF_MMS_PROXY}]`);
   }
   const programAddress = resolveAggregatorProgramId(networkOrProgramId);
   const [originalParlayPda] = await getParlayBetPda(user, quote.origBetId, programAddress);
   const perMarketMakerAccounts: { address: Address; role: AccountRole }[] = [];
   for (const mmProgram of mmPrograms) {
      const [mmConfigPda] = await getMmConfigPda(mmProgram);
      perMarketMakerAccounts.push(ro(mmProgram), ro(mmConfigPda));
      for (const leg of origLegs) {
         const [marketDataPda] = await getMmMarketDataPda(mmProgram, leg.marketId);
         const [eventStatePda] = await getEventStatePda(mmProgram, leg.marketId.eventId);
         perMarketMakerAccounts.push(ro(marketDataPda), ro(eventStatePda));
      }
   }
   return {
      programAddress,
      accounts: [ro(user), frontendMeta(frontend), ro(CLOCK_ID), ro(SYSTEM_PROGRAM_ID), ro(originalParlayPda), ...perMarketMakerAccounts],
      data: encodeAggregatorInstructionData({ kind: 'getParlayCashoutQuoteProxy', data: quote }),
   };
}

/**
 * **`settle_bet`** for a cashout ticket — same discriminator as {@link getSettleBetIx}.
 * Payout lands in the filling MM **liability ATA**; escrow is `["cashout_escrow", origOwner, origBetId, 0]`;
 * `dest_encumbrance` is the filling MM encumbrance PDA.
 */

export async function getGetQuoteProxyIx(
   quote: FillBetIxData,
   user: Address,
   mmPrograms: readonly Address[],
   frontend: FrontendAccount = { address: SYSTEM_PROGRAM_ID },
   networkOrProgramId?: NetworkOrProgramId,
): Promise<Instruction> {
   validateFillBetIxData(quote, 'quote');
   if (mmPrograms.length === 0 || mmPrograms.length > MAX_NUMBER_OF_MMS_PROXY) {
      throw new RangeError(`mmPrograms.length must be in [1, ${MAX_NUMBER_OF_MMS_PROXY}]`);
   }
   const programAddress = resolveAggregatorProgramId(networkOrProgramId);
   const perMarketMakerAccounts: { address: Address; role: AccountRole }[] = [];
   for (const mmProgram of mmPrograms) {
      const [mmConfigPda] = await getMmConfigPda(mmProgram);
      const [eventStatePda] = await getEventStatePda(mmProgram, quote.marketId.eventId);
      const [marketDataPda] = await getMmMarketDataPda(mmProgram, quote.marketId);
      perMarketMakerAccounts.push(
         ro(mmProgram),
         ro(mmConfigPda),
         ro(eventStatePda),
         ro(marketDataPda),
      );
   }
   return {
      programAddress,
      accounts: [ro(user), frontendMeta(frontend), ro(CLOCK_ID), ro(SYSTEM_PROGRAM_ID),
         ...perMarketMakerAccounts],
      data: encodeAggregatorInstructionData({
         kind: 'getQuoteProxy',
         data: quote,
      }),
   };
}

/**
 * **`get_market_quotes_proxy`** — CPI each MM `get_quote` for every side in the market; return packed quotes via transaction return data.
 *
 * **Rust:** `get_market_quotes_proxy::get_market_quotes_proxy` (`GET_MARKET_QUOTES_PROXY_IX_DISCRIMINATOR` = 202). Body matches `fill_bet` (`bet_id` / `side` unused). Return data is odds-only per side (`decodeMarketQuotesProxyReturnData` in `codex.ts`). `N` ≤ `min(20, maxProxyMmsForMarketQuotes(numSidesForMkt(mkt)))`.
 *
 * @param quote - Same fields as {@link getFillBetIx} / {@link FillBetIxData}.
 * @param user - User pubkey for MM CPI (readonly).
 * @param mmPrograms - MM program ids to query; count must fit return-data cap for the market's side count.
 */
export async function getGetMarketQuotesProxyIx(
   quote: FillBetIxData,
   user: Address,
   mmPrograms: readonly Address[],
   frontend: FrontendAccount = { address: SYSTEM_PROGRAM_ID },
   networkOrProgramId?: NetworkOrProgramId,
): Promise<Instruction> {
   validateFillBetIxData(quote, 'quote');
   const numSides = numSidesForMkt(quote.marketId.mkt);
   if (numSides === undefined) {
      throw new RangeError(`unsupported mkt ${quote.marketId.mkt} for market quotes`);
   }
   const maxMms = Math.min(MAX_NUMBER_OF_MMS_PROXY, maxProxyMmsForMarketQuotes(numSides));
   if (mmPrograms.length === 0 || mmPrograms.length > maxMms) {
      throw new RangeError(
         `mmPrograms.length must be in [1, ${maxMms}] for ${numSides}-side market (mkt=${quote.marketId.mkt})`,
      );
   }
   const programAddress = resolveAggregatorProgramId(networkOrProgramId);
   const perMarketMakerAccounts: { address: Address; role: AccountRole }[] = [];
   for (const mmProgram of mmPrograms) {
      const [mmConfigPda] = await getMmConfigPda(mmProgram);
      const [eventStatePda] = await getEventStatePda(mmProgram, quote.marketId.eventId);
      const [marketDataPda] = await getMmMarketDataPda(mmProgram, quote.marketId);
      perMarketMakerAccounts.push(
         ro(mmProgram),
         ro(mmConfigPda),
         ro(eventStatePda),
         ro(marketDataPda),
      );
   }
   return {
      programAddress,
      accounts: [ro(user), frontendMeta(frontend), ro(CLOCK_ID), ro(SYSTEM_PROGRAM_ID),
         ...perMarketMakerAccounts],
      data: encodeAggregatorInstructionData({
         kind: 'getMarketQuotesProxy',
         data: quote,
      }),
   };
}

/**
 * **`get_parlay_quote_proxy`** — CPI each MM `get_quote_parlay`, return `ProxyParlayQuoteData[]` via transaction return data.
 *
 * **Rust:** `get_parlay_quote_proxy::get_parlay_quote_proxy` (`GET_PARLAY_QUOTE_PROXY_IX_DISCRIMINATOR` = 201). Body matches `fill_parlay` (`FillParlayIxData`; `bet_id` unused). Per MM: `3 + 2 × num_legs` accounts.
 *
 * @param quote - Same fields as {@link getFillParlayIx} / {@link FillParlayIxData}.
 * @param user - User pubkey for MM CPI (readonly).
 * @param mmPrograms - MM program ids to query (1..={@link MAX_NUMBER_OF_MMS_PROXY}).
 */
export async function getGetParlayQuoteProxyIx(
   quote: FillParlayIxData,
   user: Address,
   mmPrograms: readonly Address[],
   frontend: FrontendAccount = { address: SYSTEM_PROGRAM_ID },
   networkOrProgramId?: NetworkOrProgramId,
): Promise<Instruction> {
   validateFillParlayIxData(quote, 'quote');
   if (mmPrograms.length === 0 || mmPrograms.length > MAX_NUMBER_OF_MMS_PROXY) {
      throw new RangeError(`mmPrograms.length must be in [1, ${MAX_NUMBER_OF_MMS_PROXY}]`);
   }
   if (quote.numLegs < 2 || quote.numLegs > MAX_PARLAY_LEGS) {
      throw new RangeError(`quote.numLegs must be in [2, ${MAX_PARLAY_LEGS}]`);
   }
   const programAddress = resolveAggregatorProgramId(networkOrProgramId);
   const perMarketMakerAccounts: { address: Address; role: AccountRole }[] = [];
   for (const mmProgram of mmPrograms) {
      const [mmConfigPda] = await getMmConfigPda(mmProgram);
      perMarketMakerAccounts.push(ro(mmProgram), ro(mmConfigPda));
      for (let legIdx = 0; legIdx < quote.numLegs; legIdx++) {
         const leg = quote.legs[legIdx]!;
         const [marketDataPda] = await getMmMarketDataPda(mmProgram, leg.marketId);
         const [eventStatePda] = await getEventStatePda(mmProgram, leg.marketId.eventId);
         perMarketMakerAccounts.push(ro(marketDataPda), ro(eventStatePda));
      }
   }
   return {
      programAddress,
      accounts: [ro(user), frontendMeta(frontend), ro(CLOCK_ID), ro(SYSTEM_PROGRAM_ID),
         ...perMarketMakerAccounts],
      data: encodeAggregatorInstructionData({
         kind: 'getParlayQuoteProxy',
         data: quote,
      }),
   };
}

/**
 * **`fill_parlay`** — CPI MM `get_quote_parlay` / `fill_parlay_quote`, open parlay bet PDA + ATA (no netting; **exactly one** MM).
 *
 * **Rust:** `aggregator::instructions::fill_parlay::process` (`FILL_PARLAY_IX_DISCRIMINATOR` = 11). Header is `bet_id`, `amount`, `min_odds_scaled`, `num_legs` then [`ParlayLegSel`] × `num_legs` (not the `fill_bet` layout). Bet PDA seeds are **`["parlay", user, bet_id]`**. Per MM: program, config, encumbrance, liability ATA, MM token ATA, then `(market_data, event_state)` × `num_legs`.
 *
 * @param fill - **TS:** {@link FillParlayIxData}. **Rust:** `FillParlayIxData` after router discriminator.
 * @param feepayer - **TS:** `Address` — writable signer paying rent. **Rust:** `feepayer` (writable signer).
 * @param user - **TS:** `Address` — bet owner (readonly signer). **Rust:** `user` (readonly signer).
 * @param mmProgram - **TS:** `mmProgram`. **Rust:** `6 + 2 * num_legs` accounts for MM.
 */
