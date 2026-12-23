/**
 * Encoders and decoders for aggregator instruction payloads and on-chain account data.
 *
 * @see https://www.solanakit.com/docs/concepts/codecs
 */

import {
   getAddressDecoder,
   getAddressEncoder,
   type Decoder,
   type Encoder,
   getStructDecoder,
   getStructEncoder,
   getU16Decoder,
   getU16Encoder,
   getU64Decoder,
   getU64Encoder,
   getU8Decoder,
   getU8Encoder,
   transformDecoder,
   transformEncoder,
} from '@solana/kit';


import {
   EventResultStatus,
   MarketResultStatus,
   NettingKind,
   POST_EVENT_SEQ_HEADER_LEN,
   EVENT_SEQ_ENTRY_LEN,
   type CreateNettingIxData,
   type EventSeqEntry,
   type NettingScopeIxData,
   type PostEventResultIxData,
   type PostEventSeqIxData,
   type PostMarketResultIxData,
} from '../types.js';



import {
   getEventIdDecoder,
   getEventIdEncoder,
} from './shared.js';

export const getNettingScopeIxPayloadEncoder = (): Encoder<NettingScopeIxData> =>
   getStructEncoder([
      ['eventId', getEventIdEncoder()],
      ['period', getU8Encoder()],
      ['operator', getAddressEncoder()],
      ['mint', getAddressEncoder()],
   ]);

export const getNettingScopeIxPayloadDecoder = (): Decoder<NettingScopeIxData> =>
   getStructDecoder([
      ['eventId', getEventIdDecoder()],
      ['period', getU8Decoder()],
      ['operator', getAddressDecoder()],
      ['mint', getAddressDecoder()],
   ]);

export const getCreateNettingIxPayloadEncoder = (): Encoder<CreateNettingIxData> =>
   getStructEncoder([
      ['eventId', getEventIdEncoder()],
      ['period', getU8Encoder()],
      ['operator', getAddressEncoder()],
      ['mint', getAddressEncoder()],
      ['nettingKind', transformEncoder(getU8Encoder(), (k: NettingKind) => k)],
   ]);

export const getCreateNettingIxPayloadDecoder = (): Decoder<CreateNettingIxData> =>
   getStructDecoder([
      ['eventId', getEventIdDecoder()],
      ['period', getU8Decoder()],
      ['operator', getAddressDecoder()],
      ['mint', getAddressDecoder()],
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
   ]);

export const getPostEventResultIxDataEncoder = (): Encoder<PostEventResultIxData> =>
   getStructEncoder([
      ['eventId', getEventIdEncoder()],
      ['operator', getAddressEncoder()],
      ['period', getU8Encoder()],
      ['status', transformEncoder(getU8Encoder(), (s: EventResultStatus) => s)],
      ['homeScore', getU16Encoder()],
      ['awayScore', getU16Encoder()],
   ]);

export const getPostEventResultIxDataDecoder = (): Decoder<PostEventResultIxData> =>
   getStructDecoder([
      ['eventId', getEventIdDecoder()],
      ['operator', getAddressDecoder()],
      ['period', getU8Decoder()],
      ['status', transformDecoder(getU8Decoder(), (b: number) => b as EventResultStatus)],
      ['homeScore', getU16Decoder()],
      ['awayScore', getU16Decoder()],
   ]);

export const getPostMarketResultIxDataEncoder = (): Encoder<PostMarketResultIxData> =>
   getStructEncoder([
      ['eventId', getEventIdEncoder()],
      ['operator', getAddressEncoder()],
      ['player', getU64Encoder()],
      ['mkt', getU16Encoder()],
      ['period', getU8Encoder()],
      ['status', transformEncoder(getU8Encoder(), (s: MarketResultStatus) => s)],
      ['winningSide', getU8Encoder()],
   ]);

export const getPostMarketResultIxDataDecoder = (): Decoder<PostMarketResultIxData> =>
   getStructDecoder([
      ['eventId', getEventIdDecoder()],
      ['operator', getAddressDecoder()],
      ['player', getU64Decoder()],
      ['mkt', getU16Decoder()],
      ['period', getU8Decoder()],
      ['status', transformDecoder(getU8Decoder(), (b: number) => b as MarketResultStatus)],
      ['winningSide', getU8Decoder()],
   ]);

export function encodePostEventSeqIxData(data: PostEventSeqIxData): Uint8Array {
   const headerEnc = getStructEncoder([
      ['eventId', getEventIdEncoder()],
      ['operator', getAddressEncoder()],
   ]);
   const headerBytes = headerEnc.encode({ eventId: data.eventId, operator: data.operator });
   const out = new Uint8Array(POST_EVENT_SEQ_HEADER_LEN + data.entries.length * EVENT_SEQ_ENTRY_LEN);
   out.set(headerBytes, 0);
   const dv = new DataView(out.buffer);
   for (let i = 0; i < data.entries.length; i++) {
      const e = data.entries[i]!;
      const off = POST_EVENT_SEQ_HEADER_LEN + i * EVENT_SEQ_ENTRY_LEN;
      dv.setUint16(off, e.seq, true);
      dv.setBigUint64(off + 2, e.maxValidTs, true);
   }
   return out;
}

export function decodePostEventSeqIxData(bytes: Uint8Array): PostEventSeqIxData {
   if (
      bytes.length < POST_EVENT_SEQ_HEADER_LEN ||
      (bytes.length - POST_EVENT_SEQ_HEADER_LEN) % EVENT_SEQ_ENTRY_LEN !== 0
   ) {
      throw new RangeError(`postEventSeq invalid payload len ${bytes.length}`);
   }
   const headerDec = getStructDecoder([
      ['eventId', getEventIdDecoder()],
      ['operator', getAddressDecoder()],
   ]);
   const { eventId, operator } = headerDec.decode(bytes.subarray(0, POST_EVENT_SEQ_HEADER_LEN));
   const count = (bytes.length - POST_EVENT_SEQ_HEADER_LEN) / EVENT_SEQ_ENTRY_LEN;
   const dv = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
   const entries: EventSeqEntry[] = [];
   for (let i = 0; i < count; i++) {
      const off = POST_EVENT_SEQ_HEADER_LEN + i * EVENT_SEQ_ENTRY_LEN;
      entries.push({
         seq: dv.getUint16(off, true),
         maxValidTs: dv.getBigUint64(off + 2, true),
      });
   }
   return { eventId, operator, entries };
}

