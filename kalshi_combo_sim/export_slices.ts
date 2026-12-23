import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { DEFAULT_DB_PATH } from "./constants";
import { openDatabase } from "./db";

const OUT_DIR = join(import.meta.dir, "data", "slices");

type RawRow = {
   trade_id: string;
   kind: number;
   stake: number;
   reserved_profit: number;
   odds_scaled: number;
   created_ts_ms: number;
};

type RawLeg = {
   trade_id: string;
   sport: number;
   league: number;
   event_id: number;
   player: number;
   mkt: number;
   period: number;
   side: number;
};

function main(): void {
   const db = openDatabase(DEFAULT_DB_PATH);
   mkdirSync(OUT_DIR, { recursive: true });

   const range = db
      .prepare(
         `SELECT MIN(t.created_ts_ms) AS min_ts, MAX(t.created_ts_ms) AS max_ts
          FROM std_rows r JOIN trades t ON t.trade_id = r.trade_id`,
      )
      .get() as { min_ts: number; max_ts: number };

   const targetMms = ["mm_main_1", "mm_main_2", "mm_big_2", "mm_small_4"];
   const windows = [5, 10, 15, 30];

   const manifest: Array<{
      mm_id: string;
      base_mm: string;
      window_min: number;
      slice_idx: number;
      path: string;
      unique_rows: number;
   }> = [];

   for (const mmId of targetMms) {
      const rawRows = db
         .prepare(
            `SELECT r.trade_id, r.kind, r.stake, r.reserved_profit, r.odds_scaled, t.created_ts_ms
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
         .all(mmId) as RawLeg[];

      const legsByTrade = new Map<string, RawLeg[]>();
      for (const l of rawLegs) {
         let arr = legsByTrade.get(l.trade_id);
         if (!arr) {
            arr = [];
            legsByTrade.set(l.trade_id, arr);
         }
         arr.push(l);
      }

      for (const winMin of windows) {
         const winMs = winMin * 60_000;
         const numSlices = Math.ceil((range.max_ts - range.min_ts + 1) / winMs);

         for (let s = 0; s < numSlices; s++) {
            const lo = range.min_ts + s * winMs;
            const hi = lo + winMs;
            const sliceRaw = rawRows.filter((r) => r.created_ts_ms >= lo && r.created_ts_ms < hi);

            const agg = new Map<
               string,
               { kind: number; stake: bigint; reserved: bigint; odds: number; legSpec: string }
            >();
            for (const r of sliceRaw) {
               const legs = legsByTrade.get(r.trade_id);
               if (!legs || legs.length === 0) continue;
               const legTokens = legs
                  .map((l) => `${l.sport},${l.league},${l.event_id},${l.player},${l.mkt},${l.period},${l.side}`)
                  .sort();
               const legSpec = legTokens.join(";");
               const key = `${r.kind}|${legSpec}`;
               const ex = agg.get(key);
               if (ex) {
                  ex.stake += BigInt(r.stake);
                  ex.reserved += BigInt(r.reserved_profit);
               } else {
                  agg.set(key, {
                     kind: r.kind,
                     stake: BigInt(r.stake),
                     reserved: BigInt(r.reserved_profit),
                     odds: r.odds_scaled,
                     legSpec,
                  });
               }
            }

            const sliceId = `${mmId}_${winMin}m_s${s}`;
            const outPath = join(OUT_DIR, `${sliceId}.tsv`);
            const lines: string[] = [];
            for (const row of agg.values()) {
               lines.push(`${row.kind}\t${row.stake}\t${row.reserved}\t${row.odds}\t${row.legSpec}`);
            }
            writeFileSync(outPath, lines.join("\n") + "\n", "utf8");
            manifest.push({
               mm_id: sliceId,
               base_mm: mmId,
               window_min: winMin,
               slice_idx: s,
               path: outPath,
               unique_rows: agg.size,
            });
         }
      }
      console.log(`[export_slices] exported ${mmId}`);
   }

   writeFileSync(join(OUT_DIR, "manifest.json"), JSON.stringify(manifest, null, 2), "utf8");
   db.close();
   console.log(`Wrote ${manifest.length} slices to ${OUT_DIR}`);
}

main();
