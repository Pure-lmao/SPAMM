import { DEFAULT_DB_PATH } from "./constants";
import { openDatabase } from "./db";
import type { Database } from "bun:sqlite";

type MmProfile = {
   mmId: string;
   label: string;
   role: "main_combo_and_single" | "main_combo_only" | "other_big" | "other_mid" | "other_small";
   comboWeight: number;
   singleWeight: number;
};

type CliOptions = {
   dbPath: string;
   seed: number;
   extraBig: number;
   extraMid: number;
   extraSmall: number;
   dryRun: boolean;
};

const ASSIGNMENT_SCHEMA_SQL = `
CREATE TABLE IF NOT EXISTS market_makers (
   mm_id TEXT PRIMARY KEY,
   label TEXT NOT NULL,
   role TEXT NOT NULL,
   combo_weight REAL NOT NULL,
   single_weight REAL NOT NULL,
   seed INTEGER NOT NULL,
   assigned_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS trade_mm_assignments (
   trade_id TEXT PRIMARY KEY,
   mm_id TEXT NOT NULL,
   FOREIGN KEY (trade_id) REFERENCES trades(trade_id),
   FOREIGN KEY (mm_id) REFERENCES market_makers(mm_id)
);

CREATE INDEX IF NOT EXISTS idx_trade_mm_mm_id ON trade_mm_assignments (mm_id);
`;

function mulberry32(seed: number): () => number {
   let a = seed >>> 0;
   return () => {
      a = (a + 0x6d2b79f5) >>> 0;
      let t = Math.imul(a ^ (a >>> 15), 1 | a);
      t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
      return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
   };
}

function parseArgs(argv: readonly string[]): CliOptions {
   let dbPath = DEFAULT_DB_PATH;
   let seed = 42;
   let extraBig = 2;
   let extraMid = 3;
   let extraSmall = 4;
   let dryRun = false;

   for (let i = 0; i < argv.length; i++) {
      const arg = argv[i];
      const next = argv[i + 1];
      if (arg === "--db" && next) {
         dbPath = next;
         i++;
      } else if (arg === "--seed" && next) {
         seed = Number(next);
         i++;
      } else if (arg === "--big" && next) {
         extraBig = Number(next);
         i++;
      } else if (arg === "--mid" && next) {
         extraMid = Number(next);
         i++;
      } else if (arg === "--small" && next) {
         extraSmall = Number(next);
         i++;
      } else if (arg === "--dry-run") {
         dryRun = true;
      }
   }

   return { dbPath, seed, extraBig, extraMid, extraSmall, dryRun };
}

function randRange(rng: () => number, min: number, max: number): number {
   return min + rng() * (max - min);
}

function buildMmProfiles(opts: CliOptions, rng: () => number): MmProfile[] {
   const profiles: MmProfile[] = [
      {
         mmId: "mm_main_1",
         label: "Main Combo & Singles MM",
         role: "main_combo_and_single",
         comboWeight: 0.38,
         singleWeight: 0.28,
      },
      {
         mmId: "mm_main_2",
         label: "Main Combo-Only MM",
         role: "main_combo_only",
         comboWeight: 0.34,
         singleWeight: 0.0,
      },
   ];

   const extras: MmProfile[] = [];
   for (let i = 1; i <= opts.extraBig; i++) {
      extras.push({
         mmId: `mm_big_${i}`,
         label: `Large Filler ${i}`,
         role: "other_big",
         comboWeight: randRange(rng, 0.06, 0.14),
         singleWeight: randRange(rng, 0.18, 0.34),
      });
   }
   for (let i = 1; i <= opts.extraMid; i++) {
      extras.push({
         mmId: `mm_mid_${i}`,
         label: `Medium Filler ${i}`,
         role: "other_mid",
         comboWeight: randRange(rng, 0.02, 0.055),
         singleWeight: randRange(rng, 0.05, 0.14),
      });
   }
   for (let i = 1; i <= opts.extraSmall; i++) {
      extras.push({
         mmId: `mm_small_${i}`,
         label: `Small Filler ${i}`,
         role: "other_small",
         comboWeight: randRange(rng, 0.003, 0.018),
         singleWeight: randRange(rng, 0.005, 0.04),
      });
   }

   normalizeRemainingWeights(extras, "comboWeight", 1 - 0.38 - 0.34);
   normalizeRemainingWeights(extras, "singleWeight", 1 - 0.28);

   return [...profiles, ...extras];
}

function normalizeRemainingWeights(
   profiles: MmProfile[],
   field: "comboWeight" | "singleWeight",
   targetSum: number,
): void {
   const currentSum = profiles.reduce((acc, p) => acc + p[field], 0);
   if (currentSum <= 0 || targetSum <= 0) {
      return;
   }
   for (const p of profiles) {
      p[field] = (p[field] / currentSum) * targetSum;
   }
}

function buildCdf(profiles: readonly MmProfile[], field: "comboWeight" | "singleWeight"): Array<{
   mmId: string;
   cum: number;
}> {
   const active = profiles.filter((p) => p[field] > 0);
   const total = active.reduce((acc, p) => acc + p[field], 0);
   let cum = 0;
   return active.map((p, idx) => {
      cum += p[field] / total;
      return { mmId: p.mmId, cum: idx === active.length - 1 ? 1 : cum };
   });
}

function sampleMm(cdf: readonly { mmId: string; cum: number }[], r: number): string {
   for (let i = 0; i < cdf.length; i++) {
      if (r <= cdf[i]!.cum) {
         return cdf[i]!.mmId;
      }
   }
   return cdf[cdf.length - 1]!.mmId;
}

function printSummary(db: Database): void {
   const rows = db
      .prepare(
         `SELECT
            m.mm_id,
            m.role,
            ROUND(m.combo_weight * 100, 2) AS target_combo_pct,
            ROUND(m.single_weight * 100, 2) AS target_single_pct,
            SUM(CASE WHEN t.is_combo = 1 THEN 1 ELSE 0 END) AS combo_fills,
            SUM(CASE WHEN t.is_combo = 0 THEN 1 ELSE 0 END) AS single_fills,
            ROUND(SUM(CASE WHEN t.is_combo = 1 THEN CAST(t.count_fp AS REAL) ELSE 0 END), 2) AS combo_contracts,
            ROUND(SUM(CASE WHEN t.is_combo = 0 THEN CAST(t.count_fp AS REAL) ELSE 0 END), 2) AS single_contracts
          FROM market_makers m
          LEFT JOIN trade_mm_assignments a ON a.mm_id = m.mm_id
          LEFT JOIN trades t ON t.trade_id = a.trade_id
          GROUP BY m.mm_id
          ORDER BY m.combo_weight DESC, m.single_weight DESC`,
      )
      .all() as Array<{
         mm_id: string;
         role: string;
         target_combo_pct: number;
         target_single_pct: number;
         combo_fills: number;
         single_fills: number;
         combo_contracts: number;
         single_contracts: number;
      }>;

   const totalCombos = rows.reduce((s, r) => s + r.combo_fills, 0);
   const totalSingles = rows.reduce((s, r) => s + r.single_fills, 0);

   console.log("\n=== Assigned Market Maker Distribution ===");
   console.table(
      rows.map((r) => ({
         mm_id: r.mm_id,
         role: r.role,
         combo_target: `${r.target_combo_pct}%`,
         combo_actual: totalCombos > 0 ? `${((r.combo_fills / totalCombos) * 100).toFixed(2)}%` : "0%",
         combo_fills: r.combo_fills,
         combo_contracts: r.combo_contracts,
         single_target: `${r.target_single_pct}%`,
         single_actual: totalSingles > 0 ? `${((r.single_fills / totalSingles) * 100).toFixed(2)}%` : "0%",
         single_fills: r.single_fills,
         single_contracts: r.single_contracts,
      })),
   );
}

function main(): void {
   const opts = parseArgs(process.argv.slice(2));
   const rng = mulberry32(opts.seed);
   const profiles = buildMmProfiles(opts, rng);

   console.log(`DB: ${opts.dbPath}`);
   console.log(`Seed: ${opts.seed} | MMs: ${profiles.length} (2 main + ${opts.extraBig} big + ${opts.extraMid} mid + ${opts.extraSmall} small)`);

   if (opts.dryRun) {
      console.table(
         profiles.map((p) => ({
            mm_id: p.mmId,
            role: p.role,
            combo_pct: `${(p.comboWeight * 100).toFixed(2)}%`,
            single_pct: `${(p.singleWeight * 100).toFixed(2)}%`,
         })),
      );
      return;
   }

   const db = openDatabase(opts.dbPath);
   db.exec(ASSIGNMENT_SCHEMA_SQL);

   const comboCdf = buildCdf(profiles, "comboWeight");
   const singleCdf = buildCdf(profiles, "singleWeight");
   const now = new Date().toISOString();

   const trades = db
      .prepare("SELECT trade_id, is_combo FROM trades ORDER BY created_ts_ms, trade_id")
      .all() as Array<{ trade_id: string; is_combo: number }>;

   console.log(`Assigning ${trades.length} trades across ${profiles.length} MMs...`);

   const writeTx = db.transaction(() => {
      db.exec("DELETE FROM trade_mm_assignments;");
      db.exec("DELETE FROM market_makers;");

      const mmStmt = db.prepare(
         `INSERT INTO market_makers (
            mm_id, label, role, combo_weight, single_weight, seed, assigned_at
         ) VALUES (?, ?, ?, ?, ?, ?, ?)`,
      );
      for (const p of profiles) {
         mmStmt.run(p.mmId, p.label, p.role, p.comboWeight, p.singleWeight, opts.seed, now);
      }

      const assignStmt = db.prepare(
         "INSERT INTO trade_mm_assignments (trade_id, mm_id) VALUES (?, ?)",
      );
      for (const t of trades) {
         const mmId = t.is_combo === 1
            ? sampleMm(comboCdf, rng())
            : sampleMm(singleCdf, rng());
         assignStmt.run(t.trade_id, mmId);
      }
   });

   writeTx();
   printSummary(db);
   db.close();
}

main();
