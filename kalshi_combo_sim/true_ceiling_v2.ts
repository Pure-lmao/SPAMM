import { DEFAULT_DB_PATH } from "./constants";
import { openDatabase } from "./db";

const USDC_SCALE = 1_000_000;
const db = openDatabase(DEFAULT_DB_PATH);

type Leg = { eventId: number; mkt: number; side: number; player: number; period: number };
type SimRow = { stake: number; reserved: number; gross: number; legs: Leg[] };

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

function evalLeg(leg: Leg, s: (typeof CANDIDATE_STATES)[number]): boolean {
   const h = s.homeScore;
   const a = s.awayScore;
   if (leg.player > 0) return leg.side === 0 ? s.propHigh : !s.propHigh;
   if (leg.mkt === 0) return h !== a && ((h > a && leg.side === 0) || (a > h && leg.side === 1));
   if (leg.mkt === 1) return leg.side === (h > a ? 0 : a > h ? 1 : 2);
   if (leg.mkt === 5) return leg.side === 0 ? a >= h : leg.side === 1 ? h >= a : h !== a;
   if (leg.mkt >= 100 && leg.mkt <= 299) {
      const diffH = 2 * (h - a) + (leg.mkt - 200);
      return leg.side === 0 ? diffH > 0 : diffH < 0;
   }
   if (leg.mkt >= 1000 && leg.mkt <= 1999) {
      const diffH = 2 * (h + a) - (leg.mkt - 1000);
      return leg.side === 0 ? diffH > 0 : diffH < 0;
   }
   return false;
}

for (const mmId of ["mm_small_4", "mm_mid_3", "mm_big_2", "mm_main_2", "mm_main_1"]) {
   const rowRecs = db
      .prepare("SELECT trade_id, kind, stake, reserved_profit FROM std_rows WHERE mm_id = ?")
      .all(mmId) as Array<{ trade_id: string; kind: number; stake: number; reserved_profit: number }>;
   const legRecs = db
      .prepare(
         `SELECT l.trade_id, l.event_id, l.mkt, l.side, l.player, l.period
          FROM std_row_legs l JOIN std_rows r ON r.trade_id = l.trade_id
          WHERE r.mm_id = ?`,
      )
      .all(mmId) as Array<{
         trade_id: string;
         event_id: number;
         mkt: number;
         side: number;
         player: number;
         period: number;
      }>;

   const legsByTrade = new Map<string, Leg[]>();
   for (const l of legRecs) {
      let arr = legsByTrade.get(l.trade_id);
      if (!arr) {
         arr = [];
         legsByTrade.set(l.trade_id, arr);
      }
      arr.push({ eventId: l.event_id, mkt: l.mkt, side: l.side, player: l.player, period: l.period });
   }

   // Aggregate identical tickets just like export_portfolios
   const agg = new Map<string, SimRow>();
   let totalStake = 0;
   let totalReserved = 0;
   for (const r of rowRecs) {
      const legs = legsByTrade.get(r.trade_id);
      if (!legs) continue;
      totalStake += r.stake;
      totalReserved += r.reserved_profit;
      const key = `${r.kind}|${legs
         .map((l) => `${l.eventId},${l.player},${l.mkt},${l.period},${l.side}`)
         .sort()
         .join(";")}`;
      const ex = agg.get(key);
      if (ex) {
         ex.stake += r.stake;
         ex.reserved += r.reserved_profit;
         ex.gross += r.stake + r.reserved_profit;
      } else {
         agg.set(key, { stake: r.stake, reserved: r.reserved_profit, gross: r.stake + r.reserved_profit, legs });
      }
   }

   const rows = [...agg.values()].sort((a, b) => b.gross - a.gross);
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

   // Build per-event "chalk" state (maximizing total gross payout of rows whose leg on this event wins)
   const chalkState = new Map<number, (typeof CANDIDATE_STATES)[number]>();
   for (const ev of events) {
      const touched = eventToRows.get(ev)!;
      let bestS = CANDIDATE_STATES[0]!;
      let bestScore = -1;
      for (const cand of CANDIDATE_STATES) {
         let sc = 0;
         for (const ri of touched) {
            let ok = true;
            for (const l of rows[ri]!.legs) {
               if (l.eventId === ev && !evalLeg(l, cand)) {
                  ok = false;
                  break;
               }
            }
            if (ok) sc += rows[ri]!.gross;
         }
         if (sc > bestScore) {
            bestScore = sc;
            bestS = cand;
         }
      }
      chalkState.set(ev, bestS);
   }

   const runAscent = (initMap: Map<number, (typeof CANDIDATE_STATES)[number]>): number => {
      const stateMap = new Map(initMap);
      const rowWins = new Uint8Array(rows.length);
      let curGross = 0;
      for (let i = 0; i < rows.length; i++) {
         let w = true;
         for (const l of rows[i]!.legs) {
            if (!evalLeg(l, stateMap.get(l.eventId)!)) {
               w = false;
               break;
            }
         }
         if (w) {
            rowWins[i] = 1;
            curGross += rows[i]!.gross;
         }
      }
      for (let pass = 0; pass < 5; pass++) {
         let improved = false;
         for (const ev of events) {
            const touched = eventToRows.get(ev)!;
            const orig = stateMap.get(ev)!;
            let bestS = orig;
            let bestD = 0;
            for (const cand of CANDIDATE_STATES) {
               if (cand === orig) continue;
               stateMap.set(ev, cand);
               let d = 0;
               for (const ri of touched) {
                  let w = true;
                  for (const l of rows[ri]!.legs) {
                     if (!evalLeg(l, stateMap.get(l.eventId)!)) {
                        w = false;
                        break;
                     }
                  }
                  const was = rowWins[ri] === 1;
                  if (w && !was) d += rows[ri]!.gross;
                  else if (!w && was) d -= rows[ri]!.gross;
               }
               if (d > bestD) {
                  bestD = d;
                  bestS = cand;
               }
            }
            if (bestD > 0) {
               stateMap.set(ev, bestS);
               for (const ri of touched) {
                  let w = true;
                  for (const l of rows[ri]!.legs) {
                     if (!evalLeg(l, stateMap.get(l.eventId)!)) {
                        w = false;
                        break;
                     }
                  }
                  rowWins[ri] = w ? 1 : 0;
               }
               curGross += bestD;
               improved = true;
            } else {
               stateMap.set(ev, orig);
            }
         }
         if (!improved) break;
      }
      return curGross;
   };

   // Trial 0: pure chalk initialization + ascent
   let bestGross = runAscent(chalkState);

   // Trials 1..20: seed from each of the top 20 largest rows (force all its legs to win, rest = chalk) + ascent!
   for (let k = 0; k < Math.min(20, rows.length); k++) {
      const seedMap = new Map(chalkState);
      const r = rows[k]!;
      for (const l of r.legs) {
         // Pick a candidate state that makes all legs of `r` on `l.eventId` win
         for (const cand of CANDIDATE_STATES) {
            let ok = true;
            for (const l2 of r.legs) {
               if (l2.eventId === l.eventId && !evalLeg(l2, cand)) {
                  ok = false;
                  break;
               }
            }
            if (ok) {
               seedMap.set(l.eventId, cand);
               break;
            }
         }
      }
      const g = runAscent(seedMap);
      if (g > bestGross) bestGross = g;
   }

   const minMm = Math.max(0, bestGross - totalStake);
   const maxSav = ((totalReserved - minMm) / totalReserved) * 100;
   console.log(
      `${mmId.padEnd(10)} rows=${String(rows.length).padEnd(6)} naive=$${Math.round(totalReserved / USDC_SCALE)
         .toLocaleString()
         .padEnd(11)} real_worst_mm>=$${Math.round(minMm / USDC_SCALE)
         .toLocaleString()
         .padEnd(11)} TRUE_CEILING<=${maxSav.toFixed(2)}%`,
   );
}

db.close();
