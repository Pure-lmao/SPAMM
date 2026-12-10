import { fetchImageAsDataUri } from "../lib/logos";
import { orderPairByTeams, proximityScoreMs, titleMatchesBothTeams } from "../lib/match";
import type { VenueFetchContext, VenueFetcher, VenueQuoteResult, VenueSearchContext } from "../lib/types";

const GAMMA_API = "https://gamma-api.polymarket.com";
const CLOB_API = "https://clob.polymarket.com";
const POLY_LOGO_URL = "https://polymarket.com/icons/apple-touch-icon.png";

type GammaFeeSchedule = {
   exponent?: number;
   rate?: number;
   takerOnly?: boolean;
};

type GammaMarket = {
   id: string;
   question: string;
   groupItemTitle?: string;
   sportsMarketType?: string;
   outcomes?: string | string[];
   clobTokenIds?: string | string[];
   active?: boolean;
   closed?: boolean;
   feesEnabled?: boolean;
   feeSchedule?: GammaFeeSchedule;
};

type GammaEvent = {
   slug: string;
   title: string;
   active?: boolean;
   closed?: boolean;
   startDate?: string;
   endDate?: string;
   markets?: GammaMarket[];
};

type GammaSearchResponse = {
   events?: GammaEvent[];
};

type ClobBookResponse = {
   asks?: Array<{ price: string; size: string }>;
};

type PolyOutcomeTarget = {
   tokenId: string;
   label: string;
   feeRate: number;
   feeExponent: number;
};

function parseStringArray(raw: string | string[] | undefined): string[] {
   if (Array.isArray(raw)) {
      return raw.map(String);
   }
   if (typeof raw === "string") {
      try {
         const parsed = JSON.parse(raw) as unknown;
         return Array.isArray(parsed) ? parsed.map(String) : [];
      } catch {
         return [];
      }
   }
   return [];
}

function parseSlugDateMs(slug: string): number | null {
   const m = slug.match(/(\d{4})-(\d{2})-(\d{2})$/);
   if (!m) {
      return null;
   }
   return Date.UTC(Number(m[1]), Number(m[2]) - 1, Number(m[3]), 18, 0, 0);
}

async function searchPolymarketEvent(ctx: VenueSearchContext): Promise<string | null> {
   const query = `${ctx.teamA} ${ctx.teamB}`.trim();
   const qs = new URLSearchParams({ q: query });
   const res = await fetch(`${GAMMA_API}/public-search?${qs.toString()}`);
   if (!res.ok) {
      return null;
   }
   const body = (await res.json()) as GammaSearchResponse;
   const events = body.events ?? [];

   let bestSlug: string | null = null;
   let bestScore = -Infinity;

   for (const ev of events) {
      if (!ev.slug || ev.closed === true || ev.active === false) {
         continue;
      }
      if (!titleMatchesBothTeams(ev.title ?? "", ctx.teamA, ctx.teamB)) {
         continue;
      }
      const dateMs = parseSlugDateMs(ev.slug) ?? (ev.endDate ? Date.parse(ev.endDate) : null);
      const score = proximityScoreMs(dateMs);
      if (score > bestScore) {
         bestScore = score;
         bestSlug = ev.slug;
      }
   }

   return bestSlug;
}

function marketFeeParams(m: GammaMarket): { feeRate: number; feeExponent: number } {
   if (m.feesEnabled === false) {
      return { feeRate: 0, feeExponent: 1 };
   }
   const rate = typeof m.feeSchedule?.rate === "number" && Number.isFinite(m.feeSchedule.rate)
      ? m.feeSchedule.rate
      : 0;
   const exponent = typeof m.feeSchedule?.exponent === "number" && Number.isFinite(m.feeSchedule.exponent)
      ? m.feeSchedule.exponent
      : 1;
   return { feeRate: rate, feeExponent: exponent };
}

function selectPolymarketTargets(
   markets: readonly GammaMarket[],
   threeWay: boolean | null,
   teamA: string | null,
   teamB: string | null,
): { targets: PolyOutcomeTarget[]; isThreeWay: boolean } {
   const ml = markets.filter(
      (m) =>
         m.closed !== true &&
         m.active !== false &&
         (m.sportsMarketType === "moneyline" || m.sportsMarketType === "winner"),
   );
   if (ml.length === 0) {
      throw new Error("No open moneyline markets found in Polymarket event.");
   }

   if (ml.length === 3 && threeWay !== false) {
      const drawIdx = ml.findIndex((m) => /\b(draw|tie)\b/i.test(`${m.groupItemTitle ?? ""} ${m.question ?? ""}`));
      if (drawIdx === -1) {
         throw new Error("Could not identify Draw market in 3-way Polymarket event.");
      }
      const drawM = ml[drawIdx]!;
      const teamMs = ml.filter((_, idx) => idx !== drawIdx);

      const toYesTarget = (m: GammaMarket): PolyOutcomeTarget => {
         const tokens = parseStringArray(m.clobTokenIds);
         if (!tokens[0]) {
            throw new Error(`Missing CLOB token id for Polymarket market ${m.id}`);
         }
         return {
            tokenId: tokens[0],
            label: m.groupItemTitle || m.question,
            ...marketFeeParams(m),
         };
      };

      const [first, second] = orderPairByTeams(toYesTarget(teamMs[0]!), toYesTarget(teamMs[1]!), teamA, teamB);
      return { targets: [first, toYesTarget(drawM), second], isThreeWay: true };
   }

   if (ml.length === 2) {
      const toYesTarget = (m: GammaMarket): PolyOutcomeTarget => {
         const tokens = parseStringArray(m.clobTokenIds);
         if (!tokens[0]) {
            throw new Error(`Missing CLOB token id for Polymarket market ${m.id}`);
         }
         return {
            tokenId: tokens[0],
            label: m.groupItemTitle || m.question,
            ...marketFeeParams(m),
         };
      };
      const [first, second] = orderPairByTeams(toYesTarget(ml[0]!), toYesTarget(ml[1]!), teamA, teamB);
      return { targets: [first, second], isThreeWay: false };
   }

   if (ml.length === 1) {
      const m = ml[0]!;
      const tokens = parseStringArray(m.clobTokenIds);
      const outcomes = parseStringArray(m.outcomes);
      if (tokens.length < 2) {
         throw new Error(`Expected 2 CLOB token ids for 2-way Polymarket market ${m.id}`);
      }
      const fee = marketFeeParams(m);
      const [first, second] = orderPairByTeams(
         { tokenId: tokens[0]!, label: outcomes[0] ?? "Team A", ...fee },
         { tokenId: tokens[1]!, label: outcomes[1] ?? "Team B", ...fee },
         teamA,
         teamB,
      );
      return { targets: [first, second], isThreeWay: false };
   }

   throw new Error(`Unexpected Polymarket moneyline market count (${ml.length}).`);
}

/**
 * Walk Polymarket CLOB asks (sorted ascending by price) spending exactly `stake` USD.
 * Taker fee per fill: `size * feeRate * (price * (1 - price)) ** exponent`.
 */
function calcPayoutFromClobAsks(
   rawAsks: readonly { price: string; size: string }[],
   stake: number,
   feeRate: number,
   feeExponent: number,
): string {
   const asks = rawAsks
      .map((a) => ({ price: Number(a.price), size: Number(a.size) }))
      .filter((a) => Number.isFinite(a.price) && a.price > 0 && a.price < 1 && Number.isFinite(a.size) && a.size > 0)
      .sort((a, b) => a.price - b.price);

   let remainingUsd = stake;
   let totalShares = 0;

   for (const level of asks) {
      if (remainingUsd <= 1e-12) {
         break;
      }
      const feePerShare = feeRate > 0 ? feeRate * Math.pow(level.price * (1 - level.price), feeExponent) : 0;
      const effPrice = level.price + feePerShare;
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

async function fetchPolymarketQuote(ctx: VenueFetchContext): Promise<VenueQuoteResult> {
   const slug = ctx.id.trim();
   const eventRes = await fetch(`${GAMMA_API}/events/slug/${encodeURIComponent(slug)}`);
   if (!eventRes.ok) {
      throw new Error(`Polymarket Gamma API returned ${eventRes.status} ${eventRes.statusText} for ${slug}`);
   }
   const event = (await eventRes.json()) as GammaEvent;
   const { targets, isThreeWay } = selectPolymarketTargets(event.markets ?? [], ctx.threeWay, ctx.teamA, ctx.teamB);

   const prices = await Promise.all(
      targets.map(async (t) => {
         const bookRes = await fetch(`${CLOB_API}/book?token_id=${encodeURIComponent(t.tokenId)}`);
         if (!bookRes.ok) {
            return "";
         }
         const book = (await bookRes.json()) as ClobBookResponse;
         return calcPayoutFromClobAsks(book.asks ?? [], ctx.stake, t.feeRate, t.feeExponent);
      }),
   );

   const logo = (await fetchImageAsDataUri(POLY_LOGO_URL)) ?? "";

   return {
      name: "Polymarket",
      logo,
      prices,
      combos: true,
      threeWay: isThreeWay,
      group: "other",
   };
}

export const polymarketVenue: VenueFetcher = {
   key: "polymarket",
   label: "Polymarket",
   combos: true,
   group: "other",
   search: searchPolymarketEvent,
   fetch: fetchPolymarketQuote,
};
