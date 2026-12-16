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
   type CreateNettingIxData,
   type NettingScopeIxData,
   type PostEventResultIxData,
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

