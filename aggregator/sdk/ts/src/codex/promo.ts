import {
   getStructDecoder,
   getStructEncoder,
   getU32Decoder,
   getU32Encoder,
   getU64Decoder,
   getU64Encoder,
   getU8Decoder,
   getU8Encoder,
   type ReadonlyUint8Array,
} from '@solana/kit';

import {
   ADDRESS_LEN,
   MAX_PROMO_ALLOWED_MMS,
   MAX_PROMO_ALLOWED_OPERATORS,
} from '../constants.js';

import {
   ISSUE_BOOST_IX_HEADER_LEN,
   ISSUE_FREEBET_IX_HEADER_LEN,
   issueBoostIxDataLen,
   issueFreebetIxDataLen,
   type IssueBoostIxData,
   type IssueFreebetIxData,
} from '../types.js';

import {
   validateIssueBoostIxData,
   validateIssueFreebetIxData,
} from '../validate.js';

import {
   decodeAddressList,
   getU32BigintDecoder,
   getU32BigintEncoder,
   writeAddressList,
} from './shared.js';

const getIssueFreebetIxHeaderEncoder = () =>
   getStructEncoder([
      ['freebetId', getU32Encoder()],
      ['expiry', getU32Encoder()],
      ['amount', getU64Encoder()],
      ['minOddsScaled', getU32BigintEncoder('minOddsScaled')],
      ['maxOddsScaled', getU32BigintEncoder('maxOddsScaled')],
      ['minLegs', getU8Encoder()],
      ['numMms', getU8Encoder()],
      ['numOperators', getU8Encoder()],
   ]);

const getIssueFreebetIxHeaderDecoder = () =>
   getStructDecoder([
      ['freebetId', getU32Decoder()],
      ['expiry', getU32Decoder()],
      ['amount', getU64Decoder()],
      ['minOddsScaled', getU32BigintDecoder()],
      ['maxOddsScaled', getU32BigintDecoder()],
      ['minLegs', getU8Decoder()],
      ['numMms', getU8Decoder()],
      ['numOperators', getU8Decoder()],
   ]);


export function encodeIssueFreebetIxData(data: IssueFreebetIxData): Uint8Array {
   validateIssueFreebetIxData(data);
   const expected = issueFreebetIxDataLen(data.allowedMms.length, data.allowedOperators.length);
   const header = getIssueFreebetIxHeaderEncoder().encode({
      freebetId: data.freebetId,
      expiry: data.expiry,
      amount: data.amount,
      minOddsScaled: data.minOddsScaled,
      maxOddsScaled: data.maxOddsScaled,
      minLegs: data.minLegs,
      numMms: data.allowedMms.length,
      numOperators: data.allowedOperators.length,
   });
   const out = new Uint8Array(expected);
   out.set(header, 0);
   let off = ISSUE_FREEBET_IX_HEADER_LEN;
   off = writeAddressList(out, off, data.allowedMms);
   writeAddressList(out, off, data.allowedOperators);
   if (out.length !== expected) {
      throw new RangeError(`issue_freebet body len ${out.length}; expected ${expected}`);
   }
   return out;
}

export function decodeIssueFreebetIxData(data: ReadonlyUint8Array): IssueFreebetIxData {
   if (data.length < ISSUE_FREEBET_IX_HEADER_LEN) {
      throw new RangeError(`issue_freebet body len ${data.length} < header ${ISSUE_FREEBET_IX_HEADER_LEN}`);
   }
   const bytes = new Uint8Array(data);
   const header = getIssueFreebetIxHeaderDecoder().decode(bytes.subarray(0, ISSUE_FREEBET_IX_HEADER_LEN));
   const expected = issueFreebetIxDataLen(header.numMms, header.numOperators);
   if (bytes.length !== expected) {
      throw new RangeError(`issue_freebet body len ${bytes.length}; expected ${expected}`);
   }
   if (header.numMms > MAX_PROMO_ALLOWED_MMS) {
      throw new RangeError(`freebet numMms ${header.numMms} > ${MAX_PROMO_ALLOWED_MMS}`);
   }
   if (header.numOperators > MAX_PROMO_ALLOWED_OPERATORS) {
      throw new RangeError(
         `freebet numOperators ${header.numOperators} > ${MAX_PROMO_ALLOWED_OPERATORS}`,
      );
   }
   let off = ISSUE_FREEBET_IX_HEADER_LEN;
   const allowedMms = decodeAddressList(bytes, off, header.numMms);
   off += header.numMms * ADDRESS_LEN;
   const allowedOperators = decodeAddressList(bytes, off, header.numOperators);
   return {
      freebetId: header.freebetId,
      expiry: header.expiry,
      amount: header.amount,
      minOddsScaled: header.minOddsScaled,
      maxOddsScaled: header.maxOddsScaled,
      minLegs: header.minLegs,
      allowedMms,
      allowedOperators,
   };
}

export const getIssueFreebetIxDataEncoder = (): { encode: (data: IssueFreebetIxData) => Uint8Array } => ({
   encode: encodeIssueFreebetIxData,
});

export const getIssueFreebetIxDataDecoder = (): { decode: (data: ReadonlyUint8Array) => IssueFreebetIxData } => ({
   decode: decodeIssueFreebetIxData,
});


const getIssueBoostIxHeaderEncoder = () =>
   getStructEncoder([
      ['boostId', getU32Encoder()],
      ['expiry', getU32Encoder()],
      ['maxStake', getU64Encoder()],
      ['minOddsScaled', getU32BigintEncoder('minOddsScaled')],
      ['maxOddsScaled', getU32BigintEncoder('maxOddsScaled')],
      ['boostBps', getU32Encoder()],
      ['minLegs', getU8Encoder()],
      ['numMms', getU8Encoder()],
      ['numOperators', getU8Encoder()],
   ]);

const getIssueBoostIxHeaderDecoder = () =>
   getStructDecoder([
      ['boostId', getU32Decoder()],
      ['expiry', getU32Decoder()],
      ['maxStake', getU64Decoder()],
      ['minOddsScaled', getU32BigintDecoder()],
      ['maxOddsScaled', getU32BigintDecoder()],
      ['boostBps', getU32Decoder()],
      ['minLegs', getU8Decoder()],
      ['numMms', getU8Decoder()],
      ['numOperators', getU8Decoder()],
   ]);

export function encodeIssueBoostIxData(data: IssueBoostIxData): Uint8Array {
   validateIssueBoostIxData(data);
   const expected = issueBoostIxDataLen(data.allowedMms.length, data.allowedOperators.length);
   const header = getIssueBoostIxHeaderEncoder().encode({
      boostId: data.boostId,
      expiry: data.expiry,
      maxStake: data.maxStake,
      minOddsScaled: data.minOddsScaled,
      maxOddsScaled: data.maxOddsScaled,
      boostBps: data.boostBps,
      minLegs: data.minLegs,
      numMms: data.allowedMms.length,
      numOperators: data.allowedOperators.length,
   });
   const out = new Uint8Array(expected);
   out.set(header, 0);
   let off = header.length;
   off = writeAddressList(out, off, data.allowedMms);
   writeAddressList(out, off, data.allowedOperators);
   return out;
}

export function decodeIssueBoostIxData(data: ReadonlyUint8Array): IssueBoostIxData {
   if (data.length < ISSUE_BOOST_IX_HEADER_LEN) {
      throw new RangeError(`issue boost: expected at least ${ISSUE_BOOST_IX_HEADER_LEN} bytes`);
   }
   const bytes = new Uint8Array(data);
   const header = getIssueBoostIxHeaderDecoder().decode(bytes.subarray(0, ISSUE_BOOST_IX_HEADER_LEN));
   if (header.numMms > MAX_PROMO_ALLOWED_MMS) {
      throw new RangeError(`boost numMms ${header.numMms} > ${MAX_PROMO_ALLOWED_MMS}`);
   }
   if (header.numOperators > MAX_PROMO_ALLOWED_OPERATORS) {
      throw new RangeError(`boost numOperators ${header.numOperators} > ${MAX_PROMO_ALLOWED_OPERATORS}`);
   }
   const expected = issueBoostIxDataLen(header.numMms, header.numOperators);
   if (bytes.length !== expected) {
      throw new RangeError(`issue boost len ${bytes.length}; expected ${expected}`);
   }
   let off = ISSUE_BOOST_IX_HEADER_LEN;
   const allowedMms = decodeAddressList(bytes, off, header.numMms);
   off += header.numMms * ADDRESS_LEN;
   const allowedOperators = decodeAddressList(bytes, off, header.numOperators);
   const decoded: IssueBoostIxData = {
      boostId: header.boostId,
      expiry: header.expiry,
      maxStake: header.maxStake,
      minOddsScaled: header.minOddsScaled,
      maxOddsScaled: header.maxOddsScaled,
      boostBps: header.boostBps,
      minLegs: header.minLegs,
      allowedMms,
      allowedOperators,
   };
   validateIssueBoostIxData(decoded);
   return decoded;
}

