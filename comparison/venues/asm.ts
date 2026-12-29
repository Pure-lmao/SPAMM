import {
   address,
   appendTransactionMessageInstructions,
   compileTransaction,
   createNoopSigner,
   createSolanaRpc,
   createTransactionMessage,
   getBase64EncodedWireTransaction,
   pipe,
   setTransactionMessageConfig,
   setTransactionMessageFeePayer,
   setTransactionMessageLifetimeUsingBlockhash,
   type Address,
   type Instruction,
   type Rpc,
   type SolanaRpcApi,
} from "@solana/kit";
import {
   decodeMarketQuotesProxyReturnData,
   getEventGameState,
   getGetMarketQuotesProxyIx,
   getMmListData,
   maxProxyMmsForMarketQuotes,
   MAX_NUMBER_OF_MMS_PROXY,
   numSidesForMkt,
   ODDS_SCALE,
   ONE_X2_DISPLAY_COLUMN_TO_CHAIN_SIDE,
   type MarketId,
   type ProxyMarketMmQuotes,
   type Sport,
} from "../../aggregator/sdk/ts/src/index";
import { loadAsmLogoDataUri } from "../lib/logos";
import { proximityScoreMs, titleMatchesBothTeams } from "../lib/match";
import type { Network, VenueFetchContext, VenueFetcher, VenueQuoteResult, VenueSearchContext } from "../lib/types";

const SOCCER_SPORT_ID = 1;
const MKT_ML = 0;
const MKT_1X2 = 1;
const USDC_DECIMALS = 1_000_000;
const MIN_QUOTE_AMOUNT = 100_000n;
const QUOTE_PROBE_BET_ID = 1n;
const QUOTE_PROBE_MIN_ODDS = ODDS_SCALE + 1n;
const DEFAULT_EVENT_STATE_SEQUENCE = 1;
const EVENT_GAME_STATE_PG = getEventGameState("PG", 0, 0, 0, 0);
const MAX_COMPUTE_UNIT_LIMIT = 1_400_000;
const MAX_LOADED_ACCOUNTS_DATA_SIZE_LIMIT = 64 * 1024 * 1024;

const SIM_FEE_PAYER_ADDRESS = address("YLmoSQiCt8UmM6f29DorWCx2CPqwij5XiFuWt38MnP8");
const DEFAULT_MARKET_OPERATOR = address("YLmoSQiCt8UmM6f29DorWCx2CPqwij5XiFuWt38MnP8");

const MINT_BY_NETWORK: Record<Network, Address> = {
   mainnet: address("EPjFWdd5AufqSSqeM2qN1xzybapC8G4wEGGkZwyTDt1v"),
   devnet: address("Gh9ZwEmdLJ8DscKNTkTqPbNwLNNBjuSzaG9Vp2KGtKJr"),
};

const PUBLIC_RPC_BY_NETWORK: Record<Network, string> = {
   mainnet: "https://api.mainnet-beta.solana.com",
   devnet: "https://api.devnet.solana.com",
};

const API_BASE_BY_NETWORK: Record<Network, string> = {
   mainnet: "https://api.yano.markets",
   devnet: "https://devapi.yano.markets",
};

type AsmSearchSport = {
   id: number;
   leagues?: Array<{
      id: number;
      events?: Array<{
         id: number;
         league_id: number;
         sport_id: number;
         home_name?: string;
         away_name?: string;
         event_name?: string;
         start_time?: number;
      }>;
   }>;
};

async function searchAsmEvent(ctx: VenueSearchContext): Promise<string | null> {
   const res = await fetch(`${API_BASE_BY_NETWORK[ctx.network]}/api/events?all=true`);
   if (!res.ok) {
      return null;
   }
   const sports = (await res.json()) as AsmSearchSport[];
   let bestId: string | null = null;
   let bestScore = -Infinity;

   for (const sport of sports) {
      for (const league of sport.leagues ?? []) {
         for (const ev of league.events ?? []) {
            const title = ev.event_name || `${ev.home_name ?? ""} vs ${ev.away_name ?? ""}`;
            if (!titleMatchesBothTeams(title, ctx.teamA, ctx.teamB)) {
               continue;
            }
            const score = proximityScoreMs(typeof ev.start_time === "number" ? ev.start_time : null);
            if (score > bestScore) {
               bestScore = score;
               bestId = `${ev.sport_id}/${ev.league_id}/${ev.id}`;
            }
         }
      }
   }
   return bestId;
}

function parseAsmId(raw: string): { sportId: number; leagueId: number; eventId: number } {
   const parts = raw.trim().split("/");
   if (parts.length !== 3) {
      throw new Error(`Invalid --asm id "${raw}". Expected sportId/leagueId/eventId (e.g. 1/11827/123456).`);
   }
   const [sportId, leagueId, eventId] = parts.map((p) => Number(p));
   if (!Number.isInteger(sportId) || !Number.isInteger(leagueId) || !Number.isInteger(eventId)) {
      throw new Error(`Invalid --asm id "${raw}". All three segments must be integers.`);
   }
   return { sportId: sportId!, leagueId: leagueId!, eventId: eventId! };
}

function bestOddsPerSide(quotes: readonly ProxyMarketMmQuotes[], numSides: number): number[] {
   const best = Array.from({ length: numSides }, () => 0);
   for (const mm of quotes) {
      for (let side = 0; side < numSides; side++) {
         const odds = Number(mm.oddsScaled[side] ?? 0n);
         if (odds > best[side]!) {
            best[side] = odds;
         }
      }
   }
   return best;
}

function oddsToPayouts(chainOdds: readonly number[], isThreeWay: boolean, stake: number): string[] {
   const ordered = isThreeWay
      ? ONE_X2_DISPLAY_COLUMN_TO_CHAIN_SIDE.map((side) => chainOdds[side] ?? 0)
      : [chainOdds[0] ?? 0, chainOdds[1] ?? 0];

   const scale = Number(ODDS_SCALE);
   return ordered.map((oddsScaled) => {
      if (!Number.isFinite(oddsScaled) || oddsScaled <= 0) {
         return "";
      }
      return ((stake * oddsScaled) / scale).toFixed(2);
   });
}

async function simulateInstructionReturnData(
   rpc: Rpc<SolanaRpcApi>,
   instruction: Instruction,
   feePayerAddress: Address,
): Promise<Uint8Array | null> {
   const feePayerNoop = createNoopSigner(feePayerAddress);
   const { value: latestBlockhash } = await rpc.getLatestBlockhash({ commitment: "confirmed" }).send();

   const txMessage = pipe(
      createTransactionMessage({ version: 1 }),
      (m) => setTransactionMessageFeePayer(feePayerNoop.address, m),
      (m) => setTransactionMessageLifetimeUsingBlockhash(latestBlockhash, m),
      (m) => appendTransactionMessageInstructions([instruction], m),
      (m) =>
         setTransactionMessageConfig(
            {
               computeUnitLimit: MAX_COMPUTE_UNIT_LIMIT,
               loadedAccountsDataSizeLimit: MAX_LOADED_ACCOUNTS_DATA_SIZE_LIMIT,
            },
            m,
         ),
   );

   const unsignedTx = compileTransaction(txMessage);
   const encodedTx = getBase64EncodedWireTransaction(unsignedTx);
   const simulation = await rpc
      .simulateTransaction(encodedTx, {
         encoding: "base64",
         replaceRecentBlockhash: true,
         sigVerify: false,
      })
      .send();

   console.log(simulation)
   if (simulation.value.err != null) {
      console.log(simulation.value.err)
      throw new Error(`ASM quote simulation failed: ${simulation.value.err}`);
   }
   const returnData = simulation.value.returnData?.data;
   if (!returnData) {
      return null;
   }
   return new Uint8Array(Buffer.from(returnData[0], "base64"));
}

async function fetchAsmQuote(ctx: VenueFetchContext): Promise<VenueQuoteResult> {
   const { sportId, leagueId, eventId } = parseAsmId(ctx.id);
   const isThreeWay = ctx.threeWay ?? sportId === SOCCER_SPORT_ID;
   const mkt = isThreeWay ? MKT_1X2 : MKT_ML;
   const period = isThreeWay && sportId === SOCCER_SPORT_ID ? 1 : 0;
   const numSides = numSidesForMkt(mkt);
   if (numSides === undefined) {
      throw new Error(`Unsupported ASM market id: ${mkt}`);
   }

   const rpcUrl = ctx.rpcUrl?.trim() || process.env.SOLANA_RPC_URL?.trim() || PUBLIC_RPC_BY_NETWORK[ctx.network];
   const rpc = createSolanaRpc(rpcUrl) as Rpc<SolanaRpcApi>;

   const mmList = await getMmListData(rpc);
   const maxMms = Math.min(MAX_NUMBER_OF_MMS_PROXY, maxProxyMmsForMarketQuotes(numSides));
   const mmPrograms = mmList.mmProgramAddresses.slice(0, maxMms);
   if (mmPrograms.length === 0) {
      throw new Error(`No market makers registered on-chain (${ctx.network})`);
   }
   console.log(mmPrograms)

   const marketId: MarketId = {
      eventId: {
         event: BigInt(eventId),
         league: leagueId,
         sport: sportId as Sport,
      },
      mkt,
      period,
      player: 0n,
      operator: DEFAULT_MARKET_OPERATOR,
      mint: MINT_BY_NETWORK[ctx.network],
   };

   const stakeBase = BigInt(Math.round(ctx.stake * USDC_DECIMALS));
   const amount = stakeBase > MIN_QUOTE_AMOUNT ? stakeBase : MIN_QUOTE_AMOUNT;

   const quoteIx = await getGetMarketQuotesProxyIx(
      {
         betId: QUOTE_PROBE_BET_ID,
         marketId,
         side: 0,
         amount,
         minOddsScaled: QUOTE_PROBE_MIN_ODDS,
         eventGameState: EVENT_GAME_STATE_PG,
         eventStateSequence: DEFAULT_EVENT_STATE_SEQUENCE,
      },
      SIM_FEE_PAYER_ADDRESS,
      mmPrograms,
   );

   const returnData = await simulateInstructionReturnData(rpc, quoteIx, SIM_FEE_PAYER_ADDRESS);
   if (!returnData || returnData.length === 0) {
      throw new Error("ASM quote simulation returned no data");
   }

   const quotes = decodeMarketQuotesProxyReturnData(returnData, numSides);
   const bestChainOdds = bestOddsPerSide(quotes, numSides);
   const prices = oddsToPayouts(bestChainOdds, isThreeWay, ctx.stake);
   const logo = await loadAsmLogoDataUri();

   return {
      name: "ASM",
      logo,
      prices,
      combos: true,
      threeWay: isThreeWay,
      group: "solana",
   };
}

export const asmVenue: VenueFetcher = {
   key: "asm",
   label: "ASM",
   combos: true,
   group: "solana",
   search: searchAsmEvent,
   fetch: fetchAsmQuote,
};
