import type { Address, Rpc, SolanaRpcApi, TransactionSigner } from "@solana/kit";
import {
   decodeProxyParlayQuoteReturnData,
   decodeProxyQuoteReturnData,
   getBoostedFillBetIx,
   getBoostedFillParlayIx,
   getBoostedFillRfqBetIx,
   getBoostedFillRfqParlayIx,
   getFillBetIx,
   getFillParlayIx,
   getFillRfqIxFromData,
   getFreebetFillBetIx,
   getFreebetFillParlayIx,
   getFreebetFillRfqBetIx,
   getFreebetFillRfqParlayIx,
   getGetParlayQuoteProxyIx,
   getGetQuoteProxyIx,
   MAX_NUMBER_OF_MMS,
   MAX_NUMBER_OF_MMS_PROXY,
   ODDS_SCALE,
   type FillParlayIxData,
   type MarketId,
   type ParlayLegSel,
   type ProxyQuoteData,
   type RfqFillIxFromQuote,
} from "spamm-aggregator-sdk";
import { FRONTEND_ADDRESS } from "../network";
import { DEFAULT_EVENT_STATE_SEQUENCE, EVENT_GAME_STATE_PG } from "./chainIds";
import { getMmListCached } from "./mmCache";
import { resolveUserTxFeePayer, signUserInstructions, simulateInstructionReturnData } from "./txPipeline";

const QUOTE_PROBE_MIN_ODDS = ODDS_SCALE + 100n;
/** Unused on-chain for quote-proxy instructions; must be > 0 for SDK validation. */
const QUOTE_PROBE_BET_ID = 1n;

function proxyQuotesToRows(quotes: readonly ProxyQuoteData[]): MmQuoteRow[] {
   return quotes
      .filter((q) => q.maxAmount > 0n && q.oddsScaled > 0n)
      .map((q) => ({
         mmProgramAddress: q.mmAddress,
         maxAmount: q.maxAmount,
         oddsScaled: q.oddsScaled,
      }))
      .sort((a, b) => (a.oddsScaled === b.oddsScaled ? 0 : a.oddsScaled > b.oddsScaled ? -1 : 1));
}

export type MmQuoteRow = Readonly<{
   mmProgramAddress: Address;
   maxAmount: bigint;
   oddsScaled: bigint;
}>;

export type QuoteFlowResult = Readonly<{
   topMms: MmQuoteRow[];
   conservativeMinOddsScaled: bigint;
   errors: string[];
}>;

function intersectAllowedMms(
   registered: readonly Address[],
   allowed: readonly Address[] | undefined,
): Address[] {
   if (allowed == null || allowed.length === 0) {
      return [...registered];
   }
   const set = new Set(allowed);
   return registered.filter((m) => set.has(m));
}

export type FreebetFillRef = Readonly<{
   issuerAuth: Address;
   freebetId: number;
}>;

export type BoostFillRef = Readonly<{
   issuerAuth: Address;
   boostId: number;
}>;

function assertOnePromo(freebet?: FreebetFillRef, boost?: BoostFillRef): void {
   if (freebet != null && boost != null) {
      throw new Error("A fill cannot use a freebet and a boost together.");
   }
}

export async function runMmQuoteFlow(params: {
   rpc: Rpc<SolanaRpcApi>;
   userAddress: Address;
   marketId: MarketId;
   side: number;
   /** Stake in USDC base units (6 decimals: multiply whole USDC by 10^6). */
   amount: bigint;
   allowedMms?: readonly Address[];
}): Promise<QuoteFlowResult> {
   const errors: string[] = [];
   const mmList = await getMmListCached(params.rpc);
   const mmPrograms = intersectAllowedMms(
      mmList.mmProgramAddresses.slice(0, MAX_NUMBER_OF_MMS_PROXY),
      params.allowedMms,
   );

   if (mmPrograms.length === 0) {
      return { topMms: [], conservativeMinOddsScaled: QUOTE_PROBE_MIN_ODDS, errors };
   }

   try {
      const quoteIx = await getGetQuoteProxyIx(
         {
            betId: QUOTE_PROBE_BET_ID,
            marketId: params.marketId,
            side: params.side,
            amount: params.amount,
            minOddsScaled: QUOTE_PROBE_MIN_ODDS,
            eventGameState: EVENT_GAME_STATE_PG,
            eventStateSequence: DEFAULT_EVENT_STATE_SEQUENCE,
         },
         params.userAddress,
         mmPrograms,
         FRONTEND_ADDRESS,
      );
      const feePayer = await resolveUserTxFeePayer(params.rpc, params.userAddress);
      const returnData = await simulateInstructionReturnData(params.rpc, quoteIx, feePayer);
      if (!returnData || returnData.length === 0) {
         return { topMms: [], conservativeMinOddsScaled: QUOTE_PROBE_MIN_ODDS, errors };
      }
      const sorted = proxyQuotesToRows(decodeProxyQuoteReturnData(returnData));
      const top = sorted.slice(0, MAX_NUMBER_OF_MMS_PROXY);
      const conservativeMinOddsScaled =
         top.length === 0
            ? QUOTE_PROBE_MIN_ODDS
            : top.reduce((m, x) => (x.oddsScaled < m ? x.oddsScaled : m), top[0]!.oddsScaled);

      return { topMms: top, conservativeMinOddsScaled, errors };
   } catch (e) {
      errors.push(e instanceof Error ? e.message : String(e));
      return { topMms: [], conservativeMinOddsScaled: QUOTE_PROBE_MIN_ODDS, errors };
   }
}

export async function buildAndSignFillBetTx(params: {
   rpc: Rpc<SolanaRpcApi>;
   walletSigner: TransactionSigner;
   userAddress: Address;
   fill: {
      betId: bigint;
      marketId: MarketId;
      side: number;
      /** USDC base units (6 decimals). */
      amount: bigint;
      minOddsScaled: bigint;
   };
   mmPrograms: readonly Address[];
   hasActiveNetting?: boolean;
   freebet?: FreebetFillRef;
   boost?: BoostFillRef;
}): Promise<Awaited<ReturnType<typeof signUserInstructions>>> {
   assertOnePromo(params.freebet, params.boost);
   const feePayer = await resolveUserTxFeePayer(params.rpc, params.walletSigner.address);
   const fillBody = {
      betId: params.fill.betId,
      marketId: params.fill.marketId,
      side: params.fill.side,
      amount: params.fill.amount,
      minOddsScaled: params.fill.minOddsScaled,
      eventStateSequence: DEFAULT_EVENT_STATE_SEQUENCE,
      eventGameState: EVENT_GAME_STATE_PG,
   };
   const mmPrograms = params.mmPrograms.slice(0, MAX_NUMBER_OF_MMS);
   const ix =
      params.freebet != null
         ? await getFreebetFillBetIx(
              fillBody,
              feePayer,
              params.userAddress,
              params.freebet.issuerAuth,
              params.freebet.freebetId,
              mmPrograms,
              params.hasActiveNetting ?? false,
              FRONTEND_ADDRESS,
           )
         : params.boost != null
           ? await getBoostedFillBetIx(
                fillBody,
                feePayer,
                params.userAddress,
                params.boost.issuerAuth,
                params.boost.boostId,
                mmPrograms,
                params.hasActiveNetting ?? false,
                FRONTEND_ADDRESS,
             )
           : await getFillBetIx(
                fillBody,
                feePayer,
                params.userAddress,
                mmPrograms,
                params.hasActiveNetting ?? false,
                FRONTEND_ADDRESS,
             );
   return signUserInstructions(params.rpc, {
      walletSigner: params.walletSigner,
      feePayer,
      instructions: [ix],
   });
}

export async function runMmParlayQuoteFlow(params: {
   rpc: Rpc<SolanaRpcApi>;
   userAddress: Address;
   legs: readonly ParlayLegSel[];
   amount: bigint;
   allowedMms?: readonly Address[];
}): Promise<QuoteFlowResult & { bestMm: MmQuoteRow | null }> {
   const errors: string[] = [];
   const mmList = await getMmListCached(params.rpc);
   const mmPrograms = intersectAllowedMms(
      mmList.mmProgramAddresses.slice(0, MAX_NUMBER_OF_MMS_PROXY),
      params.allowedMms,
   );

   if (mmPrograms.length === 0) {
      return { topMms: [], conservativeMinOddsScaled: QUOTE_PROBE_MIN_ODDS, errors, bestMm: null };
   }

   try {
      const quoteIx = await getGetParlayQuoteProxyIx(
         {
            betId: QUOTE_PROBE_BET_ID,
            amount: params.amount,
            minOddsScaled: QUOTE_PROBE_MIN_ODDS,
            numLegs: params.legs.length,
            legs: [...params.legs],
         },
         params.userAddress,
         mmPrograms,
         FRONTEND_ADDRESS,
      );
      const feePayer = await resolveUserTxFeePayer(params.rpc, params.userAddress);
      const returnData = await simulateInstructionReturnData(params.rpc, quoteIx, feePayer);
      if (!returnData || returnData.length === 0) {
         return { topMms: [], conservativeMinOddsScaled: QUOTE_PROBE_MIN_ODDS, errors, bestMm: null };
      }
      const sorted = proxyQuotesToRows(decodeProxyParlayQuoteReturnData(returnData));
      const best = sorted[0] ?? null;
      const conservativeMinOddsScaled =
         best === null
            ? QUOTE_PROBE_MIN_ODDS
            : sorted.reduce((m, x) => (x.oddsScaled < m ? x.oddsScaled : m), best.oddsScaled);

      return {
         topMms: sorted.slice(0, MAX_NUMBER_OF_MMS_PROXY),
         conservativeMinOddsScaled,
         errors,
         bestMm: best,
      };
   } catch (e) {
      errors.push(e instanceof Error ? e.message : String(e));
      return { topMms: [], conservativeMinOddsScaled: QUOTE_PROBE_MIN_ODDS, errors, bestMm: null };
   }
}

export async function buildAndSignFillParlayTx(params: {
   rpc: Rpc<SolanaRpcApi>;
   walletSigner: TransactionSigner;
   userAddress: Address;
   fill: FillParlayIxData;
   mmProgram: Address;
   freebet?: FreebetFillRef;
   boost?: BoostFillRef;
}): Promise<Awaited<ReturnType<typeof signUserInstructions>>> {
   assertOnePromo(params.freebet, params.boost);
   const feePayer = await resolveUserTxFeePayer(params.rpc, params.walletSigner.address);
   const ix =
      params.freebet != null
         ? await getFreebetFillParlayIx(
              params.fill,
              feePayer,
              params.userAddress,
              params.freebet.issuerAuth,
              params.freebet.freebetId,
              params.mmProgram,
              FRONTEND_ADDRESS,
           )
         : params.boost != null
           ? await getBoostedFillParlayIx(
                params.fill,
                feePayer,
                params.userAddress,
                params.boost.issuerAuth,
                params.boost.boostId,
                params.mmProgram,
                FRONTEND_ADDRESS,
             )
           : await getFillParlayIx(params.fill, feePayer, params.userAddress, params.mmProgram, FRONTEND_ADDRESS);
   return signUserInstructions(params.rpc, {
      walletSigner: params.walletSigner,
      feePayer,
      instructions: [ix],
   });
}

export async function buildAndSignFillRfqTx(params: {
   rpc: Rpc<SolanaRpcApi>;
   walletSigner: TransactionSigner;
   userAddress: Address;
   fill: RfqFillIxFromQuote;
   freebet?: FreebetFillRef;
   boost?: BoostFillRef;
}): Promise<Awaited<ReturnType<typeof signUserInstructions>>> {
   assertOnePromo(params.freebet, params.boost);
   const feePayer = await resolveUserTxFeePayer(params.rpc, params.walletSigner.address);
   let ix;
   if (params.freebet != null && params.fill.kind === "fillRfqBet") {
      ix = await getFreebetFillRfqBetIx(
         params.fill.data,
         feePayer,
         params.userAddress,
         params.freebet.issuerAuth,
         params.freebet.freebetId,
         params.fill.mmProgram,
         false,
         FRONTEND_ADDRESS,
      );
   } else if (params.freebet != null && params.fill.kind === "fillRfqParlay") {
      ix = await getFreebetFillRfqParlayIx(
         params.fill.data,
         feePayer,
         params.userAddress,
         params.freebet.issuerAuth,
         params.freebet.freebetId,
         params.fill.mmProgram,
         FRONTEND_ADDRESS,
      );
   } else if (params.boost != null && params.fill.kind === "fillRfqBet") {
      ix = await getBoostedFillRfqBetIx(
         params.fill.data,
         feePayer,
         params.userAddress,
         params.boost.issuerAuth,
         params.boost.boostId,
         params.fill.mmProgram,
         false,
         FRONTEND_ADDRESS,
      );
   } else if (params.boost != null && params.fill.kind === "fillRfqParlay") {
      ix = await getBoostedFillRfqParlayIx(
         params.fill.data,
         feePayer,
         params.userAddress,
         params.boost.issuerAuth,
         params.boost.boostId,
         params.fill.mmProgram,
         FRONTEND_ADDRESS,
      );
   } else {
      ix = await getFillRfqIxFromData(params.fill, feePayer, params.userAddress, false, FRONTEND_ADDRESS);
   }
   return signUserInstructions(params.rpc, {
      walletSigner: params.walletSigner,
      feePayer,
      instructions: [ix],
   });
}
