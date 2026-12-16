import {
   ADDRESS_LEN,
   U32_LEN,
   U64_LEN,
} from '../constants.js';
import { getEventIdEncoder, getMarketIdEncoder } from '../codex/index.js';
import {
   MARKET_ID_BODY_WIRE_SIZE,
   MARKET_QUOTES_PROXY_RETURN_MAX,
   type EventGameState,
   type EventId,
   type MarketId,
} from '../types.js';

const eventIdEncoder = getEventIdEncoder();
const marketIdEncoder = getMarketIdEncoder();

/** PDA seeds for a market id: body, operator, mint. Each slice is at most 32 bytes. */
export function marketIdPdaSeeds(marketId: MarketId): readonly [Uint8Array, Uint8Array, Uint8Array] {
   const wire = marketIdEncoder.encode(marketId);
   const operatorAt = MARKET_ID_BODY_WIRE_SIZE;
   const mintAt = operatorAt + ADDRESS_LEN;
   return [
      wire.subarray(0, operatorAt),
      wire.subarray(operatorAt, mintAt),
      wire.subarray(mintAt),
   ] as const;
}

/**
 * Encodes **`EventId`** to its **little-endian wire bytes** for PDA seeds and instruction data.
 *
 * **Rust:** `EventId::as_wire_bytes()` / codec used in `find_program_address` seeds (`EVENT_STATE_SEED`, etc.).
 *
 * @param eventId - **TS:** {@link EventId}. **Rust:** `EventId` struct (sport, league, event_id fields).
 * @returns **`Uint8Array`** — fixed-length wire encoding (same bytes the program hashes). **Note:** not Base58; raw struct bytes.
 */
export function encodeEventIdWire(eventId: EventId): Uint8Array {
   return new Uint8Array(eventIdEncoder.encode(eventId));
}


/**
 * **`u64` bet id** as **8 little-endian bytes** for bet PDA seeds (`["bet", user, bet_id]`).
 *
 * **Rust:** `bet_id.to_le_bytes()` in seed array for `BET_ACCOUNT_SEED` PDAs.
 *
 * @param betId - **TS:** `bigint` — logical bet id. **Rust:** `u64`.
 * @returns **`Uint8Array`** — length 8, LE. **Note:** does not validate range; callers should validate `u64` if needed.
 */
export function encodeBetIdLe(betId: bigint): Uint8Array {
   const out = new Uint8Array(U64_LEN);
   new DataView(out.buffer).setBigUint64(0, betId, true);
   return out;
}

/**
 * Encodes a freebet id as 4 little-endian bytes (PDA seed / ix prefix).
 */
export function encodeFreebetIdLe(freebetId: number): Uint8Array {
   if (!Number.isInteger(freebetId) || freebetId < 0 || freebetId > 0xffff_ffff) {
      throw new RangeError(`freebetId must be a u32 (${freebetId})`);
   }
   const out = new Uint8Array(U32_LEN);
   new DataView(out.buffer).setUint32(0, freebetId, true);
   return out;
}

export function getEventGameState(gamePhase: string, homePrimary: number, awayPrimary: number, homeSecondary: number, awaySecondary: number): EventGameState {
   return {
      gamePhase: gamePhase,
      homePrimary: homePrimary,
      awayPrimary: awayPrimary,
      homeSecondary: homeSecondary,
      awaySecondary: awaySecondary,
   };
}

/** Side count for `mkt`, per `id-system.md` (`ids::num_sides_for_mkt`). */
export function numSidesForMkt(mkt: number): number | undefined {
   if (mkt === 0 || mkt === 4) {
      return 2;
   }
   if (mkt === 1 || mkt === 5) {
      return 3;
   }
   if (mkt === 6) {
      return 6;
   }
   if (mkt === 7) {
      return 9;
   }
   if (mkt === 9) {
      return 1;
   }
   if (mkt >= 10 && mkt <= 50) {
      return 2;
   }
   if (mkt >= 51 && mkt <= 99) {
      return 2;
   }
   if (mkt >= 100 && mkt <= 299) {
      return 2;
   }
   if (mkt >= 300 && mkt <= 499) {
      return 2;
   }
   if (mkt === 600) {
      return 2;
   }
   if (mkt === 601) {
      return 4;
   }
   if (mkt === 602) {
      return 9;
   }
   if (mkt === 603) {
      return 13;
   }
   if (mkt === 604) {
      return 27;
   }
   if (mkt >= 1000 && mkt <= 1999) {
      return 2;
   }
   if (mkt >= 2000 && mkt <= 2999) {
      return 2;
   }
   if (mkt >= 3000 && mkt <= 3999) {
      return 2;
   }
   if (mkt >= 4000 && mkt <= 4999) {
      return 4;
   }
   if (mkt >= 5000 && mkt <= 5999) {
      return 6;
   }
   if (mkt >= 10000 && mkt <= 10909) {
      return 1;
   }
   if (mkt >= 11000) {
      return 2;
   }
   return undefined;
}

/** `mm_quote::proxy_market_mm_entry_wire_len` */
export function proxyMarketMmEntryWireLen(numSides: number): number {
   return ADDRESS_LEN + numSides * U32_LEN;
}

/** `mm_quote::max_proxy_mms_for_market_quotes` */
export function maxProxyMmsForMarketQuotes(numSides: number): number {
   if (numSides <= 0) {
      return 0;
   }
   return Math.floor(MARKET_QUOTES_PROXY_RETURN_MAX / proxyMarketMmEntryWireLen(numSides));
}