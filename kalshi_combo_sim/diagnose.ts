import { DEFAULT_DB_PATH } from "./constants";
import { openDatabase } from "./db";

const db = openDatabase(DEFAULT_DB_PATH);

console.log("=== Combo allowed_leg_misses ===");
console.table(
   db
      .prepare(
         `SELECT COALESCE(allowed_leg_misses, -1) AS misses, COUNT(*) AS combos
          FROM combos GROUP BY misses ORDER BY misses`,
      )
      .all(),
);

console.log("\n=== Combo leg_count buckets ===");
console.table(
   db
      .prepare(
         `SELECT
            CASE
               WHEN leg_count <= 2 THEN '2'
               WHEN leg_count <= 5 THEN '3-5'
               WHEN leg_count <= 10 THEN '6-10'
               WHEN leg_count <= 16 THEN '11-16'
               WHEN leg_count <= 20 THEN '17-20'
               WHEN leg_count <= 32 THEN '21-32'
               ELSE '33+'
            END AS bucket,
            COUNT(*) AS combos,
            SUM((SELECT COUNT(*) FROM trades t WHERE t.ticker = c.ticker)) AS trades
          FROM combos c
          GROUP BY bucket
          ORDER BY MIN(leg_count)`,
      )
      .all(),
);

console.log("\n=== Combo taker_side / taker_outcome_side ===");
console.table(
   db
      .prepare(
         `SELECT taker_side, taker_outcome_side, COUNT(*) AS trades,
                 ROUND(SUM(CAST(count_fp AS REAL)), 1) AS contracts
          FROM trades WHERE is_combo = 1
          GROUP BY taker_side, taker_outcome_side`,
      )
      .all(),
);

console.log("\n=== Single taker_side / taker_outcome_side ===");
console.table(
   db
      .prepare(
         `SELECT taker_side, taker_outcome_side, COUNT(*) AS trades,
                 ROUND(SUM(CAST(count_fp AS REAL)), 1) AS contracts
          FROM trades WHERE is_combo = 0
          GROUP BY taker_side, taker_outcome_side`,
      )
      .all(),
);

console.log("\n=== Leg event categories ===");
console.table(
   db
      .prepare(
         `SELECT COALESCE(e.category, '(null)') AS category,
                 COUNT(*) AS leg_refs,
                 COUNT(DISTINCT e.event_ticker) AS events
          FROM combo_legs l
          LEFT JOIN events e ON e.event_ticker = l.event_ticker
          GROUP BY category
          ORDER BY leg_refs DESC`,
      )
      .all(),
);

console.log("\n=== Top 25 Sports series_ticker (in combos) ===");
console.table(
   db
      .prepare(
         `SELECT e.series_ticker,
                 COUNT(DISTINCT l.combo_ticker) AS combos,
                 COUNT(DISTINCT e.event_ticker) AS events,
                 COUNT(*) AS leg_refs
          FROM combo_legs l
          JOIN events e ON e.event_ticker = l.event_ticker
          WHERE e.category = 'Sports'
          GROUP BY e.series_ticker
          ORDER BY leg_refs DESC
          LIMIT 25`,
      )
      .all(),
);

console.log("\n=== Top 20 Sports series_ticker (in singles) ===");
console.table(
   db
      .prepare(
         `SELECT e.series_ticker,
                 COUNT(*) AS trades,
                 ROUND(SUM(CAST(t.count_fp AS REAL)), 1) AS contracts
          FROM trades t
          JOIN markets m ON m.ticker = t.ticker
          JOIN events e ON e.event_ticker = m.event_ticker
          WHERE t.is_combo = 0 AND e.category = 'Sports'
          GROUP BY e.series_ticker
          ORDER BY trades DESC
          LIMIT 20`,
      )
      .all(),
);

db.close();
