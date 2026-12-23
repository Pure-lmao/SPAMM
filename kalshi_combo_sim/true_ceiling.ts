import { DEFAULT_DB_PATH } from "./constants";
import { openDatabase } from "./db";

const USDC_SCALE = 1_000_000;
const db = openDatabase(DEFAULT_DB_PATH);

type SimRow = {
   stake: number;
   reserved: number;
   gross: number;
   legs: Array<{ eventId: number; mkt: number; side: number; player: number; period: number }>;
};

// Simple fast outcome model per event:
//   - For each event, pick a binary home-vs-away winner (0 or 1), a margin (in points/goals), and a total.
//   - Even simpler for pure ML (mkt=0) dominance + basic spread/total evaluation:
//     represent each event as (winner: 0|1|2, marginAbs: number, total: number)
//     and optimize per-event outcomes by coordinate ascent to MAXIMIZE total payout across ALL rows simultaneously.
//   Since this is a REAL valid outcome vector, maxPayout >= trueOptimum is NOT guaranteed (it's a LOWER bound on worst-case payout),
//   which means (1 - (maxPayout - stake)/reserved) is an UPPER bound on the best savings ANY netting algorithm (even MAX_ISLAND_ROWS = infinity) can ever achieve!

function evalLeg(
   leg: { eventId: number; mkt: number; side: number; player: number },
   evState: { winner: number; homeScore: number; awayScore: number; propHigh: boolean },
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

const CANDIDATE_STATES = [
   { winner: 0, homeScore: 130, awayScore: 95, propHigh: true },
   { winner: 0, homeScore: 120, awayScore: 100, propHigh: true },
   { winner: 0, homeScore: 105, awayScore: 100, propHigh: false },
   { winner: 1, homeScore: 95, awayScore: 130, propHigh: true },
   { winner: 1, homeScore: 100, awayScore: 120, propHigh: true },
   { winner: 1, homeScore: 100, awayScore: 105, propHigh: false },
   { winner: 0, homeScore: 3, awayScore: 0, propHigh: true },
   { winner: 1, homeScore: 0, awayScore: 3, propHigh: true },
   { winner: 2, homeScore: 1, awayScore: 1, propHigh: false },
];

for (const mmId of ["mm_main_2", "mm_main_1"]) {
   const rowRecs = db
      .prepare("SELECT trade_id, stake, reserved_profit FROM std_rows WHERE mm_id = ?")
      .all(mmId) as Array<{ trade_id: string; stake: number; reserved_profit: number }>;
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

   const legsByTrade = new Map<string, SimRow["legs"]>();
   const allEventsSet = new Set<number>();
   for (const l of legRecs) {
      let arr = legsByTrade.get(l.trade_id);
      if (!arr) {
         arr = [];
         legsByTrade.set(l.trade_id, arr);
      }
      arr.push({ eventId: l.event_id, mkt: l.mkt, side: l.side, player: l.player, period: l.period });
      allEventsSet.add(l.event_id);
   }

   const rows: SimRow[] = [];
   const eventToRows = new Map<number, number[]>();
   let totalStake = 0;
   let totalReserved = 0;

   for (const r of rowRecs) {
      const legs = legsByTrade.get(r.trade_id);
      if (!legs) continue;
      const idx = rows.length;
      rows.push({ stake: r.stake, reserved: r.reserved_profit, gross: r.stake + r.reserved_profit, legs });
      totalStake += r.stake;
      totalReserved += r.reserved_profit;
      const seen = new Set<number>();
      for (const l of legs) {
         if (!seen.has(l.eventId)) {
            seen.add(l.eventId);
            let arr = eventToRows.get(l.eventId);
            if (!arr) {
               arr = [];
               eventToRows.set(l.eventId, arr);
            }
            arr.push(idx);
         }
      }
   }

   const events = [...allEventsSet];
   const stateMap = new Map<number, (typeof CANDIDATE_STATES)[number]>();
   let bestGross = 0;

   // 5 restarts of coordinate ascent
   for (let restart = 0; restart < 5; restart++) {
      for (const ev of events) {
         const pick = restart === 0 ? CANDIDATE_STATES[0]! : CANDIDATE_STATES[Math.floor(Math.random() * CANDIDATE_STATES.length)]!;
         stateMap.set(ev, pick);
      }

      const rowWins = new Uint8Array(rows.length);
      let curGross = 0;
      for (let i = 0; i < rows.length; i++) {
         const r = rows[i]!;
         let w = true;
         for (const l of r.legs) {
            if (!evalLeg(l, stateMap.get(l.eventId)!)) {
               w = false;
               break;
            }
         }
         if (w) {
            rowWins[i] = 1;
            curGross += r.gross;
         }
      }

      for (let pass = 0; pass < 4; pass++) {
         let improved = false;
         for (const ev of events) {
            const touched = eventToRows.get(ev) ?? [];
            const origState = stateMap.get(ev)!;
            let bestLocalState = origState;
            let bestLocalDelta = 0;

            for (const cand of CANDIDATE_STATES) {
               if (cand === origState) continue;
               stateMap.set(ev, cand);
               let delta = 0;
               for (const ri of touched) {
                  const r = rows[ri]!;
                  let w = true;
                  for (const l of r.legs) {
                     if (!evalLeg(l, stateMap.get(l.eventId)!)) {
                        w = false;
                        break;
                     }
                  }
                  const wasWin = rowWins[ri] === 1;
                  if (w && !wasWin) delta += r.gross;
                  else if (!w && wasWin) delta -= r.gross;
               }
               if (delta > bestLocalDelta) {
                  bestLocalDelta = delta;
                  bestLocalState = cand;
               }
            }

            if (bestLocalDelta > 0) {
               stateMap.set(ev, bestLocalState);
               for (const ri of touched) {
                  const r = rows[ri]!;
                  let w = true;
                  for (const l of r.legs) {
                     if (!evalLeg(l, stateMap.get(l.eventId)!)) {
                        w = false;
                        break;
                     }
                  }
                  rowWins[ri] = w ? 1 : 0;
               }
               curGross += bestLocalDelta;
               improved = true;
            } else {
               stateMap.set(ev, origState);
            }
         }
         if (!improved) break;
      }

      if (curGross > bestGross) {
         bestGross = curGross;
      }
   }

   const minPossibleMmCollateral = Math.max(0, bestGross - totalStake);
   const maxPossibleSavingsPct = ((totalReserved - minPossibleMmCollateral) / totalReserved) * 100;
   console.log(`\n=== ${mmId} (MAX_ISLAND_ROWS = infinity bound) ===`);
   console.log({
      naive_mm_usd: Math.round(totalReserved / USDC_SCALE),
      found_real_outcome_mm_loss_usd: Math.round(minPossibleMmCollateral / USDC_SCALE),
      max_theoretical_savings_pct: `${maxPossibleSavingsPct.toFixed(2)}%`,
      note: "Upper bound on savings — true optimum could be even LOWER than this, never higher!",
   });
}

db.close();
