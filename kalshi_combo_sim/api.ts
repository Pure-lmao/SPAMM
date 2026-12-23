import {
   BASE_RETRY_DELAY_MS,
   KALSHI_API,
   MARKETS_BATCH_SIZE,
   MAX_RETRIES,
   REQUEST_TIMEOUT_MS,
   TRADES_PAGE_LIMIT,
} from "./constants";
import type {
   EventResponse,
   KalshiEvent,
   KalshiMarket,
   MarketsResponse,
   TradesPageResponse,
} from "./types";

export function sleep(ms: number): Promise<void> {
   return new Promise((resolve) => setTimeout(resolve, ms));
}

async function fetchJsonWithRetry<T>(url: string): Promise<T | null> {
   for (let attempt = 0; attempt <= MAX_RETRIES; attempt++) {
      const controller = new AbortController();
      const timeout = setTimeout(() => controller.abort(), REQUEST_TIMEOUT_MS);
      try {
         const res = await fetch(url, { signal: controller.signal });
         if (res.status === 404) {
            return null;
         }
         if (res.status === 429 || res.status >= 500) {
            if (attempt === MAX_RETRIES) {
               throw new Error(`HTTP ${res.status} after ${MAX_RETRIES} retries: ${url}`);
            }
            const retryAfter = res.headers.get("retry-after");
            const delayMs = retryAfter
               ? Number(retryAfter) * 1000
               : BASE_RETRY_DELAY_MS * Math.pow(2, attempt) + Math.floor(Math.random() * 200);
            await sleep(Number.isFinite(delayMs) && delayMs > 0 ? delayMs : BASE_RETRY_DELAY_MS);
            continue;
         }
         if (!res.ok) {
            const body = await res.text();
            throw new Error(`HTTP ${res.status} for ${url}: ${body.slice(0, 300)}`);
         }
         return (await res.json()) as T;
      } catch (err) {
         if (attempt === MAX_RETRIES) {
            throw err;
         }
         const delayMs = BASE_RETRY_DELAY_MS * Math.pow(2, attempt) + Math.floor(Math.random() * 200);
         await sleep(delayMs);
      } finally {
         clearTimeout(timeout);
      }
   }
   return null;
}

export async function fetchTradesPage(
   minTs: number,
   maxTs: number,
   cursor: string | null,
): Promise<TradesPageResponse> {
   const params = new URLSearchParams({
      min_ts: String(minTs),
      max_ts: String(maxTs),
      limit: String(TRADES_PAGE_LIMIT),
   });
   if (cursor) {
      params.set("cursor", cursor);
   }
   const url = `${KALSHI_API}/markets/trades?${params.toString()}`;
   const body = await fetchJsonWithRetry<TradesPageResponse>(url);
   return body ?? { trades: [] };
}

export async function fetchMarketsBatch(tickers: readonly string[]): Promise<KalshiMarket[]> {
   if (tickers.length === 0) {
      return [];
   }
   const params = new URLSearchParams({
      tickers: tickers.join(","),
      limit: String(Math.min(1000, Math.max(tickers.length, MARKETS_BATCH_SIZE))),
   });
   const url = `${KALSHI_API}/markets?${params.toString()}`;
   const body = await fetchJsonWithRetry<MarketsResponse>(url);
   return body?.markets ?? [];
}

export async function fetchHistoricalMarketsBatch(
   tickers: readonly string[],
): Promise<KalshiMarket[]> {
   if (tickers.length === 0) {
      return [];
   }
   const params = new URLSearchParams({
      tickers: tickers.join(","),
      limit: String(Math.min(1000, Math.max(tickers.length, MARKETS_BATCH_SIZE))),
   });
   const url = `${KALSHI_API}/historical/markets?${params.toString()}`;
   const body = await fetchJsonWithRetry<MarketsResponse>(url);
   const hist = body?.markets ?? [];
   if (hist.length < tickers.length) {
      const seen = new Set(hist.map((m) => m.ticker));
      const missing = tickers.filter((t) => !seen.has(t));
      if (missing.length > 0) {
         const live = await fetchMarketsBatch(missing);
         return [...hist, ...live];
      }
   }
   return hist;
}

export async function fetchMarketSingle(ticker: string): Promise<KalshiMarket | null> {
   const url = `${KALSHI_API}/markets/${encodeURIComponent(ticker)}`;
   const body = await fetchJsonWithRetry<{ market?: KalshiMarket }>(url);
   return body?.market ?? null;
}

export async function fetchEvent(eventTicker: string): Promise<{
   event: KalshiEvent | null;
   markets: KalshiMarket[];
}> {
   const url = `${KALSHI_API}/events/${encodeURIComponent(eventTicker)}`;
   const body = await fetchJsonWithRetry<EventResponse>(url);
   if (!body?.event) {
      return { event: null, markets: [] };
   }
   return {
      event: body.event,
      markets: body.markets ?? body.event.markets ?? [],
   };
}

export async function runWithConcurrency<T>(
   items: readonly T[],
   concurrency: number,
   worker: (item: T, index: number) => Promise<void>,
): Promise<void> {
   let nextIdx = 0;
   const workers = Array.from({ length: Math.min(concurrency, items.length) }, async () => {
      while (nextIdx < items.length) {
         const idx = nextIdx++;
         await worker(items[idx]!, idx);
      }
   });
   await Promise.all(workers);
}

export function chunkArray<T>(items: readonly T[], size: number): T[][] {
   const chunks: T[][] = [];
   for (let i = 0; i < items.length; i += size) {
      chunks.push(items.slice(i, i + size));
   }
   return chunks;
}
