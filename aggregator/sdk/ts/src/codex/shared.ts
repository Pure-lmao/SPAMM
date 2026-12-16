/**
 * Encoders and decoders for aggregator instruction payloads and on-chain account data.
 *
 * @see https://www.solanakit.com/docs/concepts/codecs
 */

import {
   fixDecoderSize,
   fixEncoderSize,
   getAddressDecoder,
   getAddressEncoder,
   type Address,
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
   transformEncoder,
} from '@solana/kit';

import {
   ADDRESS_LEN,
   U32_LEN,
} from '../constants.js';

import {
   BetResult,
   Sport,
   type EventGameState,
   type EventId,
   type MarketId,
} from '../types.js';




/** Rust `EventGameState.game_phase`: up to 4 ASCII bytes, NUL-padded (`other.rs`). Space is encoded as `0` on the wire. */
export function encodeGamePhaseAscii4(phase: string): Uint8Array {
   const out = new Uint8Array(4);
   if (phase.length > 4) {
      throw new RangeError(`gamePhase must be at most 4 ASCII characters (got length ${phase.length})`);
   }
   for (let i = 0; i < phase.length; i++) {
      const c = phase.charCodeAt(i)!;
      if (c > 127) {
         throw new RangeError(`gamePhase must be ASCII (code ${c} at index ${i})`);
      }
      out[i] = c === 32 ? 0 : c;
   }
   return out;
}

export function decodeGamePhaseAscii4(bytes: ReadonlyUint8Array): string {
   if (bytes.length !== 4) {
      throw new RangeError('gamePhase wire must be 4 bytes');
   }
   let s = '';
   for (let i = 0; i < 4; i++) {
      const b = bytes[i]!;
      s += String.fromCharCode(b === 0 ? 32 : b);
   }
   while (s.length > 0 && s.charCodeAt(s.length - 1) === 32) {
      s = s.slice(0, -1);
   }
   return s;
}

export const getGamePhaseAscii4Encoder = (): Encoder<string> =>
   fixEncoderSize(transformEncoder(getBytesEncoder(), (s: string) => encodeGamePhaseAscii4(s)), 4);

export const getGamePhaseAscii4Decoder = (): Decoder<string> =>
   transformDecoder(fixDecoderSize(getBytesDecoder(), 4), decodeGamePhaseAscii4);

export const getEventGameStateEncoder = (): Encoder<EventGameState> =>
   getStructEncoder([
      ['gamePhase', getGamePhaseAscii4Encoder()],
      ['homePrimary', getU8Encoder()],
      ['awayPrimary', getU8Encoder()],
      ['homeSecondary', getU8Encoder()],
      ['awaySecondary', getU8Encoder()],
   ]);

export const getEventGameStateDecoder = (): Decoder<EventGameState> =>
   getStructDecoder([
      ['gamePhase', getGamePhaseAscii4Decoder()],
      ['homePrimary', getU8Decoder()],
      ['awayPrimary', getU8Decoder()],
      ['homeSecondary', getU8Decoder()],
      ['awaySecondary', getU8Decoder()],
   ]);

export const getBoolU8Encoder = (): Encoder<boolean> =>
   transformEncoder(getU8Encoder(), (v: boolean) => (v ? 1 : 0));

export const getBoolU8Decoder = (): Decoder<boolean> =>
   transformDecoder(getU8Decoder(), (n: number) => {
      if (n !== 0 && n !== 1) {
         throw new RangeError(`boolean wire byte must be 0 or 1, got ${n}`);
      }
      return n !== 0;
   });

const U32_MAX = 0xffff_ffffn;

export function assertU32Bigint(label: string, v: bigint): number {
   if (typeof v !== 'bigint') {
      throw new TypeError(`${label} must be a bigint`);
   }
   if (v < 0n || v > U32_MAX) {
      throw new RangeError(`${label} must be in [0, 2**32-1]`);
   }
   return Number(v);
}

export const getU32BigintEncoder = (label: string): Encoder<bigint> =>
   transformEncoder(getU32Encoder(), (v: bigint) => assertU32Bigint(label, v));

export const getU32BigintDecoder = (): Decoder<bigint> =>
   transformDecoder(getU32Decoder(), (n: number) => BigInt(n >>> 0));

export const addrEncoder = getAddressEncoder();
export const addrDecoder = getAddressDecoder();
export const amountDecoder = getU64Decoder();
export const oddsDecoder = getU32BigintDecoder();

export const getSportU8Encoder = (): Encoder<Sport> =>
   transformEncoder(getU8Encoder(), (s: Sport) => s);

export const getSportU8Decoder = (): Decoder<Sport> => transformDecoder(getU8Decoder(), (b: number) => b as Sport);

export function betResultFromWire(b: number): BetResult {
   if (!Number.isInteger(b) || b < BetResult.Pending || b > BetResult.CashedOut) {
      throw new RangeError(`invalid BetResult wire byte: ${b}`);
   }
   return b as BetResult;
}

export const getBetResultU8Encoder = (): Encoder<BetResult> =>
   transformEncoder(getU8Encoder(), (r: BetResult) => {
      if (!Number.isInteger(r) || r < BetResult.Pending || r > BetResult.CashedOut) {
         throw new RangeError(`invalid BetResult: ${r}`);
      }
      return r as number;
   });

export const getBetResultU8Decoder = (): Decoder<BetResult> => transformDecoder(getU8Decoder(), betResultFromWire);

export const getEventIdEncoder = (): Encoder<EventId> =>
   getStructEncoder([
      ['event', getU64Encoder()],
      ['league', getU16Encoder()],
      ['sport', getSportU8Encoder()],
   ]);

export const getEventIdDecoder = (): Decoder<EventId> =>
   getStructDecoder([
      ['event', getU64Decoder()],
      ['league', getU16Decoder()],
      ['sport', getSportU8Decoder()],
   ]);

export const getMarketIdEncoder = (): Encoder<MarketId> =>
   getStructEncoder([
      ['eventId', getEventIdEncoder()],
      ['player', getU64Encoder()],
      ['mkt', getU16Encoder()],
      ['period', getU8Encoder()],
      ['isPregame', getBoolU8Encoder()],
      ['operator', getAddressEncoder()],
      ['mint', getAddressEncoder()],
   ]);

export const getMarketIdDecoder = (): Decoder<MarketId> =>
   getStructDecoder([
      ['eventId', getEventIdDecoder()],
      ['player', getU64Decoder()],
      ['mkt', getU16Decoder()],
      ['period', getU8Decoder()],
      ['isPregame', getBoolU8Decoder()],
      ['operator', getAddressDecoder()],
      ['mint', getAddressDecoder()],
   ]);


export const getHash32Encoder = (): Encoder<Uint8Array> => fixEncoderSize(getBytesEncoder(), 32);
export const getHash32Decoder = (): Decoder<Uint8Array> =>
   transformDecoder(fixDecoderSize(getBytesDecoder(), 32), (b) => new Uint8Array(b));

export function concatDiscriminator(disc: number, payload: ReadonlyUint8Array | Uint8Array): Uint8Array {
   const p = new Uint8Array(payload);
   const out = new Uint8Array(1 + p.length);
   out[0] = disc & 0xff;
   out.set(p, 1);
   return out;
}

export function concatDiscriminatorU32Prefix(
   disc: number,
   freebetId: number,
   payload: ReadonlyUint8Array | Uint8Array,
): Uint8Array {
   if (!Number.isInteger(freebetId) || freebetId < 1 || freebetId > 0xffff_ffff) {
      throw new RangeError(`freebetId must be a u32 in [1, 2^32-1] (${freebetId})`);
   }
   const p = new Uint8Array(payload);
   const idBytes = getU32Encoder().encode(freebetId);
   const out = new Uint8Array(1 + 4 + p.length);
   out[0] = disc & 0xff;
   out.set(idBytes, 1);
   out.set(p, 5);
   return out;
}

export function parseU32Prefix(rest: ReadonlyUint8Array): { freebetId: number; body: Uint8Array } {
   if (rest.length < U32_LEN) {
      throw new RangeError(`freebet fill: expected ${U32_LEN}-byte freebetId prefix`);
   }
   const freebetId = getU32Decoder().decode(rest.subarray(0, U32_LEN));
   return { freebetId, body: new Uint8Array(rest.subarray(U32_LEN)) };
}

/**
 * `message` router body (after discriminator `220`): opaque bytes, no length prefix.
 * Rust: `aggregator::instructions::message::process` does not interpret the payload.
 * Encoding is chosen by the market operator.
 */
export function encodeMessageIxData(message: ReadonlyUint8Array): Uint8Array {
   return new Uint8Array(message);
}

export function decodeMessageIxData(data: ReadonlyUint8Array): Uint8Array {
   return new Uint8Array(data);
}

export function decodeAddressList(data: Uint8Array, offset: number, count: number): Address[] {
   const out: Address[] = [];
   for (let i = 0; i < count; i++) {
      const start = offset + i * ADDRESS_LEN;
      out.push(addrDecoder.decode(data.subarray(start, start + ADDRESS_LEN)));
   }
   return out;
}

export function writeAddressList(out: Uint8Array, offset: number, addrs: readonly Address[]): number {
   let off = offset;
   for (const a of addrs) {
      out.set(addrEncoder.encode(a), off);
      off += ADDRESS_LEN;
   }
   return off;
}

