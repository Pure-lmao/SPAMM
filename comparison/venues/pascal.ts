import { createInterface } from "node:readline/promises";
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

function parseTeamCodesFromEventSymbol(eventSymbol: string): [string, string] | null {
   const parts = eventSymbol.split("_").filter(Boolean);
   const dateIdx = parts.findIndex((p) => /^\d{2}[A-Z]{3}\d{2}$/i.test(p));
   const pairToken = dateIdx !== -1 ? parts[dateIdx + 1] : parts[parts.length - 2];

   if (!pairToken || pairToken.length < 4 || pairToken.length % 2 !== 0) {
      return null;
   }

   const mid = pairToken.length / 2;
   return [pairToken.slice(0, mid), pairToken.slice(mid)];
}

async function promptForTeamSymbols(eventSymbol: string): Promise<string[] | null> {
   if (!process.stdin.isTTY) {
      console.warn(`  [Pascal] Could not derive team codes from "${eventSymbol}" (skipping)`);
      return null;
   }
   const rl = createInterface({ input: process.stdin, output: process.stdout });
   try {
      const answer = await rl.question(
         `Pascal event "${eventSymbol}" — enter team symbols split by , (or Enter to skip): `,
      );
      const symbols = answer
         .split(",")
         .map((s: string) => s.trim())
         .filter(Boolean);
      return symbols.length > 0 ? symbols : null;
   } finally {
      rl.close();
   }
}

async function buildMarketSymbols(
   rawId: string,
   threeWay: boolean | null,
): Promise<{ symbols: string[]; drawSymbol: string | null } | null> {
   const trimmed = rawId.trim();
   if (trimmed.includes(",")) {
      const explicit = trimmed.split(",").map((s) => s.trim()).filter(Boolean);
      return { symbols: explicit, drawSymbol: null };
   }

   const parsed = parseTeamCodesFromEventSymbol(trimmed);
   if (parsed) {
      const [codeA, codeB] = parsed;
      const symA = `${trimmed}.${codeA}`;
      const symB = `${trimmed}.${codeB}`;
      const symDraw = `${trimmed}.DRAW`;

      if (threeWay === false) {
         return { symbols: [symA], drawSymbol: null };
      }
      return { symbols: [symA, symDraw, symB], drawSymbol: symDraw };
   }

   const entered = await promptForTeamSymbols(trimmed);
   if (!entered) {
      return null;
   }

   const toMarketSymbol = (s: string): string => (s.includes(".") ? s : `${trimmed}.${s}`);
   if (entered.length === 2) {
      const symA = toMarketSymbol(entered[0]!);
      const symB = toMarketSymbol(entered[1]!);
      const symDraw = `${trimmed}.DRAW`;

      if (threeWay === false) {
         return { symbols: [symA], drawSymbol: null };
      }
      return { symbols: [symA, symDraw, symB], drawSymbol: symDraw };
   }

   const symbols = entered.map(toMarketSymbol);
   const drawSymbol = symbols.find((s) => s.toUpperCase().endsWith(".DRAW")) ?? null;
   return { symbols, drawSymbol };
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

function getTakerFeeRate(book: PascalBook | undefined): number {
   const feeRate = book?.spec?.taker_fee_rate !== undefined
      ? Number(book.spec.taker_fee_rate)
      : DEFAULT_TAKER_FEE_RATE;
   return Number.isFinite(feeRate) && feeRate >= 0 ? feeRate : DEFAULT_TAKER_FEE_RATE;
}

function calcPayoutFromBids(
   bids: readonly [string, string][],
   stake: number,
   takerFeeRate: number,
): string {
   const syntheticAsks: Array<[string, string]> = bids
      .map(([priceStr, sizeStr]): [number, string] => [1 - Number(priceStr), sizeStr])
      .filter(([noPrice]) => Number.isFinite(noPrice) && noPrice > 0 && noPrice < 1)
      .sort((a, b) => a[0] - b[0])
      .map(([noPrice, sizeStr]) => [String(noPrice), sizeStr]);

   return calcPayoutFromAsks(syntheticAsks, stake, takerFeeRate);
}

async function fetchPascalBook(symbol: string): Promise<PascalBook | null> {
   const qs = new URLSearchParams({ symbols: symbol });
   const res = await fetch(`${PASCAL_BOOKS_API}?${qs.toString()}`);
   if (res.status === 422 || res.status === 404) {
      return null;
   }
   if (!res.ok) {
      throw new Error(`Pascal books API returned ${res.status} ${res.statusText}`);
   }
   const body = (await res.json()) as PascalBooksResponse;
   return body.data?.books?.[symbol] ?? null;
}

async function fetchPascalQuote(ctx: VenueFetchContext): Promise<VenueQuoteResult | null> {
   const built = await buildMarketSymbols(ctx.id, ctx.threeWay);
   if (!built) {
      return null;
   }
   const { symbols, drawSymbol } = built;

   let isThreeWay = false;
   let prices: string[];

   if (ctx.threeWay === true || (ctx.threeWay === null && symbols.length === 3 && drawSymbol === null)) {
      const books = await Promise.all(symbols.map(fetchPascalBook));
      isThreeWay = symbols.length === 3;
      prices = books.map((book) =>
         book?.asks?.length ? calcPayoutFromAsks(book.asks, ctx.stake, getTakerFeeRate(book)) : "",
      );
   } else if (ctx.threeWay === null && drawSymbol !== null) {
      const symA = symbols[0]!;
      const symB = symbols[2] ?? symbols[1];
      const [bookA, drawBook] = await Promise.all([
         fetchPascalBook(symA),
         fetchPascalBook(drawSymbol),
      ]);

      if (drawBook?.asks?.length) {
         const bookB = symB ? await fetchPascalBook(symB) : null;
         isThreeWay = true;
         prices = [bookA, drawBook, bookB].map((book) =>
            book?.asks?.length ? calcPayoutFromAsks(book.asks, ctx.stake, getTakerFeeRate(book)) : "",
         );
      } else if (!bookA && symB) {
         const bookB = await fetchPascalBook(symB);
         const feeB = getTakerFeeRate(bookB ?? undefined);
         prices = [
            bookB?.bids?.length ? calcPayoutFromBids(bookB.bids, ctx.stake, feeB) : "",
            bookB?.asks?.length ? calcPayoutFromAsks(bookB.asks, ctx.stake, feeB) : "",
         ];
      } else {
         const feeA = getTakerFeeRate(bookA ?? undefined);
         prices = [
            bookA?.asks?.length ? calcPayoutFromAsks(bookA.asks, ctx.stake, feeA) : "",
            bookA?.bids?.length ? calcPayoutFromBids(bookA.bids, ctx.stake, feeA) : "",
         ];
      }
   } else {
      const symA = symbols[0]!;
      const symB = symbols[1];
      const [bookA, bookB] = await Promise.all([
         fetchPascalBook(symA),
         symB ? fetchPascalBook(symB) : Promise.resolve(null),
      ]);

      if (!bookA && bookB) {
         const feeB = getTakerFeeRate(bookB);
         prices = [
            bookB.bids?.length ? calcPayoutFromBids(bookB.bids, ctx.stake, feeB) : "",
            bookB.asks?.length ? calcPayoutFromAsks(bookB.asks, ctx.stake, feeB) : "",
         ];
      } else {
         const feeA = getTakerFeeRate(bookA ?? undefined);
         const priceA = bookA?.asks?.length
            ? calcPayoutFromAsks(bookA.asks, ctx.stake, feeA)
            : "";
         const priceB = bookB?.asks?.length
            ? calcPayoutFromAsks(bookB.asks, ctx.stake, getTakerFeeRate(bookB))
            : bookA?.bids?.length
               ? calcPayoutFromBids(bookA.bids, ctx.stake, feeA)
               : "";
         prices = [priceA, priceB];
      }
   }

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
