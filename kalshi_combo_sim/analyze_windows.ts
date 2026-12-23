import { DEFAULT_DB_PATH } from "./constants";
import { openDatabase } from "./db";

const USDC_SCALE = 1_000_000;

type RawRow = {
   trade_id: string;
   mm_id: string;
   kind: number;
   is_combo: number;
   stake: number;
   reserved_profit: number;
   created_ts_ms: number;
};

type Leg = {
   eventId: number;
   mkt: number;
   side: number;
   player: number;
   period: number;
   sport: number;
   league: number;
};

type AggRow = {
   stake: number;
   reserved: number;
   gross: number;
   legs: Leg[];
};

const CANDIDATE_STATES = [
   { homeScore: 130, awayScore: 95, propHigh: true },
   { homeScore: 120, awayScore: 100, propHigh: true },
   { homeScore: 105, awayScore: 100, propHigh: false },
   { homeScore: 95, awayScore: 130, propHigh: true },
   { homeScore: 100, awayScore: 120, propHigh: true },
   { homeScore: 100, awayScore: 105, propHigh: false },
   { homeScore: 3, awayScore: 0, propHigh: true },
   { homeScore: 0, awayScore: 3, propHigh: true },
   { homeScore: 1, awayScore: 1, propHigh: false },
];

function evalLeg(
   leg: Leg,
   evState: { homeScore: number; awayScore: number; propHigh: boolean },
): boolean {
   const h = evState.homeScore;
   const a = evState.awayScore;
   if (leg.player > 0) {
      return leg.side === 0 ? evState.propHigh : !evState.propHigh;
   }
   if (leg.mkt === 0) {
      if (h === a) return false;
      return (h > a && leg.side === 0) || (a > h && leg.side === 1);
   }
   if (leg.mkt === 1) {
      const w = h > a ? 0 : a > h ? 1 : 2;
      return leg.side === w;
   }
   if (leg.mkt === 5) {
      if (leg.side === 0) return a >= h;
      if (leg.side === 1) return h >= a;
      return h !== a;
   }
   if (leg.mkt >= 100 && leg.mkt <= 299) {
      const lineH = leg.mkt - 200;
      const diffH = 2 * (h - a) + lineH;
      return leg.side === 0 ? diffH > 0 : diffH < 0;
   }
   if (leg.mkt >= 1000 && leg.mkt <= 1999) {
      const lineH = leg.mkt - 1000;
      const diffH = 2 * (h + a) - lineH;
      return leg.side === 0 ? diffH > 0 : diffH < 0;
   }
   return false;
}

function estimateWorstCaseGross(rows: AggRow[], restarts = 4): number {
   if (rows.length === 0) return 0;
   const eventToRows = new Map<number, number[]>();
   for (let i = 0; i < rows.length; i++) {
      const seen = new Set<number>();
      for (const l of rows[i]!.legs) {
         if (!seen.has(l.eventId)) {
            seen.add(l.eventId);
            let arr = eventToRows.get(l.eventId);
            if (!arr) {
               arr = [];
               eventToRows.set(l.eventId, arr);
            }
            arr.push(i);
         }
      }
   }
   const events = [...eventToRows.keys()];
   const stateMap = new Map<number, (typeof CANDIDATE_STATES)[number]>();
   let bestGross = 0;
   let seed = 42;
   const rand = () => {
      seed = (seed * 1664525 + 1013904223) >>> 0;
      return seed / 4294967296;
   };

   for (let r = 0; r < restarts; r++) {
      for (const ev of events) {
         const idx = r === 0 ? 0 : Math.floor(rand() * CANDIDATE_STATES.length);
         stateMap.set(ev, CANDIDATE_STATES[idx]!);
      }
      const rowWins = new Uint8Array(rows.length);
      let curGross = 0;
      for (let i = 0; i < rows.length; i++) {
         const row = rows[i]!;
         let w = true;
         for (const l of row.legs) {
            if (!evalLeg(l, stateMap.get(l.eventId)!)) {
               w = false;
               break;
            }
         }
         if (w) {
            rowWins[i] = 1;
            curGross += row.gross;
         }
      }
      for (let pass = 0; pass < 4; pass++) {
         let improved = false;
         for (const ev of events) {
            const touched = eventToRows.get(ev)!;
            const origState = stateMap.get(ev)!;
            let bestState = origState;
            let bestDelta = 0;
            for (const cand of CANDIDATE_STATES) {
               if (cand === origState) continue;
               stateMap.set(ev, cand);
               let delta = 0;
               for (const ri of touched) {
                  const row = rows[ri]!;
                  let w = true;
                  for (const l of row.legs) {
                     if (!evalLeg(l, stateMap.get(l.eventId)!)) {
                        w = false;
                        break;
                     }
                  }
                  const was = rowWins[ri] === 1;
                  if (w && !was) delta += row.gross;
                  else if (!w && was) delta -= row.gross;
               }
               if (delta > bestDelta) {
                  bestDelta = delta;
                  bestState = cand;
               }
            }
            if (bestDelta > 0) {
               stateMap.set(ev, bestState);
               for (const ri of touched) {
                  const row = rows[ri]!;
                  let w = true;
                  for (const l of row.legs) {
                     if (!evalLeg(l, stateMap.get(l.eventId)!)) {
                        w = false;
                        break;
                     }
                  }
                  rowWins[ri] = w ? 1 : 0;
               }
               curGross += bestDelta;
               improved = true;
            } else {
               stateMap.set(ev, origState);
            }
         }
         if (!improved) break;
      }
      if (curGross > bestGross) bestGross = curGross;
   }
   return bestGross;
}

function aggregateRows(raw: RawRow[], legsByTrade: Map<string, Leg[]>): AggRow[] {
   const map = new Map<string, AggRow>();
   for (const r of raw) {
      const legs = legsByTrade.get(r.trade_id);
      if (!legs || legs.length === 0) continue;
      const key = `${r.kind}|${legs
         .map((l) => `${l.sport},${l.league},${l.eventId},${l.player},${l.mkt},${l.period},${l.side}`)
         .sort()
         .join(";")}`;
      const existing = map.get(key);
      if (existing) {
         existing.stake += r.stake;
         existing.reserved += r.reserved_profit;
         existing.gross += r.stake + r.reserved_profit;
      } else {
         map.set(key, {
            stake: r.stake,
            reserved: r.reserved_profit,
            gross: r.stake + r.reserved_profit,
            legs,
         });
      }
   }
   return [...map.values()];
}

function main(): void {
   const db = openDatabase(DEFAULT_DB_PATH);
   const range = db
      .prepare(
         `SELECT MIN(t.created_ts_ms) AS min_ts, MAX(t.created_ts_ms) AS max_ts
          FROM std_rows r JOIN trades t ON t.trade_id = r.trade_id`,
      )
      .get() as { min_ts: number; max_ts: number };
   const spanMin = (range.max_ts - range.min_ts) / 60_000;
   console.log(
      `Time window: ${new Date(range.min_ts).toISOString()} -> ${new Date(range.max_ts).toISOString()} (${spanMin.toFixed(1)} min)`,
   );

   const targetMms = ["mm_main_1", "mm_main_2", "mm_big_2", "mm_mid_3", "mm_small_4"];
   const sliceMinsList = [5, 10, 15, 30, 60];

   for (const mmId of targetMms) {
      const rawRows = db
         .prepare(
            `SELECT r.trade_id, r.mm_id, r.kind, r.is_combo, r.stake, r.reserved_profit, t.created_ts_ms
             FROM std_rows r
             JOIN trades t ON t.trade_id = r.trade_id
             WHERE r.mm_id = ?
             ORDER BY t.created_ts_ms ASC`,
         )
         .all(mmId) as RawRow[];

      const rawLegs = db
         .prepare(
            `SELECT l.trade_id, l.sport, l.league, l.event_id, l.player, l.mkt, l.period, l.side
             FROM std_row_legs l
             JOIN std_rows r ON r.trade_id = l.trade_id
             WHERE r.mm_id = ?`,
         )
         .all(mmId) as Array<{
            trade_id: string;
            sport: number;
            league: number;
            event_id: number;
            player: number;
            mkt: number;
            period: number;
            side: number;
         }>;

      const legsByTrade = new Map<string, Leg[]>();
      for (const l of rawLegs) {
         let arr = legsByTrade.get(l.trade_id);
         if (!arr) {
            arr = [];
            legsByTrade.set(l.trade_id, arr);
         }
         arr.push({
            eventId: l.event_id,
            mkt: l.mkt,
            side: l.side,
            player: l.player,
            period: l.period,
            sport: l.sport,
            league: l.league,
         });
      }

      console.log(`\n==================== ${mmId} ====================`);
      const table: Array<Record<string, string | number>> = [];

      for (const sliceMin of sliceMinsList) {
         const sliceMs = sliceMin * 60_000;
         const numSlices = Math.ceil((range.max_ts - range.min_ts + 1) / sliceMs);
         let sumMaxRows = 0;
         let maxSliceRows = 0;
         let totalStake = 0;
         let totalReserved = 0;
         let sumWorstMmColl = 0;

         for (let s = 0; s < numSlices; s++) {
            const lo = range.min_ts + s * sliceMs;
            const hi = lo + sliceMs;
            const sliceRaw = rawRows.filter((r) => r.created_ts_ms >= lo && r.created_ts_ms < hi);
            const agg = aggregateRows(sliceRaw, legsByTrade);
            sumMaxRows += agg.length;
            if (agg.length > maxSliceRows) maxSliceRows = agg.length;
            let sStake = 0;
            let sRes = 0;
            for (const a of agg) {
               sStake += a.stake;
               sRes += a.reserved;
            }
            totalStake += sStake;
            totalReserved += sRes;
            const worstGross = estimateWorstCaseGross(agg, 3);
            sumWorstMmColl += Math.max(0, worstGross - sStake);
         }

         const ceilSavedPct = totalReserved > 0 ? ((totalReserved - sumWorstMmColl) / totalReserved) * 100 : 0;
         table.push({
            window: `${sliceMin}m`,
            slices: numSlices,
            avg_rows: Math.round(sumMaxRows / numSlices),
            max_rows: maxSliceRows,
            fits_4096: maxSliceRows <= 4096 ? "YES" : "NO",
            ceiling_mm_usd: `$${Math.round(sumWorstMmColl / USDC_SCALE).toLocaleString()}`,
            ceiling_saved: `${ceilSavedPct.toFixed(2)}%`,
         });
      }
      console.table(table);
   }

   db.close();
}

main();
