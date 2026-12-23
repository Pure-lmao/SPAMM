import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { DEFAULT_DB_PATH } from "./constants";
import { openDatabase } from "./db";

const OUT_DIR = join(import.meta.dir, "data", "portfolios");

type StdRow = {
   trade_id: string;
   mm_id: string;
   kind: number;
   is_combo: number;
   stake: number;
   reserved_profit: number;
   odds_scaled: number;
   leg_count: number;
};

type StdLeg = {
   trade_id: string;
   sport: number;
   league: number;
   event_id: number;
   player: number;
   mkt: number;
   period: number;
   side: number;
   odds_scaled: number;
};

type AggregatedRow = {
   kind: number;
   isCombo: number;
   stake: bigint;
   reservedProfit: bigint;
   oddsScaled: number;
   legSpec: string;
   fillCount: number;
};

function main(): void {
   const dbPath = process.argv[2] ?? DEFAULT_DB_PATH;
   const db = openDatabase(dbPath);
   mkdirSync(OUT_DIR, { recursive: true });

   const mmIds = (
      db.prepare("SELECT mm_id FROM market_makers ORDER BY combo_weight DESC, single_weight DESC").all() as Array<{
         mm_id: string;
      }>
   ).map((r) => r.mm_id);

   const rowsStmt = db.prepare(
      `SELECT trade_id, mm_id, kind, is_combo, stake, reserved_profit, odds_scaled, leg_count
       FROM std_rows
       WHERE mm_id = ?`,
   );
   const legsStmt = db.prepare(
      `SELECT l.trade_id, l.sport, l.league, l.event_id, l.player, l.mkt, l.period, l.side, l.odds_scaled
       FROM std_row_legs l
       JOIN std_rows r ON r.trade_id = l.trade_id
       WHERE r.mm_id = ?
       ORDER BY l.trade_id, l.leg_index`,
   );

   const manifest: Array<{
      mm_id: string;
      path: string;
      fills: number;
      combo_fills: number;
      single_fills: number;
      unique_rows: number;
      total_stake_usd: number;
      total_reserved_profit_usd: number;
      total_gross_payout_usd: number;
   }> = [];

   for (const mmId of mmIds) {
      const rows = rowsStmt.all(mmId) as StdRow[];
      if (rows.length === 0) {
         continue;
      }

      const legsByTrade = new Map<string, StdLeg[]>();
      const allLegs = legsStmt.all(mmId) as StdLeg[];
      for (const l of allLegs) {
         let arr = legsByTrade.get(l.trade_id);
         if (!arr) {
            arr = [];
            legsByTrade.set(l.trade_id, arr);
         }
         arr.push(l);
      }

      const agg = new Map<string, AggregatedRow>();
      let totalStake = 0n;
      let totalReserved = 0n;
      let comboFills = 0;
      let singleFills = 0;

      for (const r of rows) {
         const legs = legsByTrade.get(r.trade_id);
         if (!legs || legs.length === 0) {
            continue;
         }
         // Canonicalize leg order inside the ticket so identical combos aggregate cleanly
         const legTokens = legs
            .map((l) => `${l.sport},${l.league},${l.event_id},${l.player},${l.mkt},${l.period},${l.side}`)
            .sort();
         const key = `${r.kind}|${legTokens.join(";")}`;

         const stakeBig = BigInt(r.stake);
         const resBig = BigInt(r.reserved_profit);
         totalStake += stakeBig;
         totalReserved += resBig;
         if (r.is_combo === 1) {
            comboFills++;
         } else {
            singleFills++;
         }

         const existing = agg.get(key);
         if (existing) {
            existing.stake += stakeBig;
            existing.reservedProfit += resBig;
            existing.fillCount++;
         } else {
            agg.set(key, {
               kind: r.kind,
               isCombo: r.is_combo,
               stake: stakeBig,
               reservedProfit: resBig,
               oddsScaled: r.odds_scaled,
               legSpec: legTokens.join(";"),
               fillCount: 1,
            });
         }
      }

      const outPath = join(OUT_DIR, `${mmId}.tsv`);
      const lines: string[] = [];
      for (const row of agg.values()) {
         lines.push(
            `${row.kind}\t${row.stake.toString()}\t${row.reservedProfit.toString()}\t${row.oddsScaled}\t${row.legSpec}`,
         );
      }
      writeFileSync(outPath, lines.join("\n") + "\n", "utf8");

      const entry = {
         mm_id: mmId,
         path: outPath,
         fills: comboFills + singleFills,
         combo_fills: comboFills,
         single_fills: singleFills,
         unique_rows: agg.size,
         total_stake_usd: Number(totalStake) / 1_000_000,
         total_reserved_profit_usd: Number(totalReserved) / 1_000_000,
         total_gross_payout_usd: Number(totalStake + totalReserved) / 1_000_000,
      };
      manifest.push(entry);
      console.log(
         `[export] ${mmId}: fills=${entry.fills} unique_rows=${entry.unique_rows} stake=$${entry.total_stake_usd.toFixed(0)} reserved=$${entry.total_reserved_profit_usd.toFixed(0)}`,
      );
   }

   writeFileSync(join(OUT_DIR, "manifest.json"), JSON.stringify(manifest, null, 2), "utf8");
   db.close();
   console.log(`Wrote ${manifest.length} portfolios to ${OUT_DIR}`);
}

main();
