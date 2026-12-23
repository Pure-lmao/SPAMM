import { DEFAULT_DB_PATH } from "./constants";
import { openDatabase } from "./db";

const USDC_SCALE = 1_000_000;

type StdRow = {
   trade_id: string;
   mm_id: string;
   is_combo: number;
   ticker: string;
   stake: number;
   reserved_profit: number;
   event_id: number;
   player: number;
   mkt: number;
   period: number;
   side: number;
};

type KalshiCrResult = {
   mm_id: string;
   naive_mm_usd: number;
   kalshi_cr_usd: number;
   kalshi_saved_usd: number;
   kalshi_saved_pct: number;
   singles_naive_usd: number;
   singles_kalshi_cr_usd: number;
   combos_naive_usd: number;
   combos_kalshi_cr_usd: number;
};

function computeMmKalshiCr(rows: readonly StdRow[]): KalshiCrResult {
   let naiveTotal = 0;
   let singlesNaive = 0;
   let combosNaive = 0;

   // Group 1: Mutually exclusive GAME events (mkt 0 = 2-way ML, mkt 1 = 3-way 1X2, mkt 5 = 3-way DC)
   const meEvents = new Map<string, { payouts: [number, number, number]; stake: number }>();

   // Group 2: Non-MECE single binary markets (spread, total, prop) — nets only YES vs NO on the exact same market
   const binMarkets = new Map<string, { payouts: [number, number]; stake: number }>();

   // Group 3: Combos (KXMVE*) — each combo ticker is its own independent binary market (no cross-combo netting)
   const comboMarkets = new Map<string, { payoutYes: number; stake: number }>();

   for (const r of rows) {
      const gross = r.stake + r.reserved_profit;
      naiveTotal += r.reserved_profit;

      if (r.is_combo === 1) {
         combosNaive += r.reserved_profit;
         let entry = comboMarkets.get(r.ticker);
         if (!entry) {
            entry = { payoutYes: 0, stake: 0 };
            comboMarkets.set(r.ticker, entry);
         }
         entry.payoutYes += gross;
         entry.stake += r.stake;
         continue;
      }

      singlesNaive += r.reserved_profit;

      if (r.mkt === 0 || r.mkt === 1 || r.mkt === 5) {
         const key = `${r.event_id}:${r.period}`;
         let entry = meEvents.get(key);
         if (!entry) {
            entry = { payouts: [0, 0, 0], stake: 0 };
            meEvents.set(key, entry);
         }
         if (r.mkt === 0 || r.mkt === 1) {
            if (r.side >= 0 && r.side <= 2) {
               entry.payouts[r.side]! += gross;
            }
         } else {
            // Double chance (mkt = 5): pays on the two outcomes != side
            for (let k = 0; k < 3; k++) {
               if (k !== r.side) {
                  entry.payouts[k]! += gross;
               }
            }
         }
         entry.stake += r.stake;
      } else {
         const key = `${r.event_id}:${r.period}:${r.player}:${r.mkt}`;
         let entry = binMarkets.get(key);
         if (!entry) {
            entry = { payouts: [0, 0], stake: 0 };
            binMarkets.set(key, entry);
         }
         const idx = r.side === 0 ? 0 : 1;
         entry.payouts[idx]! += gross;
         entry.stake += r.stake;
      }
   }

   let singlesCr = 0;
   for (const e of meEvents.values()) {
      const worst = Math.max(e.payouts[0], e.payouts[1], e.payouts[2]);
      singlesCr += Math.max(0, worst - e.stake);
   }
   for (const m of binMarkets.values()) {
      const worst = Math.max(m.payouts[0], m.payouts[1]);
      singlesCr += Math.max(0, worst - m.stake);
   }

   let combosCr = 0;
   for (const c of comboMarkets.values()) {
      combosCr += Math.max(0, c.payoutYes - c.stake);
   }

   const kalshiCr = singlesCr + combosCr;
   const saved = Math.max(0, naiveTotal - kalshiCr);

   return {
      mm_id: rows[0]?.mm_id ?? "",
      naive_mm_usd: naiveTotal / USDC_SCALE,
      kalshi_cr_usd: kalshiCr / USDC_SCALE,
      kalshi_saved_usd: saved / USDC_SCALE,
      kalshi_saved_pct: naiveTotal > 0 ? (saved / naiveTotal) * 100 : 0,
      singles_naive_usd: singlesNaive / USDC_SCALE,
      singles_kalshi_cr_usd: singlesCr / USDC_SCALE,
      combos_naive_usd: combosNaive / USDC_SCALE,
      combos_kalshi_cr_usd: combosCr / USDC_SCALE,
   };
}

function main(): void {
   const dbPath = process.argv[2] ?? DEFAULT_DB_PATH;
   const db = openDatabase(dbPath);

   const mmIds = (
      db.prepare("SELECT mm_id FROM market_makers ORDER BY combo_weight DESC, single_weight DESC").all() as Array<{
         mm_id: string;
      }>
   ).map((r) => r.mm_id);

   const stmt = db.prepare(
      `SELECT r.trade_id, r.mm_id, r.is_combo, r.ticker, r.stake, r.reserved_profit,
              l.event_id, l.player, l.mkt, l.period, l.side
       FROM std_rows r
       JOIN std_row_legs l ON l.trade_id = r.trade_id AND l.leg_index = 0
       WHERE r.mm_id = ?`,
   );

   const results: KalshiCrResult[] = [];
   let totalNaive = 0;
   let totalCr = 0;
   let totalSinglesNaive = 0;
   let totalSinglesCr = 0;
   let totalCombosNaive = 0;

   for (const mmId of mmIds) {
      const rows = stmt.all(mmId) as StdRow[];
      if (rows.length === 0) {
         continue;
      }
      const res = computeMmKalshiCr(rows);
      results.push(res);
      totalNaive += res.naive_mm_usd;
      totalCr += res.kalshi_cr_usd;
      totalSinglesNaive += res.singles_naive_usd;
      totalSinglesCr += res.singles_kalshi_cr_usd;
      totalCombosNaive += res.combos_naive_usd;
   }

   console.log("=== Kalshi Collateral Return Simulation ===");
   console.table(
      results.map((r) => ({
         mm_id: r.mm_id,
         naive_usd: Math.round(r.naive_mm_usd),
         kalshi_cr_usd: Math.round(r.kalshi_cr_usd),
         kalshi_saved_usd: Math.round(r.kalshi_saved_usd),
         kalshi_saved_pct: `${r.kalshi_saved_pct.toFixed(2)}%`,
         singles_naive: Math.round(r.singles_naive_usd),
         singles_cr: Math.round(r.singles_kalshi_cr_usd),
         combos_cr: Math.round(r.combos_kalshi_cr_usd),
      })),
   );

   console.log("\n=== Totals ===");
   console.log({
      total_naive_usd: Math.round(totalNaive),
      total_kalshi_cr_usd: Math.round(totalCr),
      total_kalshi_saved_usd: Math.round(totalNaive - totalCr),
      total_kalshi_saved_pct: `${(((totalNaive - totalCr) / totalNaive) * 100).toFixed(2)}%`,
      singles_naive_usd: Math.round(totalSinglesNaive),
      singles_kalshi_cr_usd: Math.round(totalSinglesCr),
      singles_kalshi_saved_pct: `${(((totalSinglesNaive - totalSinglesCr) / totalSinglesNaive) * 100).toFixed(2)}%`,
      combos_naive_usd: Math.round(totalCombosNaive),
      combos_kalshi_cr_usd: Math.round(totalCombosNaive),
   });

   db.close();
}

main();
