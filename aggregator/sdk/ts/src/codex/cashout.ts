import { decodeRfqSignedAfterBody } from './fill.js';
/**
 * Encoders and decoders for aggregator instruction payloads and on-chain account data.
 *
 * @see https://www.solanakit.com/docs/concepts/codecs
 */

import {
   fixDecoderSize,
   fixEncoderSize,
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
   getU32Decoder,
   getU32Encoder,
   getU64Decoder,
   getU64Encoder,
   getU8Decoder,
   getU8Encoder,
   type ReadonlyUint8Array,
   transformDecoder,
} from '@solana/kit';


import {
   type CashoutSnapshot,
   type FillCashoutIxData,
   type FillParlayCashoutIxData,
   type FillRfqCashoutIxData,
   type FillRfqParlayCashoutIxBody,
   type FillRfqParlayCashoutIxData,
   FILL_CASHOUT_IX_DATA_LEN,
   FILL_PARLAY_CASHOUT_IX_HEADER_LEN,
   FILL_RFQ_CASHOUT_IX_DATA_LEN,
   FILL_RFQ_PARLAY_CASHOUT_IX_HEADER_LEN,
   RFQ_SIGNATURE_LEN,
   MAX_PARLAY_LEGS,
   fillParlayCashoutIxDataLen,
   fillRfqParlayCashoutIxDataLen,
} from '../types.js';

import {
   validateFillCashoutIxData,
   validateFillParlayCashoutIxData,
   validateFillRfqCashoutIxData,
   validateFillRfqParlayCashoutIxData,
} from '../validate.js';


import {
   getEventGameStateDecoder,
   getEventGameStateEncoder,
} from './shared.js';

export const getCashoutSnapshotEncoder = (): Encoder<CashoutSnapshot> =>
   getStructEncoder([
      ['eventStateSequence', getU16Encoder()],
      ['eventGameState', getEventGameStateEncoder()],
   ]);

export const getCashoutSnapshotDecoder = (): Decoder<CashoutSnapshot> =>
   getStructDecoder([
      ['eventStateSequence', getU16Decoder()],
      ['eventGameState', getEventGameStateDecoder()],
   ]);


export const getFillCashoutIxDataEncoder = (): Encoder<FillCashoutIxData> =>
   getStructEncoder([
      ['origBetId', getU64Encoder()],
      ['cashoutId', getU64Encoder()],
      ['amount', getU64Encoder()],
      ['minPayout', getU64Encoder()],
      ['eventStateSequence', getU16Encoder()],
      ['eventGameState', getEventGameStateEncoder()],
   ]);

export const getFillCashoutIxDataDecoder = (): Decoder<FillCashoutIxData> =>
   getStructDecoder([
      ['origBetId', getU64Decoder()],
      ['cashoutId', getU64Decoder()],
      ['amount', getU64Decoder()],
      ['minPayout', getU64Decoder()],
      ['eventStateSequence', getU16Decoder()],
      ['eventGameState', getEventGameStateDecoder()],
   ]);

export function encodeFillCashoutIxData(data: FillCashoutIxData): Uint8Array {
   validateFillCashoutIxData(data);
   const out = getFillCashoutIxDataEncoder().encode(data);
   if (out.length !== FILL_CASHOUT_IX_DATA_LEN) {
      throw new RangeError(`fillCashout payload length ${out.length}`);
   }
   return new Uint8Array(out);
}

export function decodeFillCashoutIxData(data: ReadonlyUint8Array): FillCashoutIxData {
   if (data.length !== FILL_CASHOUT_IX_DATA_LEN) {
      throw new RangeError(`fillCashout: expected ${FILL_CASHOUT_IX_DATA_LEN} bytes`);
   }
   return getFillCashoutIxDataDecoder().decode(new Uint8Array(data));
}

export const getFillParlayCashoutIxDataEncoder = (): Encoder<FillParlayCashoutIxData> =>
   getStructEncoder([
      ['origBetId', getU64Encoder()],
      ['cashoutId', getU64Encoder()],
      ['amount', getU64Encoder()],
      ['minPayout', getU64Encoder()],
      ['numLegs', getU8Encoder()],
      ['snapshots', getArrayEncoder(getCashoutSnapshotEncoder(), { size: 'remainder' })],
   ]);

export const getFillParlayCashoutIxDataDecoder = (): Decoder<FillParlayCashoutIxData> =>
   getStructDecoder([
      ['origBetId', getU64Decoder()],
      ['cashoutId', getU64Decoder()],
      ['amount', getU64Decoder()],
      ['minPayout', getU64Decoder()],
      ['numLegs', getU8Decoder()],
      ['snapshots', getArrayDecoder(getCashoutSnapshotDecoder(), { size: 'remainder' })],
   ]);

export function encodeFillParlayCashoutIxData(data: FillParlayCashoutIxData): Uint8Array {
   validateFillParlayCashoutIxData(data);
   const out = getFillParlayCashoutIxDataEncoder().encode(data);
   const expected = fillParlayCashoutIxDataLen(data.numLegs);
   if (out.length !== expected) {
      throw new RangeError(`fillParlayCashout: expected ${expected} bytes for ${data.numLegs} legs`);
   }
   return new Uint8Array(out);
}

export function decodeFillParlayCashoutIxData(data: ReadonlyUint8Array): FillParlayCashoutIxData {
   if (data.length < FILL_PARLAY_CASHOUT_IX_HEADER_LEN) {
      throw new RangeError(`fillParlayCashout: expected at least ${FILL_PARLAY_CASHOUT_IX_HEADER_LEN} bytes`);
   }
   const numLegs = data[FILL_PARLAY_CASHOUT_IX_HEADER_LEN - 1]!;
   if (numLegs < 2 || numLegs > MAX_PARLAY_LEGS) {
      throw new RangeError(`fillParlayCashout: numLegs must be in [2, ${MAX_PARLAY_LEGS}]`);
   }
   const expected = fillParlayCashoutIxDataLen(numLegs);
   if (data.length !== expected) {
      throw new RangeError(`fillParlayCashout: expected ${expected} bytes for ${numLegs} legs`);
   }
   return getFillParlayCashoutIxDataDecoder().decode(new Uint8Array(data));
}

export const getFillRfqCashoutIxDataEncoder = (): Encoder<FillRfqCashoutIxData> =>
   getStructEncoder([
      ['origBetId', getU64Encoder()],
      ['cashoutId', getU64Encoder()],
      ['amount', getU64Encoder()],
      ['minPayout', getU64Encoder()],
      ['maxPayment', getU64Encoder()],
      ['offerExpiry', getU32Encoder()],
      ['makerSalt', getU64Encoder()],
      ['eventStateSequence', getU16Encoder()],
      ['eventGameState', getEventGameStateEncoder()],
      ['signature', fixEncoderSize(getBytesEncoder(), RFQ_SIGNATURE_LEN)],
   ]);

export const getFillRfqCashoutIxDataDecoder = (): Decoder<FillRfqCashoutIxData> =>
   getStructDecoder([
      ['origBetId', getU64Decoder()],
      ['cashoutId', getU64Decoder()],
      ['amount', getU64Decoder()],
      ['minPayout', getU64Decoder()],
      ['maxPayment', getU64Decoder()],
      ['offerExpiry', getU32Decoder()],
      ['makerSalt', getU64Decoder()],
      ['eventStateSequence', getU16Decoder()],
      ['eventGameState', getEventGameStateDecoder()],
      ['signature', fixDecoderSize(getBytesDecoder(), RFQ_SIGNATURE_LEN)],
   ]);

export function encodeFillRfqCashoutIxData(data: FillRfqCashoutIxData): Uint8Array {
   validateFillRfqCashoutIxData(data);
   const out = getFillRfqCashoutIxDataEncoder().encode(data);
   if (out.length !== FILL_RFQ_CASHOUT_IX_DATA_LEN) {
      throw new RangeError(`fillRfqCashout body length ${out.length}`);
   }
   return new Uint8Array(out);
}

export function decodeFillRfqCashoutIxData(data: ReadonlyUint8Array): FillRfqCashoutIxData {
   if (data.length !== FILL_RFQ_CASHOUT_IX_DATA_LEN) {
      throw new RangeError(`fillRfqCashout: expected ${FILL_RFQ_CASHOUT_IX_DATA_LEN} bytes`);
   }
   return getFillRfqCashoutIxDataDecoder().decode(new Uint8Array(data));
}

const getFillRfqParlayCashoutIxBodyDecoder = (): Decoder<FillRfqParlayCashoutIxBody> =>
   getStructDecoder([
      ['origBetId', getU64Decoder()],
      ['cashoutId', getU64Decoder()],
      ['amount', getU64Decoder()],
      ['minPayout', getU64Decoder()],
      ['maxPayment', getU64Decoder()],
      ['offerExpiry', getU32Decoder()],
      ['makerSalt', getU64Decoder()],
      ['numLegs', getU8Decoder()],
      ['snapshots', getArrayDecoder(getCashoutSnapshotDecoder(), { size: 'remainder' })],
   ]);

export const getFillRfqParlayCashoutIxDataEncoder = (): Encoder<FillRfqParlayCashoutIxData> =>
   getStructEncoder([
      ['origBetId', getU64Encoder()],
      ['cashoutId', getU64Encoder()],
      ['amount', getU64Encoder()],
      ['minPayout', getU64Encoder()],
      ['maxPayment', getU64Encoder()],
      ['offerExpiry', getU32Encoder()],
      ['makerSalt', getU64Encoder()],
      ['numLegs', getU8Encoder()],
      ['snapshots', getArrayEncoder(getCashoutSnapshotEncoder(), { size: 'remainder' })],
      ['signature', fixEncoderSize(getBytesEncoder(), RFQ_SIGNATURE_LEN)],
   ]);

export const getFillRfqParlayCashoutIxDataDecoder = (): Decoder<FillRfqParlayCashoutIxData> =>
   transformDecoder(getBytesDecoder(), (data) =>
      decodeRfqSignedAfterBody(getFillRfqParlayCashoutIxBodyDecoder(), data),
   );

export function encodeFillRfqParlayCashoutIxData(data: FillRfqParlayCashoutIxData): Uint8Array {
   validateFillRfqParlayCashoutIxData(data);
   const out = getFillRfqParlayCashoutIxDataEncoder().encode(data);
   const expected = fillRfqParlayCashoutIxDataLen(data.numLegs);
   if (out.length !== expected) {
      throw new RangeError(`fillRfqParlayCashout: expected ${expected} bytes`);
   }
   return new Uint8Array(out);
}

export function decodeFillRfqParlayCashoutIxData(data: ReadonlyUint8Array): FillRfqParlayCashoutIxData {
   if (data.length < FILL_RFQ_PARLAY_CASHOUT_IX_HEADER_LEN + RFQ_SIGNATURE_LEN) {
      throw new RangeError('fillRfqParlayCashout: payload too short');
   }
   const numLegs = data[FILL_RFQ_PARLAY_CASHOUT_IX_HEADER_LEN - 1]!;
   const expected = fillRfqParlayCashoutIxDataLen(numLegs);
   if (data.length !== expected) {
      throw new RangeError(`fillRfqParlayCashout: expected ${expected} bytes`);
   }
   return getFillRfqParlayCashoutIxDataDecoder().decode(new Uint8Array(data));
}

