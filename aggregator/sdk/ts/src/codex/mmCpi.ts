import {
   getAddressDecoder,
   getAddressEncoder,
   getArrayDecoder,
   getStructDecoder,
   getStructEncoder,
   getU16Decoder,
   getU16Encoder,
   getU64Decoder,
   getU64Encoder,
   getU8Decoder,
   getU8Encoder,
   type Decoder,
   type Encoder,
   type ReadonlyUint8Array,
} from '@solana/kit';

import {
   ADDRESS_LEN,
   MAX_PARLAY_LEGS,
   MM_FILL_CASHOUT_PARLAY_QUOTE_IX_DISCRIMINATOR,
   MM_FILL_CASHOUT_QUOTE_IX_DISCRIMINATOR,
   MM_GET_CASHOUT_QUOTE_IX_DISCRIMINATOR,
   MM_GET_CASHOUT_QUOTE_PARLAY_IX_DISCRIMINATOR,
} from '../constants';

import {
   FILL_BET_QUOTE_IX_WIRE_LEN,
   FILL_CASHOUT_PARLAY_QUOTE_IX_WIRE_LEN,
   FILL_CASHOUT_QUOTE_IX_WIRE_LEN,
   GET_CASHOUT_QUOTE_IX_WIRE_LEN,
   GET_CASHOUT_QUOTE_PARLAY_IX_HEADER_LEN,
   GET_QUOTE_IX_WIRE_LEN,
   MARKET_QUOTES_PROXY_RETURN_MAX,
   MM_RETURN_DATA_LEN,
   PARLAY_QUOTE_RETURN_HEADER_LEN,
   PROXY_CASHOUT_QUOTE_DATA_LEN,
   PROXY_MARKET_SIDE_ODDS_WIRE_LEN,
   PROXY_PARLAY_QUOTE_HEADER_LEN,
   PROXY_QUOTE_DATA_LEN,
   getCashoutQuoteParlayIxWireLen,
   parlayQuoteReturnWireLen,
   proxyParlayQuoteDataLen,
   type FillBetQuoteIxData,
   type FillCashoutParlayQuoteIxData,
   type FillCashoutQuoteIxData,
   type GetCashoutQuoteIxData,
   type GetCashoutQuoteParlayIxData,
   type GetParlayQuoteReturnWire,
   type GetQuoteIxData,
   type MmReturnData,
   type ProxyCashoutQuoteData,
   type ProxyMarketMmQuotes,
   type ProxyParlayQuoteData,
   type ProxyQuoteData,
} from '../types';


import {
   addrDecoder,
   amountDecoder,
   getEventGameStateDecoder,
   getEventGameStateEncoder,
   getMarketIdDecoder,
   getMarketIdEncoder,
   getU32BigintDecoder,
   getU32BigintEncoder,
   oddsDecoder,
} from './shared';

import {
   decodeLiveParlayLegSelsBytes,
   encodeLiveParlayLegSelsBytes,
} from './fill';

export const getMmReturnDataDecoder = (): Decoder<MmReturnData> =>
   getStructDecoder([
      ['maxAmount', getU64Decoder()],
      ['oddsScaled', getU32BigintDecoder()],
   ]);

export const getMmReturnDataEncoder = (): Encoder<MmReturnData> =>
   getStructEncoder([
      ['maxAmount', getU64Encoder()],
      ['oddsScaled', getU32BigintEncoder('oddsScaled')],
   ]);

export const getProxyQuoteDataDecoder = (): Decoder<ProxyQuoteData> =>
   getStructDecoder([
      ['mmAddress', getAddressDecoder()],
      ['maxAmount', getU64Decoder()],
      ['oddsScaled', getU32BigintDecoder()],
   ]);

export const getProxyQuoteDataEncoder = (): Encoder<ProxyQuoteData> =>
   getStructEncoder([
      ['mmAddress', getAddressEncoder()],
      ['maxAmount', getU64Encoder()],
      ['oddsScaled', getU32BigintEncoder('oddsScaled')],
   ]);

export function decodeProxyQuoteReturnData(data: ReadonlyUint8Array): ProxyQuoteData[] {
   if (data.length % PROXY_QUOTE_DATA_LEN !== 0) {
      throw new RangeError(
         `proxy quote return data len ${data.length} is not a multiple of ${PROXY_QUOTE_DATA_LEN}`,
      );
   }
   const decoder = getProxyQuoteDataDecoder();
   const quotes: ProxyQuoteData[] = [];
   const bytes = new Uint8Array(data);
   for (let offset = 0; offset < bytes.length; offset += PROXY_QUOTE_DATA_LEN) {
      quotes.push(decoder.decode(bytes.subarray(offset, offset + PROXY_QUOTE_DATA_LEN)));
   }
   return quotes;
}

export const getProxyCashoutQuoteDataDecoder = (): Decoder<ProxyCashoutQuoteData> =>
   getStructDecoder([
      ['mmAddress', getAddressDecoder()],
      ['maxPayment', getU64Decoder()],
   ]);

export const getProxyCashoutQuoteDataEncoder = (): Encoder<ProxyCashoutQuoteData> =>
   getStructEncoder([
      ['mmAddress', getAddressEncoder()],
      ['maxPayment', getU64Encoder()],
   ]);

/** Return data from aggregator `get_cashout_quote_proxy` / `get_parlay_cashout_quote_proxy`. */
export function decodeProxyCashoutQuoteReturnData(data: ReadonlyUint8Array): ProxyCashoutQuoteData[] {
   if (data.length % PROXY_CASHOUT_QUOTE_DATA_LEN !== 0) {
      throw new RangeError(
         `proxy cashout quote return data len ${data.length} is not a multiple of ${PROXY_CASHOUT_QUOTE_DATA_LEN}`,
      );
   }
   const decoder = getProxyCashoutQuoteDataDecoder();
   const quotes: ProxyCashoutQuoteData[] = [];
   const bytes = new Uint8Array(data);
   for (let offset = 0; offset < bytes.length; offset += PROXY_CASHOUT_QUOTE_DATA_LEN) {
      quotes.push(decoder.decode(bytes.subarray(offset, offset + PROXY_CASHOUT_QUOTE_DATA_LEN)));
   }
   return quotes;
}

export const getProxyParlayQuoteDataDecoder = (): Decoder<ProxyParlayQuoteData> =>
   getStructDecoder([
      ['mmAddress', addrDecoder],
      ['maxAmount', amountDecoder],
      ['oddsScaled', oddsDecoder],
      ['numLegs', getU8Decoder()],
      ['legOdds', getArrayDecoder(oddsDecoder, { size: 'remainder' })],
   ]);

/**
 * Return data from aggregator `get_parlay_quote_proxy` (0..N × `ProxyParlayQuoteData`).
 *
 * Entries are packed back-to-back with only `numLegs` leg odds each
 * (`mm_quote.rs::proxy_parlay_quote_data_len`), so entry size varies per MM.
 */
export function decodeProxyParlayQuoteReturnData(data: ReadonlyUint8Array): ProxyParlayQuoteData[] {
   const decoder = getProxyParlayQuoteDataDecoder();
   const quotes: ProxyParlayQuoteData[] = [];

   let offset = 0;
   while (offset < data.length) {
      const remaining = data.length - offset;
      if (remaining < PROXY_PARLAY_QUOTE_HEADER_LEN) {
         throw new RangeError(
            `parlay proxy quote entry ${quotes.length} truncated: ${remaining} bytes < header ${PROXY_PARLAY_QUOTE_HEADER_LEN}`,
         );
      }
      const numLegs = data[offset + PROXY_PARLAY_QUOTE_HEADER_LEN - 1]!;
      if (numLegs > MAX_PARLAY_LEGS) {
         throw new RangeError(
            `parlay proxy quote entry ${quotes.length} numLegs ${numLegs} > ${MAX_PARLAY_LEGS}`,
         );
      }
      const entryLen = proxyParlayQuoteDataLen(numLegs);
      if (remaining < entryLen) {
         throw new RangeError(
            `parlay proxy quote entry ${quotes.length} truncated: ${remaining} bytes < entry ${entryLen}`,
         );
      }
      quotes.push(decoder.decode(data.subarray(offset, offset + entryLen)));
      offset += entryLen;
   }

   return quotes;
}

const getProxyMarketMmQuotesEntryDecoder = (numSides: number): Decoder<ProxyMarketMmQuotes> =>
   getStructDecoder([
      ['mmAddress', addrDecoder],
      ['oddsScaled', getArrayDecoder(oddsDecoder, { size: numSides })],
   ]);

/** Return data from aggregator `get_market_quotes_proxy` (fixed-size MM chunks; `numSides` from `mkt`). */
export function decodeMarketQuotesProxyReturnData(
   data: ReadonlyUint8Array,
   numSides: number,
): ProxyMarketMmQuotes[] {
   if (numSides <= 0) {
      throw new RangeError('numSides must be positive');
   }
   const entryLen = ADDRESS_LEN + numSides * PROXY_MARKET_SIDE_ODDS_WIRE_LEN;
   if (data.length === 0 || data.length % entryLen !== 0) {
      throw new RangeError(
         `market quotes return data len ${data.length} is not a multiple of ${entryLen}`,
      );
   }
   if (data.length > MARKET_QUOTES_PROXY_RETURN_MAX) {
      throw new RangeError(`market quotes return data exceeds ${MARKET_QUOTES_PROXY_RETURN_MAX} bytes`);
   }
   const decoder = getProxyMarketMmQuotesEntryDecoder(numSides);
   const quotes: ProxyMarketMmQuotes[] = [];
   const bytes = new Uint8Array(data);
   for (let offset = 0; offset < bytes.length; offset += entryLen) {
      quotes.push(decoder.decode(bytes.subarray(offset, offset + entryLen)));
   }
   return quotes;
}


export const getGetQuoteIxDataEncoder = (): Encoder<GetQuoteIxData> =>
   getStructEncoder([
      ['instructionDiscriminator', getU8Encoder()],
      ['amount', getU64Encoder()],
      ['oddsScaled', getU32BigintEncoder('oddsScaled')],
      ['marketId', getMarketIdEncoder()],
      ['side', getU8Encoder()],
      ['eventGameState', getEventGameStateEncoder()],
      ['eventStateSequence', getU16Encoder()],
   ]);

export const getGetQuoteIxDataDecoder = (): Decoder<GetQuoteIxData> =>
   getStructDecoder([
      ['instructionDiscriminator', getU8Decoder()],
      ['amount', getU64Decoder()],
      ['oddsScaled', getU32BigintDecoder()],
      ['marketId', getMarketIdDecoder()],
      ['side', getU8Decoder()],
      ['eventGameState', getEventGameStateDecoder()],
      ['eventStateSequence', getU16Decoder()],
   ]);

export const getFillBetQuoteIxDataEncoder = (): Encoder<FillBetQuoteIxData> =>
   getStructEncoder([
      ['instructionDiscriminator', getU8Encoder()],
      ['amountToFill', getU64Encoder()],
      ['oddsScaled', getU32BigintEncoder('oddsScaled')],
      ['marketId', getMarketIdEncoder()],
      ['side', getU8Encoder()],
      ['eventGameState', getEventGameStateEncoder()],
      ['eventStateSequence', getU16Encoder()],
      ['amountToSend', getU64Encoder()],
   ]);

export const getFillBetQuoteIxDataDecoder = (): Decoder<FillBetQuoteIxData> =>
   getStructDecoder([
      ['instructionDiscriminator', getU8Decoder()],
      ['amountToFill', getU64Decoder()],
      ['oddsScaled', getU32BigintDecoder()],
      ['marketId', getMarketIdDecoder()],
      ['side', getU8Decoder()],
      ['eventGameState', getEventGameStateDecoder()],
      ['eventStateSequence', getU16Decoder()],
      ['amountToSend', getU64Decoder()],
   ]);

export const getGetCashoutQuoteIxDataEncoder = (): Encoder<GetCashoutQuoteIxData> =>
   getStructEncoder([
      ['instructionDiscriminator', getU8Encoder()],
      ['amount', getU64Encoder()],
      ['payout', getU64Encoder()],
      ['minPayout', getU64Encoder()],
      ['marketId', getMarketIdEncoder()],
      ['side', getU8Encoder()],
      ['eventGameState', getEventGameStateEncoder()],
      ['eventStateSequence', getU16Encoder()],
   ]);

export const getGetCashoutQuoteIxDataDecoder = (): Decoder<GetCashoutQuoteIxData> =>
   getStructDecoder([
      ['instructionDiscriminator', getU8Decoder()],
      ['amount', getU64Decoder()],
      ['payout', getU64Decoder()],
      ['minPayout', getU64Decoder()],
      ['marketId', getMarketIdDecoder()],
      ['side', getU8Decoder()],
      ['eventGameState', getEventGameStateDecoder()],
      ['eventStateSequence', getU16Decoder()],
   ]);

export const getFillCashoutQuoteIxDataEncoder = (): Encoder<FillCashoutQuoteIxData> =>
   getStructEncoder([
      ['instructionDiscriminator', getU8Encoder()],
      ['amount', getU64Encoder()],
      ['amountToSend', getU64Encoder()],
      ['marketId', getMarketIdEncoder()],
      ['side', getU8Encoder()],
      ['eventGameState', getEventGameStateEncoder()],
      ['eventStateSequence', getU16Encoder()],
   ]);

export const getFillCashoutQuoteIxDataDecoder = (): Decoder<FillCashoutQuoteIxData> =>
   getStructDecoder([
      ['instructionDiscriminator', getU8Decoder()],
      ['amount', getU64Decoder()],
      ['amountToSend', getU64Decoder()],
      ['marketId', getMarketIdDecoder()],
      ['side', getU8Decoder()],
      ['eventGameState', getEventGameStateDecoder()],
      ['eventStateSequence', getU16Decoder()],
   ]);

export const getFillCashoutParlayQuoteIxDataEncoder = (): Encoder<FillCashoutParlayQuoteIxData> =>
   getStructEncoder([
      ['instructionDiscriminator', getU8Encoder()],
      ['amount', getU64Encoder()],
      ['amountToSend', getU64Encoder()],
   ]);

export const getFillCashoutParlayQuoteIxDataDecoder = (): Decoder<FillCashoutParlayQuoteIxData> =>
   getStructDecoder([
      ['instructionDiscriminator', getU8Decoder()],
      ['amount', getU64Decoder()],
      ['amountToSend', getU64Decoder()],
   ]);


export function encodeGetQuoteIxData(ix: GetQuoteIxData): Uint8Array {
   const out = getGetQuoteIxDataEncoder().encode(ix);
   if (out.length !== GET_QUOTE_IX_WIRE_LEN) {
      throw new RangeError(`get_quote wire len ${out.length}`);
   }
   return new Uint8Array(out);
}

export function decodeGetQuoteIxData(data: ReadonlyUint8Array): GetQuoteIxData {
   if (data.length !== GET_QUOTE_IX_WIRE_LEN) {
      throw new RangeError(`get_quote wire len ${data.length}`);
   }
   return getGetQuoteIxDataDecoder().decode(new Uint8Array(data));
}

export function decodeMmReturnData(data: ReadonlyUint8Array): MmReturnData {
   if (data.length !== MM_RETURN_DATA_LEN) {
      throw new RangeError(`mm return data len ${data.length}`);
   }
   return getMmReturnDataDecoder().decode(new Uint8Array(data));
}

export const getGetParlayQuoteReturnWireDecoder = (): Decoder<GetParlayQuoteReturnWire> =>
   getStructDecoder([
      ['maxAmount', amountDecoder],
      ['oddsScaled', oddsDecoder],
      ['numLegs', getU8Decoder()],
      ['legOdds', getArrayDecoder(oddsDecoder, { size: 'remainder' })],
   ]);

/** Return data from MM `get_quote_parlay` (`GetParlayQuoteReturnWire`). */
export function decodeGetParlayQuoteReturnWire(data: ReadonlyUint8Array): GetParlayQuoteReturnWire {
   if (data.length < PARLAY_QUOTE_RETURN_HEADER_LEN) {
      throw new RangeError(
         `get_parlay_quote return data len ${data.length} < header ${PARLAY_QUOTE_RETURN_HEADER_LEN}`,
      );
   }
   const numLegs = data[PARLAY_QUOTE_RETURN_HEADER_LEN - 1]!;
   if (numLegs < 2 || numLegs > MAX_PARLAY_LEGS) {
      throw new RangeError(`get_parlay_quote return numLegs ${numLegs}`);
   }
   const expected = parlayQuoteReturnWireLen(numLegs);
   if (data.length !== expected) {
      throw new RangeError(`get_parlay_quote return data len ${data.length}; expected ${expected}`);
   }
   return getGetParlayQuoteReturnWireDecoder().decode(new Uint8Array(data));
}

/** Full CPI payload to SPAMM `fill_bet_quote` (first byte = `MM_FILL_BET_QUOTE_IX_DISCRIMINATOR` in `instructions.ts`). */
export function encodeFillBetQuoteIxData(ix: FillBetQuoteIxData): Uint8Array {
   const out = getFillBetQuoteIxDataEncoder().encode(ix);
   if (out.length !== FILL_BET_QUOTE_IX_WIRE_LEN) {
      throw new RangeError(`fill_bet_quote wire len ${out.length}`);
   }
   return new Uint8Array(out);
}

export function decodeFillBetQuoteIxData(data: ReadonlyUint8Array): FillBetQuoteIxData {
   if (data.length !== FILL_BET_QUOTE_IX_WIRE_LEN) {
      throw new RangeError(`fill_bet_quote wire len ${data.length}`);
   }
   return getFillBetQuoteIxDataDecoder().decode(new Uint8Array(data));
}

/** Full CPI payload to MM `get_cashout_quote` (`MM_GET_CASHOUT_QUOTE_IX_DISCRIMINATOR` = 140). */
export function encodeGetCashoutQuoteIxData(ix: GetCashoutQuoteIxData): Uint8Array {
   if (ix.instructionDiscriminator !== MM_GET_CASHOUT_QUOTE_IX_DISCRIMINATOR) {
      throw new RangeError(
         `get_cashout_quote instructionDiscriminator must be ${MM_GET_CASHOUT_QUOTE_IX_DISCRIMINATOR}`,
      );
   }
   const out = getGetCashoutQuoteIxDataEncoder().encode(ix);
   if (out.length !== GET_CASHOUT_QUOTE_IX_WIRE_LEN) {
      throw new RangeError(`get_cashout_quote wire len ${out.length}`);
   }
   return new Uint8Array(out);
}

export function decodeGetCashoutQuoteIxData(data: ReadonlyUint8Array): GetCashoutQuoteIxData {
   if (data.length !== GET_CASHOUT_QUOTE_IX_WIRE_LEN) {
      throw new RangeError(`get_cashout_quote wire len ${data.length}`);
   }
   return getGetCashoutQuoteIxDataDecoder().decode(new Uint8Array(data));
}

/** Full CPI payload to MM `fill_cashout_quote` (`MM_FILL_CASHOUT_QUOTE_IX_DISCRIMINATOR` = 141). */
export function encodeFillCashoutQuoteIxData(ix: FillCashoutQuoteIxData): Uint8Array {
   if (ix.instructionDiscriminator !== MM_FILL_CASHOUT_QUOTE_IX_DISCRIMINATOR) {
      throw new RangeError(
         `fill_cashout_quote instructionDiscriminator must be ${MM_FILL_CASHOUT_QUOTE_IX_DISCRIMINATOR}`,
      );
   }
   const out = getFillCashoutQuoteIxDataEncoder().encode(ix);
   if (out.length !== FILL_CASHOUT_QUOTE_IX_WIRE_LEN) {
      throw new RangeError(`fill_cashout_quote wire len ${out.length}`);
   }
   return new Uint8Array(out);
}

export function decodeFillCashoutQuoteIxData(data: ReadonlyUint8Array): FillCashoutQuoteIxData {
   if (data.length !== FILL_CASHOUT_QUOTE_IX_WIRE_LEN) {
      throw new RangeError(`fill_cashout_quote wire len ${data.length}`);
   }
   return getFillCashoutQuoteIxDataDecoder().decode(new Uint8Array(data));
}

/** Full CPI payload to MM `get_cashout_quote_parlay` (`MM_GET_CASHOUT_QUOTE_PARLAY_IX_DISCRIMINATOR` = 142). */
export function encodeGetCashoutQuoteParlayIxData(ix: GetCashoutQuoteParlayIxData): Uint8Array {
   if (ix.instructionDiscriminator !== MM_GET_CASHOUT_QUOTE_PARLAY_IX_DISCRIMINATOR) {
      throw new RangeError(
         `get_cashout_quote_parlay instructionDiscriminator must be ${MM_GET_CASHOUT_QUOTE_PARLAY_IX_DISCRIMINATOR}`,
      );
   }
   if (ix.numLegs < 2 || ix.numLegs > MAX_PARLAY_LEGS || ix.legs.length < ix.numLegs) {
      throw new RangeError(`get_cashout_quote_parlay numLegs invalid: ${ix.numLegs}`);
   }
   const expected = getCashoutQuoteParlayIxWireLen(ix.numLegs);
   const out = new Uint8Array(expected);
   out[0] = ix.instructionDiscriminator & 0xff;
   const dv = new DataView(out.buffer);
   dv.setBigUint64(1, ix.amount, true);
   dv.setBigUint64(9, ix.payout, true);
   dv.setBigUint64(17, ix.minPayout, true);
   out[25] = ix.isNegated ? 1 : 0;
   out[26] = ix.numLegs & 0xff;
   out.set(encodeLiveParlayLegSelsBytes(ix.legs, ix.numLegs), 27);
   return out;
}

export function decodeGetCashoutQuoteParlayIxData(data: ReadonlyUint8Array): GetCashoutQuoteParlayIxData {
   if (data.length < GET_CASHOUT_QUOTE_PARLAY_IX_HEADER_LEN) {
      throw new RangeError(
         `get_cashout_quote_parlay wire len ${data.length} < header ${GET_CASHOUT_QUOTE_PARLAY_IX_HEADER_LEN}`,
      );
   }
   const u8 = new Uint8Array(data);
   const dv = new DataView(u8.buffer, u8.byteOffset, u8.byteLength);
   const instructionDiscriminator = u8[0]!;
   const amount = dv.getBigUint64(1, true);
   const payout = dv.getBigUint64(9, true);
   const minPayout = dv.getBigUint64(17, true);
   const isNegatedByte = u8[25]!;
   if (isNegatedByte !== 0 && isNegatedByte !== 1) {
      throw new RangeError(`get_cashout_quote_parlay isNegated invalid: ${isNegatedByte}`);
   }
   const isNegated = isNegatedByte === 1;
   const numLegs = u8[26]!;
   const expected = getCashoutQuoteParlayIxWireLen(numLegs);
   if (data.length !== expected) {
      throw new RangeError(`get_cashout_quote_parlay wire len ${data.length}; expected ${expected} for ${numLegs} legs`);
   }
   if (numLegs < 2 || numLegs > MAX_PARLAY_LEGS) {
      throw new RangeError(`get_cashout_quote_parlay numLegs invalid: ${numLegs}`);
   }
   const legs = decodeLiveParlayLegSelsBytes(u8.subarray(27), numLegs);
   return { instructionDiscriminator, amount, payout, minPayout, isNegated, numLegs, legs };
}

/** Full CPI payload to MM `fill_cashout_parlay_quote` (`MM_FILL_CASHOUT_PARLAY_QUOTE_IX_DISCRIMINATOR` = 143). */
export function encodeFillCashoutParlayQuoteIxData(ix: FillCashoutParlayQuoteIxData): Uint8Array {
   if (ix.instructionDiscriminator !== MM_FILL_CASHOUT_PARLAY_QUOTE_IX_DISCRIMINATOR) {
      throw new RangeError(
         `fill_cashout_parlay_quote instructionDiscriminator must be ${MM_FILL_CASHOUT_PARLAY_QUOTE_IX_DISCRIMINATOR}`,
      );
   }
   const out = getFillCashoutParlayQuoteIxDataEncoder().encode(ix);
   if (out.length !== FILL_CASHOUT_PARLAY_QUOTE_IX_WIRE_LEN) {
      throw new RangeError(`fill_cashout_parlay_quote wire len ${out.length}`);
   }
   return new Uint8Array(out);
}

export function decodeFillCashoutParlayQuoteIxData(data: ReadonlyUint8Array): FillCashoutParlayQuoteIxData {
   if (data.length !== FILL_CASHOUT_PARLAY_QUOTE_IX_WIRE_LEN) {
      throw new RangeError(`fill_cashout_parlay_quote wire len ${data.length}`);
   }
   return getFillCashoutParlayQuoteIxDataDecoder().decode(new Uint8Array(data));
}

