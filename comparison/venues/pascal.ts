import { fetchImageAsDataUri } from "../lib/logos";
import { proximityScoreMs, titleMatchesBothTeams } from "../lib/match";
import type { VenueFetchContext, VenueFetcher, VenueQuoteResult, VenueSearchContext } from "../lib/types";

const PASCAL_BOOKS_API = "https://data.pascal.trade/api/v1/books";
const PASCAL_SEARCH_API = "https://data.pascal.trade/api/v1/markets/text-search";
const PASCAL_LOGO_URL = "https://app.pascal.trade/pascalFavicon.svg";
const DEFAULT_TAKER_FEE_RATE = 0.02;

type PascalBook = {
   asks?: Array<[string, string]>;
   bids?: Array<[string, string]>;
   spec?: {
      symbol?: string;
      taker_fee_rate?: string;
      maker_rebate_share?: string;
   };
};

type PascalBooksResponse = {
   status?: string;
   data?: {
      books?: Record<string, PascalBook>;
   };
};

type PascalSearchResponse = {
   data?: Array<{
      symbol?: string;
      display_attributes?: {
         event_description?: string;
         expected_event_start_time_ms?: string;
         game_page?: {
            game_description?: string;
            section_id?: string;
         };
      };
   }>;
};

async function searchPascalEvent(ctx: VenueSearchContext): Promise<string | null> {
   const rawQuery = `${ctx.teamA} ${ctx.teamB}`.trim();
   const query = rawQuery.length <= 32 ? rawQuery : rawQuery.slice(0, 32).trim();
   const res = await fetch(PASCAL_SEARCH_API, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ query }),
   });
   if (!res.ok) {
      return null;
   }
   const body = (await res.json()) as PascalSearchResponse;
   const items = body.data ?? [];

   let bestEventSymbol: string | null = null;
   let bestScore = -Infinity;

   for (const item of items) {
      const sym = item.symbol?.trim();
      if (!sym || !sym.includes(".")) {
         continue;
      }
      const eventSymbol = sym.slice(0, sym.lastIndexOf("."));
      const isMl = /_ML$/i.test(eventSymbol) || /money-?line/i.test(item.display_attributes?.game_page?.section_id ?? "");
      if (!isMl) {
         continue;
      }
      const desc =
         item.display_attributes?.game_page?.game_description ??
         item.display_attributes?.event_description ??
         "";
      if (!titleMatchesBothTeams(desc, ctx.teamA, ctx.teamB)) {
         continue;
      }
      const startMs = item.display_attributes?.expected_event_start_time_ms
         ? Number(item.display_attributes.expected_event_start_time_ms)
         : null;
      const score = (/_ML$/i.test(eventSymbol) ? 30 : 0) + proximityScoreMs(startMs);
      if (score > bestScore) {
         bestScore = score;
         bestEventSymbol = eventSymbol;
      }
   }

   return bestEventSymbol;
}

function parseTeamCodesFromEventSymbol(eventSymbol: string): [string, string] {
   const parts = eventSymbol.split("_").filter(Boolean);
   const dateIdx = parts.findIndex((p) => /^\d{2}[A-Z]{3}\d{2}$/i.test(p));
   const pairToken = dateIdx !== -1 ? parts[dateIdx + 1] : parts[parts.length - 2];

   if (!pairToken || pairToken.length < 4 || pairToken.length % 2 !== 0) {
      throw new Error(
         `Could not derive team codes from Pascal event symbol "${eventSymbol}". Expected format like UCL_26DEC09_ARSRMA_ML.`,
      );
   }

   const mid = pairToken.length / 2;
   return [pairToken.slice(0, mid), pairToken.slice(mid)];
}

function buildMarketSymbols(
   rawId: string,
   threeWay: boolean | null,
): { symbols: string[]; drawSymbol: string | null } {
   const trimmed = rawId.trim();
   if (trimmed.includes(",")) {
      const explicit = trimmed.split(",").map((s) => s.trim()).filter(Boolean);
      return { symbols: explicit, drawSymbol: null };
   }

   const [codeA, codeB] = parseTeamCodesFromEventSymbol(trimmed);
   const symA = `${trimmed}.${codeA}`;
   const symB = `${trimmed}.${codeB}`;
   const symDraw = `${trimmed}.DRAW`;

   if (threeWay === false) {
      return { symbols: [symA, symB], drawSymbol: null };
   }
   return { symbols: [symA, symDraw, symB], drawSymbol: symDraw };
}

/**
 * Walk ask levels spending exactly `stake` USD (fractional shares allowed).
 * Taker fee per fill: `size * price * (1 - price) * takerFeeRate`.
 */
function calcPayoutFromAsks(
   asks: readonly [string, string][],
   stake: number,
   takerFeeRate: number,
): string {
   let remainingUsd = stake;
   let totalShares = 0;

   for (const [priceStr, sizeStr] of asks) {
      if (remainingUsd <= 1e-12) {
         break;
      }
      const price = Number(priceStr);
      const availShares = Number(sizeStr);
      if (!Number.isFinite(price) || price <= 0 || price >= 1 || !Number.isFinite(availShares) || availShares <= 0) {
         continue;
      }

      const effPrice = price * (1 + (1 - price) * takerFeeRate);
      const maxCost = availShares * effPrice;

      if (remainingUsd <= maxCost) {
         totalShares += remainingUsd / effPrice;
         remainingUsd = 0;
         break;
      }

      totalShares += availShares;
      remainingUsd -= maxCost;
   }

   if (remainingUsd > 1e-6 || totalShares <= 0) {
      return "";
   }
   return totalShares.toFixed(2);
}

async function fetchPascalQuote(ctx: VenueFetchContext): Promise<VenueQuoteResult> {
   const { symbols, drawSymbol } = buildMarketSymbols(ctx.id, ctx.threeWay);
   const qs = new URLSearchParams({ symbols: symbols.join(",") });
   const res = await fetch(`${PASCAL_BOOKS_API}?${qs.toString()}`);
   if (!res.ok) {
      throw new Error(`Pascal books API returned ${res.status} ${res.statusText}`);
   }

   const body = (await res.json()) as PascalBooksResponse;
   const books = body.data?.books ?? {};

   let activeSymbols = symbols;
   let isThreeWay = symbols.length === 3;
   if (ctx.threeWay === null && drawSymbol !== null) {
      const drawBook = books[drawSymbol];
      if (!drawBook || !drawBook.asks?.length) {
         activeSymbols = symbols.filter((s) => s !== drawSymbol);
         isThreeWay = false;
      }
   }

   const prices = activeSymbols.map((sym) => {
      const book = books[sym];
      if (!book?.asks?.length) {
         return "";
      }
      const feeRate = book.spec?.taker_fee_rate !== undefined
         ? Number(book.spec.taker_fee_rate)
         : DEFAULT_TAKER_FEE_RATE;
      const validFee = Number.isFinite(feeRate) && feeRate >= 0 ? feeRate : DEFAULT_TAKER_FEE_RATE;
      return calcPayoutFromAsks(book.asks, ctx.stake, validFee);
   });

   const logo = (await fetchImageAsDataUri(PASCAL_LOGO_URL)) ?? "";

   return {
      name: "Pascal",
      logo,
      prices,
      combos: false,
      threeWay: isThreeWay,
      group: "solana",
   };
}

export const pascalVenue: VenueFetcher = {
   key: "pascal",
   label: "Pascal",
   combos: false,
   group: "solana",
   search: searchPascalEvent,
   fetch: fetchPascalQuote,
};
