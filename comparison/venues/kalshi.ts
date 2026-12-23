import { orderPairByTeams, proximityScoreMs, titleMatchesBothTeams } from "../lib/match";
import type { VenueFetchContext, VenueFetcher, VenueQuoteResult, VenueSearchContext } from "../lib/types";

const KALSHI_API = "https://api.elections.kalshi.com/trade-api/v2";
const KALSHI_SEARCH_API = "https://api.elections.kalshi.com/v1/search/series";
const DEFAULT_TAKER_BASE_RATE = 0.07;

const KALSHI_LOGO_SVG = [
   '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64">',
   '<rect width="64" height="64" rx="14" fill="#09C285"/>',
   '<path d="M20 15h8v14.5L41.5 15H51L36.5 30.8 52 49h-9.8L31.2 35.8 28 39.2V49h-8V15z" fill="#081a14"/>',
   "</svg>",
].join("");
const KALSHI_LOGO_DATA_URI = `data:image/svg+xml;base64,${Buffer.from(KALSHI_LOGO_SVG).toString("base64")}`;

type KalshiMarket = {
   ticker: string;
   title: string;
   yes_sub_title?: string;
   status: string;
   close_time?: string;
   expected_expiration_time?: string;
};

type KalshiEventResponse = {
   event?: {
      event_ticker?: string;
      series_ticker?: string;
      title?: string;
      markets?: KalshiMarket[];
   };
   markets?: KalshiMarket[];
};

type KalshiSeriesResponse = {
   series?: {
      fee_type?: string;
      fee_multiplier?: number;
   };
};

type KalshiOrderbookResponse = {
   orderbook_fp?: {
      yes_dollars?: Array<[string, string]>;
      no_dollars?: Array<[string, string]>;
   };
};

type KalshiSearchResponse = {
   current_page?: Array<{
      event_ticker?: string;
      event_title?: string;
      event_subtitle?: string;
      series_ticker?: string;
      category?: string;
      markets?: Array<{ close_ts?: string; expected_expiration_ts?: string }>;
   }>;
};

function parseKalshiTickerDateMs(ticker: string): number | null {
   const m = ticker.match(/-(\d{2})([A-Z]{3})(\d{2})/i);
   if (!m) {
      return null;
   }
   const year = 2000 + Number(m[1]);
   const monthMap: Record<string, number> = {
      JAN: 0, FEB: 1, MAR: 2, APR: 3, MAY: 4, JUN: 5,
      JUL: 6, AUG: 7, SEP: 8, OCT: 9, NOV: 10, DEC: 11,
   };
   const month = monthMap[m[2]!.toUpperCase()];
   const day = Number(m[3]);
   if (month === undefined || !Number.isFinite(day)) {
      return null;
   }
   return Date.UTC(year, month, day, 18, 0, 0);
}

async function searchKalshiEvent(ctx: VenueSearchContext): Promise<string | null> {
   const query = `${ctx.teamA} ${ctx.teamB}`.trim();
   const qs = new URLSearchParams({ query, order_by: "trending" });
   const res = await fetch(`${KALSHI_SEARCH_API}?${qs.toString()}`);
   if (!res.ok) {
      return null;
   }
   const body = (await res.json()) as KalshiSearchResponse;
   const items = body.current_page ?? [];

   let bestTicker: string | null = null;
   let bestScore = -Infinity;

   for (const item of items) {
      const ticker = item.event_ticker?.trim();
      const title = item.event_title ?? "";
      if (!ticker || !titleMatchesBothTeams(title, ctx.teamA, ctx.teamB)) {
         continue;
      }
      const isGameSeries = /GAME|MATCH|WINNER|ML/i.test(item.series_ticker ?? ticker);
      const dateMs = parseKalshiTickerDateMs(ticker);
      const score = (isGameSeries ? 50 : 0) + proximityScoreMs(dateMs);
      if (score > bestScore) {
         bestScore = score;
         bestTicker = ticker.toLowerCase();
      }
   }

   return bestTicker;
}

async function fetchSeriesFeeMultiplier(seriesTicker: string | undefined): Promise<number> {
   if (!seriesTicker) {
      return 1;
   }
   try {
      const res = await fetch(`${KALSHI_API}/series/${encodeURIComponent(seriesTicker)}`);
      if (!res.ok) {
         return 1;
      }
      const body = (await res.json()) as KalshiSeriesResponse;
      const mult = body.series?.fee_multiplier;
      return typeof mult === "number" && Number.isFinite(mult) && mult >= 0 ? mult : 1;
   } catch {
      return 1;
   }
}

/**
 * Walk Kalshi YES asks (derived from NO bids: `askPrice = 1 - noBidPrice`, lowest ask first).
 * Kalshi taker fee: `feeMultiplier * 0.07 * C * p * (1 - p)`.
 */
function calcPayoutFromNoBids(
   noBids: readonly [string, string][],
   stake: number,
   feeMultiplier: number,
): string {
   const yesAsks = noBids
      .map(([noPxStr, szStr]) => ({
         price: 1 - Number(noPxStr),
         size: Number(szStr),
      }))
      .filter((l) => Number.isFinite(l.price) && l.price > 0 && l.price < 1 && Number.isFinite(l.size) && l.size > 0)
      .sort((a, b) => a.price - b.price);

   let remainingUsd = stake;
   let totalShares = 0;

   for (const level of yesAsks) {
      if (remainingUsd <= 1e-12) {
         break;
      }
      const feeRate = feeMultiplier * DEFAULT_TAKER_BASE_RATE;
      const effPrice = level.price * (1 + (1 - level.price) * feeRate);
      const maxCost = level.size * effPrice;

      if (remainingUsd <= maxCost) {
         totalShares += remainingUsd / effPrice;
         remainingUsd = 0;
         break;
      }

      totalShares += level.size;
      remainingUsd -= maxCost;
   }

   if (remainingUsd > 1e-6 || totalShares <= 0) {
      return "";
   }
   return totalShares.toFixed(2);
}

function selectKalshiMarkets(
   markets: readonly KalshiMarket[],
   threeWay: boolean | null,
   teamA: string | null,
   teamB: string | null,
): { ordered: KalshiMarket[]; isThreeWay: boolean } {
   const active = markets.filter((m) => m.status === "active" || m.status === "open");
   if (active.length === 0) {
      throw new Error("No active markets found in Kalshi event.");
   }

   if (active.length === 3 && threeWay !== false) {
      const tieIdx = active.findIndex(
         (m) =>
            /-TIE$|-DRAW$/i.test(m.ticker) ||
            /^(tie|draw)$/i.test((m.yes_sub_title ?? "").trim()) ||
            /\b(tie|draw)\b/i.test(m.title),
      );
      if (tieIdx === -1) {
         throw new Error("Could not identify Tie/Draw market in 3-way Kalshi event.");
      }
      const tieMarket = active[tieIdx]!;
      const teamMarkets = active.filter((_, idx) => idx !== tieIdx);
      const [first, second] = orderPairByTeams(
         { market: teamMarkets[0]!, label: teamMarkets[0]!.yes_sub_title || teamMarkets[0]!.title },
         { market: teamMarkets[1]!, label: teamMarkets[1]!.yes_sub_title || teamMarkets[1]!.title },
         teamA,
         teamB,
      );
      return { ordered: [first.market, tieMarket, second.market], isThreeWay: true };
   }

   if (active.length === 2) {
      const [first, second] = orderPairByTeams(
         { market: active[0]!, label: active[0]!.yes_sub_title || active[0]!.title },
         { market: active[1]!, label: active[1]!.yes_sub_title || active[1]!.title },
         teamA,
         teamB,
      );
      return { ordered: [first.market, second.market], isThreeWay: false };
   }

   throw new Error(`Unexpected Kalshi market count (${active.length}) for event.`);
}

async function fetchKalshiQuote(ctx: VenueFetchContext): Promise<VenueQuoteResult> {
   const eventTicker = ctx.id.trim().toUpperCase();
   const eventRes = await fetch(
      `${KALSHI_API}/events/${encodeURIComponent(eventTicker)}?with_nested_markets=true`,
   );
   if (!eventRes.ok) {
      throw new Error(`Kalshi event API returned ${eventRes.status} ${eventRes.statusText} for ${eventTicker}`);
   }
   const eventBody = (await eventRes.json()) as KalshiEventResponse;
   const markets = eventBody.event?.markets ?? eventBody.markets ?? [];
   const { ordered, isThreeWay } = selectKalshiMarkets(markets, ctx.threeWay, ctx.teamA, ctx.teamB);
   const feeMultiplier = await fetchSeriesFeeMultiplier(eventBody.event?.series_ticker);

   const prices = await Promise.all(
      ordered.map(async (m) => {
         const obRes = await fetch(`${KALSHI_API}/markets/${encodeURIComponent(m.ticker)}/orderbook`);
         if (!obRes.ok) {
            return "";
         }
         const ob = (await obRes.json()) as KalshiOrderbookResponse;
         return calcPayoutFromNoBids(ob.orderbook_fp?.no_dollars ?? [], ctx.stake, feeMultiplier);
      }),
   );

   return {
      name: "Kalshi",
      logo: KALSHI_LOGO_DATA_URI,
      prices,
      combos: true,
      threeWay: isThreeWay,
      group: "other",
   };
}

export const kalshiVenue: VenueFetcher = {
   key: "kalshi",
   label: "Kalshi",
   combos: true,
   group: "other",
   search: searchKalshiEvent,
   fetch: fetchKalshiQuote,
};
