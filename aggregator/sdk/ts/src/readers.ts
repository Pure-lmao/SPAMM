import { getAddressEncoder, type Address } from '@solana/kit';
import type { Rpc } from '@solana/rpc-spec';
import type { SolanaRpcApi } from '@solana/rpc-api';
import type { Base64EncodedBytes, GetProgramAccountsMemcmpFilter } from '@solana/rpc-types';

import { ADDRESS_LEN, U32_LEN, U64_LEN } from './constants';
import { resolveAggregatorProgramId, type NetworkOrProgramId } from './network';
import {
   decodeAccountData,
   decodeActiveBookLegsAccountData,
   decodeActiveBookRowsAccountData,
   decodeBetAccountDataStrict,
   decodeCashoutAccountDataStrict,
   decodeCashoutEscrowAccountData,
   decodeCashoutParlayAccountDataStrict,
   decodeConfigAccountData,
   decodeDeltaStageAccountData,
   decodeEventResultAccountData,
   decodeEventSeqAccountData,
   decodeEventStateData,
   decodeBoostAccountData,
   decodeFreebetAccountData,
   decodeFreebetIssuerAccountData,
   decodeMarketResultAccountData,
   decodeMmAccountConfig,
   decodeMmEncumbranceAccountData,
   decodeMmListAccountData,
   decodeNettingAccountData,
   decodeParlayBetAccountDataStrict,
   decodeMmInfoAccountData,
   decodeProofSessionAccountData,
   getMarketIdEncoder,
} from './codex/index';
import {
   encodeEventIdWire,
   getActiveBookLegsPda,
   getActiveBookRowsPda,
   getBetPda,
   getCashoutEscrowPda,
   getCashoutPda,
   getCashoutParlayPda,
   getConfigPda,
   getDeltaStagePda,
   getEventResultPda,
   getEventSeqPda,
   getEventStatePda,
   getBoostPda,
   getFreebetIssuerPda,
   getFreebetPda,
   getAta,
   getMarketResultPda,
   getMmConfigPda,
   getMmEncumbrancePda,
   getMmListPda,
   getNettingPda,
   getParlayBetPda,
   getMmInfoPda,
   getProofSessionPda,
} from './helpers/index';
import {
   BET_ACCOUNT_DISCRIMINATOR,
   CASHOUT_ACCOUNT_DISCRIMINATOR,
   CASHOUT_ESCROW_DISCRIMINATOR,
   CASHOUT_PARLAY_ACCOUNT_DISCRIMINATOR,
   type ActiveBookLegsAccountData,
   type ActiveBookRowsAccountData,
   type DecodedAccountData,
   EVENT_GAME_STATE_LEN,
   MARKET_ID_WIRE_SIZE,
   BOOST_ACCOUNT_DISCRIMINATOR,
   FREEBET_ACCOUNT_DISCRIMINATOR,
   PARLAY_BET_ACCOUNT_DISCRIMINATOR,
   type BetAccountData,
   type CashoutAccountData,
   type CashoutEscrowAccountData,
   type CashoutParlayAccountData,
   type ConfigAccountData,
   type DeltaStageAccountData,
   type EventId,
   type EventResultAccountData,
   type EventSeqAccountData,
   type EventStateData,
   type BoostAccountData,
   type FreebetAccountData,
   type FreebetIssuerAccountData,
   type MarketId,
   type MarketResultAccountData,
   type MMConfigAccountData,
   type MmEncumbranceAccountData,
   type MmListAccountData,
   type NettingAccountData,
   type ParlayBetAccountData,
   type MmInfoAccountData,
   type ProofSessionAccountData,
} from './types';

const addressEncoder = getAddressEncoder();
const marketIdEncoder = getMarketIdEncoder();

const MAX_GET_PROGRAM_ACCOUNTS_FILTERS = 4;

function packedOffsets<T extends Record<string, number>>(build: (add: (len: number) => number) => T): T {
   let o = 0;
   return build((len) => {
      const start = o;
      o += len;
      return start;
   });
}

/**
 * Byte offsets for on-chain `BetAccountHeader` (`account_bet.rs`, zeropod alignment-1 packed).
 * `result` matches Rust `BET_RESULT_OFFSET`.
 */
export const BET_ACCOUNT_WIRE_OFFSETS = packedOffsets((add) => ({
   discriminator: add(1),
   bump: add(1),
   owner: add(ADDRESS_LEN),
   frontend: add(ADDRESS_LEN),
   feepayer: add(ADDRESS_LEN),
   betId: add(U64_LEN),
   marketId: add(MARKET_ID_WIRE_SIZE),
   side: add(1),
   amount: add(U64_LEN),
   payout: add(U64_LEN),
   timestamp: add(U64_LEN),
   rollbackDeadline: add(U64_LEN),
   mode0LiveCranked: add(1),
   promoType: add(1),
   promoAccount: add(ADDRESS_LEN),
   eventStateSequence: add(2),
   eventGameState: add(EVENT_GAME_STATE_LEN),
   result: add(1),
   numFillers: add(1),
   hasLiveEscrow: add(1),
   fillers: add(0),
} as const));

/**
 * Byte offsets for on-chain `ParlayBetAccountData` (`account_parlay_bet.rs`, zeropod alignment-1 packed).
 * `result` matches Rust `PARLAY_BET_RESULT_OFFSET`.
 */
export const PARLAY_BET_ACCOUNT_WIRE_OFFSETS = packedOffsets((add) => ({
   discriminator: add(1),
   bump: add(1),
   owner: add(ADDRESS_LEN),
   frontend: add(ADDRESS_LEN),
   feepayer: add(ADDRESS_LEN),
   betId: add(U64_LEN),
   amount: add(U64_LEN),
   payout: add(U64_LEN),
   timestamp: add(U64_LEN),
   rollbackDeadline: add(U64_LEN),
   lateRolledBackMask: add(U64_LEN),
   promoType: add(1),
   promoAccount: add(ADDRESS_LEN),
   fillerAddress: add(ADDRESS_LEN),
   result: add(1),
   numLegs: add(1),
   isNegated: add(1),
   nettingModeFlags: add(1),
   nettedGridProfit: add(U64_LEN),
   mode1FillSeq: add(U64_LEN),
   hasLiveEscrow: add(1),
   legs: add(0),
} as const));

/**
 * Byte offsets for on-chain `FreebetIssuer` (`account_freebet_issuer.rs`).
 */
export const FREEBET_ISSUER_WIRE_OFFSETS = packedOffsets((add) => ({
   discriminator: add(1),
   bump: add(1),
   auth: add(ADDRESS_LEN),
   openCount: add(U32_LEN),
} as const));

/**
 * Byte offsets for on-chain `FreebetAccountHeader` (`account_freebet.rs`, packed ZeroPod).
 * Allowed MM addresses follow at {@link FREEBET_ACCOUNT_HEADER_LEN}.
 * Allowed operator addresses follow the MM list (`freebetAllowedOperatorsOffset(numMms)`).
 */
export const FREEBET_ACCOUNT_WIRE_OFFSETS = packedOffsets((add) => ({
   discriminator: add(1),
   bump: add(1),
   state: add(1),
   numMms: add(1),
   minLegs: add(1),
   numOperators: add(1),
   freebetId: add(U32_LEN),
   expiry: add(U64_LEN),
   minOddsScaled: add(U32_LEN),
   maxOddsScaled: add(U32_LEN),
   amount: add(U64_LEN),
   issuerAuth: add(ADDRESS_LEN),
   user: add(ADDRESS_LEN),
   mint: add(ADDRESS_LEN),
   allowedMms: add(0),
} as const));

/**
 * Byte offsets for on-chain `BoostAccountHeader` (`account_boost.rs`, packed ZeroPod).
 * Allowed MM addresses follow at {@link BOOST_ACCOUNT_HEADER_LEN}.
 */
export const BOOST_ACCOUNT_WIRE_OFFSETS = packedOffsets((add) => ({
   discriminator: add(1),
   bump: add(1),
   state: add(1),
   numMms: add(1),
   minLegs: add(1),
   numOperators: add(1),
   boostId: add(U32_LEN),
   expiry: add(U64_LEN),
   minOddsScaled: add(U32_LEN),
   maxOddsScaled: add(U32_LEN),
   boostBps: add(U32_LEN),
   maxStake: add(U64_LEN),
   issuerAuth: add(ADDRESS_LEN),
   user: add(ADDRESS_LEN),
   mint: add(ADDRESS_LEN),
   allowedMms: add(0),
} as const));

/**
 * Byte offsets for on-chain `CashoutEscrow` (`account_cashout_escrow.rs`).
 */
export const CASHOUT_ESCROW_WIRE_OFFSETS = packedOffsets((add) => ({
   discriminator: add(1),
   bump: add(1),
   owner: add(ADDRESS_LEN),
   feepayer: add(ADDRESS_LEN),
   origBetId: add(U64_LEN),
   mint: add(ADDRESS_LEN),
   cashoutId: add(U64_LEN),
   timestamp: add(U64_LEN),
   amount: add(U64_LEN),
   payoutRemoved: add(U64_LEN),
   payment: add(U64_LEN),
   marketMaker: add(ADDRESS_LEN),
   isParlay: add(1),
   escrowAta: add(ADDRESS_LEN),
} as const));

/**
 * Byte offsets for on-chain `CashoutAccountHeader` (`account_cashout.rs`, packed ZeroPod).
 * Fillers follow at {@link CASHOUT_ACCOUNT_HEADER_LEN}.
 */
export const CASHOUT_ACCOUNT_WIRE_OFFSETS = packedOffsets((add) => ({
   discriminator: add(1),
   bump: add(1),
   mm: add(ADDRESS_LEN),
   feepayer: add(ADDRESS_LEN),
   origOwner: add(ADDRESS_LEN),
   origBetId: add(U64_LEN),
   cashoutId: add(U64_LEN),
   marketId: add(MARKET_ID_WIRE_SIZE),
   side: add(1),
   amount: add(U64_LEN),
   payout: add(U64_LEN),
   timestamp: add(U64_LEN),
   origTimestamp: add(U64_LEN),
   rollbackDeadline: add(U64_LEN),
   mode0LiveCranked: add(1),
   origEventStateSequence: add(2),
   origEventGameState: add(EVENT_GAME_STATE_LEN),
   cashoutEventStateSequence: add(2),
   cashoutEventGameState: add(EVENT_GAME_STATE_LEN),
   result: add(1),
   numFillers: add(1),
   hasLiveEscrow: add(1),
   fillers: add(0),
} as const));

/**
 * Byte offsets for on-chain `CashoutParlayHeader` (`account_cashout_parlay.rs`, packed ZeroPod).
 * Legs follow at {@link CASHOUT_PARLAY_HEADER_LEN}.
 */
export const CASHOUT_PARLAY_ACCOUNT_WIRE_OFFSETS = packedOffsets((add) => ({
   discriminator: add(1),
   bump: add(1),
   mm: add(ADDRESS_LEN),
   feepayer: add(ADDRESS_LEN),
   origOwner: add(ADDRESS_LEN),
   origBetId: add(U64_LEN),
   cashoutId: add(U64_LEN),
   amount: add(U64_LEN),
   payout: add(U64_LEN),
   timestamp: add(U64_LEN),
   origTimestamp: add(U64_LEN),
   rollbackDeadline: add(U64_LEN),
   lateRolledBackMask: add(U64_LEN),
   result: add(1),
   originalFillerAddress: add(ADDRESS_LEN),
   numLegs: add(1),
   isNegated: add(1),
   nettingModeFlags: add(1),
   nettedGridProfit: add(U64_LEN),
   mode1FillSeq: add(U64_LEN),
   hasLiveEscrow: add(1),
   legs: add(0),
} as const));

export type ProgramAccountRaw = Readonly<{
   address: Address;
   data: Uint8Array;
}>;

function base64DataToUint8Array(data: readonly [string, string]): Uint8Array {
   const [b64] = data;
   const bin = atob(b64);
   const out = new Uint8Array(bin.length);
   for (let i = 0; i < bin.length; i++) {
      out[i] = bin.charCodeAt(i);
   }
   return out;
}

function bytesToBase64EncodedBytes(bytes: Uint8Array): Base64EncodedBytes {
   let binary = '';
   for (let i = 0; i < bytes.length; i++) {
      binary += String.fromCharCode(bytes[i]!);
   }
   return btoa(binary) as Base64EncodedBytes;
}

export function u8WireByte(value: number): Uint8Array {
   return new Uint8Array([value & 0xff]);
}

function u64Le(value: bigint): Uint8Array {
   const out = new Uint8Array(U64_LEN);
   new DataView(out.buffer).setBigUint64(0, value, true);
   return out;
}

export function memcmp(offset: bigint, bytes: Uint8Array): GetProgramAccountsMemcmpFilter {
   return {
      memcmp: {
         offset,
         bytes: bytesToBase64EncodedBytes(bytes),
         encoding: 'base64',
      },
   };
}

type MemcmpSeg = Readonly<{ offset: number; bytes: Uint8Array }>;

/**
 * Combines non-overlapping memcmp segments that are flush in account memory (end of A === start of B)
 * into a single filter, reducing RPC filter count.
 */
export function mergeAdjacentMemcmpSegments(segments: MemcmpSeg[]): MemcmpSeg[] {
   if (segments.length === 0) {
      return [];
   }
   const sorted = segments.sort((a, b) => a.offset - b.offset);
   const out: MemcmpSeg[] = [];
   let cur: MemcmpSeg = sorted[0]!;

   for (let i = 1; i < sorted.length; i++) {
      const next = sorted[i]!;
      const end = cur.offset + cur.bytes.length;
      if (next.offset === end) {
         const merged = new Uint8Array(cur.bytes.length + next.bytes.length);
         merged.set(cur.bytes, 0);
         merged.set(next.bytes, cur.bytes.length);
         cur = { offset: cur.offset, bytes: merged };
      } else if (next.offset < end) {
         throw new RangeError('mergeAdjacentMemcmpSegments: overlapping filter byte ranges');
      } else {
         out.push(cur);
         cur = { offset: next.offset, bytes: next.bytes.slice() };
      }
   }
   out.push(cur);
   return out;
}

function encodeMarketIdWire(marketId: MarketId): Uint8Array {
   return new Uint8Array(marketIdEncoder.encode(marketId));
}

/**
 * Fetches all program-owned accounts with `encoding: 'base64'` and maps each to `{ address, data }`.
 */
export async function readProgramAccountsRaw(
   rpc: Rpc<SolanaRpcApi>,
   program: Address,
   filters: readonly (GetProgramAccountsMemcmpFilter | { readonly dataSize: bigint })[],
): Promise<ProgramAccountRaw[]> {
   const accounts = await rpc.getProgramAccounts(program, { encoding: 'base64', filters }).send();
   return accounts.map((a) => ({
      address: a.pubkey,
      data: base64DataToUint8Array(a.account.data),
   }));
}

/**
 * Fetches a single account with `encoding: 'base64'` and returns raw data, or `null` if missing.
 */
export async function readAccountDataRaw(rpc: Rpc<SolanaRpcApi>, address: Address): Promise<Uint8Array | null> {
   const res = await rpc.getAccountInfo(address, { encoding: 'base64' }).send();
   if (res.value === null) {
      return null;
   }
   return base64DataToUint8Array(res.value.data);
}

/**
 * SPL token account balance via RPC `getTokenAccountBalance` (fractional units as `bigint`).
 */
export async function getTokenAccountBalance(rpc: Rpc<SolanaRpcApi>, account: Address): Promise<bigint> {
   const res = await rpc.getTokenAccountBalance(account).send();
   return BigInt(res.value.amount);
}

/**
 * User wallet token balance for `mint`. Returns `0n` if the ATA is missing or RPC errors.
 */
export async function getWalletUsdcTokenBalance(rpc: Rpc<SolanaRpcApi>, owner: Address, mint: Address): Promise<bigint> {
   const ata = await getAta(owner, mint);
   try {
      return await getTokenAccountBalance(rpc, ata);
   } catch {
      return 0n;
   }
}

/**
 * Liability vault ATA balance for an MM program (ATA owner = MM encumbrance PDA on the aggregator).
 * Same ATA derivation as `getWithdrawFromLiabilityAccountIx` / `settleFillerAccountRow` in `instructions.ts`.
 */
export async function getMmLiabilityAtaBalance(
   rpc: Rpc<SolanaRpcApi>,
   mmProgramId: Address,
   mint: Address,
   networkOrProgramId?: NetworkOrProgramId,
): Promise<bigint> {
   const [mmEncumbrancePda] = await getMmEncumbrancePda(mmProgramId, mint, networkOrProgramId);
   const liabilityAta = await getAta(mmEncumbrancePda, mint);
   return getTokenAccountBalance(rpc, liabilityAta);
}

/**
 * MM collateral token ATA balance (ATA owner = MM config PDA on the MM program).
 */
export async function getMmTokenAtaBalance(rpc: Rpc<SolanaRpcApi>, mmProgramId: Address, mint: Address): Promise<bigint> {
   const [mmConfigPda] = await getMmConfigPda(mmProgramId);
   const mmTokenAta = await getAta(mmConfigPda, mint);
   return getTokenAccountBalance(rpc, mmTokenAta);
}

export async function getMmListData(
   rpc: Rpc<SolanaRpcApi>,
   networkOrProgramId?: NetworkOrProgramId,
): Promise<MmListAccountData> {
   const [addr] = await getMmListPda(networkOrProgramId);
   const raw = await readAccountDataRaw(rpc, addr);
   if (raw === null) {
      throw new Error('MM list account not found');
   }
   return decodeMmListAccountData(raw);
}

export async function getAggregatorConfigData(
   rpc: Rpc<SolanaRpcApi>,
   networkOrProgramId?: NetworkOrProgramId,
): Promise<ConfigAccountData> {
   const [addr] = await getConfigPda(networkOrProgramId);
   const raw = await readAccountDataRaw(rpc, addr);
   if (raw === null) {
      throw new Error('Aggregator config account not found');
   }
   return decodeConfigAccountData(raw);
}

/** MM program `["config"]` PDA — includes `rfqSigner` used for RFQ ed25519 verify. */
export async function getMmAccountConfigData(
   rpc: Rpc<SolanaRpcApi>,
   mmProgramId: Address,
): Promise<MMConfigAccountData> {
   const [addr] = await getMmConfigPda(mmProgramId);
   const raw = await readAccountDataRaw(rpc, addr);
   if (raw === null) {
      throw new Error(`MM account config not found for ${mmProgramId}`);
   }
   return decodeMmAccountConfig(raw);
}

export type GetBetsDataFilters = Readonly<{
   user?: Address;
   feepayer?: Address;
   amount?: bigint;
   betId?: bigint;
   eventId?: EventId;
   marketId?: MarketId;
   result?: BetAccountData['result'];
}>;

/**
 * Bet PDA accounts under {@link AGGREGATOR_PROGRAM_ID}, filtered by discriminator only (variable account size).
 * Optional `memcmp` filters are merged when their byte ranges are adjacent (e.g. `user` + `feepayer`, or
 * `betId` + `marketId`), staying within Solana's filter limit ({@link MAX_GET_PROGRAM_ACCOUNTS_FILTERS} total).
 */
export async function getBetsData(
   rpc: Rpc<SolanaRpcApi>,
   optional?: GetBetsDataFilters,
   networkOrProgramId?: NetworkOrProgramId,
): Promise<ReadonlyArray<Readonly<{ address: Address; data: BetAccountData }>>> {
   const filters: (GetProgramAccountsMemcmpFilter | { readonly dataSize: bigint })[] = [
      memcmp(BigInt(BET_ACCOUNT_WIRE_OFFSETS.discriminator), u8WireByte(BET_ACCOUNT_DISCRIMINATOR)),
   ];

   const segments: MemcmpSeg[] = [];
   if (optional?.marketId !== undefined) {
      segments.push({
         offset: BET_ACCOUNT_WIRE_OFFSETS.marketId,
         bytes: encodeMarketIdWire(optional.marketId),
      });
   } else if (optional?.eventId !== undefined) {
      segments.push({
         offset: BET_ACCOUNT_WIRE_OFFSETS.marketId,
         bytes: encodeEventIdWire(optional.eventId),
      });
   }
   if (optional?.user !== undefined) {
      segments.push({
         offset: BET_ACCOUNT_WIRE_OFFSETS.owner,
         bytes: new Uint8Array(addressEncoder.encode(optional.user)),
      });
   }
   if (optional?.feepayer !== undefined) {
      segments.push({
         offset: BET_ACCOUNT_WIRE_OFFSETS.feepayer,
         bytes: new Uint8Array(addressEncoder.encode(optional.feepayer)),
      });
   }
   if (optional?.betId !== undefined) {
      segments.push({ offset: BET_ACCOUNT_WIRE_OFFSETS.betId, bytes: u64Le(optional.betId) });
   }
   if (optional?.amount !== undefined) {
      segments.push({ offset: BET_ACCOUNT_WIRE_OFFSETS.amount, bytes: u64Le(optional.amount) });
   }
   if (optional?.result !== undefined) {
      segments.push({ offset: BET_ACCOUNT_WIRE_OFFSETS.result, bytes: u8WireByte(optional.result) });
   }

   const merged = mergeAdjacentMemcmpSegments(segments);
   for (const m of merged) {
      if (filters.length >= MAX_GET_PROGRAM_ACCOUNTS_FILTERS) {
         throw new RangeError(
            `getBetsData: at most ${MAX_GET_PROGRAM_ACCOUNTS_FILTERS} filters after merging (use readProgramAccountsRaw for custom filter sets)`,
         );
      }
      filters.push(memcmp(BigInt(m.offset), m.bytes));
   }

   const rows = await readProgramAccountsRaw(
      rpc,
      resolveAggregatorProgramId(networkOrProgramId),
      filters,
   );
   return rows.map((row) => ({
      address: row.address,
      data: decodeBetAccountDataStrict(row.data),
   }));
}

export type GetParlaysDataFilters = Readonly<{
   user?: Address;
   feepayer?: Address;
   amount?: bigint;
   betId?: bigint;
   result?: ParlayBetAccountData['result'];
}>;

/**
 * Parlay bet PDA accounts under {@link AGGREGATOR_PROGRAM_ID}, filtered by discriminator only (variable account size).
 */
export async function getParlaysData(
   rpc: Rpc<SolanaRpcApi>,
   optional?: GetParlaysDataFilters,
   networkOrProgramId?: NetworkOrProgramId,
): Promise<ReadonlyArray<Readonly<{ address: Address; data: ParlayBetAccountData }>>> {
   const filters: (GetProgramAccountsMemcmpFilter | { readonly dataSize: bigint })[] = [
      memcmp(BigInt(PARLAY_BET_ACCOUNT_WIRE_OFFSETS.discriminator), u8WireByte(PARLAY_BET_ACCOUNT_DISCRIMINATOR)),
   ];

   const segments: MemcmpSeg[] = [];
   if (optional?.user !== undefined) {
      segments.push({
         offset: PARLAY_BET_ACCOUNT_WIRE_OFFSETS.owner,
         bytes: new Uint8Array(addressEncoder.encode(optional.user)),
      });
   }
   if (optional?.feepayer !== undefined) {
      segments.push({
         offset: PARLAY_BET_ACCOUNT_WIRE_OFFSETS.feepayer,
         bytes: new Uint8Array(addressEncoder.encode(optional.feepayer)),
      });
   }
   if (optional?.betId !== undefined) {
      segments.push({ offset: PARLAY_BET_ACCOUNT_WIRE_OFFSETS.betId, bytes: u64Le(optional.betId) });
   }
   if (optional?.amount !== undefined) {
      segments.push({ offset: PARLAY_BET_ACCOUNT_WIRE_OFFSETS.amount, bytes: u64Le(optional.amount) });
   }
   if (optional?.result !== undefined) {
      segments.push({ offset: PARLAY_BET_ACCOUNT_WIRE_OFFSETS.result, bytes: u8WireByte(optional.result) });
   }

   const merged = mergeAdjacentMemcmpSegments(segments);
   for (const m of merged) {
      if (filters.length >= MAX_GET_PROGRAM_ACCOUNTS_FILTERS) {
         throw new RangeError(
            `getParlaysData: at most ${MAX_GET_PROGRAM_ACCOUNTS_FILTERS} filters after merging (use readProgramAccountsRaw for custom filter sets)`,
         );
      }
      filters.push(memcmp(BigInt(m.offset), m.bytes));
   }

   const rows = await readProgramAccountsRaw(
      rpc,
      resolveAggregatorProgramId(networkOrProgramId),
      filters,
   );
   return rows.map((row) => ({
      address: row.address,
      data: decodeParlayBetAccountDataStrict(row.data),
   }));
}

export type GetBetDataKey = Address | Readonly<{ user: Address; betId: bigint }>;

function isBetPdaKey(key: GetBetDataKey): key is Readonly<{ user: Address; betId: bigint }> {
   return typeof key === 'object' && key !== null && 'user' in key && 'betId' in key;
}

/**
 * Loads one bet account by PDA address, or by `(user, betId)` via {@link getBetPda}.
 */
export async function getBetData(
   rpc: Rpc<SolanaRpcApi>,
   key: GetBetDataKey,
   networkOrProgramId?: NetworkOrProgramId,
): Promise<BetAccountData> {
   const address = isBetPdaKey(key)
      ? (await getBetPda(key.user, key.betId, networkOrProgramId))[0]
      : key;
   const raw = await readAccountDataRaw(rpc, address);
   if (raw === null) {
      throw new Error(`Bet account not found: ${String(address)}`);
   }
   return decodeBetAccountDataStrict(raw);
}

/**
 * Loads one parlay bet PDA by address, or by `(user, betId)` via {@link getParlayBetPda}.
 */
export async function getParlayData(
   rpc: Rpc<SolanaRpcApi>,
   key: GetBetDataKey,
   networkOrProgramId?: NetworkOrProgramId,
): Promise<ParlayBetAccountData> {
   const address = isBetPdaKey(key)
      ? (await getParlayBetPda(key.user, key.betId, networkOrProgramId))[0]
      : key;
   const raw = await readAccountDataRaw(rpc, address);
   if (raw === null) {
      throw new Error(`Parlay account not found: ${String(address)}`);
   }
   return decodeParlayBetAccountDataStrict(raw);
}

export async function getNettingAccountData(
   rpc: Rpc<SolanaRpcApi>,
   mmProgramId: Address,
   eventId: EventId,
   period: number,
   operator: Address,
   mint: Address,
   networkOrProgramId?: NetworkOrProgramId,
): Promise<NettingAccountData> {
   const [addr] = await getNettingPda(
      mmProgramId,
      eventId,
      period,
      operator,
      mint,
      networkOrProgramId,
   );
   const raw = await readAccountDataRaw(rpc, addr);
   if (raw === null) {
      throw new Error('Netting account not found');
   }
   return decodeNettingAccountData(raw);
}

export async function getEventResultData(
   rpc: Rpc<SolanaRpcApi>,
   operator: Address,
   eventId: EventId,
   period: number,
   networkOrProgramId?: NetworkOrProgramId,
): Promise<EventResultAccountData | null> {
   const [addr] = await getEventResultPda(operator, eventId, period, networkOrProgramId);
   const raw = await readAccountDataRaw(rpc, addr);
   return raw === null ? null : decodeEventResultAccountData(raw);
}

export async function getMarketResultData(
   rpc: Rpc<SolanaRpcApi>,
   operator: Address,
   eventId: EventId,
   player: bigint,
   mkt: number,
   period: number,
   networkOrProgramId?: NetworkOrProgramId,
): Promise<MarketResultAccountData | null> {
   const [addr] = await getMarketResultPda(
      operator,
      eventId,
      player,
      mkt,
      period,
      networkOrProgramId,
   );
   const raw = await readAccountDataRaw(rpc, addr);
   return raw === null ? null : decodeMarketResultAccountData(raw);
}

export async function getEventSeqData(
   rpc: Rpc<SolanaRpcApi>,
   operator: Address,
   eventId: EventId,
   networkOrProgramId?: NetworkOrProgramId,
): Promise<EventSeqAccountData | null> {
   const [addr] = await getEventSeqPda(operator, eventId, networkOrProgramId);
   const raw = await readAccountDataRaw(rpc, addr);
   return raw === null ? null : decodeEventSeqAccountData(raw);
}

export async function getActiveBookRowsData(
   rpc: Rpc<SolanaRpcApi>,
   mmProgramId: Address,
   mint: Address,
   networkOrProgramId?: NetworkOrProgramId,
): Promise<ActiveBookRowsAccountData | null> {
   const [addr] = await getActiveBookRowsPda(mmProgramId, mint, networkOrProgramId);
   const raw = await readAccountDataRaw(rpc, addr);
   return raw === null ? null : decodeActiveBookRowsAccountData(raw);
}

export async function getActiveBookLegsData(
   rpc: Rpc<SolanaRpcApi>,
   mmProgramId: Address,
   mint: Address,
   legPoolLen?: number,
   networkOrProgramId?: NetworkOrProgramId,
): Promise<ActiveBookLegsAccountData | null> {
   const [addr] = await getActiveBookLegsPda(mmProgramId, mint, networkOrProgramId);
   const raw = await readAccountDataRaw(rpc, addr);
   return raw === null ? null : decodeActiveBookLegsAccountData(raw, legPoolLen);
}

export async function getProofSessionData(
   rpc: Rpc<SolanaRpcApi>,
   mmProgramId: Address,
   mint: Address,
   networkOrProgramId?: NetworkOrProgramId,
): Promise<ProofSessionAccountData | null> {
   const [addr] = await getProofSessionPda(mmProgramId, mint, networkOrProgramId);
   const raw = await readAccountDataRaw(rpc, addr);
   return raw === null ? null : decodeProofSessionAccountData(raw);
}

export async function getDeltaStageData(
   rpc: Rpc<SolanaRpcApi>,
   mmProgramId: Address,
   mint: Address,
   networkOrProgramId?: NetworkOrProgramId,
): Promise<DeltaStageAccountData | null> {
   const [addr] = await getDeltaStagePda(mmProgramId, mint, networkOrProgramId);
   const raw = await readAccountDataRaw(rpc, addr);
   return raw === null ? null : decodeDeltaStageAccountData(raw);
}

export async function getEventStateData(
   rpc: Rpc<SolanaRpcApi>,
   mmProgramId: Address,
   eventId: EventId,
): Promise<EventStateData> {
   const [addr] = await getEventStatePda(mmProgramId, eventId);
   const raw = await readAccountDataRaw(rpc, addr);
   if (raw === null) {
      throw new Error('Event state account not found');
   }
   return decodeEventStateData(raw);
}

export async function getMmEncumbranceData(
   rpc: Rpc<SolanaRpcApi>,
   mmProgramId: Address,
   mint: Address,
   networkOrProgramId?: NetworkOrProgramId,
): Promise<MmEncumbranceAccountData> {
   const [addr] = await getMmEncumbrancePda(mmProgramId, mint, networkOrProgramId);
   const raw = await readAccountDataRaw(rpc, addr);
   if (raw === null) {
      throw new Error('MM encumbrance account not found');
   }
   return decodeMmEncumbranceAccountData(raw);
}

export type GetCashoutEscrowsDataFilters = Readonly<{
   owner?: Address;
   feepayer?: Address;
   origBetId?: bigint;
   mint?: Address;
   cashoutId?: bigint;
   marketMaker?: Address;
   isParlay?: boolean;
}>;

/** Cashout escrow PDAs under {@link AGGREGATOR_PROGRAM_ID}. */
export async function getCashoutEscrowsData(
   rpc: Rpc<SolanaRpcApi>,
   optional?: GetCashoutEscrowsDataFilters,
   networkOrProgramId?: NetworkOrProgramId,
): Promise<ReadonlyArray<Readonly<{ address: Address; data: CashoutEscrowAccountData }>>> {
   const filters: (GetProgramAccountsMemcmpFilter | { readonly dataSize: bigint })[] = [
      memcmp(BigInt(CASHOUT_ESCROW_WIRE_OFFSETS.discriminator), u8WireByte(CASHOUT_ESCROW_DISCRIMINATOR)),
   ];
   const segments: MemcmpSeg[] = [];
   if (optional?.owner !== undefined) {
      segments.push({
         offset: CASHOUT_ESCROW_WIRE_OFFSETS.owner,
         bytes: new Uint8Array(addressEncoder.encode(optional.owner)),
      });
   }
   if (optional?.feepayer !== undefined) {
      segments.push({
         offset: CASHOUT_ESCROW_WIRE_OFFSETS.feepayer,
         bytes: new Uint8Array(addressEncoder.encode(optional.feepayer)),
      });
   }
   if (optional?.origBetId !== undefined) {
      segments.push({ offset: CASHOUT_ESCROW_WIRE_OFFSETS.origBetId, bytes: u64Le(optional.origBetId) });
   }
   if (optional?.mint !== undefined) {
      segments.push({
         offset: CASHOUT_ESCROW_WIRE_OFFSETS.mint,
         bytes: new Uint8Array(addressEncoder.encode(optional.mint)),
      });
   }
   if (optional?.cashoutId !== undefined) {
      segments.push({ offset: CASHOUT_ESCROW_WIRE_OFFSETS.cashoutId, bytes: u64Le(optional.cashoutId) });
   }
   if (optional?.marketMaker !== undefined) {
      segments.push({
         offset: CASHOUT_ESCROW_WIRE_OFFSETS.marketMaker,
         bytes: new Uint8Array(addressEncoder.encode(optional.marketMaker)),
      });
   }
   if (optional?.isParlay !== undefined) {
      segments.push({
         offset: CASHOUT_ESCROW_WIRE_OFFSETS.isParlay,
         bytes: u8WireByte(optional.isParlay ? 1 : 0),
      });
   }
   const merged = mergeAdjacentMemcmpSegments(segments);
   for (const m of merged) {
      if (filters.length >= MAX_GET_PROGRAM_ACCOUNTS_FILTERS) {
         throw new RangeError(
            `getCashoutEscrowsData: at most ${MAX_GET_PROGRAM_ACCOUNTS_FILTERS} filters after merging`,
         );
      }
      filters.push(memcmp(BigInt(m.offset), m.bytes));
   }
   const rows = await readProgramAccountsRaw(
      rpc,
      resolveAggregatorProgramId(networkOrProgramId),
      filters,
   );
   return rows.map((row) => ({
      address: row.address,
      data: decodeCashoutEscrowAccountData(row.data),
   }));
}

export type GetCashoutsDataFilters = Readonly<{
   mm?: Address;
   feepayer?: Address;
   origBetId?: bigint;
   cashoutId?: bigint;
   marketId?: MarketId;
   eventId?: EventId;
   result?: CashoutAccountData['result'];
}>;

/** Single-bet cashout ticket PDAs under {@link AGGREGATOR_PROGRAM_ID}. */
export async function getCashoutsData(
   rpc: Rpc<SolanaRpcApi>,
   optional?: GetCashoutsDataFilters,
   networkOrProgramId?: NetworkOrProgramId,
): Promise<ReadonlyArray<Readonly<{ address: Address; data: CashoutAccountData }>>> {
   const filters: (GetProgramAccountsMemcmpFilter | { readonly dataSize: bigint })[] = [
      memcmp(BigInt(CASHOUT_ACCOUNT_WIRE_OFFSETS.discriminator), u8WireByte(CASHOUT_ACCOUNT_DISCRIMINATOR)),
   ];
   const segments: MemcmpSeg[] = [];
   if (optional?.marketId !== undefined) {
      segments.push({
         offset: CASHOUT_ACCOUNT_WIRE_OFFSETS.marketId,
         bytes: encodeMarketIdWire(optional.marketId),
      });
   } else if (optional?.eventId !== undefined) {
      segments.push({
         offset: CASHOUT_ACCOUNT_WIRE_OFFSETS.marketId,
         bytes: encodeEventIdWire(optional.eventId),
      });
   }
   if (optional?.mm !== undefined) {
      segments.push({
         offset: CASHOUT_ACCOUNT_WIRE_OFFSETS.mm,
         bytes: new Uint8Array(addressEncoder.encode(optional.mm)),
      });
   }
   if (optional?.feepayer !== undefined) {
      segments.push({
         offset: CASHOUT_ACCOUNT_WIRE_OFFSETS.feepayer,
         bytes: new Uint8Array(addressEncoder.encode(optional.feepayer)),
      });
   }
   if (optional?.origBetId !== undefined) {
      segments.push({ offset: CASHOUT_ACCOUNT_WIRE_OFFSETS.origBetId, bytes: u64Le(optional.origBetId) });
   }
   if (optional?.cashoutId !== undefined) {
      segments.push({ offset: CASHOUT_ACCOUNT_WIRE_OFFSETS.cashoutId, bytes: u64Le(optional.cashoutId) });
   }
   if (optional?.result !== undefined) {
      segments.push({ offset: CASHOUT_ACCOUNT_WIRE_OFFSETS.result, bytes: u8WireByte(optional.result) });
   }
   const merged = mergeAdjacentMemcmpSegments(segments);
   for (const m of merged) {
      if (filters.length >= MAX_GET_PROGRAM_ACCOUNTS_FILTERS) {
         throw new RangeError(
            `getCashoutsData: at most ${MAX_GET_PROGRAM_ACCOUNTS_FILTERS} filters after merging`,
         );
      }
      filters.push(memcmp(BigInt(m.offset), m.bytes));
   }
   const rows = await readProgramAccountsRaw(
      rpc,
      resolveAggregatorProgramId(networkOrProgramId),
      filters,
   );
   return rows.map((row) => ({
      address: row.address,
      data: decodeCashoutAccountDataStrict(row.data),
   }));
}

export type GetCashoutParlaysDataFilters = Readonly<{
   mm?: Address;
   feepayer?: Address;
   origBetId?: bigint;
   cashoutId?: bigint;
   result?: CashoutParlayAccountData['result'];
}>;

/** Parlay cashout ticket PDAs under {@link AGGREGATOR_PROGRAM_ID}. */
export async function getCashoutParlaysData(
   rpc: Rpc<SolanaRpcApi>,
   optional?: GetCashoutParlaysDataFilters,
   networkOrProgramId?: NetworkOrProgramId,
): Promise<ReadonlyArray<Readonly<{ address: Address; data: CashoutParlayAccountData }>>> {
   const filters: (GetProgramAccountsMemcmpFilter | { readonly dataSize: bigint })[] = [
      memcmp(
         BigInt(CASHOUT_PARLAY_ACCOUNT_WIRE_OFFSETS.discriminator),
         u8WireByte(CASHOUT_PARLAY_ACCOUNT_DISCRIMINATOR),
      ),
   ];
   const segments: MemcmpSeg[] = [];
   if (optional?.mm !== undefined) {
      segments.push({
         offset: CASHOUT_PARLAY_ACCOUNT_WIRE_OFFSETS.mm,
         bytes: new Uint8Array(addressEncoder.encode(optional.mm)),
      });
   }
   if (optional?.feepayer !== undefined) {
      segments.push({
         offset: CASHOUT_PARLAY_ACCOUNT_WIRE_OFFSETS.feepayer,
         bytes: new Uint8Array(addressEncoder.encode(optional.feepayer)),
      });
   }
   if (optional?.origBetId !== undefined) {
      segments.push({
         offset: CASHOUT_PARLAY_ACCOUNT_WIRE_OFFSETS.origBetId,
         bytes: u64Le(optional.origBetId),
      });
   }
   if (optional?.cashoutId !== undefined) {
      segments.push({
         offset: CASHOUT_PARLAY_ACCOUNT_WIRE_OFFSETS.cashoutId,
         bytes: u64Le(optional.cashoutId),
      });
   }
   if (optional?.result !== undefined) {
      segments.push({
         offset: CASHOUT_PARLAY_ACCOUNT_WIRE_OFFSETS.result,
         bytes: u8WireByte(optional.result),
      });
   }
   const merged = mergeAdjacentMemcmpSegments(segments);
   for (const m of merged) {
      if (filters.length >= MAX_GET_PROGRAM_ACCOUNTS_FILTERS) {
         throw new RangeError(
            `getCashoutParlaysData: at most ${MAX_GET_PROGRAM_ACCOUNTS_FILTERS} filters after merging`,
         );
      }
      filters.push(memcmp(BigInt(m.offset), m.bytes));
   }
   const rows = await readProgramAccountsRaw(
      rpc,
      resolveAggregatorProgramId(networkOrProgramId),
      filters,
   );
   return rows.map((row) => ({
      address: row.address,
      data: decodeCashoutParlayAccountDataStrict(row.data),
   }));
}

export type GetCashoutDataKey =
   | Address
   | Readonly<{ fillingMm: Address; cashoutId: bigint }>;

function isCashoutPdaKey(
   key: GetCashoutDataKey,
): key is Readonly<{ fillingMm: Address; cashoutId: bigint }> {
   return typeof key === 'object' && key !== null && 'fillingMm' in key && 'cashoutId' in key;
}

export async function getCashoutEscrowData(
   rpc: Rpc<SolanaRpcApi>,
   key: Address | Readonly<{ user: Address; origBetId: bigint; isParlay: boolean }>,
   networkOrProgramId?: NetworkOrProgramId,
): Promise<CashoutEscrowAccountData> {
   const address =
      typeof key === 'object' && key !== null && 'user' in key
         ? (await getCashoutEscrowPda(key.user, key.origBetId, key.isParlay, networkOrProgramId))[0]
         : key;
   const raw = await readAccountDataRaw(rpc, address);
   if (raw === null) {
      throw new Error(`Cashout escrow not found: ${String(address)}`);
   }
   return decodeCashoutEscrowAccountData(raw);
}

export async function getMmInfoData(
   rpc: Rpc<SolanaRpcApi>,
   key: Address | Readonly<{ mmProgram: Address }>,
   networkOrProgramId?: NetworkOrProgramId,
): Promise<MmInfoAccountData> {
   const address =
      typeof key === 'object' && key !== null && 'mmProgram' in key
         ? (await getMmInfoPda(key.mmProgram, networkOrProgramId))[0]
         : key;
   const raw = await readAccountDataRaw(rpc, address);
   if (raw === null) {
      throw new Error(`mm_info account not found: ${String(address)}`);
   }
   return decodeMmInfoAccountData(raw);
}

export async function getCashoutData(
   rpc: Rpc<SolanaRpcApi>,
   key: GetCashoutDataKey,
   networkOrProgramId?: NetworkOrProgramId,
): Promise<CashoutAccountData> {
   const address = isCashoutPdaKey(key)
      ? (await getCashoutPda(key.fillingMm, key.cashoutId, networkOrProgramId))[0]
      : key;
   const raw = await readAccountDataRaw(rpc, address);
   if (raw === null) {
      throw new Error(`Cashout account not found: ${String(address)}`);
   }
   return decodeCashoutAccountDataStrict(raw);
}

export async function getCashoutParlayData(
   rpc: Rpc<SolanaRpcApi>,
   key: GetCashoutDataKey,
   networkOrProgramId?: NetworkOrProgramId,
): Promise<CashoutParlayAccountData> {
   const address = isCashoutPdaKey(key)
      ? (await getCashoutParlayPda(key.fillingMm, key.cashoutId, networkOrProgramId))[0]
      : key;
   const raw = await readAccountDataRaw(rpc, address);
   if (raw === null) {
      throw new Error(`Cashout parlay account not found: ${String(address)}`);
   }
   return decodeCashoutParlayAccountDataStrict(raw);
}

export async function getFreebetIssuerData(
   rpc: Rpc<SolanaRpcApi>,
   auth: Address,
   networkOrProgramId?: NetworkOrProgramId,
): Promise<FreebetIssuerAccountData> {
   const [address] = await getFreebetIssuerPda(auth, networkOrProgramId);
   const raw = await readAccountDataRaw(rpc, address);
   if (raw === null) {
      throw new Error(`Freebet issuer not found: ${String(address)}`);
   }
   return decodeFreebetIssuerAccountData(raw);
}

type GetFreebetDataKey = Address | Readonly<{ auth: Address; mint: Address; freebetId: number }>;

function isFreebetPdaKey(key: GetFreebetDataKey): key is Readonly<{ auth: Address; mint: Address; freebetId: number }> {
   return typeof key === 'object' && key !== null && 'auth' in key && 'mint' in key && 'freebetId' in key;
}

export async function getFreebetData(
   rpc: Rpc<SolanaRpcApi>,
   key: GetFreebetDataKey,
   networkOrProgramId?: NetworkOrProgramId,
): Promise<FreebetAccountData> {
   const address = isFreebetPdaKey(key)
      ? (await getFreebetPda(key.auth, key.mint, key.freebetId, networkOrProgramId))[0]
      : key;
   const raw = await readAccountDataRaw(rpc, address);
   if (raw === null) {
      throw new Error(`Freebet account not found: ${String(address)}`);
   }
   return decodeFreebetAccountData(raw);
}

export async function getFreebetsData(
   rpc: Rpc<SolanaRpcApi>,
   optional?: Readonly<{
      /** Freebet owner. */
      user?: Address;
      /** Issuer auth embedded in the PDA seeds. */
      issuerAuth?: Address;
      /** Voucher lifecycle state (e.g. `PromoState.Available`). */
      state?: FreebetAccountData['state'];
   }>,
   networkOrProgramId?: NetworkOrProgramId,
): Promise<ReadonlyArray<Readonly<{ address: Address; data: FreebetAccountData }>>> {
   const filters: (GetProgramAccountsMemcmpFilter | { readonly dataSize: bigint })[] = [
      memcmp(BigInt(FREEBET_ACCOUNT_WIRE_OFFSETS.discriminator), u8WireByte(FREEBET_ACCOUNT_DISCRIMINATOR)),
   ];

   const segments: MemcmpSeg[] = [];
   if (optional?.user !== undefined) {
      segments.push({
         offset: FREEBET_ACCOUNT_WIRE_OFFSETS.user,
         bytes: new Uint8Array(addressEncoder.encode(optional.user)),
      });
   }
   if (optional?.issuerAuth !== undefined) {
      segments.push({
         offset: FREEBET_ACCOUNT_WIRE_OFFSETS.issuerAuth,
         bytes: new Uint8Array(addressEncoder.encode(optional.issuerAuth)),
      });
   }
   if (optional?.state !== undefined) {
      segments.push({ offset: FREEBET_ACCOUNT_WIRE_OFFSETS.state, bytes: u8WireByte(optional.state) });
   }

   const merged = mergeAdjacentMemcmpSegments(segments);
   for (const m of merged) {
      if (filters.length >= MAX_GET_PROGRAM_ACCOUNTS_FILTERS) {
         throw new RangeError(
            `getFreebetsData: at most ${MAX_GET_PROGRAM_ACCOUNTS_FILTERS} filters after merging (use readProgramAccountsRaw for custom filter sets)`,
         );
      }
      filters.push(memcmp(BigInt(m.offset), m.bytes));
   }

   const rows = await readProgramAccountsRaw(
      rpc,
      resolveAggregatorProgramId(networkOrProgramId),
      filters,
   );
   return rows.map((row) => ({
      address: row.address,
      data: decodeFreebetAccountData(row.data),
   }));
}

type GetBoostDataKey = Address | Readonly<{ auth: Address; mint: Address; boostId: number }>;

function isBoostPdaKey(key: GetBoostDataKey): key is Readonly<{ auth: Address; mint: Address; boostId: number }> {
   return typeof key === 'object' && key !== null && 'auth' in key && 'mint' in key && 'boostId' in key;
}

export async function getBoostData(
   rpc: Rpc<SolanaRpcApi>,
   key: GetBoostDataKey,
   networkOrProgramId?: NetworkOrProgramId,
): Promise<BoostAccountData> {
   const address = isBoostPdaKey(key)
      ? (await getBoostPda(key.auth, key.mint, key.boostId, networkOrProgramId))[0]
      : key;
   const raw = await readAccountDataRaw(rpc, address);
   if (raw === null) {
      throw new Error(`Boost account not found: ${String(address)}`);
   }
   return decodeBoostAccountData(raw);
}

export async function getBoostsData(
   rpc: Rpc<SolanaRpcApi>,
   optional?: Readonly<{
      user?: Address;
      issuerAuth?: Address;
      state?: BoostAccountData['state'];
   }>,
   networkOrProgramId?: NetworkOrProgramId,
): Promise<ReadonlyArray<Readonly<{ address: Address; data: BoostAccountData }>>> {
   const filters: (GetProgramAccountsMemcmpFilter | { readonly dataSize: bigint })[] = [
      memcmp(BigInt(BOOST_ACCOUNT_WIRE_OFFSETS.discriminator), u8WireByte(BOOST_ACCOUNT_DISCRIMINATOR)),
   ];
   const segments: MemcmpSeg[] = [];
   if (optional?.user !== undefined) {
      segments.push({
         offset: BOOST_ACCOUNT_WIRE_OFFSETS.user,
         bytes: new Uint8Array(addressEncoder.encode(optional.user)),
      });
   }
   if (optional?.issuerAuth !== undefined) {
      segments.push({
         offset: BOOST_ACCOUNT_WIRE_OFFSETS.issuerAuth,
         bytes: new Uint8Array(addressEncoder.encode(optional.issuerAuth)),
      });
   }
   if (optional?.state !== undefined) {
      segments.push({ offset: BOOST_ACCOUNT_WIRE_OFFSETS.state, bytes: u8WireByte(optional.state) });
   }
   const merged = mergeAdjacentMemcmpSegments(segments);
   for (const m of merged) {
      if (filters.length >= MAX_GET_PROGRAM_ACCOUNTS_FILTERS) {
         throw new RangeError(
            `getBoostsData: at most ${MAX_GET_PROGRAM_ACCOUNTS_FILTERS} filters after merging (use readProgramAccountsRaw for custom filter sets)`,
         );
      }
      filters.push(memcmp(BigInt(m.offset), m.bytes));
   }
   const rows = await readProgramAccountsRaw(
      rpc,
      resolveAggregatorProgramId(networkOrProgramId),
      filters,
   );
   return rows.map((row) => ({
      address: row.address,
      data: decodeBoostAccountData(row.data),
   }));
}

export async function getAndDecodeAccountData(rpc: Rpc<SolanaRpcApi>, address: Address): Promise<DecodedAccountData | null> {
   const raw = await readAccountDataRaw(rpc, address);
   if (raw === null) return null;
   return decodeAccountData(raw);
}