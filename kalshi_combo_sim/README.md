# kalshi_combo_sim

Tools for gathering Kalshi combo (`KXMVE*`) trade data using Kalshi's unauthenticated public REST API, enriching each combo leg with its underlying market and parent event metadata, and storing everything in a `bun:sqlite` database so we can compare MM collateral requirements across naive collateral, Kalshi Collateral Return, and SPAMM's portfolio prover.

For benchmark results and collateral savings vs. naive collateral and Kalshi CR, see [results.md](results.md).

## Usage

Pull the last 60 minutes (default):

```bash
bun run fetch_trades.ts --minutes 60
```

Pull a specific Unix-second window (idempotent — safe to overlap or re-run):

```bash
bun run fetch_trades.ts --start-ts 1797966000 --end-ts 1797969600
```

Inspect the database:

```bash
bun run stats.ts
```

## SQLite Tables (`data/kalshi.sqlite`)

- `ingest_runs` — tracks each fetched `[min_ts, max_ts]` window and counts.
- `trades` — raw fills from `/markets/trades` (`is_combo = 1` for `KXMVE*`).
- `combos` — combo market metadata from `/markets?tickers=...`.
- `combo_legs` — normalized legs (`combo_ticker`, `leg_index`, `event_ticker`, `market_ticker`, `side`).
- `markets` — underlying leg market definitions, subtitles, strikes, and settlement results.
- `events` — parent event metadata (`title`, `category`, `series_ticker`, `mutually_exclusive`).
