import { DEFAULT_DB_PATH } from "./constants";
import { openDatabase } from "./db";

const USDC_SCALE = 1_000_000;
const db = openDatabase(DEFAULT_DB_PATH);

// Focus on mm_main_1 (largest mixed book) and mm_main_2 (combo-only)
for (const mmId of ["mm_main_1", "mm_main_2"]) {
   console.log(`\n==================== ${mmId} ====================`);

   // 1. Breakdown of naive liability by sport & leg market type (single vs combo, has prop?)
   const rows = db
      .prepare(
         `SELECT r.trade_id, r.is_combo, r.stake, r.reserved_profit, r.leg_count, r.odds_scaled
          FROM std_rows r
          WHERE r.mm_id = ?`,
      )
      .all(mmId) as Array<{
         trade_id: string;
         is_combo: number;
         stake: number;
         reserved_profit: number;
         leg_count: number;
         odds_scaled: number;
      }>;

   const legs = db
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

   const legsByTrade = new Map<string, typeof legs>();
   for (const l of legs) {
      let arr = legsByTrade.get(l.trade_id);
      if (!arr) {
         arr = [];
         legsByTrade.set(l.trade_id, arr);
      }
      arr.push(l);
   }

   let totalRes = 0;
   let singleRes = 0;
   let comboRes = 0;
   let comboWithPropRes = 0;
   let comboNoPropRes = 0;
   let comboSameGameRes = 0; // any event appears >=2 times in same combo
   let comboHighOddsRes = 0; // odds >= 20x
   let comboMidOddsRes = 0;  // 3x..20x
   let comboLowOddsRes = 0;  // < 3x

   // Per-event liability concentration (sum of reserved_profit of all rows touching that event)
   const eventLiability = new Map<number, number>();
   const eventRowCount = new Map<number, number>();
   const marketKeyLiability = new Map<string, { s0: number; s1: number; s2: number; total: number }>();

   for (const r of rows) {
      const rLegs = legsByTrade.get(r.trade_id) ?? [];
      totalRes += r.reserved_profit;

      if (r.is_combo === 0) {
         singleRes += r.reserved_profit;
         const l = rLegs[0];
         if (l && l.player === 0 && (l.mkt === 0 || (l.mkt >= 100 && l.mkt <= 299) || (l.mkt >= 1000 && l.mkt <= 1999))) {
            const mk = `${l.event_id}:${l.period}:${l.mkt}`;
            let entry = marketKeyLiability.get(mk);
            if (!entry) {
               entry = { s0: 0, s1: 0, s2: 0, total: 0 };
               marketKeyLiability.set(mk, entry);
            }
            const gross = r.stake + r.reserved_profit;
            if (l.side === 0) entry.s0 += gross;
            else if (l.side === 1) entry.s1 += gross;
            else entry.s2 += gross;
            entry.total += r.reserved_profit;
         }
      } else {
         comboRes += r.reserved_profit;
         const hasProp = rLegs.some((l) => l.player > 0);
         if (hasProp) comboWithPropRes += r.reserved_profit;
         else comboNoPropRes += r.reserved_profit;

         const evSet = new Set(rLegs.map((l) => l.event_id));
         if (evSet.size < rLegs.length) comboSameGameRes += r.reserved_profit;

         const decOdds = r.odds_scaled / 10_000;
         if (decOdds >= 20) comboHighOddsRes += r.reserved_profit;
         else if (decOdds >= 3) comboMidOddsRes += r.reserved_profit;
         else comboLowOddsRes += r.reserved_profit;
      }

      const seenEv = new Set<number>();
      for (const l of rLegs) {
         if (!seenEv.has(l.event_id)) {
            seenEv.add(l.event_id);
            eventLiability.set(l.event_id, (eventLiability.get(l.event_id) ?? 0) + r.reserved_profit);
            eventRowCount.set(l.event_id, (eventRowCount.get(l.event_id) ?? 0) + 1);
         }
      }
   }

   const pct = (x: number) => (totalRes > 0 ? `${((x / totalRes) * 100).toFixed(1)}%` : "0%");
   const pctCombo = (x: number) => (comboRes > 0 ? `${((x / comboRes) * 100).toFixed(1)}%` : "0%");

   console.log({
      total_naive_usd: Math.round(totalRes / USDC_SCALE),
      singles_usd: `${Math.round(singleRes / USDC_SCALE)} (${pct(singleRes)})`,
      combos_usd: `${Math.round(comboRes / USDC_SCALE)} (${pct(comboRes)})`,
      combos_with_player_prop: `${Math.round(comboWithPropRes / USDC_SCALE)} (${pctCombo(comboWithPropRes)} of combos)`,
      combos_no_player_prop: `${Math.round(comboNoPropRes / USDC_SCALE)} (${pctCombo(comboNoPropRes)} of combos)`,
      combos_with_sgp_legs: `${Math.round(comboSameGameRes / USDC_SCALE)} (${pctCombo(comboSameGameRes)} of combos)`,
      combos_odds_lt_3x: pctCombo(comboLowOddsRes),
      combos_odds_3x_to_20x: pctCombo(comboMidOddsRes),
      combos_odds_ge_20x: pctCombo(comboHighOddsRes),
   });

   // Connected component sizing (by shared ticket_type_hash -> unique rows -> shared event_id)
   const topEventsByRows = [...eventRowCount.entries()]
      .sort((a, b) => b[1] - a[1])
      .slice(0, 8)
      .map(([evId, cnt]) => ({
         event_id: evId,
         rows: cnt,
         liability_usd: Math.round((eventLiability.get(evId) ?? 0) / USDC_SCALE),
         share_of_total: pct(eventLiability.get(evId) ?? 0),
      }));
   console.log("Top 8 most-touched events (fills touching event):");
   console.table(topEventsByRows);

   // Combo leg count distribution by liability
   const buckets = new Map<string, number>();
   for (const r of rows) {
      if (r.is_combo === 0) continue;
      const b = r.leg_count === 2 ? "2" : r.leg_count <= 5 ? "3-5" : r.leg_count <= 10 ? "6-10" : r.leg_count <= 20 ? "11-20" : "21-40";
      buckets.set(b, (buckets.get(b) ?? 0) + r.reserved_profit);
   }
   console.log("Combo naive liability by leg count:");
   console.table(
      ["2", "3-5", "6-10", "11-20", "21-40"].map((b) => ({
         legs: b,
         usd: Math.round((buckets.get(b) ?? 0) / USDC_SCALE),
         pct_of_combos: pctCombo(buckets.get(b) ?? 0),
      })),
   );

   // Measure pure theoretical ceiling on SINGLE markets (binary max(side0, side1))
   if (mmId === "mm_main_1") {
      let sNaive = 0;
      let sNettedGross = 0;
      let sImbalanceSum = 0;
      let sTotalGross = 0;
      for (const m of marketKeyLiability.values()) {
         sNaive += m.total;
         const totG = m.s0 + m.s1 + m.s2;
         const maxG = Math.max(m.s0, m.s1, m.s2);
         sNettedGross += maxG;
         sTotalGross += totG;
         sImbalanceSum += Math.abs(m.s0 - m.s1);
      }
      console.log("Single ML/spread/total market balance (side0 vs side1):");
      console.log({
         gross_total_usd: Math.round(sTotalGross / USDC_SCALE),
         gross_max_side_usd: Math.round(sNettedGross / USDC_SCALE),
         gross_cancel_pct: `${(((sTotalGross - sNettedGross) / sTotalGross) * 100).toFixed(1)}%`,
      });
   }
}

// Also check how many combos are ALL-YES favorites (e.g. same popular side across many combos!)
console.log("\n=== Top 10 most common combo legs across ALL standardized combos ===");
console.table(
   db
      .prepare(
         `SELECT e.event_key, l.mkt, l.side, COUNT(*) AS combo_fills,
                 ROUND(SUM(r.reserved_profit) / 1000000.0, 0) AS liability_usd
          FROM std_row_legs l
          JOIN std_rows r ON r.trade_id = l.trade_id
          JOIN std_events e ON e.event_id = l.event_id
          WHERE r.is_combo = 1
          GROUP BY l.event_id, l.mkt, l.side
          ORDER BY liability_usd DESC
          LIMIT 10`,
      )
      .all(),
);

db.close();
