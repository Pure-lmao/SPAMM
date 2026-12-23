import { join } from "node:path";

export const KALSHI_API = "https://external-api.kalshi.com/trade-api/v2";
export const DEFAULT_DB_PATH = join(import.meta.dir, "data", "kalshi.sqlite");

export const TRADES_PAGE_LIMIT = 1000;
export const MARKETS_BATCH_SIZE = 50;
export const EVENT_FETCH_CONCURRENCY = 2;
export const MARKET_FETCH_CONCURRENCY = 1;

export const MAX_RETRIES = 10;
export const BASE_RETRY_DELAY_MS = 1000;
export const PAGE_DELAY_MS = 80;
export const ENRICH_DELAY_MS = 220;
export const REQUEST_TIMEOUT_MS = 25_000;

export const COMBO_TICKER_PREFIX = "KXMVE";
