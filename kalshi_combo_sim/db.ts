import { mkdirSync } from "node:fs";
import { dirname } from "node:path";
import { Database } from "bun:sqlite";
import { COMBO_TICKER_PREFIX } from "./constants";
import type { KalshiEvent, KalshiMarket, KalshiTrade } from "./types";

const SCHEMA_SQL = `
CREATE TABLE IF NOT EXISTS ingest_runs (
   id INTEGER PRIMARY KEY AUTOINCREMENT,
   started_at TEXT NOT NULL,
   finished_at TEXT,
   min_ts INTEGER NOT NULL,
   max_ts INTEGER NOT NULL,
   trades_seen INTEGER NOT NULL DEFAULT 0,
   combo_trades_seen INTEGER NOT NULL DEFAULT 0,
   combos_fetched INTEGER NOT NULL DEFAULT 0,
   markets_fetched INTEGER NOT NULL DEFAULT 0,
   events_fetched INTEGER NOT NULL DEFAULT 0,
   status TEXT NOT NULL DEFAULT 'running'
);

CREATE TABLE IF NOT EXISTS trades (
   trade_id TEXT PRIMARY KEY,
   ticker TEXT NOT NULL,
   is_combo INTEGER NOT NULL,
   created_time TEXT NOT NULL,
   created_ts_ms INTEGER NOT NULL,
   count_fp TEXT,
   yes_price_dollars TEXT,
   no_price_dollars TEXT,
   taker_side TEXT,
   taker_outcome_side TEXT,
   taker_book_side TEXT,
   is_block_trade INTEGER
);

CREATE INDEX IF NOT EXISTS idx_trades_created_ts_ms ON trades (created_ts_ms);
CREATE INDEX IF NOT EXISTS idx_trades_ticker ON trades (ticker);
CREATE INDEX IF NOT EXISTS idx_trades_is_combo ON trades (is_combo);

CREATE TABLE IF NOT EXISTS combos (
   ticker TEXT PRIMARY KEY,
   event_ticker TEXT NOT NULL,
   mve_collection_ticker TEXT,
   allowed_leg_misses INTEGER,
   title TEXT,
   status TEXT,
   result TEXT,
   notional_value_dollars TEXT,
   volume_fp TEXT,
   open_interest_fp TEXT,
   created_time TEXT,
   close_time TEXT,
   expected_expiration_time TEXT,
   latest_expiration_time TEXT,
   leg_count INTEGER NOT NULL,
   raw_json TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_combos_collection ON combos (mve_collection_ticker);
CREATE INDEX IF NOT EXISTS idx_combos_event_ticker ON combos (event_ticker);

CREATE TABLE IF NOT EXISTS combo_legs (
   combo_ticker TEXT NOT NULL,
   leg_index INTEGER NOT NULL,
   event_ticker TEXT NOT NULL,
   market_ticker TEXT NOT NULL,
   side TEXT NOT NULL,
   yes_settlement_value_dollars TEXT,
   PRIMARY KEY (combo_ticker, leg_index)
);

CREATE INDEX IF NOT EXISTS idx_combo_legs_market ON combo_legs (market_ticker);
CREATE INDEX IF NOT EXISTS idx_combo_legs_event ON combo_legs (event_ticker);

CREATE TABLE IF NOT EXISTS markets (
   ticker TEXT PRIMARY KEY,
   event_ticker TEXT NOT NULL,
   title TEXT,
   yes_sub_title TEXT,
   no_sub_title TEXT,
   market_type TEXT,
   status TEXT,
   result TEXT,
   close_time TEXT,
   expected_expiration_time TEXT,
   strike_type TEXT,
   floor_strike REAL,
   cap_strike REAL,
   custom_strike_json TEXT,
   raw_json TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_markets_event ON markets (event_ticker);

CREATE TABLE IF NOT EXISTS events (
   event_ticker TEXT PRIMARY KEY,
   series_ticker TEXT,
   category TEXT,
   title TEXT,
   sub_title TEXT,
   mutually_exclusive INTEGER,
   strike_period TEXT,
   raw_json TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_events_series ON events (series_ticker);
CREATE INDEX IF NOT EXISTS idx_events_category ON events (category);
`;

export function openDatabase(dbPath: string): Database {
   mkdirSync(dirname(dbPath), { recursive: true });
   const db = new Database(dbPath);
   db.exec("PRAGMA journal_mode = WAL;");
   db.exec("PRAGMA synchronous = NORMAL;");
   db.exec("PRAGMA foreign_keys = OFF;");
   db.exec(SCHEMA_SQL);
   return db;
}

export function isComboTicker(ticker: string): boolean {
   return ticker.startsWith(COMBO_TICKER_PREFIX);
}

export function createIngestRun(db: Database, minTs: number, maxTs: number): number {
   const stmt = db.prepare(
      "INSERT INTO ingest_runs (started_at, min_ts, max_ts) VALUES (?, ?, ?)",
   );
   const result = stmt.run(new Date().toISOString(), minTs, maxTs);
   return Number(result.lastInsertRowid);
}

export function finishIngestRun(
   db: Database,
   runId: number,
   stats: {
      tradesSeen: number;
      comboTradesSeen: number;
      combosFetched: number;
      marketsFetched: number;
      eventsFetched: number;
      status: "completed" | "partial" | "failed";
   },
): void {
   db.prepare(
      `UPDATE ingest_runs
       SET finished_at = ?,
           trades_seen = ?,
           combo_trades_seen = ?,
           combos_fetched = ?,
           markets_fetched = ?,
           events_fetched = ?,
           status = ?
       WHERE id = ?`,
   ).run(
      new Date().toISOString(),
      stats.tradesSeen,
      stats.comboTradesSeen,
      stats.combosFetched,
      stats.marketsFetched,
      stats.eventsFetched,
      stats.status,
      runId,
   );
}

export function insertTradesBatch(db: Database, trades: readonly KalshiTrade[]): number {
   if (trades.length === 0) {
      return 0;
   }
   const stmt = db.prepare(
      `INSERT OR IGNORE INTO trades (
         trade_id, ticker, is_combo, created_time, created_ts_ms,
         count_fp, yes_price_dollars, no_price_dollars,
         taker_side, taker_outcome_side, taker_book_side, is_block_trade
      ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)`,
   );
   let inserted = 0;
   const tx = db.transaction((rows: readonly KalshiTrade[]) => {
      for (const t of rows) {
         const tsMs = Date.parse(t.created_time);
         const res = stmt.run(
            t.trade_id,
            t.ticker,
            isComboTicker(t.ticker) ? 1 : 0,
            t.created_time,
            Number.isFinite(tsMs) ? tsMs : 0,
            t.count_fp ?? (t.count !== undefined ? String(t.count) : null),
            t.yes_price_dollars ?? null,
            t.no_price_dollars ?? null,
            t.taker_side ?? null,
            t.taker_outcome_side ?? null,
            t.taker_book_side ?? null,
            t.is_block_trade === undefined ? null : t.is_block_trade ? 1 : 0,
         );
         inserted += res.changes;
      }
   });
   tx(trades);
   return inserted;
}

export function upsertComboMarkets(db: Database, markets: readonly KalshiMarket[]): void {
   if (markets.length === 0) {
      return;
   }
   const comboStmt = db.prepare(
      `INSERT OR REPLACE INTO combos (
         ticker, event_ticker, mve_collection_ticker, allowed_leg_misses,
         title, status, result, notional_value_dollars, volume_fp, open_interest_fp,
         created_time, close_time, expected_expiration_time, latest_expiration_time,
         leg_count, raw_json
      ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)`,
   );
   const deleteLegsStmt = db.prepare("DELETE FROM combo_legs WHERE combo_ticker = ?");
   const legStmt = db.prepare(
      `INSERT INTO combo_legs (
         combo_ticker, leg_index, event_ticker, market_ticker, side, yes_settlement_value_dollars
      ) VALUES (?, ?, ?, ?, ?, ?)`,
   );

   const tx = db.transaction((rows: readonly KalshiMarket[]) => {
      for (const m of rows) {
         const legs = m.mve_selected_legs ?? [];
         comboStmt.run(
            m.ticker,
            m.event_ticker,
            m.mve_collection_ticker ?? null,
            m.allowed_leg_misses ?? null,
            m.title ?? null,
            m.status ?? null,
            m.result ?? null,
            m.notional_value_dollars ?? null,
            m.volume_fp ?? null,
            m.open_interest_fp ?? null,
            m.created_time ?? null,
            m.close_time ?? null,
            m.expected_expiration_time ?? null,
            m.latest_expiration_time ?? null,
            legs.length,
            JSON.stringify(m),
         );
         deleteLegsStmt.run(m.ticker);
         for (let i = 0; i < legs.length; i++) {
            const leg = legs[i]!;
            legStmt.run(
               m.ticker,
               i,
               leg.event_ticker,
               leg.market_ticker,
               leg.side,
               leg.yes_settlement_value_dollars ?? null,
            );
         }
      }
   });
   tx(markets);
}

export function upsertMarkets(db: Database, markets: readonly KalshiMarket[]): void {
   if (markets.length === 0) {
      return;
   }
   const stmt = db.prepare(
      `INSERT OR REPLACE INTO markets (
         ticker, event_ticker, title, yes_sub_title, no_sub_title,
         market_type, status, result, close_time, expected_expiration_time,
         strike_type, floor_strike, cap_strike, custom_strike_json, raw_json
      ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)`,
   );
   const tx = db.transaction((rows: readonly KalshiMarket[]) => {
      for (const m of rows) {
         stmt.run(
            m.ticker,
            m.event_ticker,
            m.title ?? null,
            m.yes_sub_title ?? null,
            m.no_sub_title ?? null,
            m.market_type ?? null,
            m.status ?? null,
            m.result ?? null,
            m.close_time ?? null,
            m.expected_expiration_time ?? null,
            m.strike_type ?? null,
            m.floor_strike ?? null,
            m.cap_strike ?? null,
            m.custom_strike ? JSON.stringify(m.custom_strike) : null,
            JSON.stringify(m),
         );
      }
   });
   tx(markets);
}

export function upsertEvents(db: Database, events: readonly KalshiEvent[]): void {
   if (events.length === 0) {
      return;
   }
   const stmt = db.prepare(
      `INSERT OR REPLACE INTO events (
         event_ticker, series_ticker, category, title, sub_title,
         mutually_exclusive, strike_period, raw_json
      ) VALUES (?, ?, ?, ?, ?, ?, ?, ?)`,
   );
   const tx = db.transaction((rows: readonly KalshiEvent[]) => {
      for (const e of rows) {
         stmt.run(
            e.event_ticker,
            e.series_ticker ?? null,
            e.category ?? null,
            e.title ?? null,
            e.sub_title ?? null,
            e.mutually_exclusive === undefined ? null : e.mutually_exclusive ? 1 : 0,
            e.strike_period ?? null,
            JSON.stringify(e),
         );
      }
   });
   tx(events);
}

export function loadExistingTickers(db: Database, table: "combos" | "markets" | "events"): Set<string> {
   const keyCol = table === "events" ? "event_ticker" : "ticker";
   const rows = db.prepare(`SELECT ${keyCol} AS id FROM ${table}`).all() as Array<{ id: string }>;
   return new Set(rows.map((r) => r.id));
}

export function loadMissingComboTickers(db: Database): string[] {
   const rows = db
      .prepare(
         `SELECT DISTINCT t.ticker AS ticker
          FROM trades t
          LEFT JOIN combos c ON c.ticker = t.ticker
          WHERE t.is_combo = 1 AND c.ticker IS NULL`,
      )
      .all() as Array<{ ticker: string }>;
   return rows.map((r) => r.ticker);
}

export function loadMissingNonComboTradeMarkets(db: Database): string[] {
   const rows = db
      .prepare(
         `SELECT DISTINCT t.ticker AS ticker
          FROM trades t
          LEFT JOIN markets m ON m.ticker = t.ticker
          WHERE t.is_combo = 0 AND m.ticker IS NULL`,
      )
      .all() as Array<{ ticker: string }>;
   return rows.map((r) => r.ticker);
}

export function loadMissingLegMarketsAndEvents(db: Database): {
   missingMarkets: string[];
   missingEvents: string[];
} {
   const marketRows = db
      .prepare(
         `SELECT DISTINCT l.market_ticker AS ticker
          FROM combo_legs l
          LEFT JOIN markets m ON m.ticker = l.market_ticker
          WHERE m.ticker IS NULL`,
      )
      .all() as Array<{ ticker: string }>;
   const eventRows = db
      .prepare(
         `SELECT DISTINCT event_ticker FROM (
            SELECT l.event_ticker AS event_ticker
            FROM combo_legs l
            LEFT JOIN events e ON e.event_ticker = l.event_ticker
            WHERE e.event_ticker IS NULL
            UNION
            SELECT m.event_ticker AS event_ticker
            FROM markets m
            LEFT JOIN events e ON e.event_ticker = m.event_ticker
            WHERE e.event_ticker IS NULL
         )`,
      )
      .all() as Array<{ event_ticker: string }>;
   return {
      missingMarkets: marketRows.map((r) => r.ticker),
      missingEvents: eventRows.map((r) => r.event_ticker),
   };
}
