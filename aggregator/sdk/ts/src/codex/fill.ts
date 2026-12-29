/**
 * Encoders and decoders for aggregator instruction payloads and on-chain account data.
 *
 * @see https://www.solanakit.com/docs/concepts/codecs
 */

import {
   fixDecoderSize,
   fixEncoderSize,
   getAddressEncoder,
   getArrayDecoder,
   getArrayEncoder,
   type Decoder,
   type Encoder,
   getBytesDecoder,
   getBytesEncoder,
   getStructDecoder,
   getStructEncoder,
   getU16Decoder,
   getU16Encoder,
   getU64Decoder,
   getU64Encoder,
   getU8Decoder,
   getU8Encoder,
   type ReadonlyUint8Array,
   transformDecoder,
   transformEncoder,
} from '@solana/kit';


import {
   type FillBetIxData,
   type FillRfqBetIxBody,
   type FillRfqBetIxData,
   type FillRfqParlayIxBody,
   type FillRfqParlayIxData,
   type RfqBetMessageInput,
   type RfqCashoutMessageInput,
   type RfqCashoutParlayMessageInput,
   type RfqParlayMessageInput,
   type FillParlayIxData,
   type FillParlayQuoteIxData,
   type GetQuoteParlayIxData,
   type ParlayLegQuoted,
   type ParlayLegSel,
   type ParlayLegWire,
   FILL_RFQ_BET_IX_BODY_LEN,
   FILL_RFQ_BET_IX_DATA_LEN,
   FILL_RFQ_PARLAY_IX_HEADER_LEN,
   RFQ_BET_MESSAGE_KIND,
   RFQ_BET_MESSAGE_LEN,
   RFQ_CASHOUT_MESSAGE_KIND,
   RFQ_CASHOUT_MESSAGE_LEN,
   RFQ_CASHOUT_PARLAY_MESSAGE_KIND,
   RFQ_PARLAY_MESSAGE_KIND,
   RFQ_SIGNATURE_LEN,
   FILL_QUOTE_PARLAY_IX_WIRE_LEN,
   GET_QUOTE_PARLAY_IX_HEADER_LEN,
   PARLAY_LEG_QUOTED_LEN,
   PARLAY_LEG_SEL_LEN,
   PARLAY_LEG_WIRE_LEN,
   FILL_PARLAY_IX_HEADER_LEN,
   fillParlayIxDataLen,
   fillRfqParlayIxBodyLen,
   fillRfqParlayIxDataLen,
   getQuoteParlayIxWireLen,
   rfqCashoutParlayMessageLen,
   rfqParlayMessageLen,
} from '../types';

import {
   validateFillParlayIxData,
   validateFillRfqBetIxData,
   validateFillRfqParlayIxData,
   validateGetQuoteParlayIxData,
} from '../validate';

import {
   MM_FILL_QUOTE_PARLAY_IX_DISCRIMINATOR,
   MM_GET_QUOTE_PARLAY_IX_DISCRIMINATOR,
} from '../constants';

import {
   getBetResultU8Decoder,
   getBetResultU8Encoder,
   getBoolU8Decoder,
   getBoolU8Encoder,
   getEventGameStateDecoder,
   getEventGameStateEncoder,
   getMarketIdDecoder,
   getMarketIdEncoder,
   getU32BigintDecoder,
   getU32BigintEncoder,
} from './shared';

export const getFillBetIxDataEncoder = (): Encoder<FillBetIxData> =>
   getStructEncoder([
      ['betId', getU64Encoder()],
      ['marketId', getMarketIdEncoder()],
      ['side', getU8Encoder()],
      ['amount', getU64Encoder()],
      ['minOddsScaled', getU32BigintEncoder('minOddsScaled')],
      ['eventStateSequence', getU16Encoder()],
      ['eventGameState', getEventGameStateEncoder()],
   ]);

export const getFillBetIxDataDecoder = (): Decoder<FillBetIxData> =>
   getStructDecoder([
      ['betId', getU64Decoder()],
      ['marketId', getMarketIdDecoder()],
      ['side', getU8Decoder()],
      ['amount', getU64Decoder()],
      ['minOddsScaled', getU32BigintDecoder()],
      ['eventStateSequence', getU16Decoder()],
      ['eventGameState', getEventGameStateDecoder()],
   ]);

export const getParlayLegSelEncoder = (): Encoder<ParlayLegSel> =>
   getStructEncoder([
      ['marketId', getMarketIdEncoder()],
      ['side', getU8Encoder()],
      ['eventStateSequence', getU16Encoder()],
      ['eventGameState', getEventGameStateEncoder()],
   ]);

export const getParlayLegSelDecoder = (): Decoder<ParlayLegSel> =>
   getStructDecoder([
      ['marketId', getMarketIdDecoder()],
      ['side', getU8Decoder()],
      ['eventStateSequence', getU16Decoder()],
      ['eventGameState', getEventGameStateDecoder()],
   ]);

export const getParlayLegQuotedEncoder = (): Encoder<ParlayLegQuoted> =>
   getStructEncoder([
      ['marketId', getMarketIdEncoder()],
      ['side', getU8Encoder()],
      ['eventStateSequence', getU16Encoder()],
      ['eventGameState', getEventGameStateEncoder()],
      ['oddsScaled', getU32BigintEncoder('oddsScaled')],
   ]);

export const getParlayLegQuotedDecoder = (): Decoder<ParlayLegQuoted> =>
   getStructDecoder([
      ['marketId', getMarketIdDecoder()],
      ['side', getU8Decoder()],
      ['eventStateSequence', getU16Decoder()],
      ['eventGameState', getEventGameStateDecoder()],
      ['oddsScaled', getU32BigintDecoder()],
   ]);

export const getParlayLegWireEncoder = (): Encoder<ParlayLegWire> =>
   getStructEncoder([
      ['marketId', getMarketIdEncoder()],
      ['side', getU8Encoder()],
      ['eventStateSequence', getU16Encoder()],
      ['eventGameState', getEventGameStateEncoder()],
      ['oddsScaled', getU32BigintEncoder('oddsScaled')],
      ['result', getBetResultU8Encoder()],
   ]);

export const getParlayLegWireDecoder = (): Decoder<ParlayLegWire> =>
   getStructDecoder([
      ['marketId', getMarketIdDecoder()],
      ['side', getU8Decoder()],
      ['eventStateSequence', getU16Decoder()],
      ['eventGameState', getEventGameStateDecoder()],
      ['oddsScaled', getU32BigintDecoder()],
      ['result', getBetResultU8Decoder()],
   ]);

/** Encode only `numLegs` live fill/quote selection legs (no padding). */
export function encodeLiveParlayLegSelsBytes(legs: readonly ParlayLegSel[], numLegs: number): Uint8Array {
   if (numLegs < 1 || legs.length < numLegs) {
      throw new RangeError('encodeLiveParlayLegSelsBytes: invalid legs / numLegs');
   }
   const enc = getParlayLegSelEncoder();
   const out = new Uint8Array(numLegs * PARLAY_LEG_SEL_LEN);
   for (let i = 0; i < numLegs; i++) {
      out.set(enc.encode(legs[i]!), i * PARLAY_LEG_SEL_LEN);
   }
   return out;
}

/** Decode `numLegs` live fill/quote selection legs from unpadded wire bytes. */
export function decodeLiveParlayLegSelsBytes(bytes: ReadonlyUint8Array, numLegs: number): ParlayLegSel[] {
   const expected = numLegs * PARLAY_LEG_SEL_LEN;
   if (bytes.length !== expected) {
      throw new RangeError(`live parlay sel bytes ${bytes.length}; expected ${expected} for ${numLegs} legs`);
   }
   const dec = getParlayLegSelDecoder();
   const legs: ParlayLegSel[] = [];
   for (let i = 0; i < numLegs; i++) {
      const off = i * PARLAY_LEG_SEL_LEN;
      legs.push(dec.decode(bytes.subarray(off, off + PARLAY_LEG_SEL_LEN)));
   }
   return legs;
}

/** Encode only `numLegs` live RFQ quoted legs (no padding). */
export function encodeLiveParlayLegQuotedBytes(legs: readonly ParlayLegQuoted[], numLegs: number): Uint8Array {
   if (numLegs < 1 || legs.length < numLegs) {
      throw new RangeError('encodeLiveParlayLegQuotedBytes: invalid legs / numLegs');
   }
   const enc = getParlayLegQuotedEncoder();
   const out = new Uint8Array(numLegs * PARLAY_LEG_QUOTED_LEN);
   for (let i = 0; i < numLegs; i++) {
      out.set(enc.encode(legs[i]!), i * PARLAY_LEG_QUOTED_LEN);
   }
   return out;
}

/** Decode `numLegs` live RFQ quoted legs from unpadded wire bytes. */
export function decodeLiveParlayLegQuotedBytes(
   bytes: ReadonlyUint8Array,
   numLegs: number,
): ParlayLegQuoted[] {
   const expected = numLegs * PARLAY_LEG_QUOTED_LEN;
   if (bytes.length !== expected) {
      throw new RangeError(`live parlay quoted bytes ${bytes.length}; expected ${expected} for ${numLegs} legs`);
   }
   const dec = getParlayLegQuotedDecoder();
   const legs: ParlayLegQuoted[] = [];
   for (let i = 0; i < numLegs; i++) {
      const off = i * PARLAY_LEG_QUOTED_LEN;
      legs.push(dec.decode(bytes.subarray(off, off + PARLAY_LEG_QUOTED_LEN)));
   }
   return legs;
}

/** Encode only `numLegs` live stored parlay-account legs (no padding). */
export function encodeLiveParlayLegsBytes(legs: readonly ParlayLegWire[], numLegs: number): Uint8Array {
   if (numLegs < 1 || legs.length < numLegs) {
      throw new RangeError('encodeLiveParlayLegsBytes: invalid legs / numLegs');
   }
   const enc = getParlayLegWireEncoder();
   const out = new Uint8Array(numLegs * PARLAY_LEG_WIRE_LEN);
   for (let i = 0; i < numLegs; i++) {
      out.set(enc.encode(legs[i]!), i * PARLAY_LEG_WIRE_LEN);
   }
   return out;
}

/** Decode `numLegs` live stored parlay-account legs from unpadded wire bytes. */
export function decodeLiveParlayLegsBytes(bytes: ReadonlyUint8Array, numLegs: number): ParlayLegWire[] {
   const expected = numLegs * PARLAY_LEG_WIRE_LEN;
   if (bytes.length !== expected) {
      throw new RangeError(`live parlay legs bytes ${bytes.length}; expected ${expected} for ${numLegs} legs`);
   }
   const dec = getParlayLegWireDecoder();
   const legs: ParlayLegWire[] = [];
   for (let i = 0; i < numLegs; i++) {
      const off = i * PARLAY_LEG_WIRE_LEN;
      legs.push(dec.decode(bytes.subarray(off, off + PARLAY_LEG_WIRE_LEN)));
   }
   return legs;
}


export const getFillParlayIxDataEncoder = (): Encoder<FillParlayIxData> =>
   getStructEncoder([
      ['betId', getU64Encoder()],
      ['amount', getU64Encoder()],
      ['minOddsScaled', getU32BigintEncoder('minOddsScaled')],
      ['isNegated', getBoolU8Encoder()],
      ['numLegs', getU8Encoder()],
      ['legs', getArrayEncoder(getParlayLegSelEncoder(), { size: 'remainder' })],
   ]);

export const getFillParlayIxDataDecoder = (): Decoder<FillParlayIxData> =>
   getStructDecoder([
      ['betId', getU64Decoder()],
      ['amount', getU64Decoder()],
      ['minOddsScaled', getU32BigintDecoder()],
      ['isNegated', getBoolU8Decoder()],
      ['numLegs', getU8Decoder()],
      ['legs', getArrayDecoder(getParlayLegSelDecoder(), { size: 'remainder' })],
   ]);

export function encodeFillParlayIxData(data: FillParlayIxData): Uint8Array {
   validateFillParlayIxData(data);
   const out = getFillParlayIxDataEncoder().encode(data);
   const expected = fillParlayIxDataLen(data.numLegs);
   if (out.length !== expected) {
      throw new RangeError(`fill_parlay body len ${out.length}; expected ${expected}`);
   }
   return new Uint8Array(out);
}

export function decodeFillParlayIxData(data: ReadonlyUint8Array): FillParlayIxData {
   if (data.length < FILL_PARLAY_IX_HEADER_LEN) {
      throw new RangeError(`fill_parlay body len ${data.length} < header ${FILL_PARLAY_IX_HEADER_LEN}`);
   }
   const numLegs = data[FILL_PARLAY_IX_HEADER_LEN - 1]!;
   const expected = fillParlayIxDataLen(numLegs);
   if (data.length !== expected) {
      throw new RangeError(`fill_parlay body len ${data.length}; expected ${expected} for ${numLegs} legs`);
   }
   return getFillParlayIxDataDecoder().decode(new Uint8Array(data));
}

export const getGetQuoteParlayIxDataEncoder = (): Encoder<GetQuoteParlayIxData> =>
   getStructEncoder([
      ['instructionDiscriminator', getU8Encoder()],
      ['amount', getU64Encoder()],
      ['oddsScaled', getU32BigintEncoder('oddsScaled')],
      ['isNegated', getBoolU8Encoder()],
      ['numLegs', getU8Encoder()],
      ['legs', getArrayEncoder(getParlayLegSelEncoder(), { size: 'remainder' })],
   ]);

export const getGetQuoteParlayIxDataDecoder = (): Decoder<GetQuoteParlayIxData> =>
   getStructDecoder([
      ['instructionDiscriminator', getU8Decoder()],
      ['amount', getU64Decoder()],
      ['oddsScaled', getU32BigintDecoder()],
      ['isNegated', getBoolU8Decoder()],
      ['numLegs', getU8Decoder()],
      ['legs', getArrayDecoder(getParlayLegSelDecoder(), { size: 'remainder' })],
   ]);

export function encodeGetQuoteParlayIxData(ix: GetQuoteParlayIxData): Uint8Array {
   if (ix.instructionDiscriminator !== MM_GET_QUOTE_PARLAY_IX_DISCRIMINATOR) {
      throw new RangeError(
         `get_quote_parlay instructionDiscriminator must be ${MM_GET_QUOTE_PARLAY_IX_DISCRIMINATOR}`,
      );
   }
   validateGetQuoteParlayIxData(
      {
         amount: ix.amount,
         oddsScaled: ix.oddsScaled,
         isNegated: ix.isNegated,
         numLegs: ix.numLegs,
         legs: ix.legs,
      },
      'getQuoteParlay',
   );
   const out = getGetQuoteParlayIxDataEncoder().encode(ix);
   const expected = getQuoteParlayIxWireLen(ix.numLegs);
   if (out.length !== expected) {
      throw new RangeError(`get_quote_parlay wire len ${out.length}; expected ${expected}`);
   }
   return new Uint8Array(out);
}

export function decodeGetQuoteParlayIxData(data: ReadonlyUint8Array): GetQuoteParlayIxData {
   if (data.length < GET_QUOTE_PARLAY_IX_HEADER_LEN) {
      throw new RangeError(`get_quote_parlay wire len ${data.length} < header ${GET_QUOTE_PARLAY_IX_HEADER_LEN}`);
   }
   const numLegs = data[GET_QUOTE_PARLAY_IX_HEADER_LEN - 1]!;
   const expected = getQuoteParlayIxWireLen(numLegs);
   if (data.length !== expected) {
      throw new RangeError(`get_quote_parlay wire len ${data.length}; expected ${expected} for ${numLegs} legs`);
   }
   return getGetQuoteParlayIxDataDecoder().decode(new Uint8Array(data));
}

export const getFillParlayQuoteIxDataEncoder = (): Encoder<FillParlayQuoteIxData> =>
   getStructEncoder([
      ['instructionDiscriminator', getU8Encoder()],
      ['amountToFill', getU64Encoder()],
      ['oddsScaled', getU32BigintEncoder('oddsScaled')],
      ['amountToSend', getU64Encoder()],
   ]);

export const getFillParlayQuoteIxDataDecoder = (): Decoder<FillParlayQuoteIxData> =>
   getStructDecoder([
      ['instructionDiscriminator', getU8Decoder()],
      ['amountToFill', getU64Decoder()],
      ['oddsScaled', getU32BigintDecoder()],
      ['amountToSend', getU64Decoder()],
   ]);

export function encodeFillParlayQuoteIxData(ix: FillParlayQuoteIxData): Uint8Array {
   if (ix.instructionDiscriminator !== MM_FILL_QUOTE_PARLAY_IX_DISCRIMINATOR) {
      throw new RangeError(
         `fill_parlay_quote instructionDiscriminator must be ${MM_FILL_QUOTE_PARLAY_IX_DISCRIMINATOR}`,
      );
   }
   const out = getFillParlayQuoteIxDataEncoder().encode(ix);
   if (out.length !== FILL_QUOTE_PARLAY_IX_WIRE_LEN) {
      throw new RangeError(`fill_parlay_quote wire len ${out.length}`);
   }
   return new Uint8Array(out);
}

export function decodeFillParlayQuoteIxData(data: ReadonlyUint8Array): FillParlayQuoteIxData {
   if (data.length !== FILL_QUOTE_PARLAY_IX_WIRE_LEN) {
      throw new RangeError(`fill_parlay_quote wire len ${data.length}`);
   }
   return getFillParlayQuoteIxDataDecoder().decode(new Uint8Array(data));
}

const getFillRfqBetIxBodyEncoder = (): Encoder<FillRfqBetIxBody> =>
   getStructEncoder([
      ['betId', getU64Encoder()],
      ['marketId', getMarketIdEncoder()],
      ['side', getU8Encoder()],
      ['amount', getU64Encoder()],
      ['oddsScaled', getU32BigintEncoder('oddsScaled')],
      ['eventStateSequence', getU16Encoder()],
      ['eventGameState', getEventGameStateEncoder()],
      ['maxStake', getU64Encoder()],
      ['offerExpiry', getU64Encoder()],
      ['makerSalt', getU64Encoder()],
   ]);

export function encodeFillRfqBetIxBody(data: FillRfqBetIxBody): Uint8Array {
   const out = getFillRfqBetIxBodyEncoder().encode(data);
   if (out.length !== FILL_RFQ_BET_IX_BODY_LEN) {
      throw new RangeError(`fillRfqBet body len ${out.length}; expected ${FILL_RFQ_BET_IX_BODY_LEN}`);
   }
   return new Uint8Array(out);
}

const getFillRfqParlayIxBodyEncoder = (): Encoder<FillRfqParlayIxBody> =>
   getStructEncoder([
      ['betId', getU64Encoder()],
      ['amount', getU64Encoder()],
      ['oddsScaled', getU32BigintEncoder('oddsScaled')],
      ['maxStake', getU64Encoder()],
      ['offerExpiry', getU64Encoder()],
      ['makerSalt', getU64Encoder()],
      ['isNegated', getBoolU8Encoder()],
      ['numLegs', getU8Encoder()],
      ['legs', getArrayEncoder(getParlayLegQuotedEncoder(), { size: 'remainder' })],
   ]);

const getFillRfqParlayIxBodyDecoder = (): Decoder<FillRfqParlayIxBody> =>
   getStructDecoder([
      ['betId', getU64Decoder()],
      ['amount', getU64Decoder()],
      ['oddsScaled', getU32BigintDecoder()],
      ['maxStake', getU64Decoder()],
      ['offerExpiry', getU64Decoder()],
      ['makerSalt', getU64Decoder()],
      ['isNegated', getBoolU8Decoder()],
      ['numLegs', getU8Decoder()],
      ['legs', getArrayDecoder(getParlayLegQuotedDecoder(), { size: 'remainder' })],
   ]);

/** Remainder arrays consume to end-of-buffer, so trailing RFQ signatures are decoded from a sliced body. */
export function decodeRfqSignedAfterBody<TBody extends object>(
   bodyDecoder: Decoder<TBody>,
   data: ReadonlyUint8Array,
): TBody & { signature: ReadonlyUint8Array } {
   const bodyLen = data.length - RFQ_SIGNATURE_LEN;
   return {
      ...bodyDecoder.decode(data.subarray(0, bodyLen)),
      signature: data.subarray(bodyLen),
   };
}

export function encodeFillRfqParlayIxBody(data: FillRfqParlayIxBody): Uint8Array {
   const out = getFillRfqParlayIxBodyEncoder().encode(data);
   const expected = fillRfqParlayIxBodyLen(data.numLegs);
   if (out.length !== expected) {
      throw new RangeError(`fillRfqParlay body len ${out.length}; expected ${expected}`);
   }
   return new Uint8Array(out);
}

export const getRfqBetMessageEncoder = (): Encoder<RfqBetMessageInput> =>
   transformEncoder(
      getStructEncoder([
         ['networkDomain', getU8Encoder()],
         ['messageKind', getU8Encoder()],
         ['user', getAddressEncoder()],
         ['betId', getU64Encoder()],
         ['marketId', getMarketIdEncoder()],
         ['eventGameState', getEventGameStateEncoder()],
         ['eventStateSequence', getU16Encoder()],
         ['side', getU8Encoder()],
         ['maxStake', getU64Encoder()],
         ['oddsScaled', getU32BigintEncoder('oddsScaled')],
         ['offerExpiry', getU64Encoder()],
         ['makerSalt', getU64Encoder()],
         ['mmProgramId', getAddressEncoder()],
      ]),
      (input) => ({
         ...input,
         messageKind: RFQ_BET_MESSAGE_KIND,
      }),
   );

/** Canonical ed25519 message bytes for a single-bet RFQ quote. */
export function encodeRfqBetMessageBytes(input: RfqBetMessageInput): Uint8Array {
   const out = getRfqBetMessageEncoder().encode(input);
   if (out.length !== RFQ_BET_MESSAGE_LEN) {
      throw new RangeError(`rfq bet message len ${out.length}; expected ${RFQ_BET_MESSAGE_LEN}`);
   }
   return new Uint8Array(out);
}

export const getRfqParlayMessageEncoder = (): Encoder<RfqParlayMessageInput> =>
   transformEncoder(
      getStructEncoder([
         ['networkDomain', getU8Encoder()],
         ['messageKind', getU8Encoder()],
         ['user', getAddressEncoder()],
         ['betId', getU64Encoder()],
         ['maxStake', getU64Encoder()],
         ['oddsScaled', getU32BigintEncoder('oddsScaled')],
         ['offerExpiry', getU64Encoder()],
         ['makerSalt', getU64Encoder()],
         ['mmProgramId', getAddressEncoder()],
         ['isNegated', getBoolU8Encoder()],
         ['numLegs', getU8Encoder()],
         ['legs', getArrayEncoder(getParlayLegQuotedEncoder(), { size: 'remainder' })],
      ]),
      (input) => ({
         ...input,
         messageKind: RFQ_PARLAY_MESSAGE_KIND,
      }),
   );

/** Canonical ed25519 message bytes for a parlay RFQ quote (live legs only, no padding). */
export function encodeRfqParlayMessageBytes(input: RfqParlayMessageInput): Uint8Array {
   const out = getRfqParlayMessageEncoder().encode(input);
   const expected = rfqParlayMessageLen(input.numLegs);
   if (out.length !== expected) {
      throw new RangeError(`rfq parlay message len ${out.length}; expected ${expected}`);
   }
   return new Uint8Array(out);
}

export const getRfqCashoutMessageEncoder = (): Encoder<RfqCashoutMessageInput> =>
   transformEncoder(
      getStructEncoder([
         ['networkDomain', getU8Encoder()],
         ['messageKind', getU8Encoder()],
         ['user', getAddressEncoder()],
         ['origBetId', getU64Encoder()],
         ['cashoutId', getU64Encoder()],
         ['amount', getU64Encoder()],
         ['maxPayment', getU64Encoder()],
         ['offerExpiry', getU64Encoder()],
         ['makerSalt', getU64Encoder()],
         ['eventStateSequence', getU16Encoder()],
         ['eventGameState', getEventGameStateEncoder()],
         ['marketId', getMarketIdEncoder()],
         ['side', getU8Encoder()],
         ['origAmount', getU64Encoder()],
         ['origPayout', getU64Encoder()],
         ['origTimestamp', getU64Encoder()],
         ['mmProgramId', getAddressEncoder()],
      ]),
      (input) => ({
         networkDomain: input.networkDomain,
         messageKind: RFQ_CASHOUT_MESSAGE_KIND,
         user: input.user,
         origBetId: input.origBetId,
         cashoutId: input.cashoutId,
         amount: input.amount,
         maxPayment: input.maxPayment,
         offerExpiry: input.offerExpiry,
         makerSalt: input.makerSalt,
         eventStateSequence: input.eventStateSequence,
         eventGameState: input.eventGameState,
         marketId: input.marketId,
         side: input.side,
         origAmount: input.origAmount,
         origPayout: input.origPayout,
         origTimestamp: input.origTimestamp,
         mmProgramId: input.mmProgramId,
      }),
   );

/** Canonical ed25519 message bytes for a single-bet cashout RFQ quote. */
export function encodeRfqCashoutMessageBytes(input: RfqCashoutMessageInput): Uint8Array {
   const out = getRfqCashoutMessageEncoder().encode(input);
   if (out.length !== RFQ_CASHOUT_MESSAGE_LEN) {
      throw new RangeError(`rfq cashout message len ${out.length}; expected ${RFQ_CASHOUT_MESSAGE_LEN}`);
   }
   return new Uint8Array(out);
}


export const getRfqCashoutParlayMessageEncoder = (): Encoder<RfqCashoutParlayMessageInput> =>
   transformEncoder(
      getStructEncoder([
         ['networkDomain', getU8Encoder()],
         ['messageKind', getU8Encoder()],
         ['user', getAddressEncoder()],
         ['origBetId', getU64Encoder()],
         ['cashoutId', getU64Encoder()],
         ['amount', getU64Encoder()],
         ['maxPayment', getU64Encoder()],
         ['offerExpiry', getU64Encoder()],
         ['makerSalt', getU64Encoder()],
         ['fillerAddress', getAddressEncoder()],
         ['origAmount', getU64Encoder()],
         ['origPayout', getU64Encoder()],
         ['origTimestamp', getU64Encoder()],
         ['mmProgramId', getAddressEncoder()],
         ['isNegated', getBoolU8Encoder()],
         ['numLegs', getU8Encoder()],
         ['legs', getArrayEncoder(getParlayLegQuotedEncoder(), { size: 'remainder' })],
      ]),
      (input) => ({
         ...input,
         messageKind: RFQ_CASHOUT_PARLAY_MESSAGE_KIND,
         legs: input.legs.slice(0, input.numLegs),
      }),
   );

/** Canonical ed25519 message bytes for a parlay cashout RFQ quote. */
export function encodeRfqCashoutParlayMessageBytes(input: RfqCashoutParlayMessageInput): Uint8Array {
   const out = getRfqCashoutParlayMessageEncoder().encode(input);
   const expected = rfqCashoutParlayMessageLen(input.numLegs);
   if (out.length !== expected) {
      throw new RangeError(`rfq cashout parlay message len ${out.length}; expected ${expected}`);
   }
   return new Uint8Array(out);
}


export const getFillRfqBetIxDataEncoder = (): Encoder<FillRfqBetIxData> =>
   getStructEncoder([
      ['betId', getU64Encoder()],
      ['marketId', getMarketIdEncoder()],
      ['side', getU8Encoder()],
      ['amount', getU64Encoder()],
      ['oddsScaled', getU32BigintEncoder('oddsScaled')],
      ['eventStateSequence', getU16Encoder()],
      ['eventGameState', getEventGameStateEncoder()],
      ['maxStake', getU64Encoder()],
      ['offerExpiry', getU64Encoder()],
      ['makerSalt', getU64Encoder()],
      ['signature', fixEncoderSize(getBytesEncoder(), RFQ_SIGNATURE_LEN)],
   ]);

export function encodeFillRfqBetIxData(data: FillRfqBetIxData): Uint8Array {
   validateFillRfqBetIxData(data);
   const out = getFillRfqBetIxDataEncoder().encode(data);
   if (out.length !== FILL_RFQ_BET_IX_DATA_LEN) {
      throw new RangeError(`fillRfqBet data len ${out.length}; expected ${FILL_RFQ_BET_IX_DATA_LEN}`);
   }
   return new Uint8Array(out);
}

export const getFillRfqBetIxDataDecoder = (): Decoder<FillRfqBetIxData> =>
   getStructDecoder([
      ['betId', getU64Decoder()],
      ['marketId', getMarketIdDecoder()],
      ['side', getU8Decoder()],
      ['amount', getU64Decoder()],
      ['oddsScaled', getU32BigintDecoder()],
      ['eventStateSequence', getU16Decoder()],
      ['eventGameState', getEventGameStateDecoder()],
      ['maxStake', getU64Decoder()],
      ['offerExpiry', getU64Decoder()],
      ['makerSalt', getU64Decoder()],
      ['signature', fixDecoderSize(getBytesDecoder(), RFQ_SIGNATURE_LEN)],
   ]);

export const getFillRfqParlayIxDataEncoder = (): Encoder<FillRfqParlayIxData> =>
   getStructEncoder([
      ['betId', getU64Encoder()],
      ['amount', getU64Encoder()],
      ['oddsScaled', getU32BigintEncoder('oddsScaled')],
      ['maxStake', getU64Encoder()],
      ['offerExpiry', getU64Encoder()],
      ['makerSalt', getU64Encoder()],
      ['isNegated', getBoolU8Encoder()],
      ['numLegs', getU8Encoder()],
      ['legs', getArrayEncoder(getParlayLegQuotedEncoder(), { size: 'remainder' })],
      ['signature', fixEncoderSize(getBytesEncoder(), RFQ_SIGNATURE_LEN)],
   ]);

export const getFillRfqParlayIxDataDecoder = (): Decoder<FillRfqParlayIxData> =>
   transformDecoder(getBytesDecoder(), (data) =>
      decodeRfqSignedAfterBody(getFillRfqParlayIxBodyDecoder(), data),
   );

export function encodeFillRfqParlayIxData(data: FillRfqParlayIxData): Uint8Array {
   validateFillRfqParlayIxData(data);
   const out = getFillRfqParlayIxDataEncoder().encode(data);
   const expected = fillRfqParlayIxDataLen(data.numLegs);
   if (out.length !== expected) {
      throw new RangeError(`fillRfqParlay data len ${out.length}; expected ${expected}`);
   }
   return new Uint8Array(out);
}

export function decodeFillRfqParlayIxData(rest: ReadonlyUint8Array): FillRfqParlayIxData {
   if (rest.length < FILL_RFQ_PARLAY_IX_HEADER_LEN + RFQ_SIGNATURE_LEN) {
      throw new RangeError(`fillRfqParlay: data too short (${rest.length} bytes)`);
   }
   const bodyLen = rest.length - RFQ_SIGNATURE_LEN;
   const numLegs = rest[FILL_RFQ_PARLAY_IX_HEADER_LEN - 1]!;
   const expectedBody = fillRfqParlayIxBodyLen(numLegs);
   if (bodyLen !== expectedBody) {
      throw new RangeError(`fillRfqParlay body len ${bodyLen}; expected ${expectedBody} for ${numLegs} legs`);
   }
   return getFillRfqParlayIxDataDecoder().decode(new Uint8Array(rest));
}

