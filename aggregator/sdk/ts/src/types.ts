import type { Address, ReadonlyUint8Array } from '@solana/kit';

/**
 * Odds fields (`oddsScaled`, `minOddsScaled`, `maxOddsScaled`, leg odds, …) use `bigint` in
 * TypeScript to distinguish scaled on-chain integers from decimal odds in UI math. Wire encoding
 * for these values remains `u32` (see `ODDS_SCALE` in `constants.ts`).
 */

import {
   ADDRESS_LEN,
   FIXED_GRID_CELLS,
   MAX_1D_CELLS,
   MAX_1D_CUTS,
   MAX_2D_MARGIN_CUTS,
   MAX_2D_TOTAL_CUTS,
   MAX_APPROVED_NETTING_OPERATORS,
   MAX_BOOK_OPERATORS,
   MAX_FRAME_DROPS,
   MAX_ISLAND_ROWS,
   MAX_NUMBER_OF_MMS,
   MAX_PARLAY_LEGS,
   MAX_RFQ_PARLAY_LEGS,
   MAX_STACK_DEPTH,
   MM_INFO_RFQ_LINES,
   U32_LEN,
   U64_LEN,
} from './constants';

export { MAX_PARLAY_LEGS, MAX_RFQ_PARLAY_LEGS, MM_INFO_RFQ_LINES };

/** Wire sizes from `aggregator/program` packed layouts (`state/ids.rs`, `ZeroPodFixed::SIZE`). */
export const EVENT_ID_WIRE_SIZE = 11;

/**
 * Scaled odds (`oddsScaled`, `minOddsScaled`, etc.) use `bigint` in TS for safe arithmetic;
 * on-wire encoding is always `u32` (see `getU32BigintEncoder` / `ODDS_SCALE`).
 */
/** `MarketId` wire without `operator` and `mint` (PDA seed body; max seed is 32 bytes). */
export const MARKET_ID_BODY_WIRE_SIZE = EVENT_ID_WIRE_SIZE + U64_LEN + 2 + 1;
/** `MarketId`: body + `operator: Address` + `mint: Address`. */
export const MARKET_ID_WIRE_SIZE = MARKET_ID_BODY_WIRE_SIZE + ADDRESS_LEN + ADDRESS_LEN;
/** Packed `EventGameState` (`other.rs`): 4-byte phase + 4 scores. */
export const EVENT_GAME_STATE_LEN = 8;
/** `FillBetIxData` packed wire size (see `state/ix_fill_bet.rs`). */
export const FILL_BET_IX_DATA_LEN =
   U64_LEN + MARKET_ID_WIRE_SIZE + 1 + U64_LEN + U32_LEN + 2 + EVENT_GAME_STATE_LEN;
export const PARLAY_LEG_SEL_LEN = MARKET_ID_WIRE_SIZE + 1 + 2 + EVENT_GAME_STATE_LEN;
export const PARLAY_LEG_QUOTED_LEN = PARLAY_LEG_SEL_LEN + U32_LEN;
export const PARLAY_LEG_WIRE_LEN = PARLAY_LEG_QUOTED_LEN + 1;
export const FILL_PARLAY_IX_HEADER_LEN = U64_LEN + U64_LEN + U32_LEN + 1 + 1;
/** Max fill_parlay body size (header + MAX_PARLAY_LEGS live selection legs). */
export const FILL_PARLAY_IX_DATA_LEN = FILL_PARLAY_IX_HEADER_LEN + MAX_PARLAY_LEGS * PARLAY_LEG_SEL_LEN;
export const fillParlayIxDataLen = (numLegs: number): number =>
   FILL_PARLAY_IX_HEADER_LEN + numLegs * PARLAY_LEG_SEL_LEN;
export const NETTING_SCOPE_IX_LEN = EVENT_ID_WIRE_SIZE + 1 + ADDRESS_LEN + ADDRESS_LEN;
export const CREATE_NETTING_IX_LEN = NETTING_SCOPE_IX_LEN + 1;
/** Aggregator config PDA packed size (1,067 bytes). */
export const CONFIG_PDA_LEN =
   1 + 1 + ADDRESS_LEN + U32_LEN + U32_LEN + 1 + MAX_APPROVED_NETTING_OPERATORS * ADDRESS_LEN;
/** `EventStateData` header on-chain (`event_state.rs`); `eventId` wire is 11 bytes. Account may be longer. */
export const EVENT_STATE_HEADER_LEN = 1 + 1 + EVENT_ID_WIRE_SIZE + 2 + EVENT_GAME_STATE_LEN;
export const NETTING_COMMON_HEADER_LEN = 1 + 1 + 1 + 1 + EVENT_ID_WIRE_SIZE + 1 + U64_LEN;
export const FIXED_GRID_ACCOUNT_LEN = NETTING_COMMON_HEADER_LEN + U64_LEN + FIXED_GRID_CELLS * U64_LEN;
export const DYN2D_HEADER_LEN =
   NETTING_COMMON_HEADER_LEN + 1 + 1 + MAX_2D_MARGIN_CUTS * 2 + MAX_2D_TOTAL_CUTS * 2 + U64_LEN;
export const DYN2D_INITIAL_CELL_CAPACITY = 16;
export const DYN2D_INITIAL_ALLOC_LEN = DYN2D_HEADER_LEN + DYN2D_INITIAL_CELL_CAPACITY * U64_LEN;
export const SEP1D_ACCOUNT_LEN =
   NETTING_COMMON_HEADER_LEN +
   1 +
   1 +
   U64_LEN +
   U64_LEN +
   MAX_1D_CUTS * 2 +
   MAX_1D_CUTS * 2 +
   MAX_1D_CELLS * U64_LEN +
   MAX_1D_CELLS * U64_LEN;
export const BET_FILLER_WIRE_LEN = ADDRESS_LEN + U64_LEN + U64_LEN + U32_LEN + 1 + U64_LEN;
/** Fixed header size for single bet PDA (`BetAccountHeader`), including `num_fillers`. */
export const BET_ACCOUNT_HEADER_LEN =
   1 +
   1 +
   ADDRESS_LEN +
   ADDRESS_LEN +
   ADDRESS_LEN +
   U64_LEN +
   MARKET_ID_WIRE_SIZE +
   1 +
   U64_LEN +
   U64_LEN +
   U64_LEN +
   U64_LEN +
   1 +
   1 +
   ADDRESS_LEN +
   2 +
   EVENT_GAME_STATE_LEN +
   1 +
   1 +
   1;
export const BET_ACCOUNT_MIN_LEN = BET_ACCOUNT_HEADER_LEN + BET_FILLER_WIRE_LEN;
export const BET_ACCOUNT_MAX_LEN =
   BET_ACCOUNT_HEADER_LEN + MAX_NUMBER_OF_MMS * BET_FILLER_WIRE_LEN;
export const betAccountLen = (numFillers: number): number =>
   BET_ACCOUNT_HEADER_LEN + numFillers * BET_FILLER_WIRE_LEN;
export const PARLAY_BET_ACCOUNT_DISCRIMINATOR = 2;
/** Fixed header size for parlay bet PDA (`ParlayBetAccountHeader`). */
export const PARLAY_BET_HEADER_LEN =
   1 +
   1 +
   ADDRESS_LEN +
   ADDRESS_LEN +
   ADDRESS_LEN +
   U64_LEN +
   U64_LEN +
   U64_LEN +
   U64_LEN +
   U64_LEN +
   U64_LEN +
   1 +
   ADDRESS_LEN +
   ADDRESS_LEN +
   1 +
   1 +
   1 +
   1 +
   U64_LEN +
   U64_LEN +
   1;
export const PARLAY_BET_ACCOUNT_MIN_LEN = PARLAY_BET_HEADER_LEN + 2 * PARLAY_LEG_WIRE_LEN;
export const PARLAY_BET_ACCOUNT_MAX_LEN =
   PARLAY_BET_HEADER_LEN + MAX_RFQ_PARLAY_LEGS * PARLAY_LEG_WIRE_LEN;
export const parlayBetAccountLen = (numLegs: number): number =>
   PARLAY_BET_HEADER_LEN + numLegs * PARLAY_LEG_WIRE_LEN;
export const MM_ENCUMBRANCE_PDA_LEN = 271;
export const MAX_MODE1_LOG_BUF_CAPACITY = 10 * 1024 * 1024 - MM_ENCUMBRANCE_PDA_LEN - 36;

export type Mode1LogBufferHeader = {
   magic: Uint8Array;
   headOffset: number;
   tailOffset: number;
   usedBytes: number;
   oldestSeq: bigint;
   newestSeq: bigint;
   capacity: number;
};

export type Mode1RingRecord = {
   op: number;
   seq: bigint;
   payload: Uint8Array;
};
/** MM `["config"]` PDA header (`disc` + `bump` + `admin` + `rfq_signer` + `allow_rfq_without_pdas`). Account may be longer. */
export const MM_CONFIG_PDA_HEADER_LEN = 1 + 1 + ADDRESS_LEN + ADDRESS_LEN + 1;
export const MM_MARKET_DATA_PDA_MIN_LEN = 2 + MARKET_ID_WIRE_SIZE;
export const MM_LIST_HEADER_LEN = 3;
export const GET_QUOTE_IX_WIRE_LEN =
   1 + U64_LEN + U32_LEN + MARKET_ID_WIRE_SIZE + 1 + EVENT_GAME_STATE_LEN + 2;
/** Full MM `get_quote_parlay` ix data (includes leading discriminator `122`); max size. */
export const GET_QUOTE_PARLAY_IX_HEADER_LEN = 1 + U64_LEN + U32_LEN + 1 + 1;
export const GET_QUOTE_PARLAY_IX_WIRE_LEN = GET_QUOTE_PARLAY_IX_HEADER_LEN + MAX_PARLAY_LEGS * PARLAY_LEG_SEL_LEN;
export const getQuoteParlayIxWireLen = (numLegs: number): number =>
   GET_QUOTE_PARLAY_IX_HEADER_LEN + numLegs * PARLAY_LEG_SEL_LEN;
/** Full MM `fill_bet_quote` ix data (includes leading discriminator `121`). */
export const FILL_BET_QUOTE_IX_WIRE_LEN =
   1 + U64_LEN + U32_LEN + MARKET_ID_WIRE_SIZE + 1 + EVENT_GAME_STATE_LEN + 2 + U64_LEN;
/** Full MM `fill_parlay_quote` ix data (includes leading discriminator `123`). */
export const FILL_QUOTE_PARLAY_IX_WIRE_LEN = 1 + U64_LEN + U32_LEN + U64_LEN;
export const MM_RETURN_DATA_LEN = U64_LEN + U32_LEN;
export const PARLAY_QUOTE_RETURN_HEADER_LEN = U64_LEN + U32_LEN + 1;
/** Max parlay quote return wire size. */
export const PARLAY_QUOTE_RETURN_WIRE_LEN = PARLAY_QUOTE_RETURN_HEADER_LEN + MAX_PARLAY_LEGS * U32_LEN;
export const parlayQuoteReturnWireLen = (numLegs: number): number =>
   PARLAY_QUOTE_RETURN_HEADER_LEN + numLegs * U32_LEN;
export const PROXY_PARLAY_QUOTE_HEADER_LEN = ADDRESS_LEN + U64_LEN + U32_LEN + 1;
export const PROXY_PARLAY_QUOTE_DATA_LEN = PROXY_PARLAY_QUOTE_HEADER_LEN + MAX_PARLAY_LEGS * U32_LEN;
export const proxyParlayQuoteDataLen = (numLegs: number): number =>
   PROXY_PARLAY_QUOTE_HEADER_LEN + numLegs * U32_LEN;

/** Wire `u8` (`state/ids.rs`). */
export enum Sport {
   Invalid = 0,
   Soccer = 1,
   AmericanFootball = 2,
   Baseball = 3,
   Basketball = 4,
   IceHockey = 5,
   Tennis = 6,
   Golf = 7,
   Motorsports = 8,
   Cricket = 9,
   Mma = 10,
   Boxing = 11,
   Cs2 = 101,
   Dota = 102,
   Lol = 103,
   Valorant = 104,
}

export enum SportFamily {
   ScorelineLow = 1,
   ScorelineHigh = 2,
   Combat = 3,
   Generic = 4,
}

export type FightOutcome = {
   winner: number;
   method: number;
   round: number;
   half: number;
};

/** Wire `u8` (`account_bet.rs` `BetResult`). */
export enum BetResult {
   Pending = 0,
   Won = 1,
   Lost = 2,
   HalfWon = 3,
   HalfLost = 4,
   Push = 5,
   Cancelled = 6,
   RolledBack = 7,
   ModifiedWin = 8,
   CashedOut = 9,
}

export type EventId = {
   event: bigint;
   league: number;
   sport: Sport;
};

export type MarketId = {
   eventId: EventId;
   player: bigint;
   mkt: number;
   period: number;
   operator: Address;
   mint: Address;
};

export type BetFiller = {
   mmAddress: Address;
   amount: bigint;
   reservedProfit: bigint;
   oddsScaled: bigint;
   nettingRoute: number;
   mode1FillSeq: bigint;
};

/**
 * On-chain bet account body (`BET_ACCOUNT_DISCRIMINATOR`).
 * Wire layout: `BetAccountHeader` + `BetFiller` × `numFillers`.
 */
export const BET_ACCOUNT_DISCRIMINATOR = 1;

export type BetAccountData = {
   discriminator: number;
   bump: number;
   owner: Address;
   frontend: Address;
   feepayer: Address;
   betId: bigint;
   marketId: MarketId;
   side: number;
   amount: bigint;
   payout: bigint;
   timestamp: bigint;
   rollbackDeadline: bigint;
   mode0LiveCranked: boolean;
   promoType: number;
   promoAccount: Address;
   eventStateSequence: number;
   eventGameState: EventGameState;
   result: BetResult;
   numFillers: number;
   hasLiveEscrow: boolean;
   fillers: BetFiller[];
};

/** Wire layout matches `ParlayBetAccountData` (`account_parlay_bet.rs`). */
export type ParlayBetAccountData = {
   discriminator: number;
   bump: number;
   owner: Address;
   frontend: Address;
   feepayer: Address;
   betId: bigint;
   amount: bigint;
   payout: bigint;
   timestamp: bigint;
   rollbackDeadline: bigint;
   lateRolledBackMask: bigint;
   promoType: number;
   promoAccount: Address;
   fillerAddress: Address;
   result: BetResult;
   numLegs: number;
   isNegated: boolean;
   nettingModeFlags: number;
   nettedGridProfit: bigint;
   mode1FillSeq: bigint;
   hasLiveEscrow: boolean;
   /** Live legs only (`0..numLegs-1`); wire is unpadded after the fixed header. */
   legs: ParlayLegWire[];
};

/** MM `get_quote_parlay` CPI return wire (`GetParlayQuoteReturnWire`). */
export type GetParlayQuoteReturnWire = {
   maxAmount: bigint;
   oddsScaled: bigint;
   numLegs: number;
   legOdds: bigint[];
};

/** Mode 0 Netting PDA (`NETTING_PDA_DISCRIMINATOR`). */
export const NETTING_PDA_DISCRIMINATOR = 6;

export enum NettingKind {
   FixedScorelineGrid = 1,
   Dynamic2DStaircase = 2,
   Separate1DStaircases = 3,
   FightGrid = 4,
}

export type NettingCommonHeader = {
   discriminator: number;
   bump: number;
   nettingKind: NettingKind;
   period: number;
   eventId: EventId;
   routeNewToMode1: number;
   eventCancelledPayout: bigint;
};

export type FixedGridNettingAccountData = NettingCommonHeader & {
   nettingKind: NettingKind.FixedScorelineGrid;
   peakLiability: bigint;
   cells: bigint[];
};

export type Dynamic2DNettingAccountData = NettingCommonHeader & {
   nettingKind: NettingKind.Dynamic2DStaircase;
   numMarginCuts: number;
   numTotalCuts: number;
   marginCuts: number[];
   totalCuts: number[];
   peakLiability: bigint;
   cells: bigint[];
};

export type Separate1DNettingAccountData = NettingCommonHeader & {
   nettingKind: NettingKind.Separate1DStaircases;
   numMarginCuts: number;
   numTotalCuts: number;
   marginPeak: bigint;
   totalPeak: bigint;
   marginCuts: number[];
   totalCuts: number[];
   marginCells: bigint[];
   totalCells: bigint[];
};

export type FightGridNettingAccountData = NettingCommonHeader & {
   nettingKind: NettingKind.FightGrid;
   peakLiability: bigint;
   cells: bigint[];
};

export type NettingAccountData =
   | FixedGridNettingAccountData
   | Dynamic2DNettingAccountData
   | Separate1DNettingAccountData
   | FightGridNettingAccountData;

/** Fill / get-quote selection: market, side, event snapshot. No per-leg odds or grade. */
export type ParlayLegSel = {
   marketId: MarketId;
   side: number;
   eventStateSequence: number;
   eventGameState: EventGameState;
};

/** Selection + per-leg odds. RFQ fill ix. */
export type ParlayLegQuoted = {
   marketId: MarketId;
   side: number;
   eventStateSequence: number;
   eventGameState: EventGameState;
   /** Per-leg odds from the MM quote (`0` = deliberate same-event companion leg). */
   oddsScaled: bigint;
};

/** Stored parlay bet-account leg (selection + odds + grade result). */
export type ParlayLegWire = {
   marketId: MarketId;
   side: number;
   eventStateSequence: number;
   eventGameState: EventGameState;
   oddsScaled: bigint;
   result: BetResult;
};

/** Aggregator config PDA (`CONFIG_PDA_DISCRIMINATOR`). */
export const CONFIG_PDA_DISCRIMINATOR = 4;

export type ConfigAccountData = {
   discriminator: number;
   status: number;
   authority: Address;
   liveCashoutDelay: number;
   liveRollbackBucketSecs: number;
   numNettingOperators: number;
   nettingOperators: Address[];
};

/** MM list PDA header (`MM_LIST_PDA_DISCRIMINATOR`). */
export const MM_LIST_PDA_DISCRIMINATOR = 3;

export type MmListAccountDataHeader = {
   discriminator: number;
   numberOfMms: number;
};

export type MmListAccountData = MmListAccountDataHeader & {
   mmProgramAddresses: Address[];
};

/** Event state PDA (`EVENT_STATE_DISCRIMINATOR`). */
export const EVENT_STATE_DISCRIMINATOR = 104;

export type EventGameState = {
   gamePhase: string;
   homePrimary: number;
   awayPrimary: number;
   homeSecondary: number;
   awaySecondary: number;
};

export type EventStateData = {
   discriminator: number;
   bump: number;
   eventId: EventId;
   sequence: number;
   gameState: EventGameState;
};

/** MM market data PDA body (`MM_MARKET_DATA_PDA_DISCRIMINATOR`). */
export const MM_MARKET_DATA_PDA_DISCRIMINATOR = 100;

export type MmMarketDataAccountData = {
   discriminator: number;
   bump: number;
   marketId: MarketId;
};

/** MM encumbrance PDA (`MM_ENCUMBRANCE_PDA_DISCRIMINATOR`). */
export const MM_ENCUMBRANCE_PDA_DISCRIMINATOR = 5;

export type MmEncumbranceAccountData = {
   discriminator: number;
   bump: number;
   encumbranceMode0: bigint;
   encumbranceMode1: bigint;
   openCashoutTickets: number;
   portfolioMode: number;
   seq: bigint;
   logHash: Uint8Array;
   openTotalPayoutMode1: bigint;
   cumPayoutAdded: bigint;
   cumPayoutsPaid: bigint;
   postSnapUnverifiedLossReleased: bigint;
   verifiedSeq: bigint;
   verifiedLogHash: Uint8Array;
   lastVerifiedTs: bigint;
   snapSeq: bigint;
   snapLogHash: Uint8Array;
   snapCumPayoutAdded: bigint;
   snapCumPayoutsPaid: bigint;
   snapTs: bigint;
   mmTokenAccount: Address;
   mmLiabilityAta: Address;
};

/** MM `["config"]` PDA under the SPAMM program (`MM_ACCOUNT_CONFIG_DISCRIMINATOR`). */
export const MM_ACCOUNT_CONFIG_DISCRIMINATOR = 101;

export type MMConfigAccountData = {
   discriminator: number;
   bump: number;
   admin: Address;
   rfqSigner: Address;
   allowRfqWithoutPdas: boolean;
};

export const RFQ_SIGNATURE_LEN = 64;
/** Byte after `networkDomain`: bet=1, parlay=2, cashout bet=3, cashout parlay=4 (`rfq_message.rs`). */
export {
   RFQ_BET_MESSAGE_KIND,
   RFQ_PARLAY_MESSAGE_KIND,
   RFQ_CASHOUT_MESSAGE_KIND,
   RFQ_CASHOUT_PARLAY_MESSAGE_KIND,
} from './constants';
/** Canonical RFQ bet message: `networkDomain` + `kind` + offer body + `makerSalt` + `mmProgramId`. */
export const RFQ_BET_MESSAGE_LEN =
   1 + 1 + ADDRESS_LEN + U64_LEN + MARKET_ID_WIRE_SIZE + EVENT_GAME_STATE_LEN + 2 + 1 + U64_LEN + U32_LEN + U64_LEN + U64_LEN + ADDRESS_LEN;
/** Packed `RfqParlayMessageHeader` (`numLegs` last). */
export const RFQ_PARLAY_MESSAGE_HEADER_LEN =
   1 + 1 + ADDRESS_LEN + U64_LEN + U64_LEN + U32_LEN + U64_LEN + U64_LEN + ADDRESS_LEN + 1 + 1;
/** Offset of `numLegs` (immediately before live legs). */
export const RFQ_PARLAY_NUM_LEGS_OFFSET = RFQ_PARLAY_MESSAGE_HEADER_LEN - 1;
/** Header without `numLegs`. */
export const RFQ_PARLAY_MESSAGE_FIXED_LEN = RFQ_PARLAY_NUM_LEGS_OFFSET;
export const RFQ_PARLAY_MESSAGE_LEN =
   RFQ_PARLAY_MESSAGE_HEADER_LEN + MAX_RFQ_PARLAY_LEGS * PARLAY_LEG_QUOTED_LEN;
export const rfqParlayMessageLen = (numLegs: number): number =>
   RFQ_PARLAY_MESSAGE_HEADER_LEN + numLegs * PARLAY_LEG_QUOTED_LEN;
/** RFQ body: `event_state_sequence` + `event_game_state` before `max_stake` / `odds_scaled` / `offer_expiry` / `maker_salt`. */
export const FILL_RFQ_BET_IX_BODY_LEN =
   FILL_BET_IX_DATA_LEN - U32_LEN + U64_LEN + U32_LEN + U64_LEN + U64_LEN;
export const FILL_RFQ_BET_IX_DATA_LEN = FILL_RFQ_BET_IX_BODY_LEN + RFQ_SIGNATURE_LEN;
/** Header: betId + amount + odds + maxStake + expiry + makerSalt + numLegs (numLegs last). */
export const FILL_RFQ_PARLAY_IX_HEADER_LEN = U64_LEN + U64_LEN + U32_LEN + U64_LEN + U64_LEN + U64_LEN + 1 + 1;
export const fillRfqParlayIxBodyLen = (numLegs: number): number =>
   FILL_RFQ_PARLAY_IX_HEADER_LEN + numLegs * PARLAY_LEG_QUOTED_LEN;
export const fillRfqParlayIxDataLen = (numLegs: number): number =>
   fillRfqParlayIxBodyLen(numLegs) + RFQ_SIGNATURE_LEN;
export const FILL_RFQ_PARLAY_IX_BODY_LEN =
   FILL_RFQ_PARLAY_IX_HEADER_LEN + MAX_RFQ_PARLAY_LEGS * PARLAY_LEG_QUOTED_LEN;
export const FILL_RFQ_PARLAY_IX_DATA_LEN = FILL_RFQ_PARLAY_IX_BODY_LEN + RFQ_SIGNATURE_LEN;

/** `CashoutEscrow` packed size (`account_cashout_escrow.rs`). */
export const CASHOUT_ESCROW_DISCRIMINATOR = 7;
export const CASHOUT_ESCROW_LEN =
   1 + 1 + ADDRESS_LEN + ADDRESS_LEN + U64_LEN + ADDRESS_LEN + U64_LEN + U64_LEN + U64_LEN + U64_LEN + U64_LEN + ADDRESS_LEN + 1 + ADDRESS_LEN;

/** `CashoutAccountHeader` + fillers (`account_cashout.rs`). */
export const CASHOUT_ACCOUNT_DISCRIMINATOR = 8;
export const CASHOUT_ACCOUNT_HEADER_LEN =
   1 +
   1 +
   ADDRESS_LEN +
   ADDRESS_LEN +
   ADDRESS_LEN +
   U64_LEN +
   U64_LEN +
   MARKET_ID_WIRE_SIZE +
   1 +
   U64_LEN +
   U64_LEN +
   U64_LEN +
   U64_LEN +
   U64_LEN +
   1 +
   2 +
   EVENT_GAME_STATE_LEN +
   2 +
   EVENT_GAME_STATE_LEN +
   1 +
   1 +
   1;
export const CASHOUT_ACCOUNT_MIN_LEN = CASHOUT_ACCOUNT_HEADER_LEN + BET_FILLER_WIRE_LEN;
export const CASHOUT_ACCOUNT_MAX_LEN =
   CASHOUT_ACCOUNT_HEADER_LEN + MAX_NUMBER_OF_MMS * BET_FILLER_WIRE_LEN;
export const cashoutAccountLen = (numFillers: number): number =>
   CASHOUT_ACCOUNT_HEADER_LEN + numFillers * BET_FILLER_WIRE_LEN;

/** `CashoutParlayHeader` + legs (`account_cashout_parlay.rs`). */
export const CASHOUT_PARLAY_ACCOUNT_DISCRIMINATOR = 9;
export const CASHOUT_PARLAY_HEADER_LEN =
   1 +
   1 +
   ADDRESS_LEN +
   ADDRESS_LEN +
   ADDRESS_LEN +
   U64_LEN +
   U64_LEN +
   U64_LEN +
   U64_LEN +
   U64_LEN +
   U64_LEN +
   U64_LEN +
   U64_LEN +
   1 +
   ADDRESS_LEN +
   1 +
   1 +
   1 +
   U64_LEN +
   U64_LEN +
   1;
export const CASHOUT_PARLAY_LEG_WIRE_LEN =
   MARKET_ID_WIRE_SIZE + 1 + 2 + EVENT_GAME_STATE_LEN + 2 + EVENT_GAME_STATE_LEN + U32_LEN + 1;
export const CASHOUT_PARLAY_ACCOUNT_MIN_LEN =
   CASHOUT_PARLAY_HEADER_LEN + 2 * CASHOUT_PARLAY_LEG_WIRE_LEN;
export const CASHOUT_PARLAY_ACCOUNT_MAX_LEN =
   CASHOUT_PARLAY_HEADER_LEN + MAX_RFQ_PARLAY_LEGS * CASHOUT_PARLAY_LEG_WIRE_LEN;
export const cashoutParlayAccountLen = (numLegs: number): number =>
   CASHOUT_PARLAY_HEADER_LEN + numLegs * CASHOUT_PARLAY_LEG_WIRE_LEN;

/** Live snapshot in fill_parlay_cashout / RFQ parlay cashout ix (`u16` + `EventGameState`). */
export const CASHOUT_SNAPSHOT_WIRE_LEN = 2 + EVENT_GAME_STATE_LEN;

/** `FillCashoutIxData` packed body (after router disc). */
export const FILL_CASHOUT_IX_DATA_LEN = U64_LEN + U64_LEN + U64_LEN + U64_LEN + 2 + EVENT_GAME_STATE_LEN;
export const FILL_PARLAY_CASHOUT_IX_HEADER_LEN = U64_LEN + U64_LEN + U64_LEN + U64_LEN + 1;
export const fillParlayCashoutIxDataLen = (numLegs: number): number =>
   FILL_PARLAY_CASHOUT_IX_HEADER_LEN + numLegs * CASHOUT_SNAPSHOT_WIRE_LEN;

export const FILL_RFQ_CASHOUT_IX_BODY_LEN =
   U64_LEN + U64_LEN + U64_LEN + U64_LEN + U64_LEN + U64_LEN + U64_LEN + 2 + EVENT_GAME_STATE_LEN;
export const FILL_RFQ_CASHOUT_IX_DATA_LEN = FILL_RFQ_CASHOUT_IX_BODY_LEN + RFQ_SIGNATURE_LEN;

export const FILL_RFQ_PARLAY_CASHOUT_IX_HEADER_LEN =
   U64_LEN + U64_LEN + U64_LEN + U64_LEN + U64_LEN + U64_LEN + U64_LEN + 1;
export const fillRfqParlayCashoutIxBodyLen = (numLegs: number): number =>
   FILL_RFQ_PARLAY_CASHOUT_IX_HEADER_LEN + numLegs * CASHOUT_SNAPSHOT_WIRE_LEN;
export const fillRfqParlayCashoutIxDataLen = (numLegs: number): number =>
   fillRfqParlayCashoutIxBodyLen(numLegs) + RFQ_SIGNATURE_LEN;

export const RFQ_CASHOUT_MESSAGE_LEN =
   1 +
   1 +
   ADDRESS_LEN +
   U64_LEN +
   U64_LEN +
   U64_LEN +
   U64_LEN +
   U64_LEN +
   U64_LEN +
   2 +
   EVENT_GAME_STATE_LEN +
   MARKET_ID_WIRE_SIZE +
   1 +
   U64_LEN +
   U64_LEN +
   U64_LEN +
   ADDRESS_LEN;
/** Packed `RfqCashoutParlayMessageHeader` (`numLegs` last). */
export const RFQ_CASHOUT_PARLAY_MESSAGE_HEADER_LEN =
   1 +
   1 +
   ADDRESS_LEN +
   U64_LEN +
   U64_LEN +
   U64_LEN +
   U64_LEN +
   U64_LEN +
   U64_LEN +
   ADDRESS_LEN +
   U64_LEN +
   U64_LEN +
   U64_LEN +
   ADDRESS_LEN +
   1 +
   1;
export const RFQ_CASHOUT_PARLAY_MESSAGE_FIXED_LEN = RFQ_CASHOUT_PARLAY_MESSAGE_HEADER_LEN - 1;
/** Trailing cashout-parlay RFQ legs are `ParlayLegQuoted` (ticket identity + live snapshot event state). */
export const RFQ_CASHOUT_PARLAY_LEG_LEN = PARLAY_LEG_QUOTED_LEN;
export const rfqCashoutParlayMessageLen = (numLegs: number): number =>
   RFQ_CASHOUT_PARLAY_MESSAGE_HEADER_LEN + numLegs * PARLAY_LEG_QUOTED_LEN;
export const RFQ_CASHOUT_PARLAY_MESSAGE_LEN = rfqCashoutParlayMessageLen(MAX_RFQ_PARLAY_LEGS);

/** `MmInfo` account (`account_mm_info.rs`). */
export const MM_INFO_DISCRIMINATOR = 13;
export const RFQ_REGISTER_LINE_LEN = U64_LEN + U64_LEN;
export const MM_INFO_HEADER_LEN = 1 + 1 + 1 + 1 + ADDRESS_LEN;
export const MM_INFO_LEN = MM_INFO_HEADER_LEN + MM_INFO_RFQ_LINES * RFQ_REGISTER_LINE_LEN;

export const GET_CASHOUT_QUOTE_IX_WIRE_LEN =
   1 + U64_LEN + U64_LEN + U64_LEN + MARKET_ID_WIRE_SIZE + 1 + EVENT_GAME_STATE_LEN + 2;
export const FILL_CASHOUT_QUOTE_IX_WIRE_LEN =
   1 + U64_LEN + U64_LEN + MARKET_ID_WIRE_SIZE + 1 + EVENT_GAME_STATE_LEN + 2;
export const GET_CASHOUT_QUOTE_PARLAY_IX_HEADER_LEN = 1 + U64_LEN + U64_LEN + U64_LEN + 1 + 1;
export const getCashoutQuoteParlayIxWireLen = (numLegs: number): number =>
   GET_CASHOUT_QUOTE_PARLAY_IX_HEADER_LEN + numLegs * PARLAY_LEG_SEL_LEN;
export const FILL_CASHOUT_PARLAY_QUOTE_IX_WIRE_LEN = 1 + U64_LEN + U64_LEN;
export const CASHOUT_QUOTE_RETURN_LEN = U64_LEN;

export const FREEBET_ISSUER_DISCRIMINATOR = 10;
export const FREEBET_ACCOUNT_DISCRIMINATOR = 11;
/** `FreebetIssuer` ZeroPod size (`u8` + `u8` + `Address` + `u32`). */
export const FREEBET_ISSUER_LEN = 1 + 1 + ADDRESS_LEN + U32_LEN;
/** `FreebetAccountHeader` ZeroPod size. */
export const FREEBET_ACCOUNT_HEADER_LEN =
   1 + 1 + 1 + 1 + 1 + 1 + U32_LEN + U64_LEN + U32_LEN + U32_LEN + U64_LEN + ADDRESS_LEN + ADDRESS_LEN + ADDRESS_LEN;
export const ISSUE_FREEBET_IX_HEADER_LEN =
   U32_LEN + U64_LEN + U64_LEN + U32_LEN + U32_LEN + 1 + 1 + 1;
export const freebetAccountLen = (numMms: number, numOperators: number): number =>
   FREEBET_ACCOUNT_HEADER_LEN + numMms * ADDRESS_LEN + numOperators * ADDRESS_LEN;
export const issueFreebetIxDataLen = (numMms: number, numOperators: number): number =>
   ISSUE_FREEBET_IX_HEADER_LEN + numMms * ADDRESS_LEN + numOperators * ADDRESS_LEN;
export const freebetAllowedOperatorsOffset = (numMms: number): number =>
   FREEBET_ACCOUNT_HEADER_LEN + numMms * ADDRESS_LEN;

export const BOOST_ACCOUNT_DISCRIMINATOR = 12;
/** `BoostAccountHeader` ZeroPod size. `boost_bps` sits in front of `max_stake`. */
export const BOOST_ACCOUNT_HEADER_LEN =
   1 + 1 + 1 + 1 + 1 + 1 + U32_LEN + U64_LEN + U32_LEN + U32_LEN + U32_LEN + U64_LEN + ADDRESS_LEN + ADDRESS_LEN + ADDRESS_LEN;
export const ISSUE_BOOST_IX_HEADER_LEN =
   U32_LEN + U64_LEN + U64_LEN + U32_LEN + U32_LEN + U32_LEN + 1 + 1 + 1;
export const boostAccountLen = (numMms: number, numOperators: number): number =>
   BOOST_ACCOUNT_HEADER_LEN + numMms * ADDRESS_LEN + numOperators * ADDRESS_LEN;
export const issueBoostIxDataLen = (numMms: number, numOperators: number): number =>
   ISSUE_BOOST_IX_HEADER_LEN + numMms * ADDRESS_LEN + numOperators * ADDRESS_LEN;

export enum PromoState {
   Available = 0,
   Used = 1,
}

export type FreebetIssuerAccountData = {
   discriminator: number;
   bump: number;
   auth: Address;
   openCount: number;
};

export type FreebetAccountData = {
   discriminator: number;
   bump: number;
   state: PromoState;
   numMms: number;
   minLegs: number;
   numOperators: number;
   freebetId: number;
   expiry: bigint;
   minOddsScaled: bigint;
   maxOddsScaled: bigint;
   amount: bigint;
   issuerAuth: Address;
   user: Address;
   mint: Address;
   allowedMms: Address[];
   allowedOperators: Address[];
};

export type BoostAccountData = {
   discriminator: number;
   bump: number;
   state: PromoState;
   numMms: number;
   minLegs: number;
   numOperators: number;
   boostId: number;
   expiry: bigint;
   minOddsScaled: bigint;
   maxOddsScaled: bigint;
   boostBps: number;
   maxStake: bigint;
   issuerAuth: Address;
   user: Address;
   mint: Address;
   allowedMms: Address[];
   allowedOperators: Address[];
};

export type IssueBoostIxData = {
   boostId: number;
   expiry: bigint;
   maxStake: bigint;
   minOddsScaled: bigint;
   maxOddsScaled: bigint;
   /** `10_000` pays 100% of the profit the market maker actually paid. */
   boostBps: number;
   minLegs: number;
   allowedMms: Address[];
   allowedOperators: Address[];
};

export type IssueFreebetIxData = {
   freebetId: number;
   expiry: bigint;
   amount: bigint;
   minOddsScaled: bigint;
   maxOddsScaled: bigint;
   minLegs: number;
   allowedMms: Address[];
   allowedOperators: Address[];
};

export type CashoutEscrowAccountData = {
   discriminator: number;
   bump: number;
   owner: Address;
   feepayer: Address;
   origBetId: bigint;
   mint: Address;
   cashoutId: bigint;
   timestamp: bigint;
   amount: bigint;
   payoutRemoved: bigint;
   payment: bigint;
   marketMaker: Address;
   isParlay: boolean;
   escrowAta: Address;
};

export type CashoutAccountData = {
   discriminator: number;
   bump: number;
   mm: Address;
   feepayer: Address;
   origOwner: Address;
   origBetId: bigint;
   cashoutId: bigint;
   marketId: MarketId;
   side: number;
   amount: bigint;
   payout: bigint;
   timestamp: bigint;
   origTimestamp: bigint;
   rollbackDeadline: bigint;
   mode0LiveCranked: boolean;
   origEventStateSequence: number;
   origEventGameState: EventGameState;
   cashoutEventStateSequence: number;
   cashoutEventGameState: EventGameState;
   result: BetResult;
   numFillers: number;
   hasLiveEscrow: boolean;
   fillers: BetFiller[];
};

export type CashoutParlayLeg = {
   marketId: MarketId;
   side: number;
   origEventStateSequence: number;
   origEventGameState: EventGameState;
   cashoutEventStateSequence: number;
   cashoutEventGameState: EventGameState;
   oddsScaled: bigint;
   result: BetResult;
};

export type CashoutParlayAccountData = {
   discriminator: number;
   bump: number;
   mm: Address;
   feepayer: Address;
   origOwner: Address;
   origBetId: bigint;
   cashoutId: bigint;
   amount: bigint;
   payout: bigint;
   timestamp: bigint;
   origTimestamp: bigint;
   rollbackDeadline: bigint;
   lateRolledBackMask: bigint;
   result: BetResult;
   originalFillerAddress: Address;
   numLegs: number;
   isNegated: boolean;
   nettingModeFlags: number;
   nettedGridProfit: bigint;
   mode1FillSeq: bigint;
   hasLiveEscrow: boolean;
   legs: CashoutParlayLeg[];
};

export type CashoutSnapshot = {
   eventStateSequence: number;
   eventGameState: EventGameState;
};

export type FillCashoutIxData = {
   origBetId: bigint;
   cashoutId: bigint;
   amount: bigint;
   minPayout: bigint;
   eventStateSequence: number;
   eventGameState: EventGameState;
};

export type FillParlayCashoutIxData = {
   origBetId: bigint;
   cashoutId: bigint;
   amount: bigint;
   minPayout: bigint;
   numLegs: number;
   snapshots: CashoutSnapshot[];
};

export type FillRfqCashoutIxData = {
   origBetId: bigint;
   cashoutId: bigint;
   amount: bigint;
   minPayout: bigint;
   maxPayment: bigint;
   offerExpiry: bigint;
   makerSalt: bigint;
   eventStateSequence: number;
   eventGameState: EventGameState;
   signature: ReadonlyUint8Array;
};

export type FillRfqParlayCashoutIxData = {
   origBetId: bigint;
   cashoutId: bigint;
   amount: bigint;
   minPayout: bigint;
   maxPayment: bigint;
   offerExpiry: bigint;
   makerSalt: bigint;
   numLegs: number;
   snapshots: CashoutSnapshot[];
   signature: ReadonlyUint8Array;
};

export type FillRfqCashoutIxBody = Omit<FillRfqCashoutIxData, 'signature'>;
export type FillRfqParlayCashoutIxBody = Omit<FillRfqParlayCashoutIxData, 'signature'>;

/** Canonical ed25519 message bytes for a single-bet cashout RFQ quote. */
export type RfqCashoutMessageInput = {
   networkDomain: number;
   user: Address;
   origBetId: bigint;
   cashoutId: bigint;
   amount: bigint;
   maxPayment: bigint;
   offerExpiry: bigint;
   makerSalt: bigint;
   eventStateSequence: number;
   eventGameState: EventGameState;
   marketId: MarketId;
   side: number;
   origAmount: bigint;
   origPayout: bigint;
   origTimestamp: bigint;
   mmProgramId: Address;
};

/** Canonical ed25519 message bytes for a parlay cashout RFQ quote. */
export type RfqCashoutParlayMessageInput = {
   networkDomain: number;
   user: Address;
   origBetId: bigint;
   cashoutId: bigint;
   amount: bigint;
   maxPayment: bigint;
   offerExpiry: bigint;
   makerSalt: bigint;
   fillerAddress: Address;
   origAmount: bigint;
   origPayout: bigint;
   origTimestamp: bigint;
   mmProgramId: Address;
   isNegated: boolean;
   numLegs: number;
   /** Ticket identity + live snapshot event state (`ParlayLegQuoted`). */
   legs: ParlayLegQuoted[];
};

/** Canonical ed25519 message bytes for a single-bet RFQ quote (`rfq_message.rs`). */
export type RfqBetMessageInput = {
   networkDomain: number;
   user: Address;
   betId: bigint;
   marketId: MarketId;
   eventGameState: EventGameState;
   eventStateSequence: number;
   side: number;
   maxStake: bigint;
   oddsScaled: bigint;
   offerExpiry: bigint;
   makerSalt: bigint;
   mmProgramId: Address;
};

/** Canonical ed25519 message bytes for a parlay RFQ quote (`rfq_message.rs`). */
export type RfqParlayMessageInput = {
   networkDomain: number;
   user: Address;
   betId: bigint;
   maxStake: bigint;
   oddsScaled: bigint;
   offerExpiry: bigint;
   makerSalt: bigint;
   mmProgramId: Address;
   isNegated: boolean;
   numLegs: number;
   legs: ParlayLegQuoted[];
};

export type FillRfqBetIxData = {
   betId: bigint;
   marketId: MarketId;
   side: number;
   amount: bigint;
   oddsScaled: bigint;
   eventStateSequence: number;
   eventGameState: EventGameState;
   maxStake: bigint;
   offerExpiry: bigint;
   makerSalt: bigint;
   signature: ReadonlyUint8Array;
};

export type FillRfqParlayIxData = {
   betId: bigint;
   amount: bigint;
   oddsScaled: bigint;
   maxStake: bigint;
   offerExpiry: bigint;
   makerSalt: bigint;
   isNegated: boolean;
   numLegs: number;
   legs: ParlayLegQuoted[];
   signature: ReadonlyUint8Array;
};

export type RfqRegisterLine = {
   expiry: bigint;
   makerSalt: bigint;
};

export type MmInfoAccountData = {
   discriminator: number;
   bump: number;
   blacklisted: boolean;
   openVaults: number;
   mmProgram: Address;
   lines: RfqRegisterLine[];
};

export type FillRfqBetIxBody = Omit<FillRfqBetIxData, 'signature'>;
export type FillRfqParlayIxBody = Omit<FillRfqParlayIxData, 'signature'>;

export type SignedRfqBetQuote = {
   message: Uint8Array;
   signature: Uint8Array;
   /** Fields needed for {@link FillRfqBetIxData} except `amount` / `signature`. */
   offer: Omit<RfqBetMessageInput, 'mmProgramId'>;
   mmProgramId: Address;
};

export type SignedRfqParlayQuote = {
   message: Uint8Array;
   signature: Uint8Array;
   offer: Omit<RfqParlayMessageInput, 'mmProgramId'>;
   mmProgramId: Address;
};

export type SignedRfqCashoutQuote = {
   message: Uint8Array;
   signature: Uint8Array;
   offer: Omit<RfqCashoutMessageInput, 'mmProgramId'>;
   mmProgramId: Address;
};

export type SignedRfqCashoutParlayQuote = {
   message: Uint8Array;
   signature: Uint8Array;
   offer: Omit<RfqCashoutParlayMessageInput, 'mmProgramId'>;
   mmProgramId: Address;
};

/** Discriminated fill payload produced from an HTTP request + MM quote. */
export type RfqFillIxFromQuote =
   | { kind: 'fillRfqBet'; data: FillRfqBetIxData; mmProgram: Address }
   | { kind: 'fillRfqParlay'; data: FillRfqParlayIxData; mmProgram: Address };

export type RfqCashoutFillIxFromQuote =
   | {
        kind: 'fillRfqCashout';
        data: FillRfqCashoutIxData;
        mmProgram: Address;
        marketId: MarketId;
     }
   | {
        kind: 'fillRfqParlayCashout';
        data: FillRfqParlayCashoutIxData;
        mmProgram: Address;
        marketIds: MarketId[];
     };

export type MmReturnData = {
   maxAmount: bigint;
   oddsScaled: bigint;
};

/** One MM quote from `get_quote_proxy` return data (`ProxyQuoteData` on-chain). */
export type ProxyQuoteData = {
   mmAddress: Address;
   maxAmount: bigint;
   oddsScaled: bigint;
};

/** One MM parlay quote from `get_parlay_quote_proxy` return data. */
export type ProxyParlayQuoteData = {
   mmAddress: Address;
   maxAmount: bigint;
   oddsScaled: bigint;
   numLegs: number;
   legOdds: bigint[];
};

/** One MM cashout quote from `get_cashout_quote_proxy` / `get_parlay_cashout_quote_proxy`. */
export type ProxyCashoutQuoteData = {
   mmAddress: Address;
   maxPayment: bigint;
};

/** `state::mm_quote::PROXY_QUOTE_DATA_LEN` — `repr(C)` size of one `ProxyQuoteData`. */
export const PROXY_QUOTE_DATA_LEN = ADDRESS_LEN + U64_LEN + U32_LEN;

/** `state::mm_cashout::PROXY_CASHOUT_QUOTE_DATA_LEN` — filling MM + max payment. */
export const PROXY_CASHOUT_QUOTE_DATA_LEN = ADDRESS_LEN + U64_LEN;

/** All side odds for one MM from `get_market_quotes_proxy` (index = side). */
export type ProxyMarketMmQuotes = {
   mmAddress: Address;
   oddsScaled: bigint[];
};

/** `ProxyMarketSideOdds` wire size (`u32` odds per side). */
export const PROXY_MARKET_SIDE_ODDS_WIRE_LEN = U32_LEN;
export const MARKET_QUOTES_PROXY_RETURN_MAX = 1024;

export type FillBetIxData = {
   betId: bigint;
   marketId: MarketId;
   side: number;
   amount: bigint;
   minOddsScaled: bigint;
   eventStateSequence: number;
   eventGameState: EventGameState;
};

/** Router body for `fill_parlay` (after leading discriminator `11`). `legs.length` must equal `numLegs`. */
export type FillParlayIxData = {
   betId: bigint;
   amount: bigint;
   minOddsScaled: bigint;
   isNegated: boolean;
   numLegs: number;
   legs: ParlayLegSel[];
};

export type NettingScopeIxData = {
   eventId: EventId;
   period: number;
   operator: Address;
   mint: Address;
};

export type CreateNettingIxData = NettingScopeIxData & {
   nettingKind: NettingKind;
};

export const EVENT_RESULT_DISCRIMINATOR = 14;
export const EVENT_RESULT_LEN = 1 + 1 + 1 + 2 + 2 + U64_LEN;
export const MARKET_RESULT_DISCRIMINATOR = 15;
export const MARKET_RESULT_LEN = 1 + 1 + 1 + 1 + U64_LEN;

export enum EventResultStatus {
   Pending = 0,
   Final = 1,
   Cancelled = 2,
}

export type EventResultAccountData = {
   discriminator: number;
   bump: number;
   status: EventResultStatus;
   homeScore: number;
   awayScore: number;
   finalizedAt: bigint;
};

export enum MarketResultStatus {
   Resolved = 1,
   Cancelled = 2,
   Push = 3,
   HalfWin = 4,
}

export type MarketResultAccountData = {
   discriminator: number;
   bump: number;
   status: MarketResultStatus;
   winningSide: number;
   finalizedAt: bigint;
};

export const POST_EVENT_RESULT_IX_LEN = EVENT_ID_WIRE_SIZE + ADDRESS_LEN + 1 + 1 + 2 + 2;
export const POST_MARKET_RESULT_IX_LEN = EVENT_ID_WIRE_SIZE + ADDRESS_LEN + U64_LEN + 2 + 1 + 1 + 1;

export type PostEventResultIxData = {
   eventId: EventId;
   operator: Address;
   period: number;
   status: EventResultStatus;
   homeScore: number;
   awayScore: number;
};

export type PostMarketResultIxData = {
   eventId: EventId;
   operator: Address;
   player: bigint;
   mkt: number;
   period: number;
   status: MarketResultStatus;
   winningSide: number;
};

export const EVENT_SEQ_DISCRIMINATOR = 16;
export const MAX_EVENT_SEQ_ENTRIES = 512;
export const EVENT_SEQ_HEADER_LEN = 1 + 1 + 2 + U64_LEN;
export const EVENT_SEQ_ENTRY_LEN = 2 + U64_LEN;
export const eventSeqAccountLen = (count: number): number =>
   EVENT_SEQ_HEADER_LEN + count * EVENT_SEQ_ENTRY_LEN;
export const POST_EVENT_SEQ_HEADER_LEN = EVENT_ID_WIRE_SIZE + ADDRESS_LEN;

export type EventSeqEntry = {
   seq: number;
   maxValidTs: bigint;
};

export type EventSeqAccountData = {
   discriminator: number;
   bump: number;
   count: number;
   updatedAt: bigint;
   entries: EventSeqEntry[];
};

export type PostEventSeqIxData = {
   eventId: EventId;
   operator: Address;
   entries: EventSeqEntry[];
};

export const ACTIVE_BOOK_ROWS_DISCRIMINATOR = 17;
export const ACTIVE_BOOK_LEGS_DISCRIMINATOR = 18;
export const PROOF_SESSION_DISCRIMINATOR = 19;
export const DELTA_STAGE_DISCRIMINATOR = 20;

export const CACHED_ISLAND_LEN = U64_LEN + U32_LEN + 2 + 1 + 1 + 32;
export const DELTA_STAGE_HEADER_LEN =
   1 +
   1 +
   ADDRESS_LEN +
   U64_LEN +
   32 +
   2 +
   U64_LEN +
   32 +
   2 +
   1 +
   U32_LEN +
   U32_LEN +
   1 +
   MAX_BOOK_OPERATORS * ADDRESS_LEN;
export const ACTIVE_BOOK_HEADER_LEN =
   1 +
   1 +
   U64_LEN +
   32 +
   1 +
   1 +
   MAX_BOOK_OPERATORS * ADDRESS_LEN +
   2 +
   2 +
   U32_LEN +
   2 +
   2 +
   U32_LEN +
   1 +
   MAX_BOOK_OPERATORS +
   128 * CACHED_ISLAND_LEN;
export const ACTIVE_BOOK_LEGS_HEADER_LEN = 2;
export const BOOK_ROW_LEN = 32 + U64_LEN + U64_LEN + U64_LEN + U32_LEN + 1 + 1 + 2;
export const BOOK_LEG_LEN = EVENT_ID_WIRE_SIZE + U64_LEN + 2 + 1 + 1 + 1 + U64_LEN + U32_LEN;
export const STACK_FRAME_LEN = 32 + 32 + 32 + MAX_FRAME_DROPS * U32_LEN + MAX_FRAME_DROPS + 1 + 7;
export const PROOF_SESSION_BASE_LEN =
   1 +
   1 +
   1 +
   ADDRESS_LEN +
   U64_LEN +
   U64_LEN +
   U64_LEN +
   U64_LEN +
   1 +
   U64_LEN +
   2 +
   MAX_ISLAND_ROWS * 2 +
   MAX_ISLAND_ROWS * 2 +
   1 +
   2 +
   1 +
   2 +
   2 +
   1 +
   1 +
   16 +
   MAX_STACK_DEPTH * STACK_FRAME_LEN;
export const PROOF_SESSION_LEN = PROOF_SESSION_BASE_LEN;

export const GROW_ACTIVE_BOOK_IX_LEN = U32_LEN + U32_LEN;
export const GROW_MODE1_LOG_BUF_IX_LEN = U32_LEN;

export type CachedIsland = {
   capC: bigint;
   opMask: number;
   liveRows: number;
   flags: number;
   rowsHash: Uint8Array;
};

export type DeltaStageAccountData = {
   discriminator: number;
   bump: number;
   payer: Address;
   baseSeq: bigint;
   baseLogHash: Uint8Array;
   baseNumRows: number;
   stagedSeq: bigint;
   stagedLogHash: Uint8Array;
   stagedNumRows: number;
   committed: boolean;
   applyOff: number;
   opsLen: number;
   stagedNumOperators: number;
   stagedOperators: Address[];
   opsData: Uint8Array;
};

export type CarryCleanIslandsIxData = {
   islandId: number;
   rowIndices: number[];
};

export type BookRow = {
   ticketTypeHash: Uint8Array;
   stake: bigint;
   reservedProfit: bigint;
   modifiedWinMaxProfit: bigint;
   legStart: number;
   numLegs: number;
   flags: number;
   islandId: number;
};

export type ActiveBookRowsAccountData = {
   discriminator: number;
   bump: number;
   syncedSeq: bigint;
   syncedLogHash: Uint8Array;
   sessionLocked: number;
   numOperators: number;
   operators: Address[];
   numRows: number;
   liveRows: number;
   legPoolLen: number;
   compactReadRow: number;
   compactWriteRow: number;
   compactWriteLeg: number;
   compactNewNumOps: number;
   compactOpRemap: Uint8Array;
   cachedIslands: CachedIsland[];
   rows: BookRow[];
};

export type BookLeg = {
   eventId: EventId;
   player: bigint;
   mkt: number;
   period: number;
   operatorIdx: number;
   side: number;
   rollbackDeadline: bigint;
   oddsScaled: bigint;
};

export type ActiveBookLegsAccountData = {
   discriminator: number;
   bump: number;
   legs: BookLeg[];
};

export type StackFrame = {
   fullMask: bigint[];
   modMask: bigint[];
   stakeOnlyMask: bigint[];
   dropLegs: number[];
   dropMeta: Uint8Array;
   numDrops: number;
};

export type ProofSessionAccountData = {
   discriminator: number;
   bump: number;
   sessionActive: boolean;
   payer: Address;
   startedAt: bigint;
   snapTs: bigint;
   snapSeq: bigint;
   runningTotalC: bigint;
   islandActive: boolean;
   islandCapC: bigint;
   islandLen: number;
   islandRows: number[];
   islandWeights: number[];
   stackLen: number;
   verifiedRowCursor: number;
   leafEvalActive: number;
   leafEvalNextCell: number;
   leafEvalLocalRow: number;
   leafEvalLegIdx: number;
   lastIslandCacheable: boolean;
   carriedIslandMask: bigint[];
   stack: StackFrame[];
   coveredBps: number[];
};

export type GrowActiveBookIxData = {
   addRowsBytes: number;
   addLegsBytes: number;
};

export type DeltaAddNewLeg = {
   eventId: EventId;
   player: bigint;
   mkt: number;
   period: number;
   operator: Address;
   side: number;
   rollbackDeadline: bigint;
   oddsScaled: bigint;
};

export type DeltaOp =
   | { op: 'addExisting'; rowIdx: number; stake: bigint; reservedProfit: bigint }
   | {
        op: 'addNew';
        kind: number;
        stake: bigint;
        reservedProfit: bigint;
        legs: DeltaAddNewLeg[];
     }
   | { op: 'remove'; rowIdx: number; stake: bigint; reservedProfit: bigint }
   | {
        op: 'rollbackExisting';
        fromRowIdx: number;
        toRowIdx: number;
        stake: bigint;
        reservedProfit: bigint;
     }
   | {
        op: 'rollbackNew';
        fromRowIdx: number;
        kind: number;
        stake: bigint;
        reservedProfit: bigint;
        legs: DeltaAddNewLeg[];
     };

export type StartIslandIxData = {
   islandCapC: bigint;
   rowIndices: number[];
   /** Optional per-row fractional weights in bps (`1..=10_000`). Defaults to `10_000` when omitted. */
   rowWeights?: number[];
};

export type TreeOp =
   | { op: 'splitMarket'; localRow: number; legIdx: number }
   | { op: 'leafSum' }
   | { op: 'leafCliques'; groupMasks: bigint[][] }
   | { op: 'leafEventGrid'; localRow: number; legIdx: number }
   | { op: 'leafEventStaircase'; localRow: number; legIdx: number }
   | { op: 'leafFightGrid'; localRow: number; legIdx: number }
   | {
        op: 'leafGridChunk';
        kind: number;
        localRow: number;
        legIdx: number;
        cellStart: number;
        cellEnd: number;
     };

export type GetQuoteIxData = {
   instructionDiscriminator: number;
   amount: bigint;
   oddsScaled: bigint;
   marketId: MarketId;
   side: number;
   eventGameState: EventGameState;
   eventStateSequence: number;
};

export type FillBetQuoteIxData = {
   instructionDiscriminator: number;
   amountToFill: bigint;
   oddsScaled: bigint;
   marketId: MarketId;
   side: number;
   eventGameState: EventGameState;
   eventStateSequence: number;
   amountToSend: bigint;
};

export type GetQuoteParlayIxData = {
   instructionDiscriminator: number;
   amount: bigint;
   oddsScaled: bigint;
   isNegated: boolean;
   numLegs: number;
   legs: ParlayLegSel[];
};

/** High-level MM `get_quote` payload (SDK maps `minOddsScaled` → wire `odds_scaled`). */
export type MmGetQuote = {
   amount: bigint;
   minOddsScaled: bigint;
   side: number;
   eventGameState: EventGameState;
   eventStateSequence: number;
   marketId: MarketId;
};

/** High-level MM `get_quote_parlay` payload (same legs as `fill_parlay`). */
export type MmGetQuoteParlay = {
   amount: bigint;
   /** Minimum combined scaled odds hint; wire field `odds_scaled` on `GetQuoteParlayIxData`. */
   minOddsScaled: bigint;
   isNegated: boolean;
   legs: ParlayLegSel[];
};

export type FillParlayQuoteIxData = {
   instructionDiscriminator: number;
   amountToFill: bigint;
   oddsScaled: bigint;
   amountToSend: bigint;
};

export type GetCashoutQuoteIxData = {
   instructionDiscriminator: number;
   amount: bigint;
   payout: bigint;
   minPayout: bigint;
   marketId: MarketId;
   side: number;
   eventGameState: EventGameState;
   eventStateSequence: number;
};

export type FillCashoutQuoteIxData = {
   instructionDiscriminator: number;
   amount: bigint;
   amountToSend: bigint;
   marketId: MarketId;
   side: number;
   eventGameState: EventGameState;
   eventStateSequence: number;
};

export type GetCashoutQuoteParlayIxData = {
   instructionDiscriminator: number;
   amount: bigint;
   payout: bigint;
   minPayout: bigint;
   isNegated: boolean;
   numLegs: number;
   legs: ParlayLegSel[];
};

export type FillCashoutParlayQuoteIxData = {
   instructionDiscriminator: number;
   amount: bigint;
   amountToSend: bigint;
};

/** High-level MM `get_cashout_quote` payload (maps to {@link GetCashoutQuoteIxData} wire). */
export type MmGetCashoutQuote = {
   amount: bigint;
   payout: bigint;
   minPayout: bigint;
   marketId: MarketId;
   side: number;
   eventGameState: EventGameState;
   eventStateSequence: number;
};

/** High-level MM `get_cashout_quote_parlay` payload (same legs as {@link FillParlayCashoutIxData}). */
export type MmGetCashoutQuoteParlay = {
   amount: bigint;
   payout: bigint;
   minPayout: bigint;
   isNegated: boolean;
   legs: ParlayLegSel[];
};

export type CloseOldResultTarget =
   | { kind: 'eventSeq'; eventId: EventId }
   | { kind: 'eventResult'; eventId: EventId; period: number }
   | { kind: 'marketResult'; eventId: EventId; player: bigint; mkt: number; period: number };

export type DecodedAggregatorInstruction =
   | { kind: 'initProgram' }
   | { kind: 'changeConfigStatus'; status: 0 | 1 }
   | { kind: 'setLiveCashoutDelay'; liveCashoutDelay: number }
   | { kind: 'setLiveRollbackBucketSecs'; liveRollbackBucketSecs: number }
   | { kind: 'transferAuthority' }
   | { kind: 'registerMm' }
   | { kind: 'deregisterMm' }
   | { kind: 'initFreebetIssuer' }
   | { kind: 'removeFreebetIssuer' }
   | { kind: 'withdrawFreebetFunds'; amount: bigint }
   | { kind: 'issueFreebet'; data: IssueFreebetIxData }
   | { kind: 'revokeFreebet'; freebetId: number }
   | { kind: 'issueBoost'; data: IssueBoostIxData }
   | { kind: 'revokeBoost'; boostId: number }
   | { kind: 'fillBet'; data: FillBetIxData }
   | { kind: 'fillRfqBet'; data: FillRfqBetIxData }
   | { kind: 'fillParlay'; data: FillParlayIxData }
   | { kind: 'fillRfqParlay'; data: FillRfqParlayIxData }
   | { kind: 'freebetFillBet'; freebetId: number; data: FillBetIxData }
   | { kind: 'freebetFillParlay'; freebetId: number; data: FillParlayIxData }
   | { kind: 'freebetFillRfqBet'; freebetId: number; data: FillRfqBetIxData }
   | { kind: 'freebetFillRfqParlay'; freebetId: number; data: FillRfqParlayIxData }
   | { kind: 'boostedFillBet'; boostId: number; data: FillBetIxData }
   | { kind: 'boostedFillParlay'; boostId: number; data: FillParlayIxData }
   | { kind: 'boostedFillRfqBet'; boostId: number; data: FillRfqBetIxData }
   | { kind: 'boostedFillRfqParlay'; boostId: number; data: FillRfqParlayIxData }
   | { kind: 'fillCashout'; data: FillCashoutIxData }
   | { kind: 'fillParlayCashout'; data: FillParlayCashoutIxData }
   | { kind: 'fillRfqCashout'; data: FillRfqCashoutIxData }
   | { kind: 'fillRfqParlayCashout'; data: FillRfqParlayCashoutIxData }
   | { kind: 'claimCashoutEscrow' }
   | { kind: 'revertCashout' }
   | { kind: 'getQuoteProxy'; data: FillBetIxData }
   | { kind: 'getParlayQuoteProxy'; data: FillParlayIxData }
   | { kind: 'getMarketQuotesProxy'; data: FillBetIxData }
   | { kind: 'getCashoutQuoteProxy'; data: FillCashoutIxData }
   | { kind: 'getParlayCashoutQuoteProxy'; data: FillParlayCashoutIxData }
   | { kind: 'postEventResult'; data: PostEventResultIxData }
   | { kind: 'postMarketResult'; data: PostMarketResultIxData }
   | { kind: 'postEventSeq'; data: PostEventSeqIxData }
   | { kind: 'rollbackBet'; legIndices: Uint8Array }
   | { kind: 'applyResultsToParlay'; legIndices: Uint8Array }
   | { kind: 'closeOldResult'; target: CloseOldResultTarget }
   | { kind: 'settleBet' }
   | { kind: 'settleParlay'; earlyLossLegIdx?: number }
   | { kind: 'settleFreebet' }
   | { kind: 'settleFreebetParlay'; earlyLossLegIdx?: number }
   | { kind: 'settleBoostedBet' }
   | { kind: 'settleBoostedParlay'; earlyLossLegIdx?: number }
   | { kind: 'createNettingAccount'; data: CreateNettingIxData }
   | { kind: 'crankLiveNetting' }
   | { kind: 'setNettingRouteFreeze'; data: NettingScopeIxData; frozen: boolean }
   | { kind: 'closeNettingAccount'; data: NettingScopeIxData }
   | { kind: 'setNettingOperatorApproved'; operator: Address; approved: boolean }
   | { kind: 'setVaultPortfolioMode'; portfolioMode: 0 | 1 | 2 }
   | { kind: 'migrateBetMode0ToMode1'; fillerIndex: number }
   | { kind: 'migrateBetMode1ToMode0'; fillerIndex: number }
   | { kind: 'migrateParlayMode0ToMode1' }
   | { kind: 'migrateParlayMode1ToMode0' }
   | { kind: 'growMode1LogBuf'; addBytes: number }
   | { kind: 'growActiveBook'; data: GrowActiveBookIxData }
   | { kind: 'compactActiveBook'; maxRows?: number; maxLegs?: number }
   | { kind: 'closeActiveBook' }
   | { kind: 'snapshotPortfolio' }
   | { kind: 'applyLogDelta'; ops: DeltaOp[] }
   | { kind: 'startProofSession' }
   | { kind: 'startIsland'; data: StartIslandIxData }
   | { kind: 'stepVerifyTree'; ops: TreeOp[] }
   | { kind: 'finalizeProofSession'; maxRows?: number }
   | { kind: 'abortProofSession' }
   | { kind: 'stageLogDelta'; ops: DeltaOp[] }
   | { kind: 'commitStagedDeltas'; maxOps?: number }
   | { kind: 'abortDeltaStage' }
   | { kind: 'growProofSession'; addBytes: number }
   | { kind: 'closeProofSession' }
   | { kind: 'emitMode1Log'; payload: Uint8Array }
   | { kind: 'carryCleanIslands'; data: CarryCleanIslandsIxData }
   | { kind: 'cacheLastIsland'; slot?: number }
   | { kind: 'setMmBlacklist'; blacklisted: boolean }
   | { kind: 'withdrawFromLiabilityAccount'; amount: bigint }
   | { kind: 'message'; message: Uint8Array }
   | { kind: 'writeArbitraryData'; data: Uint8Array }
   | { kind: 'forceClosePda' };

export type DecodedAccountData =
   | { kind: 'betAccount'; data: BetAccountData }
   | { kind: 'parlayBetAccount'; data: ParlayBetAccountData }
   | { kind: 'mmListAccount'; data: MmListAccountData }
   | { kind: 'configAccount'; data: ConfigAccountData }
   | { kind: 'mmEncumbranceAccount'; data: MmEncumbranceAccountData }
   | { kind: 'nettingAccount'; data: NettingAccountData }
   | { kind: 'mmInfoAccount'; data: MmInfoAccountData }
   | { kind: 'cashoutEscrowAccount'; data: CashoutEscrowAccountData }
   | { kind: 'cashoutAccount'; data: CashoutAccountData }
   | { kind: 'cashoutParlayAccount'; data: CashoutParlayAccountData }
   | { kind: 'freebetIssuerAccount'; data: FreebetIssuerAccountData }
   | { kind: 'freebetAccount'; data: FreebetAccountData }
   | { kind: 'boostAccount'; data: BoostAccountData }
   | { kind: 'eventResultAccount'; data: EventResultAccountData }
   | { kind: 'marketResultAccount'; data: MarketResultAccountData }
   | { kind: 'eventSeqAccount'; data: EventSeqAccountData }
   | { kind: 'activeBookRowsAccount'; data: ActiveBookRowsAccountData }
   | { kind: 'activeBookLegsAccount'; data: ActiveBookLegsAccountData }
   | { kind: 'proofSessionAccount'; data: ProofSessionAccountData }
   | { kind: 'deltaStageAccount'; data: DeltaStageAccountData };