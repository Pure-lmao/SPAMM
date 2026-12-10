import { fetchImageAsDataUri } from "../lib/logos";
import { orderPairByTeams, proximityScoreMs, titleMatchesBothTeams } from "../lib/match";
import type { VenueFetchContext, VenueFetcher, VenueQuoteResult, VenueSearchContext } from "../lib/types";

const JUP_PREDICTION_API = "https://api.jup.ag/prediction/v1";
const USDC_MINT = "EPjFWdd5AufqSSqeM2qN1xzybapC8G4wEGGkZwyTDt1v";
const MICRO_USD = 1_000_000;
const JUP_LOGO_URL = "https://static.jup.ag/jup/icon.png";

type JupMarket = {
   marketId: string;
   status: string;
   title: string;
   sportsMarketType: string | null;
   periodType: string | null;
   periodNumber: number | null;
   outcomes?: string[];
   comboStatus?: string;
   team?: {
      name?: string;
      imageUrl?: string;
      abbreviation?: string;
   } | null;
};

type JupEventResponse = {
   eventId: string;
   isActive?: boolean;
   beginAt?: string;
   metadata?: {
      title?: string;
      closeTime?: string;
   };
   markets?: JupMarket[];
};

type JupSearchResponse = {
   data?: JupEventResponse[];
};

async function searchJupiterEvent(ctx: VenueSearchContext): Promise<string | null> {
   const qs = new URLSearchParams({ query: `${ctx.teamA} ${ctx.teamB}`.trim() });
   const res = await fetch(`${JUP_PREDICTION_API}/events/search?${qs.toString()}`, {
      headers: jupHeaders(),
   });
   if (!res.ok) {
      return null;
   }
   const body = (await res.json()) as JupSearchResponse;
   const events = body.data ?? [];

   let bestId: string | null = null;
   let bestScore = -Infinity;

   for (const ev of events) {
      if (!ev.eventId || ev.isActive === false) {
         continue;
      }
      if (!titleMatchesBothTeams(ev.metadata?.title ?? "", ctx.teamA, ctx.teamB)) {
         continue;
      }
      const beginSec = ev.beginAt ? Number(ev.beginAt) : NaN;
      const timeMs = Number.isFinite(beginSec)
         ? beginSec * 1000
         : (ev.metadata?.closeTime ? Date.parse(ev.metadata.closeTime) : null);
      const score = proximityScoreMs(timeMs);
      if (score > bestScore) {
         bestScore = score;
         bestId = ev.eventId;
      }
   }

   return bestId;
}

type JupTradesResponse = {
   data?: Array<{ ownerPubkey?: string }>;
};

type JupOrderResponse = {
   order?: {
      newPayoutUsd?: string;
      payoutUsd?: string;
      contractsDecimal?: string;
      orderCostUsd?: string;
      estimatedTotalFeeUsd?: string;
   };
   code?: string;
   message?: string;
};

type OutcomeTarget = {
   marketId: string;
   isYes: boolean;
   label: string;
   logoUrl?: string;
};

function jupHeaders(): Record<string, string> {
   const headers: Record<string, string> = { "Content-Type": "application/json" };
   const apiKey = process.env.JUP_API_KEY?.trim();
   if (apiKey) {
      headers["x-api-key"] = apiKey;
   }
   return headers;
}

function selectMoneylineTargets(
   markets: readonly JupMarket[],
   threeWay: boolean | null,
   teamA: string | null,
   teamB: string | null,
): { targets: OutcomeTarget[]; isThreeWay: boolean; combos: boolean } {
   const openMl = markets.filter(
      (m) =>
         m.status === "open" &&
         (m.sportsMarketType === "moneyline" || m.sportsMarketType === "winner") &&
         m.periodType == null &&
         m.periodNumber == null,
   );

   if (openMl.length === 0) {
      throw new Error("No open moneyline markets found in Jupiter event.");
   }

   const combos = openMl.every((m) => m.comboStatus === "enabled");

   if (openMl.length === 3 && threeWay !== false) {
      const drawIdx = openMl.findIndex((m) => /^(draw|tie)$/i.test(m.title.trim()) || m.team == null);
      if (drawIdx === -1) {
         throw new Error("Could not identify Draw market in 3-way Jupiter event.");
      }
      const drawMarket = openMl[drawIdx]!;
      const teamMarkets = openMl.filter((_, idx) => idx !== drawIdx);
      const [home, away] = orderPairByTeams(
         {
            marketId: teamMarkets[0]!.marketId,
            isYes: true,
            label: teamMarkets[0]!.team?.name ?? teamMarkets[0]!.title,
            logoUrl: teamMarkets[0]!.team?.imageUrl,
         },
         {
            marketId: teamMarkets[1]!.marketId,
            isYes: true,
            label: teamMarkets[1]!.team?.name ?? teamMarkets[1]!.title,
            logoUrl: teamMarkets[1]!.team?.imageUrl,
         },
         teamA,
         teamB,
      );
      return {
         targets: [home, { marketId: drawMarket.marketId, isYes: true, label: "Draw" }, away],
         isThreeWay: true,
         combos,
      };
   }

   if (openMl.length === 2) {
      const [home, away] = orderPairByTeams(
         {
            marketId: openMl[0]!.marketId,
            isYes: true,
            label: openMl[0]!.team?.name ?? openMl[0]!.title,
            logoUrl: openMl[0]!.team?.imageUrl,
         },
         {
            marketId: openMl[1]!.marketId,
            isYes: true,
            label: openMl[1]!.team?.name ?? openMl[1]!.title,
            logoUrl: openMl[1]!.team?.imageUrl,
         },
         teamA,
         teamB,
      );
      return { targets: [home, away], isThreeWay: false, combos };
   }

   if (openMl.length === 1) {
      const m = openMl[0]!;
      const [o0, o1] = m.outcomes ?? ["Yes", "No"];
      const [home, away] = orderPairByTeams(
         { marketId: m.marketId, isYes: true, label: o0 ?? "Yes" },
         { marketId: m.marketId, isYes: false, label: o1 ?? "No" },
         teamA,
         teamB,
      );
      return { targets: [home, away], isThreeWay: false, combos };
   }

   throw new Error(`Unexpected Jupiter moneyline market count (${openMl.length}) for threeWay=${String(threeWay)}.`);
}

async function fetchCandidateQuoteWallets(): Promise<string[]> {
   const configured = process.env.JUP_QUOTE_WALLET?.trim();
   if (configured) {
      return [configured];
   }
   const res = await fetch(`${JUP_PREDICTION_API}/trades?limit=25`, { headers: jupHeaders() });
   if (!res.ok) {
      return [];
   }
   const body = (await res.json()) as JupTradesResponse;
   const seen = new Set<string>();
   const out: string[] = [];
   for (const t of body.data ?? []) {
      if (t.ownerPubkey && !seen.has(t.ownerPubkey)) {
         seen.add(t.ownerPubkey);
         out.push(t.ownerPubkey);
      }
   }
   return out;
}

async function postOrderQuote(
   ownerPubkey: string,
   marketId: string,
   isYes: boolean,
   depositAmountMicro: string,
): Promise<{ status: number; body: JupOrderResponse }> {
   const res = await fetch(`${JUP_PREDICTION_API}/orders`, {
      method: "POST",
      headers: jupHeaders(),
      body: JSON.stringify({
         ownerPubkey,
         marketId,
         isYes,
         isBuy: true,
         depositAmount: depositAmountMicro,
         depositMint: USDC_MINT,
      }),
   });
   const body = (await res.json()) as JupOrderResponse;
   return { status: res.status, body };
}

function parsePayoutFromOrder(body: JupOrderResponse): string {
   const microStr = body.order?.newPayoutUsd ?? body.order?.payoutUsd;
   if (microStr) {
      const micro = Number(microStr);
      if (Number.isFinite(micro) && micro > 0) {
         return (micro / MICRO_USD).toFixed(2);
      }
   }
   const contracts = Number(body.order?.contractsDecimal);
   if (Number.isFinite(contracts) && contracts > 0) {
      return contracts.toFixed(2);
   }
   return "";
}

async function fetchJupiterQuote(ctx: VenueFetchContext): Promise<VenueQuoteResult> {
   const eventId = ctx.id.trim();
   const eventRes = await fetch(`${JUP_PREDICTION_API}/events/${encodeURIComponent(eventId)}`, {
      headers: jupHeaders(),
   });
   if (!eventRes.ok) {
      throw new Error(`Jupiter event API returned ${eventRes.status} ${eventRes.statusText} for ${eventId}`);
   }
   const eventData = (await eventRes.json()) as JupEventResponse;
   const { targets, isThreeWay, combos } = selectMoneylineTargets(
      eventData.markets ?? [],
      ctx.threeWay,
      ctx.teamA,
      ctx.teamB,
   );

   const depositAmountMicro = String(Math.round(ctx.stake * MICRO_USD));
   const wallets = await fetchCandidateQuoteWallets();
   if (wallets.length === 0) {
      throw new Error("Could not find a funded Solana wallet for Jupiter order simulation. Set JUP_QUOTE_WALLET.");
   }

   let activeWallet: string | null = null;
   const prices: string[] = [];

   for (const target of targets) {
      let quoted: JupOrderResponse | null = null;

      if (activeWallet !== null) {
         const res = await postOrderQuote(activeWallet, target.marketId, target.isYes, depositAmountMicro);
         if (res.status === 200) {
            quoted = res.body;
         }
      }

      if (quoted === null) {
         for (const wallet of wallets) {
            const res = await postOrderQuote(wallet, target.marketId, target.isYes, depositAmountMicro);
            if (res.status === 200) {
               activeWallet = wallet;
               quoted = res.body;
               break;
            }
         }
      }

      if (quoted === null) {
         throw new Error(`Jupiter POST /orders failed for ${target.marketId} (${target.label})`);
      }

      prices.push(parsePayoutFromOrder(quoted));
   }

   const logo = (await fetchImageAsDataUri(JUP_LOGO_URL)) ?? "";
   const homeTarget = targets[0];
   const awayTarget = targets[targets.length - 1];

   return {
      name: "Jupiter",
      logo,
      prices,
      combos,
      threeWay: isThreeWay,
      group: "solana",
      teamA: homeTarget?.label,
      teamB: awayTarget?.label,
      logoAUrl: homeTarget?.logoUrl,
      logoBUrl: awayTarget?.logoUrl,
   };
}

export const jupiterVenue: VenueFetcher = {
   key: "jupiter",
   label: "Jupiter",
   combos: true,
   group: "solana",
   search: searchJupiterEvent,
   fetch: fetchJupiterQuote,
};
