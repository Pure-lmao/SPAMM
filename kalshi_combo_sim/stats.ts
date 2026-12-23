import { DEFAULT_DB_PATH } from "./constants";
import { openDatabase } from "./db";

const dbPath = process.argv[2] ?? DEFAULT_DB_PATH;
const db = openDatabase(dbPath);

const counts = db
   .prepare(
      `SELECT
         (SELECT COUNT(*) FROM ingest_runs) AS runs,
         (SELECT COUNT(*) FROM trades) AS trades,
         (SELECT COUNT(*) FROM trades WHERE is_combo = 1) AS combo_trades,
         (SELECT COUNT(*) FROM combos) AS combos,
         (SELECT COUNT(*) FROM combo_legs) AS combo_legs,
         (SELECT COUNT(*) FROM markets) AS markets,
         (SELECT COUNT(*) FROM events) AS events`,
   )
   .get() as Record<string, number>;

console.log("=== Database Summary ===");
console.log(counts);

const tradeRange = db
   .prepare(
      `SELECT MIN(created_time) AS earliest, MAX(created_time) AS latest FROM trades`,
   )
   .get();
console.log("\n=== Trade Time Range ===");
console.log(tradeRange);

const missingLinks = db
   .prepare(
      `SELECT
         (SELECT COUNT(DISTINCT t.ticker) FROM trades t LEFT JOIN combos c ON c.ticker = t.ticker WHERE t.is_combo = 1 AND c.ticker IS NULL) AS missing_combos,
         (SELECT COUNT(DISTINCT t.ticker) FROM trades t LEFT JOIN markets m ON m.ticker = t.ticker WHERE t.is_combo = 0 AND m.ticker IS NULL) AS missing_non_combo_markets,
         (SELECT COUNT(DISTINCT l.market_ticker) FROM combo_legs l LEFT JOIN markets m ON m.ticker = l.market_ticker WHERE m.ticker IS NULL) AS missing_leg_markets,
         (SELECT COUNT(DISTINCT l.event_ticker) FROM combo_legs l LEFT JOIN events e ON e.event_ticker = l.event_ticker WHERE e.event_ticker IS NULL) AS missing_leg_events,
         (SELECT COUNT(DISTINCT m.event_ticker) FROM markets m LEFT JOIN events e ON e.event_ticker = m.event_ticker WHERE e.event_ticker IS NULL) AS missing_market_events`,
   )
   .get();
console.log("\n=== Unresolved Links ===");
console.log(missingLinks);

const byLegs = db
   .prepare(
      `SELECT leg_count, COUNT(*) AS combo_count
       FROM combos
       GROUP BY leg_count
       ORDER BY leg_count`,
   )
   .all();
console.log("\n=== Combos by Leg Count ===");
console.log(byLegs);

const byCategory = db
   .prepare(
      `SELECT COALESCE(e.category, '(unknown)') AS category, COUNT(*) AS leg_refs
       FROM combo_legs l
       LEFT JOIN events e ON e.event_ticker = l.event_ticker
       GROUP BY category
       ORDER BY leg_refs DESC
       LIMIT 10`,
   )
   .all();
console.log("\n=== Top Leg Event Categories ===");
console.log(byCategory);

const sampleCombos = db
   .prepare(
      `SELECT c.ticker, c.leg_count, c.mve_collection_ticker, COUNT(t.trade_id) AS trade_count
       FROM combos c
       JOIN trades t ON t.ticker = c.ticker
       GROUP BY c.ticker
       ORDER BY trade_count DESC
       LIMIT 2`,
   )
   .all() as Array<{ ticker: string; leg_count: number; mve_collection_ticker: string; trade_count: number }>;

console.log("\n=== Sample Enriched Combos ===");
for (const combo of sampleCombos) {
   console.log(`\n${combo.ticker} (${combo.leg_count} legs, ${combo.trade_count} trades, collection=${combo.mve_collection_ticker})`);
   const legs = db
      .prepare(
         `SELECT l.leg_index, l.side, l.event_ticker, e.title AS event_title, e.mutually_exclusive,
                 l.market_ticker, m.yes_sub_title, m.title AS market_title, m.status
          FROM combo_legs l
          LEFT JOIN events e ON e.event_ticker = l.event_ticker
          LEFT JOIN markets m ON m.ticker = l.market_ticker
          WHERE l.combo_ticker = ?
          ORDER BY l.leg_index`,
      )
      .all(combo.ticker);
   console.log(legs);
}

db.close();
