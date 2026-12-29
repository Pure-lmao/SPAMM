import type { Address } from '@solana/kit';
import {
   ODDS_SCALE,
   productParlayOdds,
   type BetAccountData,
   type EventGameState,
   type MarketId,
   type Network,
   type ParlayBetAccountData,
} from 'spamm-aggregator-sdk';

import type { RpcClients } from './rpc';

export type PricingContext = Readonly<{
   rpc: RpcClients['rpc'];
   mmProgramId: Address;
   rfqSignerAddress: Address;
   network: Network;
}>;

export type SelectionInput = Readonly<{
   marketId: MarketId;
   side: number;
   eventStateSequence: number;
   eventGameState: EventGameState;
}>;

export type SingleBetPricingRequest = Readonly<{
   requestId: string;
   user: Address;
   betId: bigint;
   amount: bigint;
   selection: SelectionInput;
}>;

export type SingleBetQuoteDecision = Readonly<{
   /** Must be >= request.amount for a full fill. */
   maxStake: bigint;
   /** Decimal odds * ODDS_SCALE (10_000). Must be > ODDS_SCALE. */
   oddsScaled: bigint;
   offerTtlSecs?: number;
}>;

export type ParlayPricingRequest = Readonly<{
   requestId: string;
   user: Address;
   betId: bigint;
   amount: bigint;
   isNegated: boolean;
   legs: readonly SelectionInput[];
}>;

export type ParlayQuoteDecision = Readonly<{
   maxStake: bigint;
   /** Combined decimal odds * ODDS_SCALE. Must equal productParlayOdds(legOddsScaled) when !isNegated. */
   oddsScaled: bigint;
   /** Length must equal request.legs.length. All entries must be 0n when isNegated is true. */
   legOddsScaled: readonly bigint[];
   offerTtlSecs?: number;
}>;

export type CashoutSnapshotInput = Readonly<{
   eventStateSequence: number;
   eventGameState: EventGameState;
}>;

export type CashoutSinglePricingRequest = Readonly<{
   requestId: string;
   user: Address;
   origBetId: bigint;
   cashoutId: bigint;
   amount: bigint;
   minPayout: bigint;
   proportionalPayout: bigint;
   bet: BetAccountData;
   snapshot: CashoutSnapshotInput;
}>;

export type CashoutParlayPricingRequest = Readonly<{
   requestId: string;
   user: Address;
   origBetId: bigint;
   cashoutId: bigint;
   amount: bigint;
   minPayout: bigint;
   proportionalPayout: bigint;
   parlay: ParlayBetAccountData;
   snapshots: readonly CashoutSnapshotInput[];
}>;

export type CashoutQuoteDecision = Readonly<{
   /** Total payout to user (must be >= minPayout and <= proportionalPayout). */
   maxPayment: bigint;
   offerTtlSecs?: number;
}>;

/**
 * Implement this interface with your own odds feed, pricing model, and risk checks.
 * Return `null` from any method to decline quoting that request.
 */
export interface RfqPricer {
   priceSingleBet(
      req: SingleBetPricingRequest,
      ctx: PricingContext,
   ): Promise<SingleBetQuoteDecision | null>;

   priceParlay(
      req: ParlayPricingRequest,
      ctx: PricingContext,
   ): Promise<ParlayQuoteDecision | null>;

   priceCashoutSingle(
      req: CashoutSinglePricingRequest,
      ctx: PricingContext,
   ): Promise<CashoutQuoteDecision | null>;

   priceCashoutParlay(
      req: CashoutParlayPricingRequest,
      ctx: PricingContext,
   ): Promise<CashoutQuoteDecision | null>;
}

/** Converts decimal odds (e.g. 1.95) to scaled on-chain odds (19_500n). */
export function decimalToScaledOdds(decimalOdds: number): bigint {
   if (!Number.isFinite(decimalOdds) || decimalOdds <= 1) {
      return 0n;
   }
   return BigInt(Math.floor(decimalOdds * Number(ODDS_SCALE)));
}

/** Converts scaled on-chain odds (e.g. 19_500n) to decimal odds (1.95). */
export function scaledToDecimalOdds(oddsScaled: bigint): number {
   return Number(oddsScaled) / Number(ODDS_SCALE);
}

/** Applies a target overround (e.g. 1.04 for 4% vig) to fair decimal odds. */
export function applyVigToDecimalOdds(fairDecimalOdds: number, overround: number): number {
   if (fairDecimalOdds <= 1 || overround < 1) {
      return 0;
   }
   return fairDecimalOdds / overround;
}

/** Computes exact on-chain parlay product odds matching aggregator integer truncation. */
export function parlayOddsFromLegs(legOddsScaled: readonly bigint[]): bigint {
   return productParlayOdds(legOddsScaled.map((oddsScaled) => ({ oddsScaled })));
}

/** Computes a simple cashout payment given the ticket's cashed payout and current market odds. */
export function fairCashoutPayment(
   proportionalPayout: bigint,
   currentOddsScaled: bigint,
   marginBps: bigint = 0n,
): bigint {
   if (currentOddsScaled <= ODDS_SCALE) {
      return 0n;
   }
   const fair = (proportionalPayout * ODDS_SCALE) / currentOddsScaled;
   if (marginBps <= 0n) {
      return fair;
   }
   const keep = ODDS_SCALE > marginBps ? ODDS_SCALE - marginBps : 0n;
   return (fair * keep) / ODDS_SCALE;
}

/**
 * Default pricer declines all requests.
 * Replace each method with your odds source, correlation/SGP model, and inventory limits.
 */
export const defaultRfqPricer: RfqPricer = {
   async priceSingleBet(_req, _ctx) {
      // Example:
      // const oddsScaled = decimalToScaledOdds(1.95);
      // return { maxStake: req.amount, oddsScaled };
      return null;
   },

   async priceParlay(_req, _ctx) {
      // Example (standard parlay):
      // const legOddsScaled = req.legs.map(() => decimalToScaledOdds(1.91));
      // const oddsScaled = parlayOddsFromLegs(legOddsScaled);
      // return { maxStake: req.amount, oddsScaled, legOddsScaled };
      //
      // Example (negated parlay where req.isNegated === true):
      // const legOddsScaled = req.legs.map(() => 0n);
      // return { maxStake: req.amount, oddsScaled: decimalToScaledOdds(1.30), legOddsScaled };
      return null;
   },

   async priceCashoutSingle(_req, _ctx) {
      // Example:
      // const maxPayment = fairCashoutPayment(req.proportionalPayout, currentOddsScaled, 300n);
      // if (maxPayment < req.minPayout) return null;
      // return { maxPayment };
      return null;
   },

   async priceCashoutParlay(_req, _ctx) {
      return null;
   },
};
