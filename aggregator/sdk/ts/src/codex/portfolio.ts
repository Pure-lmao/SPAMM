import {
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
   type Decoder,
   type Encoder,
   type ReadonlyUint8Array,
} from '@solana/kit';

import {
   DELTA_OP_ADD_EXISTING,
   DELTA_OP_ADD_NEW,
   DELTA_OP_REMOVE,
   DELTA_OP_ROLLBACK_EXISTING,
   DELTA_OP_ROLLBACK_NEW,
   MAX_CACHED_ISLANDS,
   MAX_CLIQUE_GROUPS,
   MAX_ISLAND_ROWS,
   MAX_SINGLE_REALLOC_BYTES,
   TREE_OP_LEAF_CLIQUES,
   TREE_OP_LEAF_EVENT_GRID,
   TREE_OP_LEAF_EVENT_STAIRCASE,
   TREE_OP_LEAF_FIGHT_GRID,
   TREE_OP_LEAF_GRID_CHUNK,
   TREE_OP_LEAF_SUM,
   TREE_OP_SPLIT_MARKET,
} from '../constants';

import {
   GROW_ACTIVE_BOOK_IX_LEN,
   type CarryCleanIslandsIxData,
   type DeltaAddNewLeg,
   type DeltaOp,
   type GrowActiveBookIxData,
   type StartIslandIxData,
   type TreeOp,
} from '../types';


import {
   addrDecoder,
   addrEncoder,
   getEventIdDecoder,
   getEventIdEncoder,
   getU32BigintDecoder,
   getU32BigintEncoder,
} from './shared';

export const getGrowActiveBookIxDataEncoder = (): Encoder<GrowActiveBookIxData> =>
   getStructEncoder([
      ['addRowsBytes', getU32Encoder()],
      ['addLegsBytes', getU32Encoder()],
   ]);

export const getGrowActiveBookIxDataDecoder = (): Decoder<GrowActiveBookIxData> =>
   getStructDecoder([
      ['addRowsBytes', getU32Decoder()],
      ['addLegsBytes', getU32Decoder()],
   ]);

export function encodeGrowActiveBookIxData(data: GrowActiveBookIxData): Uint8Array {
   if (
      data.addRowsBytes > MAX_SINGLE_REALLOC_BYTES ||
      data.addLegsBytes > MAX_SINGLE_REALLOC_BYTES
   ) {
      throw new RangeError(`growActiveBook bytes must be <= ${MAX_SINGLE_REALLOC_BYTES}`);
   }
   const out = getGrowActiveBookIxDataEncoder().encode(data);
   if (out.length !== GROW_ACTIVE_BOOK_IX_LEN) {
      throw new RangeError(`growActiveBook len ${out.length}`);
   }
   return new Uint8Array(out);
}

const getDeltaAddNewLegEncoder = (): Encoder<DeltaAddNewLeg> =>
   getStructEncoder([
      ['eventId', getEventIdEncoder()],
      ['player', getU64Encoder()],
      ['mkt', getU16Encoder()],
      ['period', getU8Encoder()],
      ['operator', addrEncoder],
      ['side', getU8Encoder()],
      ['rollbackDeadline', getU64Encoder()],
      ['oddsScaled', getU32BigintEncoder('oddsScaled')],
   ]);

const getDeltaAddNewLegDecoder = (): Decoder<DeltaAddNewLeg> =>
   getStructDecoder([
      ['eventId', getEventIdDecoder()],
      ['player', getU64Decoder()],
      ['mkt', getU16Decoder()],
      ['period', getU8Decoder()],
      ['operator', addrDecoder],
      ['side', getU8Decoder()],
      ['rollbackDeadline', getU64Decoder()],
      ['oddsScaled', getU32BigintDecoder()],
   ]);

const DELTA_ADD_NEW_LEG_LEN = 67;

export function encodeApplyLogDeltaIxData(ops: readonly DeltaOp[]): Uint8Array {
   const chunks: Uint8Array[] = [];
   const legEnc = getDeltaAddNewLegEncoder();
   for (const item of ops) {
      if (item.op === 'addExisting' || item.op === 'remove') {
         const buf = new Uint8Array(19);
         const dv = new DataView(buf.buffer);
         buf[0] = item.op === 'addExisting' ? DELTA_OP_ADD_EXISTING : DELTA_OP_REMOVE;
         dv.setUint16(1, item.rowIdx, true);
         dv.setBigUint64(3, item.stake, true);
         dv.setBigUint64(11, item.reservedProfit, true);
         chunks.push(buf);
      } else if (item.op === 'addNew') {
         const buf = new Uint8Array(19 + item.legs.length * DELTA_ADD_NEW_LEG_LEN);
         const dv = new DataView(buf.buffer);
         buf[0] = DELTA_OP_ADD_NEW;
         buf[1] = item.kind & 0xff;
         dv.setBigUint64(2, item.stake, true);
         dv.setBigUint64(10, item.reservedProfit, true);
         buf[18] = item.legs.length & 0xff;
         for (let i = 0; i < item.legs.length; i++) {
            buf.set(legEnc.encode(item.legs[i]!), 19 + i * DELTA_ADD_NEW_LEG_LEN);
         }
         chunks.push(buf);
      } else if (item.op === 'rollbackExisting') {
         const buf = new Uint8Array(21);
         const dv = new DataView(buf.buffer);
         buf[0] = DELTA_OP_ROLLBACK_EXISTING;
         dv.setUint16(1, item.fromRowIdx, true);
         dv.setUint16(3, item.toRowIdx, true);
         dv.setBigUint64(5, item.stake, true);
         dv.setBigUint64(13, item.reservedProfit, true);
         chunks.push(buf);
      } else {
         const buf = new Uint8Array(21 + item.legs.length * DELTA_ADD_NEW_LEG_LEN);
         const dv = new DataView(buf.buffer);
         buf[0] = DELTA_OP_ROLLBACK_NEW;
         dv.setUint16(1, item.fromRowIdx, true);
         buf[3] = item.kind & 0xff;
         dv.setBigUint64(4, item.stake, true);
         dv.setBigUint64(12, item.reservedProfit, true);
         buf[20] = item.legs.length & 0xff;
         for (let i = 0; i < item.legs.length; i++) {
            buf.set(legEnc.encode(item.legs[i]!), 21 + i * DELTA_ADD_NEW_LEG_LEN);
         }
         chunks.push(buf);
      }
   }
   let total = 0;
   for (const c of chunks) total += c.length;
   const out = new Uint8Array(total);
   let off = 0;
   for (const c of chunks) {
      out.set(c, off);
      off += c.length;
   }
   return out;
}

export function decodeApplyLogDeltaIxData(data: ReadonlyUint8Array): DeltaOp[] {
   const bytes = new Uint8Array(data);
   const dv = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
   const legDec = getDeltaAddNewLegDecoder();
   const ops: DeltaOp[] = [];
   let off = 0;
   while (off < bytes.length) {
      const tag = bytes[off]!;
      off += 1;
      if (tag === DELTA_OP_ADD_EXISTING || tag === DELTA_OP_REMOVE) {
         if (off + 18 > bytes.length) {
            throw new RangeError('applyLogDelta truncated row mutation');
         }
         const rowIdx = dv.getUint16(off, true);
         const stake = dv.getBigUint64(off + 2, true);
         const reservedProfit = dv.getBigUint64(off + 10, true);
         off += 18;
         ops.push({
            op: tag === DELTA_OP_ADD_EXISTING ? 'addExisting' : 'remove',
            rowIdx,
            stake,
            reservedProfit,
         });
      } else if (tag === DELTA_OP_ADD_NEW) {
         if (off + 18 > bytes.length) {
            throw new RangeError('applyLogDelta truncated addNew header');
         }
         const kind = bytes[off]!;
         const stake = dv.getBigUint64(off + 1, true);
         const reservedProfit = dv.getBigUint64(off + 9, true);
         const numLegs = bytes[off + 17]!;
         off += 18;
         if (off + numLegs * DELTA_ADD_NEW_LEG_LEN > bytes.length) {
            throw new RangeError('applyLogDelta truncated addNew legs');
         }
         const legs: DeltaAddNewLeg[] = [];
         for (let i = 0; i < numLegs; i++) {
            legs.push(legDec.decode(bytes.subarray(off, off + DELTA_ADD_NEW_LEG_LEN)));
            off += DELTA_ADD_NEW_LEG_LEN;
         }
         ops.push({ op: 'addNew', kind, stake, reservedProfit, legs });
      } else if (tag === DELTA_OP_ROLLBACK_EXISTING) {
         if (off + 20 > bytes.length) {
            throw new RangeError('applyLogDelta truncated rollbackExisting');
         }
         const fromRowIdx = dv.getUint16(off, true);
         const toRowIdx = dv.getUint16(off + 2, true);
         const stake = dv.getBigUint64(off + 4, true);
         const reservedProfit = dv.getBigUint64(off + 12, true);
         off += 20;
         ops.push({ op: 'rollbackExisting', fromRowIdx, toRowIdx, stake, reservedProfit });
      } else if (tag === DELTA_OP_ROLLBACK_NEW) {
         if (off + 20 > bytes.length) {
            throw new RangeError('applyLogDelta truncated rollbackNew header');
         }
         const fromRowIdx = dv.getUint16(off, true);
         const kind = bytes[off + 2]!;
         const stake = dv.getBigUint64(off + 3, true);
         const reservedProfit = dv.getBigUint64(off + 11, true);
         const numLegs = bytes[off + 19]!;
         off += 20;
         if (off + numLegs * DELTA_ADD_NEW_LEG_LEN > bytes.length) {
            throw new RangeError('applyLogDelta truncated rollbackNew legs');
         }
         const legs: DeltaAddNewLeg[] = [];
         for (let i = 0; i < numLegs; i++) {
            legs.push(legDec.decode(bytes.subarray(off, off + DELTA_ADD_NEW_LEG_LEN)));
            off += DELTA_ADD_NEW_LEG_LEN;
         }
         ops.push({ op: 'rollbackNew', fromRowIdx, kind, stake, reservedProfit, legs });
      } else {
         throw new RangeError(`applyLogDelta unknown op tag ${tag}`);
      }
   }
   return ops;
}

export function encodeStartIslandIxData(data: StartIslandIxData): Uint8Array {
   if (data.rowIndices.length === 0 || data.rowIndices.length > MAX_ISLAND_ROWS) {
      throw new RangeError(`startIsland rowIndices length must be in [1, ${MAX_ISLAND_ROWS}]`);
   }
   const hasWeights = data.rowWeights !== undefined;
   if (hasWeights && data.rowWeights!.length !== data.rowIndices.length) {
      throw new RangeError('startIsland rowWeights length must match rowIndices length');
   }
   const n = data.rowIndices.length;
   const out = new Uint8Array(10 + n * (hasWeights ? 4 : 2));
   const dv = new DataView(out.buffer);
   dv.setBigUint64(0, data.islandCapC, true);
   dv.setUint16(8, n, true);
   for (let i = 0; i < n; i++) {
      dv.setUint16(10 + i * 2, data.rowIndices[i]!, true);
   }
   if (hasWeights) {
      for (let i = 0; i < n; i++) {
         dv.setUint16(10 + n * 2 + i * 2, data.rowWeights![i]!, true);
      }
   }
   return out;
}

export function decodeStartIslandIxData(data: ReadonlyUint8Array): StartIslandIxData {
   if (data.length < 10) {
      throw new RangeError(`startIsland data len ${data.length} < 10`);
   }
   const bytes = new Uint8Array(data);
   const dv = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
   const islandCapC = dv.getBigUint64(0, true);
   const islandLen = dv.getUint16(8, true);
   const unweightedLen = 10 + islandLen * 2;
   const weightedLen = 10 + islandLen * 4;
   if (bytes.length !== unweightedLen && bytes.length !== weightedLen) {
      throw new RangeError(`startIsland len ${bytes.length} !== ${unweightedLen} or ${weightedLen}`);
   }
   const rowIndices: number[] = [];
   for (let i = 0; i < islandLen; i++) {
      rowIndices.push(dv.getUint16(10 + i * 2, true));
   }
   if (bytes.length === weightedLen) {
      const rowWeights: number[] = [];
      for (let i = 0; i < islandLen; i++) {
         rowWeights.push(dv.getUint16(10 + islandLen * 2 + i * 2, true));
      }
      return { islandCapC, rowIndices, rowWeights };
   }
   return { islandCapC, rowIndices };
}

function encodeRowLegOp(tag: number, localRow: number, legIdx: number): Uint8Array {
   const buf = new Uint8Array(4);
   buf[0] = tag;
   buf[1] = localRow & 0xff;
   buf[2] = (localRow >>> 8) & 0xff;
   buf[3] = legIdx & 0xff;
   return buf;
}

export function encodeStepVerifyTreeIxData(ops: readonly TreeOp[]): Uint8Array {
   const chunks: Uint8Array[] = [];
   for (const item of ops) {
      if (item.op === 'splitMarket') {
         chunks.push(encodeRowLegOp(TREE_OP_SPLIT_MARKET, item.localRow, item.legIdx));
      } else if (item.op === 'leafSum') {
         chunks.push(new Uint8Array([TREE_OP_LEAF_SUM]));
      } else if (item.op === 'leafEventGrid') {
         chunks.push(encodeRowLegOp(TREE_OP_LEAF_EVENT_GRID, item.localRow, item.legIdx));
      } else if (item.op === 'leafEventStaircase') {
         chunks.push(encodeRowLegOp(TREE_OP_LEAF_EVENT_STAIRCASE, item.localRow, item.legIdx));
      } else if (item.op === 'leafFightGrid') {
         chunks.push(encodeRowLegOp(TREE_OP_LEAF_FIGHT_GRID, item.localRow, item.legIdx));
      } else if (item.op === 'leafGridChunk') {
         const buf = new Uint8Array(9);
         const dv = new DataView(buf.buffer);
         buf[0] = TREE_OP_LEAF_GRID_CHUNK;
         buf[1] = item.kind & 0xff;
         dv.setUint16(2, item.localRow, true);
         buf[4] = item.legIdx & 0xff;
         dv.setUint16(5, item.cellStart, true);
         dv.setUint16(7, item.cellEnd, true);
         chunks.push(buf);
      } else {
         if (item.groupMasks.length === 0 || item.groupMasks.length > MAX_CLIQUE_GROUPS) {
            throw new RangeError(`leafCliques group count must be in [1, ${MAX_CLIQUE_GROUPS}]`);
         }
         const buf = new Uint8Array(2 + item.groupMasks.length * 32);
         const dv = new DataView(buf.buffer);
         buf[0] = TREE_OP_LEAF_CLIQUES;
         buf[1] = item.groupMasks.length;
         for (let g = 0; g < item.groupMasks.length; g++) {
            const mask = item.groupMasks[g]!;
            for (let w = 0; w < 4; w++) {
               dv.setBigUint64(2 + g * 32 + w * 8, mask[w] ?? 0n, true);
            }
         }
         chunks.push(buf);
      }
   }
   let total = 0;
   for (const c of chunks) total += c.length;
   const out = new Uint8Array(total);
   let off = 0;
   for (const c of chunks) {
      out.set(c, off);
      off += c.length;
   }
   return out;
}

export function decodeStepVerifyTreeIxData(data: ReadonlyUint8Array): TreeOp[] {
   const bytes = new Uint8Array(data);
   const dv = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
   const ops: TreeOp[] = [];
   let off = 0;
   while (off < bytes.length) {
      const tag = bytes[off]!;
      off += 1;
      if (tag === TREE_OP_SPLIT_MARKET) {
         if (off + 3 > bytes.length) {
            throw new RangeError('stepVerifyTree truncated splitMarket');
         }
         ops.push({ op: 'splitMarket', localRow: dv.getUint16(off, true), legIdx: bytes[off + 2]! });
         off += 3;
      } else if (tag === TREE_OP_LEAF_SUM) {
         ops.push({ op: 'leafSum' });
      } else if (tag === TREE_OP_LEAF_EVENT_GRID) {
         if (off + 3 > bytes.length) {
            throw new RangeError('stepVerifyTree truncated leafEventGrid');
         }
         ops.push({ op: 'leafEventGrid', localRow: dv.getUint16(off, true), legIdx: bytes[off + 2]! });
         off += 3;
      } else if (tag === TREE_OP_LEAF_EVENT_STAIRCASE) {
         if (off + 3 > bytes.length) {
            throw new RangeError('stepVerifyTree truncated leafEventStaircase');
         }
         ops.push({
            op: 'leafEventStaircase',
            localRow: dv.getUint16(off, true),
            legIdx: bytes[off + 2]!,
         });
         off += 3;
      } else if (tag === TREE_OP_LEAF_FIGHT_GRID) {
         if (off + 3 > bytes.length) {
            throw new RangeError('stepVerifyTree truncated leafFightGrid');
         }
         ops.push({ op: 'leafFightGrid', localRow: dv.getUint16(off, true), legIdx: bytes[off + 2]! });
         off += 3;
      } else if (tag === TREE_OP_LEAF_GRID_CHUNK) {
         if (off + 8 > bytes.length) {
            throw new RangeError('stepVerifyTree truncated leafGridChunk');
         }
         ops.push({
            op: 'leafGridChunk',
            kind: bytes[off]!,
            localRow: dv.getUint16(off + 1, true),
            legIdx: bytes[off + 3]!,
            cellStart: dv.getUint16(off + 4, true),
            cellEnd: dv.getUint16(off + 6, true),
         });
         off += 8;
      } else if (tag === TREE_OP_LEAF_CLIQUES) {
         if (off >= bytes.length) {
            throw new RangeError('stepVerifyTree truncated leafCliques count');
         }
         const numGroups = bytes[off]!;
         off += 1;
         if (
            numGroups === 0 ||
            numGroups > MAX_CLIQUE_GROUPS ||
            off + numGroups * 32 > bytes.length
         ) {
            throw new RangeError('stepVerifyTree invalid leafCliques payload');
         }
         const groupMasks: bigint[][] = [];
         for (let g = 0; g < numGroups; g++) {
            const words: bigint[] = [];
            for (let w = 0; w < 4; w++) {
               words.push(dv.getBigUint64(off + g * 32 + w * 8, true));
            }
            groupMasks.push(words);
         }
         off += numGroups * 32;
         ops.push({ op: 'leafCliques', groupMasks });
      } else {
         throw new RangeError(`stepVerifyTree unknown op tag ${tag}`);
      }
   }
   return ops;
}

export function encodeCarryCleanIslandsIxData(data: CarryCleanIslandsIxData): Uint8Array {
   if (!Number.isInteger(data.islandId) || data.islandId < 0 || data.islandId >= MAX_CACHED_ISLANDS) {
      throw new RangeError(`carryCleanIslands islandId must be in [0, ${MAX_CACHED_ISLANDS - 1}]`);
   }
   if (data.rowIndices.length === 0) {
      throw new RangeError('carryCleanIslands rowIndices must be non-empty');
   }
   const out = new Uint8Array(2 + data.rowIndices.length * 2);
   const dv = new DataView(out.buffer);
   dv.setUint16(0, data.islandId, true);
   for (let i = 0; i < data.rowIndices.length; i++) {
      dv.setUint16(2 + i * 2, data.rowIndices[i]!, true);
   }
   return out;
}

export function decodeCarryCleanIslandsIxData(data: ReadonlyUint8Array): CarryCleanIslandsIxData {
   if (data.length < 4 || (data.length & 1) !== 0) {
      throw new RangeError(`carryCleanIslands data len ${data.length} invalid`);
   }
   const bytes = new Uint8Array(data);
   const dv = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
   const islandId = dv.getUint16(0, true);
   if (islandId >= MAX_CACHED_ISLANDS) {
      throw new RangeError(`carryCleanIslands islandId ${islandId} >= ${MAX_CACHED_ISLANDS}`);
   }
   const count = (bytes.length - 2) / 2;
   const rowIndices: number[] = [];
   for (let i = 0; i < count; i++) {
      rowIndices.push(dv.getUint16(2 + i * 2, true));
   }
   return { islandId, rowIndices };
}

