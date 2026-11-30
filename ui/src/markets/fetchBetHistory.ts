import { Address } from "@solana/connector";
import { address, type Address as KitAddress, type Rpc, type SolanaRpcApi } from "@solana/kit";
import {
   PROMO_BOOST,
   PROMO_FREEBET,
   getBetsData,
   getParlaysData,
   type BetAccountData,
   type BetResult,
   type MarketId,
   type ParlayBetAccountData,
} from "spamm-aggregator-sdk";
import { mapBoostAccountToIssuerAuth, mapFreebetAccountToIssuerAuth } from "../betting/freebets";
import { type BetRecord, type Selection } from "../../../api/realIndexer";

import { LABS_DOMAIN } from "../network";

export type WalletParlayLeg = {
   marketId: MarketId;
   side: number;
   /** Per-leg scaled odds; `0n` is a same-event SGP companion. `null` when history omitted it. */
   oddsScaled: bigint | null;
   result?: BetResult | null;
};

export type WalletSingleRow = {
   kind: "single";
   address: string;
   data: BetAccountData;
   issuerAuth?: KitAddress;
   finalPayout?: bigint | null;
   historySig?: string;
};

export type WalletParlayRow = {
   kind: "parlay";
   address: string;
   betId: bigint;
   timestamp: number;
   amount: bigint;
   payout: bigint;
   result: BetResult;
   legs: readonly WalletParlayLeg[];
   /** Present when loaded from chain (open bets); used for settle. */
   account?: ParlayBetAccountData;
   issuerAuth?: KitAddress;
   promoType?: number;
   promoId?: number;
   finalPayout?: bigint | null;
   historySig?: string;
};

export type WalletBetRow = WalletSingleRow | WalletParlayRow;

function promoAccountOf(row: WalletBetRow, promoType: number): Address | null {
   if (row.kind === "single") {
      return row.data.promoType === promoType ? row.data.promoAccount : null;
   }
   const type = row.promoType ?? row.account?.promoType ?? 0;
   return type === promoType ? row.account?.promoAccount ?? null : null;
}

export function walletBetRowBetId(row: WalletBetRow): bigint {
   return row.kind === "single" ? row.data.betId : row.betId;
}

export function walletBetRowTimestamp(row: WalletBetRow): number {
   return row.kind === "single" ? row.data.timestamp : row.timestamp;
}

export function walletBetRowResult(row: WalletBetRow): BetResult {
   return row.kind === "single" ? row.data.result : row.result;
}

export function sortWalletBetRows<T extends WalletBetRow>(rows: readonly T[]): T[] {
   return [...rows].sort((a, b) => {
      const aTs = walletBetRowTimestamp(a);
      const bTs = walletBetRowTimestamp(b);
      return aTs < bTs ? 1 : aTs > bTs ? -1 : 0;
   });
}

export function parlayLegsFromAccount(p: ParlayBetAccountData): readonly WalletParlayLeg[] {
   return p.legs.slice(0, p.numLegs).map((leg) => ({
      marketId: leg.marketId,
      side: leg.side,
      oddsScaled: leg.oddsScaled,
      result: leg.result,
   }));
}

function toBigIntField(value: unknown, label: string): bigint {
   if (value === undefined || value === null) {
      throw new Error(`Cannot convert undefined to a BigInt (${label})`);
   }
   return BigInt(value as string | number | bigint);
}

function optionalBigIntField(value: unknown): bigint | null {
   if (value === undefined || value === null || value === "") {
      return null;
   }
   try {
      return toBigIntField(value, "odds_scaled");
   } catch {
      return null;
   }
}

/** API/DB may return selections as a JSON string; normalize before mapping to wallet rows. */
export function parseSelectionsField(raw: unknown): Selection[] {
   let parsed: unknown = raw;
   if (typeof parsed === "string") {
      try {
         parsed = JSON.parse(parsed);
      } catch {
         return [];
      }
   }
   if (!Array.isArray(parsed)) {
      return [];
   }
   const out: Selection[] = [];
   for (const item of parsed) {
      if (item == null || typeof item !== "object") {
         continue;
      }
      const r = item as Record<string, unknown>;
      const sport_id = Number(r.sport_id ?? r.sportId);
      const league_id = Number(r.league_id ?? r.leagueId);
      const event_id = Number(r.event_id ?? r.eventId);
      const mkt_id = Number(r.mkt_id ?? r.mktId);
      const period_id = Number(r.period_id ?? r.periodId);
      const player_id = Number(r.player_id ?? r.playerId);
      const side = Number(r.side);
      if (
         !Number.isFinite(sport_id) ||
         !Number.isFinite(league_id) ||
         !Number.isFinite(event_id) ||
         !Number.isFinite(mkt_id) ||
         !Number.isFinite(period_id) ||
         !Number.isFinite(player_id) ||
         !Number.isFinite(side)
      ) {
         continue;
      }
      const isRaw = r.is_pregame ?? r.isPregame;
      out.push({
         sport_id,
         league_id,
         event_id,
         mkt_id,
         period_id,
         player_id,
         is_pregame: isRaw === 1 || isRaw === true ? 1 : 0,
         operator: String(r.operator ?? ""),
         mint: String(r.mint ?? ""),
         side,
         event_state_sequence: Number(r.event_state_sequence ?? r.eventStateSequence ?? 0) || 0,
         event_game_state: { gamePhase: "", homePrimary: 0, awayPrimary: 0, homeSecondary: 0, awaySecondary: 0 },
         odds_scaled: optionalBigIntField(r.odds_scaled ?? r.oddsScaled),
         result: r.result == null || r.result === "" ? null : Number(r.result) as BetResult,
      });
   }
   return out;
}

export function normalizeBetRecordFromApi(raw: unknown): BetRecord | null {
   if (raw == null || typeof raw !== "object") {
      return null;
   }
   const r = raw as Record<string, unknown>;
   const selections = parseSelectionsField(r.selections);
   if (selections.length === 0) {
      return null;
   }
   if (r.id == null || r.bet_id == null || r.user_address == null || typeof r.signal_signer !== "string" || r.signal_signer === "") {
      return null;
   }
   const operator = typeof r.operator === "string" ? r.operator : "";
   const mint = typeof r.mint === "string" ? r.mint : "";
   if (operator === "" || mint === "") {
      return null;
   }
   const amount_requested = Number(r.amount_requested);
   const amount_filled = Number(r.amount_filled);
   const min_odds_requested = Number(r.min_odds_requested);
   const payout = Number(r.payout);
   const result = Number(r.result);
   if (
      !Number.isFinite(amount_requested) ||
      !Number.isFinite(amount_filled) ||
      !Number.isFinite(min_odds_requested) ||
      !Number.isFinite(payout) ||
      !Number.isFinite(result)
   ) {
      return null;
   }
   const typeRaw = r.type;
   const type: BetRecord["type"] =
      typeRaw === "parlay" || (typeRaw == null && selections.length > 1) ? "parlay" : "single";

   return {
      id: String(r.id),
      bet_id: toBigIntField(r.bet_id, "bet_id"),
      type,
      user_address: String(r.user_address),
      signal_signer: r.signal_signer,
      operator,
      mint,
      selections,
      amount_requested,
      amount_filled,
      min_odds_requested,
      payout,
      freebet_id: Number(r.freebet_id ?? 0),
      promo_type: Number(r.promo_type ?? (Number(r.freebet_id ?? 0) !== 0 ? PROMO_FREEBET : 0)),
      timestamp: Number(r.timestamp),
      result: result as BetResult,
      fillers: [],
      created_at: Number(r.created_at),
      created_sig: String(r.created_sig ?? ""),
      graded_at: r.graded_at == null ? null : Number(r.graded_at),
      graded_sig: r.graded_sig == null ? null : String(r.graded_sig),
      final_payout: r.final_payout == null ? null : Number(r.final_payout),
      claimed_at: r.claimed_at == null ? null : Number(r.claimed_at),
      claimed_sig: r.claimed_sig == null ? null : String(r.claimed_sig),
      last_update_slot: Number(r.last_update_slot),
      status: String(r.status) as BetRecord["status"],
   };
}

export function selectionToMarketId(sel: Selection): MarketId {
   return {
      eventId: {
         sport: sel.sport_id,
         league: sel.league_id,
         event: toBigIntField(sel.event_id, "event_id"),
      },
      player: toBigIntField(sel.player_id, "player_id"),
      mkt: sel.mkt_id,
      period: sel.period_id,
      isPregame: Boolean(sel.is_pregame),
      operator: address(sel.operator),
      mint: address(sel.mint),
   };
}

function closedBetRecordToSingleRow(rec: BetRecord): WalletSingleRow | null {
   if (rec.selections.length === 0) {
      return null;
   }
   const sel = rec.selections[0]!;
   const amountFilled = toBigIntField(rec.amount_filled, "amount_filled");
   const historySig = rec.claimed_sig || rec.created_sig || undefined;
   const finalPayout = rec.final_payout == null ? null : toBigIntField(rec.final_payout, "final_payout");

   return {
      kind: "single",
      address: rec.id,
      historySig,
      finalPayout,
      data: {
         discriminator: 0,
         bump: 0,
         owner: rec.user_address as Address,
         signalSigner: address(rec.signal_signer),
         feepayer: rec.user_address as Address,
         betId: toBigIntField(rec.bet_id, "bet_id"),
         marketId: selectionToMarketId(sel),
         side: sel.side,
         amount: amountFilled,
         payout: toBigIntField(rec.payout, "payout"),
         timestamp: rec.timestamp,
         eventStateSequence: 0,
         eventGameState: {
            gamePhase: "",
            homePrimary: 0,
            awayPrimary: 0,
            homeSecondary: 0,
            awaySecondary: 0,
         },
         result: rec.result,
         promoType: rec.promo_type,
         promoAccount: address("11111111111111111111111111111111"),
         numFillers: 0,
         fillers: [],
      },
   };
}

function closedBetRecordToParlayRow(rec: BetRecord): WalletParlayRow | null {
   if (rec.selections.length === 0) {
      return null;
   }
   return {
      kind: "parlay",
      address: rec.id,
      betId: toBigIntField(rec.bet_id, "bet_id"),
      timestamp: rec.timestamp,
      amount: toBigIntField(rec.amount_filled, "amount_filled"),
      payout: toBigIntField(rec.payout, "payout"),
      result: rec.result,
      promoType: rec.promo_type,
      promoId: rec.freebet_id,
      finalPayout: rec.final_payout == null ? null : toBigIntField(rec.final_payout, "final_payout"),
      historySig: rec.claimed_sig || rec.created_sig || undefined,
      legs: rec.selections.map((sel) => ({
         marketId: selectionToMarketId(sel),
         side: sel.side,
         oddsScaled: sel.odds_scaled,
         result: sel.result,
      })),
   };
}

export function closedBetRecordToRow(rec: BetRecord): WalletBetRow | null {
   if (rec.type === "parlay") {
      return closedBetRecordToParlayRow(rec);
   }
   return closedBetRecordToSingleRow(rec);
}

/** Open singles + parlays for a wallet from chain. */
export async function fetchOpenWalletBets(
   rpc: Rpc<SolanaRpcApi>,
   userAddress: string,
): Promise<readonly WalletBetRow[]> {
   const user = address(userAddress);
   const [singles, parlays] = await Promise.all([getBetsData(rpc, { user }), getParlaysData(rpc, { user })]);
   const rows: WalletBetRow[] = [
      ...singles.map((r) => ({
         kind: "single" as const,
         address: String(r.address),
         data: r.data,
      })),
      ...parlays.map((r) => ({
         kind: "parlay" as const,
         address: String(r.address),
         betId: r.data.betId,
         timestamp: r.data.timestamp,
         amount: r.data.amount,
         payout: r.data.payout,
         result: r.data.result,
         legs: parlayLegsFromAccount(r.data),
         account: r.data,
      })),
   ];
   const freebetAccounts = rows.flatMap((row) => {
      const acct = promoAccountOf(row, PROMO_FREEBET);
      return acct == null ? [] : [acct];
   });
   const boostAccounts = rows.flatMap((row) => {
      const acct = promoAccountOf(row, PROMO_BOOST);
      return acct == null ? [] : [acct];
   });
   const [freebetIssuers, boostIssuers] = await Promise.all([
      mapFreebetAccountToIssuerAuth(rpc, user, freebetAccounts),
      mapBoostAccountToIssuerAuth(rpc, user, boostAccounts),
   ]);
   return sortWalletBetRows(
      rows.map((row) => {
         const freebet = promoAccountOf(row, PROMO_FREEBET);
         const boost = promoAccountOf(row, PROMO_BOOST);
         const issuerAuth = (freebet != null ? freebetIssuers.get(String(freebet)) : undefined)
            ?? (boost != null ? boostIssuers.get(String(boost)) : undefined);
         return issuerAuth == null ? row : { ...row, issuerAuth };
      }),
   );
}

export type ClosedBetHistoryPage = {
   rows: readonly WalletBetRow[];
   /** `created_at:id` cursor for the next older page. `null` when this page is the last. */
   next: string | null;
};

export type ClosedBetHistoryQuery = {
   limit?: number;
   before?: string | null;
   mint?: string;
   operator?: string;
};

/** One page of claimed bets (`/api/betHistory?user=&limit=&before=`). Newest first. */
export async function fetchClosedBetHistory(
   userAddress: string,
   query: ClosedBetHistoryQuery = {},
): Promise<ClosedBetHistoryPage> {
   const q = new URLSearchParams({ user: userAddress });
   if (query.limit != null) {
      q.set("limit", String(query.limit));
   }
   if (query.before != null && query.before !== "") {
      q.set("before", query.before);
   }
   if (query.mint != null && query.mint !== "") {
      q.set("mint", query.mint);
   }
   if (query.operator != null && query.operator !== "") {
      q.set("operator", query.operator);
   }
   const res = await fetch(`${LABS_DOMAIN}/api/betHistory?${q.toString()}`);
   if (!res.ok) {
      throw new Error(`${res.status} ${res.statusText}`);
   }
   const raw = (await res.json()) as unknown;
   if (raw == null || typeof raw !== "object" || !Array.isArray((raw as { accounts?: unknown }).accounts)) {
      throw new Error("Expected { accounts, next } from /api/betHistory");
   }
   const body = raw as { accounts: unknown[]; next?: unknown };
   const next = typeof body.next === "string" && body.next !== "" ? body.next : null;
   const records = body.accounts.map((item, i) => {
      const rec = normalizeBetRecordFromApi(item);
      if (rec == null) {
         console.warn("Dropped closed bet history row", i);
      }
      return rec;
   }).filter((rec): rec is BetRecord => rec !== null);
   return {
      rows: sortWalletBetRows(records.map(closedBetRecordToRow).filter((row): row is WalletBetRow => row !== null)),
      next,
   };
}
