import os
import sqlite3
import time
import urllib.request
import duckdb

DB_PATH = os.path.join("kalshi_combo_sim", "data", "kalshi_weekend.sqlite")
CACHE_DIR = os.path.join("kalshi_combo_sim", "data", "hf_cache")
START_ISO = "2025-12-19 00:00:00+00"
END_ISO = "2025-12-23 00:00:00+00"

BASE_URL = "https://huggingface.co/datasets/TrevorJS/kalshi-trades/resolve/main"
SHARD_NAMES = ["trades-0014.parquet"]

SCHEMA_SQL = """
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

CREATE TABLE IF NOT EXISTS combo_legs (
   combo_ticker TEXT NOT NULL,
   leg_index INTEGER NOT NULL,
   event_ticker TEXT NOT NULL,
   market_ticker TEXT NOT NULL,
   side TEXT NOT NULL,
   yes_settlement_value_dollars TEXT,
   PRIMARY KEY (combo_ticker, leg_index)
);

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
"""


def download_shard(name: str) -> str:
   os.makedirs(CACHE_DIR, exist_ok=True)
   local_path = os.path.join(CACHE_DIR, name)
   if os.path.exists(local_path) and os.path.getsize(local_path) > 100_000_000:
      print(f"Using cached {local_path} ({os.path.getsize(local_path)/1e6:.1f} MB)")
      return local_path
   url = f"{BASE_URL}/{name}"
   for attempt in range(6):
      print(f"Downloading {url} -> {local_path} (attempt {attempt + 1})...", flush=True)
      req = urllib.request.Request(url, headers={"User-Agent": "kalshi-combo-sim/1.0"})
      try:
         with urllib.request.urlopen(req, timeout=180) as resp, open(local_path, "wb") as out:
            while True:
               chunk = resp.read(4 * 1024 * 1024)
               if not chunk:
                  break
               out.write(chunk)
         print(f"Downloaded {local_path} ({os.path.getsize(local_path)/1e6:.1f} MB)", flush=True)
         return local_path
      except urllib.error.HTTPError as e:
         if e.code == 429 and attempt < 5:
            ra = e.headers.get("Retry-After")
            wait_s = int(ra) if (ra and ra.isdigit()) else 35 * (attempt + 1)
            print(f"HF 429 rate-limited (Retry-After={ra}); sleeping {wait_s}s...", flush=True)
            time.sleep(wait_s)
            continue
         raise
   raise RuntimeError(f"Failed to download {url}")


def main() -> None:
   t0 = time.time()
   os.makedirs(os.path.dirname(DB_PATH), exist_ok=True)
   local_paths = [download_shard(n) for n in SHARD_NAMES]

   if os.path.exists(DB_PATH):
      os.remove(DB_PATH)

   scon = sqlite3.connect(DB_PATH)
   scon.executescript(SCHEMA_SQL)
   scon.close()

   dcon = duckdb.connect()
   dcon.execute("INSTALL sqlite; LOAD sqlite;")
   dcon.execute(f"ATTACH '{DB_PATH}' AS outdb (TYPE SQLITE);")

   url_list_sql = ", ".join(f"'{p.replace(chr(92), '/')}'" for p in local_paths)
   print(f"Querying {len(local_paths)} local shard(s) for {START_ISO} -> {END_ISO}...")

   dcon.execute(
      f"""
      CREATE TEMP TABLE wk_trades AS
      SELECT
         trade_id,
         ticker,
         CASE WHEN ticker LIKE 'KXMVE%' THEN 1 ELSE 0 END AS is_combo,
         strftime(created_time AT TIME ZONE 'UTC', '%Y-%m-%dT%H:%M:%S.%fZ') AS created_time,
         CAST(epoch_ms(created_time) AS BIGINT) AS created_ts_ms,
         CAST(count AS VARCHAR) AS count_fp,
         printf('%.4f', yes_price / 100.0) AS yes_price_dollars,
         printf('%.4f', no_price / 100.0) AS no_price_dollars,
         taker_side,
         taker_side AS taker_outcome_side,
         'bid' AS taker_book_side,
         0 AS is_block_trade
      FROM read_parquet([{url_list_sql}])
      WHERE created_time >= TIMESTAMPTZ '{START_ISO}'
        AND created_time < TIMESTAMPTZ '{END_ISO}';
      """
   )

   stats = dcon.execute(
      """
      SELECT
         COUNT(*),
         SUM(is_combo),
         COUNT(DISTINCT ticker) FILTER (WHERE is_combo = 1),
         COUNT(DISTINCT ticker) FILTER (WHERE is_combo = 0)
      FROM wk_trades
      """
   ).fetchone()
   print(
      f"Extracted {stats[0]:,} trades ({stats[1]:,} combo, {stats[2]:,} unique combos, {stats[3]:,} unique non-combos) in {time.time()-t0:.1f}s"
   )

   daily = dcon.execute(
      """
      SELECT
         substr(created_time, 1, 10) AS day,
         COUNT(*) AS trades,
         SUM(is_combo) AS combos,
         COUNT(*) FILTER (WHERE ticker LIKE 'KXNFL%') AS nfl
      FROM wk_trades
      GROUP BY 1
      ORDER BY 1
      """
   ).fetchall()
   for day, tr, cb, nfl in daily:
      print(f"  {day}: trades={tr:,} combos={cb:,} nfl={nfl:,}")

   t1 = time.time()
   dcon.execute(
      """
      INSERT INTO outdb.trades
      SELECT * FROM wk_trades
      QUALIFY ROW_NUMBER() OVER (PARTITION BY trade_id) = 1;
      """
   )
   dcon.close()
   print(f"Wrote to SQLite in {time.time()-t1:.1f}s. Creating indexes...")

   scon = sqlite3.connect(DB_PATH)
   scon.executescript(
      """
      PRAGMA journal_mode = WAL;
      CREATE INDEX IF NOT EXISTS idx_trades_created_ts_ms ON trades (created_ts_ms);
      CREATE INDEX IF NOT EXISTS idx_trades_ticker ON trades (ticker);
      CREATE INDEX IF NOT EXISTS idx_trades_is_combo ON trades (is_combo);
      CREATE INDEX IF NOT EXISTS idx_combos_collection ON combos (mve_collection_ticker);
      CREATE INDEX IF NOT EXISTS idx_combos_event_ticker ON combos (event_ticker);
      CREATE INDEX IF NOT EXISTS idx_combo_legs_market ON combo_legs (market_ticker);
      CREATE INDEX IF NOT EXISTS idx_combo_legs_event ON combo_legs (event_ticker);
      CREATE INDEX IF NOT EXISTS idx_markets_event ON markets (event_ticker);
      CREATE INDEX IF NOT EXISTS idx_events_series ON events (series_ticker);
      CREATE INDEX IF NOT EXISTS idx_events_category ON events (category);
      """
   )
   scon.close()
   print(f"Done! Total time: {time.time()-t0:.1f}s | DB: {DB_PATH}")


if __name__ == "__main__":
   main()
