import { writeFileSync } from "node:fs";
import { join } from "node:path";
import { DEFAULT_DB_PATH } from "./constants";
import { openDatabase } from "./db";

function parseArgs(argv: readonly string[]): { dbPath: string; mmId: string; outPath: string } {
   let dbPath = DEFAULT_DB_PATH;
   let mmId = "mm_small_4";
   let outPath = "";
   for (let i = 0; i < argv.length; i++) {
      if (argv[i] === "--db" && argv[i + 1]) {
         dbPath = argv[++i]!;
      } else if (argv[i] === "--mm" && argv[i + 1]) {
         mmId = argv[++i]!;
      } else if (argv[i] === "--out" && argv[i + 1]) {
         outPath = argv[++i]!;
      }
   }
   if (!outPath) {
      outPath = join(import.meta.dir, "data", `rolling_${mmId}.tsv`);
   }
   return { dbPath, mmId, outPath };
}

function parseIsoMs(s: string | null | undefined): number | null {
   if (!s) return null;
   const ms = Date.parse(s);
   return Number.isFinite(ms) ? ms : null;
}

function main(): void {
   const { dbPath, mmId, outPath } = parseArgs(process.argv.slice(2));
   const db = openDatabase(dbPath);

   const rows = db
      .prepare(
         `SELECT
             r.trade_id,
             r.kind,
             r.is_combo,
             r.stake,
             r.reserved_profit,
             r.created_ts_ms,
             COALESCE(c.close_time, c.expected_expiration_time) AS combo_close,
             COALESCE(m.close_time, m.expected_expiration_time) AS mkt_close
          FROM std_rows r
          LEFT JOIN combos c ON r.is_combo = 1 AND c.ticker = r.ticker
          LEFT JOIN markets m ON r.is_combo = 0 AND m.ticker = r.ticker
          WHERE r.mm_id = ?
          ORDER BY r.created_ts_ms ASC, r.trade_id ASC`,
      )
      .all(mmId) as Array<{
         trade_id: string;
         kind: number;
         is_combo: number;
         stake: number;
         reserved_profit: number;
         created_ts_ms: number;
         combo_close: string | null;
         mkt_close: string | null;
      }>;

   const legs = db
      .prepare(
         `SELECT l.trade_id, l.sport, l.league, l.event_id, l.player, l.mkt, l.period, l.side
          FROM std_row_legs l
          JOIN std_rows r ON r.trade_id = l.trade_id
          WHERE r.mm_id = ?
          ORDER BY l.trade_id, l.leg_index`,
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

   const legsByTrade = new Map<string, string[]>();
   for (const l of legs) {
      let arr = legsByTrade.get(l.trade_id);
      if (!arr) {
         arr = [];
         legsByTrade.set(l.trade_id, arr);
      }
      arr.push(`${l.sport},${l.league},${l.event_id},${l.player},${l.mkt},${l.period},${l.side}`);
   }

   const lines: string[] = [];
   let settledWithRealClose = 0;
   for (const r of rows) {
      const legTokens = legsByTrade.get(r.trade_id);
      if (!legTokens || legTokens.length === 0) continue;
      legTokens.sort();

      const closeMs = parseIsoMs(r.is_combo === 1 ? r.combo_close : r.mkt_close);
      if (closeMs !== null) settledWithRealClose++;
      const settleMs = Math.max(
         r.created_ts_ms + 60_000,
         closeMs ?? r.created_ts_ms + 4 * 3600 * 1000,
      );

      lines.push(
         `${r.created_ts_ms}\t${settleMs}\t${r.kind}\t${r.is_combo}\t${r.stake}\t${r.reserved_profit}\t${legTokens.join(";")}`,
      );
   }

   writeFileSync(outPath, lines.join("\n") + "\n", "utf8");
   db.close();
   console.log(
      `[export_rolling] ${mmId}: exported ${lines.length} fills (${settledWithRealClose} with real close_time) -> ${outPath}`,
   );
}

main();
