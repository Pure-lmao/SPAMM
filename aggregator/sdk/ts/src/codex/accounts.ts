import {
   fixDecoderSize,
   getAddressDecoder,
   getAddressEncoder,
   getArrayDecoder,
   getArrayEncoder,
   getBytesDecoder,
   getBytesEncoder,
   getStructDecoder,
   getStructEncoder,
   getU16Decoder,
   getU16Encoder,
   getU32Decoder,
   getU32Encoder,
   getU64Decoder,
   getU64Encoder,
   getU8Decoder,
   getU8Encoder,
   transformDecoder,
   transformEncoder,
   type Address,
   type Decoder,
   type Encoder,
   type ReadonlyUint8Array,
} from '@solana/kit';

import {
   ADDRESS_LEN,
   BOXING_FIGHT_GRID_CELLS,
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
   MAX_PROMO_ALLOWED_MMS,
   MAX_PROMO_ALLOWED_OPERATORS,
   MAX_RFQ_PARLAY_LEGS,
   MAX_STACK_DEPTH,
   MMA_FIGHT_GRID_CELLS,
   MM_INFO_RFQ_LINES,
   MODE1_LOG_BUF_HEADER_LEN,
   MODE1_LOG_BUF_MAGIC,
   SYSTEM_PROGRAM_ID,
   U64_LEN,
} from '../constants';

import {
   ACTIVE_BOOK_HEADER_LEN,
   ACTIVE_BOOK_LEGS_DISCRIMINATOR,
   ACTIVE_BOOK_LEGS_HEADER_LEN,
   ACTIVE_BOOK_ROWS_DISCRIMINATOR,
   BET_ACCOUNT_DISCRIMINATOR,
   BET_ACCOUNT_HEADER_LEN,
   BET_ACCOUNT_MIN_LEN,
   BET_FILLER_WIRE_LEN,
   BOOK_LEG_LEN,
   BOOK_ROW_LEN,
   BOOST_ACCOUNT_DISCRIMINATOR,
   BOOST_ACCOUNT_HEADER_LEN,
   CASHOUT_ACCOUNT_DISCRIMINATOR,
   CASHOUT_ACCOUNT_HEADER_LEN,
   CASHOUT_ACCOUNT_MIN_LEN,
   CASHOUT_ESCROW_DISCRIMINATOR,
   CASHOUT_ESCROW_LEN,
   CASHOUT_PARLAY_ACCOUNT_DISCRIMINATOR,
   CASHOUT_PARLAY_ACCOUNT_MIN_LEN,
   CASHOUT_PARLAY_HEADER_LEN,
   CASHOUT_PARLAY_LEG_WIRE_LEN,
   CONFIG_PDA_DISCRIMINATOR,
   CONFIG_PDA_LEN,
   DELTA_STAGE_DISCRIMINATOR,
   DELTA_STAGE_HEADER_LEN,
   DYN2D_HEADER_LEN,
   EVENT_RESULT_DISCRIMINATOR,
   EVENT_RESULT_LEN,
   EVENT_SEQ_DISCRIMINATOR,
   EVENT_SEQ_ENTRY_LEN,
   EVENT_SEQ_HEADER_LEN,
   EVENT_STATE_DISCRIMINATOR,
   EVENT_STATE_HEADER_LEN,
   EventResultStatus,
   MAX_EVENT_SEQ_ENTRIES,
   eventSeqAccountLen,
   type EventSeqAccountData,
   type EventSeqEntry,
   FIXED_GRID_ACCOUNT_LEN,
   FREEBET_ACCOUNT_DISCRIMINATOR,
   FREEBET_ACCOUNT_HEADER_LEN,
   FREEBET_ISSUER_DISCRIMINATOR,
   FREEBET_ISSUER_LEN,
   MARKET_RESULT_DISCRIMINATOR,
   MARKET_RESULT_LEN,
   MM_CONFIG_PDA_HEADER_LEN,
   MM_ENCUMBRANCE_PDA_LEN,
   MM_INFO_DISCRIMINATOR,
   MM_INFO_LEN,
   MM_LIST_HEADER_LEN,
   MM_MARKET_DATA_PDA_MIN_LEN,
   MarketResultStatus,
   NETTING_COMMON_HEADER_LEN,
   NETTING_PDA_DISCRIMINATOR,
   NettingKind,
   PARLAY_BET_ACCOUNT_DISCRIMINATOR,
   PARLAY_BET_ACCOUNT_MIN_LEN,
   PARLAY_BET_HEADER_LEN,
   PROOF_SESSION_DISCRIMINATOR,
   PROOF_SESSION_LEN,
   PromoState,
   SEP1D_ACCOUNT_LEN,
   Sport,
   betAccountLen,
   boostAccountLen,
   cashoutAccountLen,
   cashoutParlayAccountLen,
   freebetAccountLen,
   parlayBetAccountLen,
   type ActiveBookLegsAccountData,
   type ActiveBookRowsAccountData,
   type BetAccountData,
   type BetFiller,
   type BookLeg,
   type BookRow,
   type CachedIsland,
   type BoostAccountData,
   type CashoutAccountData,
   type CashoutEscrowAccountData,
   type CashoutParlayAccountData,
   type CashoutParlayLeg,
   type ConfigAccountData,
   type DecodedAccountData,
   type DeltaStageAccountData,
   type EventResultAccountData,
   type EventStateData,
   type FreebetAccountData,
   type FreebetIssuerAccountData,
   type MMConfigAccountData,
   type MarketResultAccountData,
   type MmEncumbranceAccountData,
   type MmInfoAccountData,
   type MmListAccountData,
   type MmMarketDataAccountData,
   type Mode1LogBufferHeader,
   type Mode1RingRecord,
   type NettingAccountData,
   type NettingCommonHeader,
   type ParlayBetAccountData,
   type ProofSessionAccountData,
   type StackFrame,
} from '../types';


import {
   addrDecoder,
   addrEncoder,
   decodeAddressList,
   getBetResultU8Decoder,
   getBetResultU8Encoder,
   getBoolU8Decoder,
   getBoolU8Encoder,
   getEventGameStateDecoder,
   getEventGameStateEncoder,
   getEventIdDecoder,
   getEventIdEncoder,
   getHash32Decoder,
   getHash32Encoder,
   getMarketIdDecoder,
   getMarketIdEncoder,
   getU32BigintDecoder,
   getU32BigintEncoder,
} from './shared';

import { decodeLiveParlayLegsBytes } from './fill';

const getBetFillerWireEncoder = (): Encoder<BetFiller> =>
   getStructEncoder([
      ['mmAddress', getAddressEncoder()],
      ['amount', getU64Encoder()],
      ['reservedProfit', getU64Encoder()],
      ['oddsScaled', getU32BigintEncoder('oddsScaled')],
      ['nettingRoute', getU8Encoder()],
      ['mode1FillSeq', getU64Encoder()],
   ]);

const getBetFillerWireDecoder = (): Decoder<BetFiller> =>
   getStructDecoder([
      ['mmAddress', getAddressDecoder()],
      ['amount', getU64Decoder()],
      ['reservedProfit', getU64Decoder()],
      ['oddsScaled', getU32BigintDecoder()],
      ['nettingRoute', getU8Decoder()],
      ['mode1FillSeq', getU64Decoder()],
   ]);

const getBetAccountHeaderDecoder = (): Decoder<Omit<BetAccountData, 'fillers'>> =>
   getStructDecoder([
      ['discriminator', getU8Decoder()],
      ['bump', getU8Decoder()],
      ['owner', getAddressDecoder()],
      ['frontend', getAddressDecoder()],
      ['feepayer', getAddressDecoder()],
      ['betId', getU64Decoder()],
      ['marketId', getMarketIdDecoder()],
      ['side', getU8Decoder()],
      ['amount', getU64Decoder()],
      ['payout', getU64Decoder()],
      ['timestamp', getU64Decoder()],
      ['rollbackDeadline', getU64Decoder()],
      ['mode0LiveCranked', getBoolU8Decoder()],
      ['promoType', getU8Decoder()],
      ['promoAccount', getAddressDecoder()],
      ['eventStateSequence', getU16Decoder()],
      ['eventGameState', getEventGameStateDecoder()],
      ['result', getBetResultU8Decoder()],
      ['numFillers', getU8Decoder()],
      ['hasLiveEscrow', getBoolU8Decoder()],
   ]);

function encodeLiveBetFillersBytes(fillers: readonly BetFiller[], numFillers: number): Uint8Array {
   if (numFillers < 1 || numFillers > MAX_NUMBER_OF_MMS) {
      throw new RangeError(`bet numFillers invalid: ${numFillers}`);
   }
   if (fillers.length < numFillers) {
      throw new RangeError(`bet fillers length ${fillers.length} < numFillers ${numFillers}`);
   }
   const enc = getBetFillerWireEncoder();
   const out = new Uint8Array(numFillers * BET_FILLER_WIRE_LEN);
   for (let i = 0; i < numFillers; i++) {
      out.set(enc.encode(fillers[i]!), i * BET_FILLER_WIRE_LEN);
   }
   return out;
}

function decodeLiveBetFillersBytes(bytes: ReadonlyUint8Array, numFillers: number): BetFiller[] {
   if (numFillers < 1 || numFillers > MAX_NUMBER_OF_MMS) {
      throw new RangeError(`bet numFillers invalid: ${numFillers}`);
   }
   const expected = numFillers * BET_FILLER_WIRE_LEN;
   if (bytes.length !== expected) {
      throw new RangeError(`bet fillers bytes ${bytes.length}; expected ${expected}`);
   }
   const dec = getBetFillerWireDecoder();
   const fillers: BetFiller[] = [];
   for (let i = 0; i < numFillers; i++) {
      const off = i * BET_FILLER_WIRE_LEN;
      fillers.push(dec.decode(bytes.subarray(off, off + BET_FILLER_WIRE_LEN)));
   }
   return fillers;
}

/** On-chain layout: `BetAccountHeader` + `BetFiller` × `numFillers`. */
export const getBetAccountDataEncoder = (): Encoder<BetAccountData> =>
   transformEncoder(
      getStructEncoder([
         ['discriminator', getU8Encoder()],
         ['bump', getU8Encoder()],
         ['owner', getAddressEncoder()],
         ['frontend', getAddressEncoder()],
         ['feepayer', getAddressEncoder()],
         ['betId', getU64Encoder()],
         ['marketId', getMarketIdEncoder()],
         ['side', getU8Encoder()],
         ['amount', getU64Encoder()],
         ['payout', getU64Encoder()],
         ['timestamp', getU64Encoder()],
         ['rollbackDeadline', getU64Encoder()],
         ['mode0LiveCranked', getBoolU8Encoder()],
         ['promoType', getU8Encoder()],
         ['promoAccount', getAddressEncoder()],
         ['eventStateSequence', getU16Encoder()],
         ['eventGameState', getEventGameStateEncoder()],
         ['result', getBetResultU8Encoder()],
         ['numFillers', getU8Encoder()],
         ['hasLiveEscrow', getBoolU8Encoder()],
         ['fillersBytes', getBytesEncoder()],
      ]),
      (data) => ({
         discriminator: data.discriminator,
         bump: data.bump,
         owner: data.owner,
         frontend: data.frontend,
         feepayer: data.feepayer,
         betId: data.betId,
         marketId: data.marketId,
         side: data.side,
         amount: data.amount,
         payout: data.payout,
         timestamp: data.timestamp,
         rollbackDeadline: data.rollbackDeadline,
         mode0LiveCranked: data.mode0LiveCranked,
         promoType: data.promoType,
         promoAccount: data.promoAccount,
         eventStateSequence: data.eventStateSequence,
         eventGameState: data.eventGameState,
         result: data.result,
         numFillers: data.numFillers,
         hasLiveEscrow: data.hasLiveEscrow,
         fillersBytes: encodeLiveBetFillersBytes(data.fillers, data.numFillers),
      }),
   );

export const getBetAccountDataDecoder = (): Decoder<BetAccountData> =>
   transformDecoder(
      getStructDecoder([
         ['discriminator', getU8Decoder()],
         ['bump', getU8Decoder()],
         ['owner', getAddressDecoder()],
         ['frontend', getAddressDecoder()],
         ['feepayer', getAddressDecoder()],
         ['betId', getU64Decoder()],
         ['marketId', getMarketIdDecoder()],
         ['side', getU8Decoder()],
         ['amount', getU64Decoder()],
         ['payout', getU64Decoder()],
         ['timestamp', getU64Decoder()],
         ['rollbackDeadline', getU64Decoder()],
         ['mode0LiveCranked', getBoolU8Decoder()],
         ['promoType', getU8Decoder()],
         ['promoAccount', getAddressDecoder()],
         ['eventStateSequence', getU16Decoder()],
         ['eventGameState', getEventGameStateDecoder()],
         ['result', getBetResultU8Decoder()],
         ['numFillers', getU8Decoder()],
         ['hasLiveEscrow', getBoolU8Decoder()],
         ['fillersBytes', getBytesDecoder()],
      ]),
      (decoded) => ({
         discriminator: decoded.discriminator,
         bump: decoded.bump,
         owner: decoded.owner,
         frontend: decoded.frontend,
         feepayer: decoded.feepayer,
         betId: decoded.betId,
         marketId: decoded.marketId,
         side: decoded.side,
         amount: decoded.amount,
         payout: decoded.payout,
         timestamp: decoded.timestamp,
         rollbackDeadline: decoded.rollbackDeadline,
         mode0LiveCranked: decoded.mode0LiveCranked,
         promoType: decoded.promoType,
         promoAccount: decoded.promoAccount,
         eventStateSequence: decoded.eventStateSequence,
         eventGameState: decoded.eventGameState,
         result: decoded.result,
         numFillers: decoded.numFillers,
         hasLiveEscrow: decoded.hasLiveEscrow,
         fillers: decodeLiveBetFillersBytes(decoded.fillersBytes, decoded.numFillers),
      }),
   );

export const decodeBetAccountData = (data: ReadonlyUint8Array): BetAccountData =>
   decodeBetAccountDataStrict(data);

const getNettingCommonHeaderDecoder = (): Decoder<NettingCommonHeader> =>
   getStructDecoder([
      ['discriminator', getU8Decoder()],
      ['bump', getU8Decoder()],
      [
         'nettingKind',
         transformDecoder(getU8Decoder(), (b: number): NettingKind => {
            if (
               b !== NettingKind.FixedScorelineGrid &&
               b !== NettingKind.Dynamic2DStaircase &&
               b !== NettingKind.Separate1DStaircases &&
               b !== NettingKind.FightGrid
            ) {
               throw new RangeError(`invalid NettingKind: ${b}`);
            }
            return b as NettingKind;
         }),
      ],
      ['period', getU8Decoder()],
      ['eventId', getEventIdDecoder()],
      ['routeNewToMode1', getU8Decoder()],
      ['eventCancelledPayout', getU64Decoder()],
   ]);

function readU64Array(dv: DataView, offset: number, count: number): bigint[] {
   const out: bigint[] = [];
   for (let i = 0; i < count; i++) {
      out.push(dv.getBigUint64(offset + i * U64_LEN, true));
   }
   return out;
}

function readI16Array(dv: DataView, offset: number, count: number): number[] {
   const out: number[] = [];
   for (let i = 0; i < count; i++) {
      out.push(dv.getInt16(offset + i * 2, true));
   }
   return out;
}

export const decodeNettingAccountData = (data: ReadonlyUint8Array): NettingAccountData => {
   if (data.length < NETTING_COMMON_HEADER_LEN) {
      throw new RangeError(
         `netting account data length ${data.length} < header ${NETTING_COMMON_HEADER_LEN}`,
      );
   }
   const bytes = new Uint8Array(data);
   const header = getNettingCommonHeaderDecoder().decode(
      bytes.subarray(0, NETTING_COMMON_HEADER_LEN),
   );
   if (header.discriminator !== NETTING_PDA_DISCRIMINATOR) {
      throw new RangeError(
         `netting discriminator ${header.discriminator}; expected ${NETTING_PDA_DISCRIMINATOR}`,
      );
   }
   const dv = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
   if (header.nettingKind === NettingKind.FixedScorelineGrid) {
      if (bytes.length < FIXED_GRID_ACCOUNT_LEN) {
         throw new RangeError(
            `fixed grid netting len ${bytes.length} < ${FIXED_GRID_ACCOUNT_LEN}`,
         );
      }
      const peakLiability = dv.getBigUint64(NETTING_COMMON_HEADER_LEN, true);
      const cells = readU64Array(dv, NETTING_COMMON_HEADER_LEN + U64_LEN, FIXED_GRID_CELLS);
      return {
         ...header,
         nettingKind: NettingKind.FixedScorelineGrid,
         peakLiability,
         cells,
      };
   }
   if (header.nettingKind === NettingKind.FightGrid) {
      const cellCount =
         header.eventId.sport === Sport.Mma
            ? MMA_FIGHT_GRID_CELLS
            : header.eventId.sport === Sport.Boxing
              ? BOXING_FIGHT_GRID_CELLS
              : 0;
      const minLen = NETTING_COMMON_HEADER_LEN + U64_LEN + cellCount * U64_LEN;
      if (cellCount === 0 || bytes.length < minLen) {
         throw new RangeError(`fight grid netting len ${bytes.length} < ${minLen}`);
      }
      const peakLiability = dv.getBigUint64(NETTING_COMMON_HEADER_LEN, true);
      const cells = readU64Array(dv, NETTING_COMMON_HEADER_LEN + U64_LEN, cellCount);
      return {
         ...header,
         nettingKind: NettingKind.FightGrid,
         peakLiability,
         cells,
      };
   }
   if (header.nettingKind === NettingKind.Dynamic2DStaircase) {
      if (bytes.length < DYN2D_HEADER_LEN) {
         throw new RangeError(`dyn2d netting len ${bytes.length} < header ${DYN2D_HEADER_LEN}`);
      }
      const numMarginCuts = bytes[NETTING_COMMON_HEADER_LEN]!;
      const numTotalCuts = bytes[NETTING_COMMON_HEADER_LEN + 1]!;
      if (numMarginCuts > MAX_2D_MARGIN_CUTS || numTotalCuts > MAX_2D_TOTAL_CUTS) {
         throw new RangeError(
            `dyn2d cuts out of range: m=${numMarginCuts}, t=${numTotalCuts}`,
         );
      }
      const mCutsOff = NETTING_COMMON_HEADER_LEN + 2;
      const tCutsOff = mCutsOff + MAX_2D_MARGIN_CUTS * 2;
      const peakOff = tCutsOff + MAX_2D_TOTAL_CUTS * 2;
      const cellsOff = peakOff + U64_LEN;
      const cellCount = (numMarginCuts + 1) * (numTotalCuts + 1);
      if (bytes.length < cellsOff + cellCount * U64_LEN) {
         throw new RangeError(
            `dyn2d netting len ${bytes.length} < required ${cellsOff + cellCount * U64_LEN}`,
         );
      }
      return {
         ...header,
         nettingKind: NettingKind.Dynamic2DStaircase,
         numMarginCuts,
         numTotalCuts,
         marginCuts: readI16Array(dv, mCutsOff, numMarginCuts),
         totalCuts: readI16Array(dv, tCutsOff, numTotalCuts),
         peakLiability: dv.getBigUint64(peakOff, true),
         cells: readU64Array(dv, cellsOff, cellCount),
      };
   }
   if (bytes.length < SEP1D_ACCOUNT_LEN) {
      throw new RangeError(`sep1d netting len ${bytes.length} < ${SEP1D_ACCOUNT_LEN}`);
   }
   const numMarginCuts = bytes[NETTING_COMMON_HEADER_LEN]!;
   const numTotalCuts = bytes[NETTING_COMMON_HEADER_LEN + 1]!;
   if (numMarginCuts > MAX_1D_CUTS || numTotalCuts > MAX_1D_CUTS) {
      throw new RangeError(`sep1d cuts out of range: m=${numMarginCuts}, t=${numTotalCuts}`);
   }
   const mPeakOff = NETTING_COMMON_HEADER_LEN + 2;
   const tPeakOff = mPeakOff + U64_LEN;
   const mCutsOff = tPeakOff + U64_LEN;
   const tCutsOff = mCutsOff + MAX_1D_CUTS * 2;
   const mCellsOff = tCutsOff + MAX_1D_CUTS * 2;
   const tCellsOff = mCellsOff + MAX_1D_CELLS * U64_LEN;
   return {
      ...header,
      nettingKind: NettingKind.Separate1DStaircases,
      numMarginCuts,
      numTotalCuts,
      marginPeak: dv.getBigUint64(mPeakOff, true),
      totalPeak: dv.getBigUint64(tPeakOff, true),
      marginCuts: readI16Array(dv, mCutsOff, numMarginCuts),
      totalCuts: readI16Array(dv, tCutsOff, numTotalCuts),
      marginCells: readU64Array(dv, mCellsOff, numMarginCuts + 1),
      totalCells: readU64Array(dv, tCellsOff, numTotalCuts + 1),
   };
};

export const getConfigAccountDataEncoder = (): Encoder<ConfigAccountData> =>
   transformEncoder(
      getStructEncoder([
         ['discriminator', getU8Encoder()],
         ['status', getU8Encoder()],
         ['authority', getAddressEncoder()],
         ['liveCashoutDelay', getU32Encoder()],
         ['liveRollbackBucketSecs', getU32Encoder()],
         ['numNettingOperators', getU8Encoder()],
         ['nettingOperators', getArrayEncoder(addrEncoder, { size: MAX_APPROVED_NETTING_OPERATORS })],
      ]),
      (cfg: ConfigAccountData) => {
         if (cfg.nettingOperators.length > MAX_APPROVED_NETTING_OPERATORS) {
            throw new RangeError(
               `nettingOperators length ${cfg.nettingOperators.length} > ${MAX_APPROVED_NETTING_OPERATORS}`,
            );
         }
         const padded: Address[] = new Array<Address>(MAX_APPROVED_NETTING_OPERATORS).fill(
            SYSTEM_PROGRAM_ID,
         );
         for (let i = 0; i < cfg.nettingOperators.length; i++) {
            padded[i] = cfg.nettingOperators[i]!;
         }
         return {
            discriminator: cfg.discriminator,
            status: cfg.status,
            authority: cfg.authority,
            liveCashoutDelay: cfg.liveCashoutDelay,
            liveRollbackBucketSecs: cfg.liveRollbackBucketSecs,
            numNettingOperators: cfg.numNettingOperators,
            nettingOperators: padded,
         };
      },
   );

export const getConfigAccountDataDecoder = (): Decoder<ConfigAccountData> =>
   transformDecoder(
      getStructDecoder([
         ['discriminator', getU8Decoder()],
         ['status', getU8Decoder()],
         ['authority', getAddressDecoder()],
         ['liveCashoutDelay', getU32Decoder()],
         ['liveRollbackBucketSecs', getU32Decoder()],
         ['numNettingOperators', getU8Decoder()],
         ['nettingOperators', getArrayDecoder(addrDecoder, { size: MAX_APPROVED_NETTING_OPERATORS })],
      ]),
      (raw) => {
         if (raw.numNettingOperators > MAX_APPROVED_NETTING_OPERATORS) {
            throw new RangeError(
               `config numNettingOperators ${raw.numNettingOperators} > ${MAX_APPROVED_NETTING_OPERATORS}`,
            );
         }
         return {
            discriminator: raw.discriminator,
            status: raw.status,
            authority: raw.authority,
            liveCashoutDelay: raw.liveCashoutDelay,
            liveRollbackBucketSecs: raw.liveRollbackBucketSecs,
            numNettingOperators: raw.numNettingOperators,
            nettingOperators: raw.nettingOperators.slice(0, raw.numNettingOperators),
         };
      },
   );

export const getEventStateDataEncoder = (): Encoder<EventStateData> =>
   getStructEncoder([
      ['discriminator', getU8Encoder()],
      ['bump', getU8Encoder()],
      ['eventId', getEventIdEncoder()],
      ['sequence', getU16Encoder()],
      ['gameState', getEventGameStateEncoder()],
   ]);

export const getEventStateDataDecoder = (): Decoder<EventStateData> =>
   getStructDecoder([
      ['discriminator', getU8Decoder()],
      ['bump', getU8Decoder()],
      ['eventId', getEventIdDecoder()],
      ['sequence', getU16Decoder()],
      ['gameState', getEventGameStateDecoder()],
   ]);


export const getMmEncumbranceAccountDataEncoder = (): Encoder<MmEncumbranceAccountData> =>
   getStructEncoder([
      ['discriminator', getU8Encoder()],
      ['bump', getU8Encoder()],
      ['encumbranceMode0', getU64Encoder()],
      ['encumbranceMode1', getU64Encoder()],
      ['openCashoutTickets', getU32Encoder()],
      ['portfolioMode', getU8Encoder()],
      ['seq', getU64Encoder()],
      ['logHash', getHash32Encoder()],
      ['openTotalPayoutMode1', getU64Encoder()],
      ['cumPayoutAdded', getU64Encoder()],
      ['cumPayoutsPaid', getU64Encoder()],
      ['postSnapUnverifiedLossReleased', getU64Encoder()],
      ['verifiedSeq', getU64Encoder()],
      ['verifiedLogHash', getHash32Encoder()],
      ['lastVerifiedTs', getU64Encoder()],
      ['snapSeq', getU64Encoder()],
      ['snapLogHash', getHash32Encoder()],
      ['snapCumPayoutAdded', getU64Encoder()],
      ['snapCumPayoutsPaid', getU64Encoder()],
      ['snapTs', getU64Encoder()],
      ['mmTokenAccount', getAddressEncoder()],
      ['mmLiabilityAta', getAddressEncoder()],
   ]);

export const getMmEncumbranceAccountDataDecoder = (): Decoder<MmEncumbranceAccountData> =>
   getStructDecoder([
      ['discriminator', getU8Decoder()],
      ['bump', getU8Decoder()],
      ['encumbranceMode0', getU64Decoder()],
      ['encumbranceMode1', getU64Decoder()],
      ['openCashoutTickets', getU32Decoder()],
      ['portfolioMode', getU8Decoder()],
      ['seq', getU64Decoder()],
      ['logHash', getHash32Decoder()],
      ['openTotalPayoutMode1', getU64Decoder()],
      ['cumPayoutAdded', getU64Decoder()],
      ['cumPayoutsPaid', getU64Decoder()],
      ['postSnapUnverifiedLossReleased', getU64Decoder()],
      ['verifiedSeq', getU64Decoder()],
      ['verifiedLogHash', getHash32Decoder()],
      ['lastVerifiedTs', getU64Decoder()],
      ['snapSeq', getU64Decoder()],
      ['snapLogHash', getHash32Decoder()],
      ['snapCumPayoutAdded', getU64Decoder()],
      ['snapCumPayoutsPaid', getU64Decoder()],
      ['snapTs', getU64Decoder()],
      ['mmTokenAccount', getAddressDecoder()],
      ['mmLiabilityAta', getAddressDecoder()],
   ]);

export const getMmMarketDataAccountDataEncoder = (): Encoder<MmMarketDataAccountData> =>
   getStructEncoder([
      ['discriminator', getU8Encoder()],
      ['bump', getU8Encoder()],
      ['marketId', getMarketIdEncoder()],
   ]);

export const getMmMarketDataAccountDataDecoder = (): Decoder<MmMarketDataAccountData> =>
   getStructDecoder([
      ['discriminator', getU8Decoder()],
      ['bump', getU8Decoder()],
      ['marketId', getMarketIdDecoder()],
   ]);

export const getMmAccountConfigEncoder = (): Encoder<MMConfigAccountData> =>
   getStructEncoder([
      ['discriminator', getU8Encoder()],
      ['bump', getU8Encoder()],
      ['admin', getAddressEncoder()],
      ['rfqSigner', getAddressEncoder()],
      ['allowRfqWithoutPdas', getBoolU8Encoder()],
   ]);

export const getMmAccountConfigDecoder = (): Decoder<MMConfigAccountData> =>
   getStructDecoder([
      ['discriminator', getU8Decoder()],
      ['bump', getU8Decoder()],
      ['admin', getAddressDecoder()],
      ['rfqSigner', getAddressDecoder()],
      ['allowRfqWithoutPdas', getBoolU8Decoder()],
   ]);

const getMmListAccountDataEncoder = (): Encoder<MmListAccountData> =>
   getStructEncoder([
      ['discriminator', getU8Encoder()],
      ['numberOfMms', getU16Encoder()],
      ['mmProgramAddresses', getArrayEncoder(addrEncoder, { size: 'remainder' })],
   ]);

const getMmListAccountDataDecoder = (): Decoder<MmListAccountData> =>
   getStructDecoder([
      ['discriminator', getU8Decoder()],
      ['numberOfMms', getU16Decoder()],
      ['mmProgramAddresses', getArrayDecoder(addrDecoder, { size: 'remainder' })],
   ]);

export const decodeMmListAccountData = (data: ReadonlyUint8Array): MmListAccountData => {
   if (data.length < MM_LIST_HEADER_LEN) {
      throw new RangeError(`mm_list data too short: ${data.length}`);
   }
   const decoded = getMmListAccountDataDecoder().decode(new Uint8Array(data));
   const expectLen = MM_LIST_HEADER_LEN + decoded.numberOfMms * ADDRESS_LEN;
   if (data.length !== expectLen) {
      throw new RangeError(`mm_list data length ${data.length} !== expected ${expectLen}`);
   }
   return decoded;
};

export const encodeMmListAccountData = (list: MmListAccountData): Uint8Array => {
   return new Uint8Array(getMmListAccountDataEncoder().encode(list));
};


const getParlayBetAccountHeaderDecoder = (): Decoder<Omit<ParlayBetAccountData, 'legs'>> =>
   getStructDecoder([
      ['discriminator', getU8Decoder()],
      ['bump', getU8Decoder()],
      ['owner', getAddressDecoder()],
      ['frontend', getAddressDecoder()],
      ['feepayer', getAddressDecoder()],
      ['betId', getU64Decoder()],
      ['amount', getU64Decoder()],
      ['payout', getU64Decoder()],
      ['timestamp', getU64Decoder()],
      ['rollbackDeadline', getU64Decoder()],
      ['lateRolledBackMask', getU64Decoder()],
      ['promoType', getU8Decoder()],
      ['promoAccount', getAddressDecoder()],
      ['fillerAddress', getAddressDecoder()],
      ['result', getBetResultU8Decoder()],
      ['numLegs', getU8Decoder()],
      ['isNegated', getBoolU8Decoder()],
      ['nettingModeFlags', getU8Decoder()],
      ['nettedGridProfit', getU64Decoder()],
      ['mode1FillSeq', getU64Decoder()],
      ['hasLiveEscrow', getBoolU8Decoder()],
   ]);


export const getCashoutEscrowEncoder = (): Encoder<CashoutEscrowAccountData> =>
   getStructEncoder([
      ['discriminator', getU8Encoder()],
      ['bump', getU8Encoder()],
      ['owner', getAddressEncoder()],
      ['feepayer', getAddressEncoder()],
      ['origBetId', getU64Encoder()],
      ['mint', getAddressEncoder()],
      ['cashoutId', getU64Encoder()],
      ['timestamp', getU64Encoder()],
      ['amount', getU64Encoder()],
      ['payoutRemoved', getU64Encoder()],
      ['payment', getU64Encoder()],
      ['marketMaker', getAddressEncoder()],
      ['isParlay', getBoolU8Encoder()],
      ['escrowAta', getAddressEncoder()],
   ]);

export const getCashoutEscrowDecoder = (): Decoder<CashoutEscrowAccountData> =>
   getStructDecoder([
      ['discriminator', getU8Decoder()],
      ['bump', getU8Decoder()],
      ['owner', getAddressDecoder()],
      ['feepayer', getAddressDecoder()],
      ['origBetId', getU64Decoder()],
      ['mint', getAddressDecoder()],
      ['cashoutId', getU64Decoder()],
      ['timestamp', getU64Decoder()],
      ['amount', getU64Decoder()],
      ['payoutRemoved', getU64Decoder()],
      ['payment', getU64Decoder()],
      ['marketMaker', getAddressDecoder()],
      ['isParlay', getBoolU8Decoder()],
      ['escrowAta', getAddressDecoder()],
   ]);

export const decodeCashoutEscrowAccountData = (data: ReadonlyUint8Array): CashoutEscrowAccountData => {
   if (data.length !== CASHOUT_ESCROW_LEN) {
      throw new RangeError(`cashout escrow len ${data.length}; expected ${CASHOUT_ESCROW_LEN}`);
   }
   const decoded = getCashoutEscrowDecoder().decode(new Uint8Array(data));
   if (decoded.discriminator !== CASHOUT_ESCROW_DISCRIMINATOR) {
      throw new RangeError(
         `cashout escrow discriminator ${decoded.discriminator}; expected ${CASHOUT_ESCROW_DISCRIMINATOR}`,
      );
   }
   return decoded;
};

export const getRfqRegisterLineDecoder = (): Decoder<{ expiry: bigint; makerSalt: bigint }> =>
   getStructDecoder([
      ['expiry', getU64Decoder()],
      ['makerSalt', getU64Decoder()],
   ]);

export const getMmInfoDecoder = (): Decoder<MmInfoAccountData> =>
   getStructDecoder([
      ['discriminator', getU8Decoder()],
      ['bump', getU8Decoder()],
      ['blacklisted', getBoolU8Decoder()],
      ['openVaults', getU8Decoder()],
      ['mmProgram', getAddressDecoder()],
      ['lines', getArrayDecoder(getRfqRegisterLineDecoder(), { size: MM_INFO_RFQ_LINES })],
   ]);

export const decodeMmInfoAccountData = (data: ReadonlyUint8Array): MmInfoAccountData => {
   if (data.length !== MM_INFO_LEN) {
      throw new RangeError(`mm_info len ${data.length}; expected ${MM_INFO_LEN}`);
   }
   const decoded = getMmInfoDecoder().decode(new Uint8Array(data));
   if (decoded.discriminator !== MM_INFO_DISCRIMINATOR) {
      throw new RangeError(
         `mm_info discriminator ${decoded.discriminator}; expected ${MM_INFO_DISCRIMINATOR}`,
      );
   }
   return decoded;
};

const getCashoutAccountHeaderDecoder = (): Decoder<Omit<CashoutAccountData, 'fillers'>> =>
   getStructDecoder([
      ['discriminator', getU8Decoder()],
      ['bump', getU8Decoder()],
      ['mm', getAddressDecoder()],
      ['feepayer', getAddressDecoder()],
      ['origOwner', getAddressDecoder()],
      ['origBetId', getU64Decoder()],
      ['cashoutId', getU64Decoder()],
      ['marketId', getMarketIdDecoder()],
      ['side', getU8Decoder()],
      ['amount', getU64Decoder()],
      ['payout', getU64Decoder()],
      ['timestamp', getU64Decoder()],
      ['origTimestamp', getU64Decoder()],
      ['rollbackDeadline', getU64Decoder()],
      ['mode0LiveCranked', getBoolU8Decoder()],
      ['origEventStateSequence', getU16Decoder()],
      ['origEventGameState', getEventGameStateDecoder()],
      ['cashoutEventStateSequence', getU16Decoder()],
      ['cashoutEventGameState', getEventGameStateDecoder()],
      ['result', getBetResultU8Decoder()],
      ['numFillers', getU8Decoder()],
      ['hasLiveEscrow', getBoolU8Decoder()],
   ]);

export const decodeCashoutAccountDataStrict = (data: ReadonlyUint8Array): CashoutAccountData => {
   if (data.length < CASHOUT_ACCOUNT_MIN_LEN) {
      throw new RangeError(`cashout account len ${data.length} < min ${CASHOUT_ACCOUNT_MIN_LEN}`);
   }
   const header = getCashoutAccountHeaderDecoder().decode(
      new Uint8Array(data.subarray(0, CASHOUT_ACCOUNT_HEADER_LEN)),
   );
   if (header.discriminator !== CASHOUT_ACCOUNT_DISCRIMINATOR) {
      throw new RangeError(
         `cashout discriminator ${header.discriminator}; expected ${CASHOUT_ACCOUNT_DISCRIMINATOR}`,
      );
   }
   if (header.numFillers < 1 || header.numFillers > MAX_NUMBER_OF_MMS) {
      throw new RangeError(`cashout numFillers ${header.numFillers}`);
   }
   const expected = cashoutAccountLen(header.numFillers);
   if (data.length !== expected) {
      throw new RangeError(
         `cashout account len ${data.length}; expected ${expected} for ${header.numFillers} fillers`,
      );
   }
   const fillers = decodeLiveBetFillersBytes(data.subarray(CASHOUT_ACCOUNT_HEADER_LEN), header.numFillers);
   return { ...header, fillers };
};

const getCashoutParlayLegDecoder = (): Decoder<CashoutParlayLeg> =>
   getStructDecoder([
      ['marketId', getMarketIdDecoder()],
      ['side', getU8Decoder()],
      ['origEventStateSequence', getU16Decoder()],
      ['origEventGameState', getEventGameStateDecoder()],
      ['cashoutEventStateSequence', getU16Decoder()],
      ['cashoutEventGameState', getEventGameStateDecoder()],
      ['oddsScaled', getU32BigintDecoder()],
      ['result', getBetResultU8Decoder()],
   ]);

function decodeLiveCashoutParlayLegsBytes(
   bytes: ReadonlyUint8Array,
   numLegs: number,
): CashoutParlayLeg[] {
   const expected = numLegs * CASHOUT_PARLAY_LEG_WIRE_LEN;
   if (bytes.length !== expected) {
      throw new RangeError(`cashout parlay legs len ${bytes.length}; expected ${expected}`);
   }
   const dec = getCashoutParlayLegDecoder();
   const legs: CashoutParlayLeg[] = [];
   for (let i = 0; i < numLegs; i++) {
      const off = i * CASHOUT_PARLAY_LEG_WIRE_LEN;
      legs.push(dec.decode(bytes.subarray(off, off + CASHOUT_PARLAY_LEG_WIRE_LEN)));
   }
   return legs;
}

const getCashoutParlayHeaderDecoder = (): Decoder<Omit<CashoutParlayAccountData, 'legs'>> =>
   getStructDecoder([
      ['discriminator', getU8Decoder()],
      ['bump', getU8Decoder()],
      ['mm', getAddressDecoder()],
      ['feepayer', getAddressDecoder()],
      ['origOwner', getAddressDecoder()],
      ['origBetId', getU64Decoder()],
      ['cashoutId', getU64Decoder()],
      ['amount', getU64Decoder()],
      ['payout', getU64Decoder()],
      ['timestamp', getU64Decoder()],
      ['origTimestamp', getU64Decoder()],
      ['rollbackDeadline', getU64Decoder()],
      ['lateRolledBackMask', getU64Decoder()],
      ['result', getBetResultU8Decoder()],
      ['originalFillerAddress', getAddressDecoder()],
      ['numLegs', getU8Decoder()],
      ['isNegated', getBoolU8Decoder()],
      ['nettingModeFlags', getU8Decoder()],
      ['nettedGridProfit', getU64Decoder()],
      ['mode1FillSeq', getU64Decoder()],
      ['hasLiveEscrow', getBoolU8Decoder()],
   ]);

export const decodeCashoutParlayAccountDataStrict = (
   data: ReadonlyUint8Array,
): CashoutParlayAccountData => {
   if (data.length < CASHOUT_PARLAY_ACCOUNT_MIN_LEN) {
      throw new RangeError(
         `cashout parlay account len ${data.length} < min ${CASHOUT_PARLAY_ACCOUNT_MIN_LEN}`,
      );
   }
   const header = getCashoutParlayHeaderDecoder().decode(
      new Uint8Array(data.subarray(0, CASHOUT_PARLAY_HEADER_LEN)),
   );
   if (header.discriminator !== CASHOUT_PARLAY_ACCOUNT_DISCRIMINATOR) {
      throw new RangeError(
         `cashout parlay discriminator ${header.discriminator}; expected ${CASHOUT_PARLAY_ACCOUNT_DISCRIMINATOR}`,
      );
   }
   if (header.numLegs < 2 || header.numLegs > MAX_RFQ_PARLAY_LEGS) {
      throw new RangeError(`cashout parlay numLegs ${header.numLegs}`);
   }
   const expected = cashoutParlayAccountLen(header.numLegs);
   if (data.length !== expected) {
      throw new RangeError(
         `cashout parlay account len ${data.length}; expected ${expected} for ${header.numLegs} legs`,
      );
   }
   return {
      ...header,
      legs: decodeLiveCashoutParlayLegsBytes(data.subarray(CASHOUT_PARLAY_HEADER_LEN), header.numLegs),
   };
};


export const getEventResultAccountDataDecoder = (): Decoder<EventResultAccountData> =>
   getStructDecoder([
      ['discriminator', getU8Decoder()],
      ['bump', getU8Decoder()],
      ['status', transformDecoder(getU8Decoder(), (b: number) => b as EventResultStatus)],
      ['homeScore', getU16Decoder()],
      ['awayScore', getU16Decoder()],
      ['finalizedAt', getU64Decoder()],
   ]);

export const decodeEventResultAccountData = (
   data: ReadonlyUint8Array,
): EventResultAccountData => {
   if (data.length !== EVENT_RESULT_LEN) {
      throw new RangeError(`event result len ${data.length}; expected ${EVENT_RESULT_LEN}`);
   }
   const decoded = getEventResultAccountDataDecoder().decode(new Uint8Array(data));
   if (decoded.discriminator !== EVENT_RESULT_DISCRIMINATOR) {
      throw new RangeError(
         `event result discriminator ${decoded.discriminator}; expected ${EVENT_RESULT_DISCRIMINATOR}`,
      );
   }
   return decoded;
};

export const getMarketResultAccountDataDecoder = (): Decoder<MarketResultAccountData> =>
   getStructDecoder([
      ['discriminator', getU8Decoder()],
      ['bump', getU8Decoder()],
      ['status', transformDecoder(getU8Decoder(), (b: number) => b as MarketResultStatus)],
      ['winningSide', getU8Decoder()],
      ['finalizedAt', getU64Decoder()],
   ]);

export const decodeMarketResultAccountData = (
   data: ReadonlyUint8Array,
): MarketResultAccountData => {
   if (data.length !== MARKET_RESULT_LEN) {
      throw new RangeError(`market result len ${data.length}; expected ${MARKET_RESULT_LEN}`);
   }
   const decoded = getMarketResultAccountDataDecoder().decode(new Uint8Array(data));
   if (decoded.discriminator !== MARKET_RESULT_DISCRIMINATOR) {
      throw new RangeError(
         `market result discriminator ${decoded.discriminator}; expected ${MARKET_RESULT_DISCRIMINATOR}`,
      );
   }
   return decoded;
};

export const decodeEventSeqAccountData = (
   data: ReadonlyUint8Array,
): EventSeqAccountData => {
   if (data.length < EVENT_SEQ_HEADER_LEN || data[0] !== EVENT_SEQ_DISCRIMINATOR) {
      throw new RangeError(`event seq invalid header or len ${data.length}`);
   }
   const bytes = new Uint8Array(data);
   const dv = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
   const discriminator = bytes[0]!;
   const bump = bytes[1]!;
   const count = dv.getUint16(2, true);
   const updatedAt = dv.getBigUint64(4, true);
   const expected = eventSeqAccountLen(count);
   if (count > MAX_EVENT_SEQ_ENTRIES || bytes.length !== expected) {
      throw new RangeError(`event seq len ${bytes.length}; expected ${expected} for count ${count}`);
   }
   const entries: EventSeqEntry[] = [];
   for (let i = 0; i < count; i++) {
      const off = EVENT_SEQ_HEADER_LEN + i * EVENT_SEQ_ENTRY_LEN;
      entries.push({
         seq: dv.getUint16(off, true),
         maxValidTs: dv.getBigUint64(off + 2, true),
      });
   }
   return { discriminator, bump, count, updatedAt, entries };
};

const getCachedIslandDecoder = (): Decoder<CachedIsland> =>
   transformDecoder(
      getStructDecoder([
         ['capC', getU64Decoder()],
         ['opMask', getU32Decoder()],
         ['liveRows', getU16Decoder()],
         ['flags', getU8Decoder()],
         ['_pad', getU8Decoder()],
         ['rowsHash', getHash32Decoder()],
      ]),
      (c) => ({
         capC: c.capC,
         opMask: c.opMask,
         liveRows: c.liveRows,
         flags: c.flags,
         rowsHash: c.rowsHash,
      }),
   );

const getBookRowDecoder = (): Decoder<BookRow> =>
   getStructDecoder([
      ['ticketTypeHash', getHash32Decoder()],
      ['stake', getU64Decoder()],
      ['reservedProfit', getU64Decoder()],
      ['modifiedWinMaxProfit', getU64Decoder()],
      ['legStart', getU32Decoder()],
      ['numLegs', getU8Decoder()],
      ['flags', getU8Decoder()],
      ['islandId', getU16Decoder()],
   ]);

export const decodeActiveBookRowsAccountData = (
   data: ReadonlyUint8Array,
): ActiveBookRowsAccountData => {
   if (data.length < ACTIVE_BOOK_HEADER_LEN) {
      throw new RangeError(
         `active book rows len ${data.length} < header ${ACTIVE_BOOK_HEADER_LEN}`,
      );
   }
   const bytes = new Uint8Array(data);
   const hdrDec = getStructDecoder([
      ['discriminator', getU8Decoder()],
      ['bump', getU8Decoder()],
      ['syncedSeq', getU64Decoder()],
      ['syncedLogHash', getHash32Decoder()],
      ['sessionLocked', getU8Decoder()],
      ['numOperators', getU8Decoder()],
      ['operators', getArrayDecoder(addrDecoder, { size: MAX_BOOK_OPERATORS })],
      ['numRows', getU16Decoder()],
      ['liveRows', getU16Decoder()],
      ['legPoolLen', getU32Decoder()],
      ['compactReadRow', getU16Decoder()],
      ['compactWriteRow', getU16Decoder()],
      ['compactWriteLeg', getU32Decoder()],
      ['compactNewNumOps', getU8Decoder()],
      ['compactOpRemap', fixDecoderSize(getBytesDecoder(), MAX_BOOK_OPERATORS)],
      ['cachedIslands', getArrayDecoder(getCachedIslandDecoder(), { size: 128 })],
   ]);
   const hdr = hdrDec.decode(bytes.subarray(0, ACTIVE_BOOK_HEADER_LEN));
   if (hdr.discriminator !== ACTIVE_BOOK_ROWS_DISCRIMINATOR) {
      throw new RangeError(
         `active book rows disc ${hdr.discriminator}; expected ${ACTIVE_BOOK_ROWS_DISCRIMINATOR}`,
      );
   }
   const expectedMin = ACTIVE_BOOK_HEADER_LEN + hdr.numRows * BOOK_ROW_LEN;
   if (bytes.length < expectedMin) {
      throw new RangeError(`active book rows len ${bytes.length} < required ${expectedMin}`);
   }
   const rowDec = getBookRowDecoder();
   const rows: BookRow[] = [];
   for (let i = 0; i < hdr.numRows; i++) {
      const off = ACTIVE_BOOK_HEADER_LEN + i * BOOK_ROW_LEN;
      rows.push(rowDec.decode(bytes.subarray(off, off + BOOK_ROW_LEN)));
   }
   return {
      discriminator: hdr.discriminator,
      bump: hdr.bump,
      syncedSeq: hdr.syncedSeq,
      syncedLogHash: hdr.syncedLogHash,
      sessionLocked: hdr.sessionLocked,
      numOperators: hdr.numOperators,
      operators: hdr.operators.slice(0, hdr.numOperators),
      numRows: hdr.numRows,
      liveRows: hdr.liveRows,
      legPoolLen: hdr.legPoolLen,
      compactReadRow: hdr.compactReadRow,
      compactWriteRow: hdr.compactWriteRow,
      compactWriteLeg: hdr.compactWriteLeg,
      compactNewNumOps: hdr.compactNewNumOps,
      compactOpRemap: new Uint8Array(hdr.compactOpRemap),
      cachedIslands: hdr.cachedIslands,
      rows,
   };
};

const getBookLegDecoder = (): Decoder<BookLeg> =>
   getStructDecoder([
      ['eventId', getEventIdDecoder()],
      ['player', getU64Decoder()],
      ['mkt', getU16Decoder()],
      ['period', getU8Decoder()],
      ['operatorIdx', getU8Decoder()],
      ['side', getU8Decoder()],
      ['rollbackDeadline', getU64Decoder()],
      ['oddsScaled', getU32BigintDecoder()],
   ]);

export const decodeActiveBookLegsAccountData = (
   data: ReadonlyUint8Array,
   legPoolLen?: number,
): ActiveBookLegsAccountData => {
   if (data.length < ACTIVE_BOOK_LEGS_HEADER_LEN) {
      throw new RangeError(`active book legs len ${data.length} < ${ACTIVE_BOOK_LEGS_HEADER_LEN}`);
   }
   const bytes = new Uint8Array(data);
   const discriminator = bytes[0]!;
   const bump = bytes[1]!;
   if (discriminator !== ACTIVE_BOOK_LEGS_DISCRIMINATOR) {
      throw new RangeError(
         `active book legs disc ${discriminator}; expected ${ACTIVE_BOOK_LEGS_DISCRIMINATOR}`,
      );
   }
   const avail = Math.floor((bytes.length - ACTIVE_BOOK_LEGS_HEADER_LEN) / BOOK_LEG_LEN);
   const count = legPoolLen !== undefined ? Math.min(legPoolLen, avail) : avail;
   const legDec = getBookLegDecoder();
   const legs: BookLeg[] = [];
   for (let i = 0; i < count; i++) {
      const off = ACTIVE_BOOK_LEGS_HEADER_LEN + i * BOOK_LEG_LEN;
      legs.push(legDec.decode(bytes.subarray(off, off + BOOK_LEG_LEN)));
   }
   return { discriminator, bump, legs };
};

const getStackFrameDecoder = (): Decoder<StackFrame> =>
   transformDecoder(
      getStructDecoder([
         ['fullMask', getArrayDecoder(getU64Decoder(), { size: MAX_ISLAND_ROWS / 64 })],
         ['modMask', getArrayDecoder(getU64Decoder(), { size: MAX_ISLAND_ROWS / 64 })],
         ['stakeOnlyMask', getArrayDecoder(getU64Decoder(), { size: MAX_ISLAND_ROWS / 64 })],
         ['dropLegs', getArrayDecoder(getU32Decoder(), { size: MAX_FRAME_DROPS })],
         ['dropMeta', fixDecoderSize(getBytesDecoder(), MAX_FRAME_DROPS)],
         ['numDrops', getU8Decoder()],
         ['_pad', fixDecoderSize(getBytesDecoder(), 7)],
      ]),
      (f) => ({
         fullMask: f.fullMask,
         modMask: f.modMask,
         stakeOnlyMask: f.stakeOnlyMask,
         dropLegs: f.dropLegs.slice(0, f.numDrops),
         dropMeta: new Uint8Array(f.dropMeta.subarray(0, f.numDrops)),
         numDrops: f.numDrops,
      }),
   );

export const decodeProofSessionAccountData = (
   data: ReadonlyUint8Array,
): ProofSessionAccountData => {
   if (data.length < PROOF_SESSION_LEN) {
      throw new RangeError(`proof session len ${data.length} < ${PROOF_SESSION_LEN}`);
   }
   const bytes = new Uint8Array(data.subarray(0, PROOF_SESSION_LEN));
   const dec = getStructDecoder([
      ['discriminator', getU8Decoder()],
      ['bump', getU8Decoder()],
      ['sessionActive', getBoolU8Decoder()],
      ['payer', addrDecoder],
      ['startedAt', getU64Decoder()],
      ['snapTs', getU64Decoder()],
      ['snapSeq', getU64Decoder()],
      ['runningTotalC', getU64Decoder()],
      ['islandActive', getBoolU8Decoder()],
      ['islandCapC', getU64Decoder()],
      ['islandLen', getU16Decoder()],
      ['islandRows', getArrayDecoder(getU16Decoder(), { size: MAX_ISLAND_ROWS })],
      ['islandWeights', getArrayDecoder(getU16Decoder(), { size: MAX_ISLAND_ROWS })],
      ['stackLen', getU8Decoder()],
      ['verifiedRowCursor', getU16Decoder()],
      ['leafEvalActive', getU8Decoder()],
      ['leafEvalNextCell', getU16Decoder()],
      ['leafEvalLocalRow', getU16Decoder()],
      ['leafEvalLegIdx', getU8Decoder()],
      ['lastIslandCacheable', getBoolU8Decoder()],
      ['carriedIslandMask', getArrayDecoder(getU64Decoder(), { size: 2 })],
      ['stack', getArrayDecoder(getStackFrameDecoder(), { size: MAX_STACK_DEPTH })],
   ]);
   const raw = dec.decode(bytes);
   if (raw.discriminator !== PROOF_SESSION_DISCRIMINATOR) {
      throw new RangeError(
         `proof session disc ${raw.discriminator}; expected ${PROOF_SESSION_DISCRIMINATOR}`,
      );
   }
   const tailLen = data.length - PROOF_SESSION_LEN;
   const numCovered = Math.floor(tailLen / 2);
   const coveredBps: number[] = [];
   if (numCovered > 0) {
      const tailBytes = new Uint8Array(data.subarray(PROOF_SESSION_LEN, PROOF_SESSION_LEN + numCovered * 2));
      const dv = new DataView(tailBytes.buffer, tailBytes.byteOffset, tailBytes.byteLength);
      for (let i = 0; i < numCovered; i++) {
         coveredBps.push(dv.getUint16(i * 2, true));
      }
   }
   return {
      discriminator: raw.discriminator,
      bump: raw.bump,
      sessionActive: raw.sessionActive,
      payer: raw.payer,
      startedAt: raw.startedAt,
      snapTs: raw.snapTs,
      snapSeq: raw.snapSeq,
      runningTotalC: raw.runningTotalC,
      islandActive: raw.islandActive,
      islandCapC: raw.islandCapC,
      islandLen: raw.islandLen,
      islandRows: raw.islandRows.slice(0, raw.islandLen),
      islandWeights: raw.islandWeights.slice(0, raw.islandLen),
      stackLen: raw.stackLen,
      verifiedRowCursor: raw.verifiedRowCursor,
      leafEvalActive: raw.leafEvalActive,
      leafEvalNextCell: raw.leafEvalNextCell,
      leafEvalLocalRow: raw.leafEvalLocalRow,
      leafEvalLegIdx: raw.leafEvalLegIdx,
      lastIslandCacheable: raw.lastIslandCacheable,
      carriedIslandMask: raw.carriedIslandMask,
      stack: raw.stack.slice(0, raw.stackLen),
      coveredBps,
   };
};

export const decodeDeltaStageAccountData = (
   data: ReadonlyUint8Array,
): DeltaStageAccountData => {
   if (data.length < DELTA_STAGE_HEADER_LEN) {
      throw new RangeError(`delta stage len ${data.length} < header ${DELTA_STAGE_HEADER_LEN}`);
   }
   const bytes = new Uint8Array(data);
   const dec = getStructDecoder([
      ['discriminator', getU8Decoder()],
      ['bump', getU8Decoder()],
      ['payer', addrDecoder],
      ['baseSeq', getU64Decoder()],
      ['baseLogHash', getHash32Decoder()],
      ['baseNumRows', getU16Decoder()],
      ['stagedSeq', getU64Decoder()],
      ['stagedLogHash', getHash32Decoder()],
      ['stagedNumRows', getU16Decoder()],
      ['committed', getBoolU8Decoder()],
      ['applyOff', getU32Decoder()],
      ['opsLen', getU32Decoder()],
      ['stagedNumOperators', getU8Decoder()],
      ['stagedOperators', getArrayDecoder(addrDecoder, { size: MAX_BOOK_OPERATORS })],
   ]);
   const hdr = dec.decode(bytes.subarray(0, DELTA_STAGE_HEADER_LEN));
   if (hdr.discriminator !== DELTA_STAGE_DISCRIMINATOR) {
      throw new RangeError(
         `delta stage disc ${hdr.discriminator}; expected ${DELTA_STAGE_DISCRIMINATOR}`,
      );
   }
   const opsEnd = DELTA_STAGE_HEADER_LEN + hdr.opsLen;
   if (bytes.length < opsEnd) {
      throw new RangeError(`delta stage len ${bytes.length} < required ${opsEnd}`);
   }
   return {
      discriminator: hdr.discriminator,
      bump: hdr.bump,
      payer: hdr.payer,
      baseSeq: hdr.baseSeq,
      baseLogHash: hdr.baseLogHash,
      baseNumRows: hdr.baseNumRows,
      stagedSeq: hdr.stagedSeq,
      stagedLogHash: hdr.stagedLogHash,
      stagedNumRows: hdr.stagedNumRows,
      committed: hdr.committed,
      applyOff: hdr.applyOff,
      opsLen: hdr.opsLen,
      stagedNumOperators: hdr.stagedNumOperators,
      stagedOperators: hdr.stagedOperators.slice(0, hdr.stagedNumOperators),
      opsData: bytes.slice(DELTA_STAGE_HEADER_LEN, opsEnd),
   };
};

export const decodeMode1LogBufferHeader = (
   data: ReadonlyUint8Array,
): Mode1LogBufferHeader | null => {
   if (data.length < MM_ENCUMBRANCE_PDA_LEN + MODE1_LOG_BUF_HEADER_LEN) {
      return null;
   }
   const hdrBytes = new Uint8Array(
      data.subarray(MM_ENCUMBRANCE_PDA_LEN, MM_ENCUMBRANCE_PDA_LEN + MODE1_LOG_BUF_HEADER_LEN),
   );
   for (let i = 0; i < MODE1_LOG_BUF_MAGIC.length; i++) {
      if (hdrBytes[i] !== MODE1_LOG_BUF_MAGIC[i]) {
         return null;
      }
   }
   const dv = new DataView(hdrBytes.buffer, hdrBytes.byteOffset, hdrBytes.byteLength);
   return {
      magic: hdrBytes.slice(0, 4),
      headOffset: dv.getUint32(4, true),
      tailOffset: dv.getUint32(8, true),
      usedBytes: dv.getUint32(12, true),
      oldestSeq: dv.getBigUint64(16, true),
      newestSeq: dv.getBigUint64(24, true),
      capacity: dv.getUint32(32, true),
   };
};

export const decodeMode1RingRecords = (
   data: ReadonlyUint8Array,
): Mode1RingRecord[] => {
   const hdr = decodeMode1LogBufferHeader(data);
   if (hdr === null || hdr.capacity === 0 || hdr.usedBytes === 0) {
      return [];
   }
   const ringStart = MM_ENCUMBRANCE_PDA_LEN + MODE1_LOG_BUF_HEADER_LEN;
   if (data.length < ringStart + hdr.capacity) {
      return [];
   }
   const ring = new Uint8Array(data.subarray(ringStart, ringStart + hdr.capacity));
   const dv = new DataView(ring.buffer, ring.byteOffset, ring.byteLength);
   const records: Mode1RingRecord[] = [];
   let head = hdr.headOffset;
   let remaining = hdr.usedBytes;
   while (remaining > 0) {
      if (hdr.capacity - head < 2) {
         const pad = hdr.capacity - head;
         head = 0;
         remaining = Math.max(0, remaining - pad);
         continue;
      }
      const recLen = dv.getUint16(head, true);
      if (recLen === 0) {
         const pad = hdr.capacity - head;
         head = 0;
         remaining = Math.max(0, remaining - pad);
         continue;
      }
      const total = 2 + recLen;
      if (total > remaining || head + total > hdr.capacity || recLen < 9) {
         break;
      }
      const op = ring[head + 2]!;
      const seq = dv.getBigUint64(head + 3, true);
      const payload = ring.slice(head + 2, head + total);
      records.push({ op, seq, payload });
      head += total;
      if (head >= hdr.capacity) {
         head = 0;
      }
      remaining -= total;
   }
   return records;
};


export const getFreebetIssuerDecoder = (): Decoder<FreebetIssuerAccountData> =>
   getStructDecoder([
      ['discriminator', getU8Decoder()],
      ['bump', getU8Decoder()],
      ['auth', addrDecoder],
      ['openCount', getU32Decoder()],
   ]);

export const decodeFreebetIssuerAccountData = (data: ReadonlyUint8Array): FreebetIssuerAccountData => {
   if (data.length !== FREEBET_ISSUER_LEN) {
      throw new RangeError(`freebet issuer len ${data.length}; expected ${FREEBET_ISSUER_LEN}`);
   }
   const decoded = getFreebetIssuerDecoder().decode(new Uint8Array(data));
   if (decoded.discriminator !== FREEBET_ISSUER_DISCRIMINATOR) {
      throw new RangeError(
         `freebet issuer discriminator ${decoded.discriminator}; expected ${FREEBET_ISSUER_DISCRIMINATOR}`,
      );
   }
   return decoded;
};

const getPromoStateDecoder = (): Decoder<PromoState> =>
   transformDecoder(getU8Decoder(), (n: number) => {
      if (n === PromoState.Available) {
         return PromoState.Available;
      }
      if (n === PromoState.Used) {
         return PromoState.Used;
      }
      throw new RangeError(`freebet state ${n}`);
   });

const getFreebetAccountHeaderDecoder = () =>
   getStructDecoder([
      ['discriminator', getU8Decoder()],
      ['bump', getU8Decoder()],
      ['state', getPromoStateDecoder()],
      ['numMms', getU8Decoder()],
      ['minLegs', getU8Decoder()],
      ['numOperators', getU8Decoder()],
      ['freebetId', getU32Decoder()],
      ['expiry', getU64Decoder()],
      ['minOddsScaled', getU32BigintDecoder()],
      ['maxOddsScaled', getU32BigintDecoder()],
      ['amount', getU64Decoder()],
      ['issuerAuth', addrDecoder],
      ['user', addrDecoder],
      ['mint', addrDecoder],
   ]);

export const decodeFreebetAccountData = (data: ReadonlyUint8Array): FreebetAccountData => {
   if (data.length < FREEBET_ACCOUNT_HEADER_LEN) {
      throw new RangeError(`freebet account len ${data.length} < header ${FREEBET_ACCOUNT_HEADER_LEN}`);
   }
   const bytes = new Uint8Array(data);
   const numMms = bytes[3]!;
   const numOperators = bytes[5]!;
   if (numMms > MAX_PROMO_ALLOWED_MMS) {
      throw new RangeError(`freebet numMms ${numMms} > ${MAX_PROMO_ALLOWED_MMS}`);
   }
   if (numOperators > MAX_PROMO_ALLOWED_OPERATORS) {
      throw new RangeError(`freebet numOperators ${numOperators} > ${MAX_PROMO_ALLOWED_OPERATORS}`);
   }
   const expected = freebetAccountLen(numMms, numOperators);
   if (bytes.length !== expected) {
      throw new RangeError(`freebet account len ${bytes.length}; expected ${expected}`);
   }
   const header = getFreebetAccountHeaderDecoder().decode(bytes.subarray(0, FREEBET_ACCOUNT_HEADER_LEN));
   if (header.discriminator !== FREEBET_ACCOUNT_DISCRIMINATOR) {
      throw new RangeError(
         `freebet discriminator ${header.discriminator}; expected ${FREEBET_ACCOUNT_DISCRIMINATOR}`,
      );
   }
   let off = FREEBET_ACCOUNT_HEADER_LEN;
   const allowedMms = decodeAddressList(bytes, off, numMms);
   off += numMms * ADDRESS_LEN;
   const allowedOperators = decodeAddressList(bytes, off, numOperators);
   return {
      discriminator: header.discriminator,
      bump: header.bump,
      state: header.state,
      numMms: header.numMms,
      minLegs: header.minLegs,
      numOperators: header.numOperators,
      freebetId: header.freebetId,
      expiry: header.expiry,
      minOddsScaled: header.minOddsScaled,
      maxOddsScaled: header.maxOddsScaled,
      amount: header.amount,
      issuerAuth: header.issuerAuth,
      user: header.user,
      mint: header.mint,
      allowedMms,
      allowedOperators,
   };
};

export const getFreebetAccountDataDecoder = (): { decode: (data: ReadonlyUint8Array) => FreebetAccountData } => ({
   decode: decodeFreebetAccountData,
});


const getBoostAccountHeaderDecoder = () =>
   getStructDecoder([
      ['discriminator', getU8Decoder()],
      ['bump', getU8Decoder()],
      ['state', getPromoStateDecoder()],
      ['numMms', getU8Decoder()],
      ['minLegs', getU8Decoder()],
      ['numOperators', getU8Decoder()],
      ['boostId', getU32Decoder()],
      ['expiry', getU64Decoder()],
      ['minOddsScaled', getU32BigintDecoder()],
      ['maxOddsScaled', getU32BigintDecoder()],
      ['boostBps', getU32Decoder()],
      ['maxStake', getU64Decoder()],
      ['issuerAuth', addrDecoder],
      ['user', addrDecoder],
      ['mint', addrDecoder],
   ]);

export const decodeBoostAccountData = (data: ReadonlyUint8Array): BoostAccountData => {
   if (data.length < BOOST_ACCOUNT_HEADER_LEN) {
      throw new RangeError(`boost account len ${data.length} < header ${BOOST_ACCOUNT_HEADER_LEN}`);
   }
   const bytes = new Uint8Array(data);
   const numMms = bytes[3]!;
   const numOperators = bytes[5]!;
   if (numMms > MAX_PROMO_ALLOWED_MMS) {
      throw new RangeError(`boost numMms ${numMms} > ${MAX_PROMO_ALLOWED_MMS}`);
   }
   if (numOperators > MAX_PROMO_ALLOWED_OPERATORS) {
      throw new RangeError(`boost numOperators ${numOperators} > ${MAX_PROMO_ALLOWED_OPERATORS}`);
   }
   const expected = boostAccountLen(numMms, numOperators);
   if (bytes.length !== expected) {
      throw new RangeError(`boost account len ${bytes.length}; expected ${expected}`);
   }
   const header = getBoostAccountHeaderDecoder().decode(bytes.subarray(0, BOOST_ACCOUNT_HEADER_LEN));
   if (header.discriminator !== BOOST_ACCOUNT_DISCRIMINATOR) {
      throw new RangeError(
         `boost discriminator ${header.discriminator}; expected ${BOOST_ACCOUNT_DISCRIMINATOR}`,
      );
   }
   let off = BOOST_ACCOUNT_HEADER_LEN;
   const allowedMms = decodeAddressList(bytes, off, numMms);
   off += numMms * ADDRESS_LEN;
   const allowedOperators = decodeAddressList(bytes, off, numOperators);
   return {
      discriminator: header.discriminator,
      bump: header.bump,
      state: header.state,
      numMms: header.numMms,
      minLegs: header.minLegs,
      numOperators: header.numOperators,
      boostId: header.boostId,
      expiry: header.expiry,
      minOddsScaled: header.minOddsScaled,
      maxOddsScaled: header.maxOddsScaled,
      boostBps: header.boostBps,
      maxStake: header.maxStake,
      issuerAuth: header.issuerAuth,
      user: header.user,
      mint: header.mint,
      allowedMms,
      allowedOperators,
   };
};

/** Full CPI payload to SPAMM `get_quote` (first byte = `MM_GET_QUOTE_IX_DISCRIMINATOR` in `instructions.ts`). */

export const decodeConfigAccountData = (data: ReadonlyUint8Array): ConfigAccountData => {
   if (data.length !== CONFIG_PDA_LEN) {
      throw new RangeError(`config pda len ${data.length}`);
   }
   const decoded = getConfigAccountDataDecoder().decode(new Uint8Array(data));
   if (decoded.discriminator !== CONFIG_PDA_DISCRIMINATOR) {
      throw new RangeError(
         `config discriminator ${decoded.discriminator}; expected ${CONFIG_PDA_DISCRIMINATOR}`,
      );
   }
   return decoded;
};

export const decodeEventStateData = (data: ReadonlyUint8Array): EventStateData => {
   if (data.length < EVENT_STATE_HEADER_LEN) {
      throw new RangeError(`event state len ${data.length}`);
   }
   if (data[0] !== EVENT_STATE_DISCRIMINATOR) {
      throw new RangeError(`event state discriminator ${data[0]} != ${EVENT_STATE_DISCRIMINATOR}`);
   }
   return getEventStateDataDecoder().decode(new Uint8Array(data.subarray(0, EVENT_STATE_HEADER_LEN)));
};

export const decodeMmEncumbranceAccountData = (data: ReadonlyUint8Array): MmEncumbranceAccountData => {
   if (data.length < MM_ENCUMBRANCE_PDA_LEN) {
      throw new RangeError(`mm encumbrance len ${data.length} < ${MM_ENCUMBRANCE_PDA_LEN}`);
   }
   return getMmEncumbranceAccountDataDecoder().decode(
      new Uint8Array(data.subarray(0, MM_ENCUMBRANCE_PDA_LEN)),
   );
};

export const decodeMmMarketDataAccountData = (data: ReadonlyUint8Array): MmMarketDataAccountData => {
   if (data.length < MM_MARKET_DATA_PDA_MIN_LEN) {
      throw new RangeError(`mm market data len ${data.length}`);
   }
   return getMmMarketDataAccountDataDecoder().decode(new Uint8Array(data.subarray(0, MM_MARKET_DATA_PDA_MIN_LEN)));
};

export const decodeMmAccountConfig = (data: ReadonlyUint8Array): MMConfigAccountData => {
   if (data.length < MM_CONFIG_PDA_HEADER_LEN) {
      throw new RangeError(`mm account config len ${data.length}`);
   }
   return getMmAccountConfigDecoder().decode(new Uint8Array(data.subarray(0, MM_CONFIG_PDA_HEADER_LEN)));
};

export const decodeBetAccountDataStrict = (data: ReadonlyUint8Array): BetAccountData => {
   if (data.length < BET_ACCOUNT_MIN_LEN) {
      throw new RangeError(`bet account len ${data.length} < min ${BET_ACCOUNT_MIN_LEN}`);
   }
   if (data.length < BET_ACCOUNT_HEADER_LEN) {
      throw new RangeError(`bet account len ${data.length} < header ${BET_ACCOUNT_HEADER_LEN}`);
   }
   const header = getBetAccountHeaderDecoder().decode(new Uint8Array(data.subarray(0, BET_ACCOUNT_HEADER_LEN)));
   if (header.discriminator !== BET_ACCOUNT_DISCRIMINATOR) {
      throw new RangeError(
         `bet discriminator ${header.discriminator}; expected ${BET_ACCOUNT_DISCRIMINATOR}`,
      );
   }
   if (header.numFillers < 1 || header.numFillers > MAX_NUMBER_OF_MMS) {
      throw new RangeError(`bet numFillers ${header.numFillers}`);
   }
   const expected = betAccountLen(header.numFillers);
   if (data.length !== expected) {
      throw new RangeError(`bet account len ${data.length}; expected ${expected} for ${header.numFillers} fillers`);
   }
   const fillers = decodeLiveBetFillersBytes(data.subarray(BET_ACCOUNT_HEADER_LEN), header.numFillers);
   return { ...header, fillers };
};

export const decodeParlayBetAccountDataStrict = (data: ReadonlyUint8Array): ParlayBetAccountData => {
   if (data.length < PARLAY_BET_ACCOUNT_MIN_LEN) {
      throw new RangeError(`parlay bet account len ${data.length} < min ${PARLAY_BET_ACCOUNT_MIN_LEN}`);
   }
   if (data.length < PARLAY_BET_HEADER_LEN) {
      throw new RangeError(`parlay bet account len ${data.length} < header ${PARLAY_BET_HEADER_LEN}`);
   }
   const header = getParlayBetAccountHeaderDecoder().decode(new Uint8Array(data.subarray(0, PARLAY_BET_HEADER_LEN)));
   if (header.discriminator !== PARLAY_BET_ACCOUNT_DISCRIMINATOR) {
      throw new RangeError(
         `parlay bet discriminator ${header.discriminator}; expected ${PARLAY_BET_ACCOUNT_DISCRIMINATOR}`,
      );
   }
   if (header.numLegs < 2 || header.numLegs > MAX_RFQ_PARLAY_LEGS) {
      throw new RangeError(`parlay bet numLegs ${header.numLegs}`);
   }
   const expected = parlayBetAccountLen(header.numLegs);
   if (data.length !== expected) {
      throw new RangeError(`parlay bet account len ${data.length}; expected ${expected} for ${header.numLegs} legs`);
   }
   const legs = decodeLiveParlayLegsBytes(data.subarray(PARLAY_BET_HEADER_LEN), header.numLegs);
   return { ...header, legs };
};


export const decodeAccountData = (data: ReadonlyUint8Array): DecodedAccountData => {
   const disc = data[0];
   switch (disc) {
      case 1:
         return { kind: 'betAccount', data: decodeBetAccountDataStrict(data) };
      case 2:
         return { kind: 'parlayBetAccount', data: decodeParlayBetAccountDataStrict(data) };
      case 3:
         return { kind: 'mmListAccount', data: decodeMmListAccountData(data) };
      case 4:
         return { kind: 'configAccount', data: decodeConfigAccountData(data) };
      case 5:
         return { kind: 'mmEncumbranceAccount', data: decodeMmEncumbranceAccountData(data) };
      case 6:
         return { kind: 'nettingAccount', data: decodeNettingAccountData(data) };
      case 7:
         return { kind: 'cashoutEscrowAccount', data: decodeCashoutEscrowAccountData(data) };
      case 8:
         return { kind: 'cashoutAccount', data: decodeCashoutAccountDataStrict(data) };
      case 9:
         return { kind: 'cashoutParlayAccount', data: decodeCashoutParlayAccountDataStrict(data) };
      case 10:
         return { kind: 'freebetIssuerAccount', data: decodeFreebetIssuerAccountData(data) };
      case 11:
         return { kind: 'freebetAccount', data: decodeFreebetAccountData(data) };
      case 12:
         return { kind: 'boostAccount', data: decodeBoostAccountData(data) };
      case MM_INFO_DISCRIMINATOR:
         return { kind: 'mmInfoAccount', data: decodeMmInfoAccountData(data) };
      case EVENT_RESULT_DISCRIMINATOR:
         return { kind: 'eventResultAccount', data: decodeEventResultAccountData(data) };
      case MARKET_RESULT_DISCRIMINATOR:
         return { kind: 'marketResultAccount', data: decodeMarketResultAccountData(data) };
      case EVENT_SEQ_DISCRIMINATOR:
         return { kind: 'eventSeqAccount', data: decodeEventSeqAccountData(data) };
      case ACTIVE_BOOK_ROWS_DISCRIMINATOR:
         return { kind: 'activeBookRowsAccount', data: decodeActiveBookRowsAccountData(data) };
      case ACTIVE_BOOK_LEGS_DISCRIMINATOR:
         return { kind: 'activeBookLegsAccount', data: decodeActiveBookLegsAccountData(data) };
      case PROOF_SESSION_DISCRIMINATOR:
         return { kind: 'proofSessionAccount', data: decodeProofSessionAccountData(data) };
      case DELTA_STAGE_DISCRIMINATOR:
         return { kind: 'deltaStageAccount', data: decodeDeltaStageAccountData(data) };
      default:
         throw new Error(`Unknown account discriminator: ${disc}`);
   }
};
