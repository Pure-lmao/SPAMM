/**
 * RFQ test helpers: MM signs a quote off-chain, user builds/sends `fill_rfq_*`.
 *
 * Direct (no hub):
 *   1. `makeSignedRfqBetFill` / `makeSignedRfqParlayFill` — RFQ signer produces Fill*IxData
 *   2. `placeRfqBet` / `placeRfqParlay` — user turns that into an ix and sim/sends
 *
 * Local hub (API + MM WS + user):
 *   1. `bun run api` in `api/` (default :8787)
 *   2. `bun run rfq` in `market_maker/backend/` (WS → hub)
 *   3. `requestRfqFromLocalApi` / `requestAndPlaceRfqFromLocalApi` here
 *
 * The RFQ signer pubkey must match `MmAccountConfig.rfqSigner` for the MM program.
 * MM must have created the RFQ register PDA (`createRfqRegister` in market_maker/client/admin.ts).
 */

import path from 'node:path';
import { fileURLToPath } from 'node:url';
import type { Address, KeyPairSigner } from '@solana/kit';
import {
   getEventGameState,
   getFillRfqBetIx,
   getFillRfqIxFromData,
   getFillRfqParlayIx,
   getMmAccountConfigData,
   makeSignedRfqBetFill,
   makeSignedRfqParlayFill,
   marketIdToJson,
   newRfqMakerSalt,
   ODDS_SCALE,
   RFQ_NETWORK_DOMAIN,
   rfqRequestAndQuoteToFillIxData,
   type FillRfqBetIxData,
   type FillRfqParlayIxData,
   type ParlayLegQuoted,
   type RfqHttpRequestJson,
   type RfqHttpResponseJson,
   type RfqQuoteJson,
   type Sport,
} from 'spamm-aggregator-sdk';

import { createRpcClients, sendAndConfirmInstructions, simulateTransaction } from './txSend.ts';
import { loadKeypairSignerFromJsonFile } from './utils.ts';
import { USER_SIGNER } from './user.ts';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const clients = createRpcClients();

/** MM program that will fill the RFQ (must have `rfqSigner` set on its config PDA). */
const DumbMarketMaker = 'DUMBu4faqgx9KJWKAp8xRzKMiHEcBUvuH7pMkvMneMTt' as Address;

/**
 * Keypair whose pubkey is stored as MM `rfqSigner`.
 * Create with: `solana-keygen new -o rfq_signer_keypair.json --no-bip39-passphrase`
 * then set on-chain via MM `set_rfq_signer` if needed.
 */
export const RFQ_SIGNER: KeyPairSigner = await loadKeypairSignerFromJsonFile(
   path.join(__dirname, 'rfq_signer_keypair.json'),
);

const betId = 21n;
const sport = 1 as Sport;
const marketId = {
   eventId: {
      event: 1n,
      league: 1,
      sport,
   },
   mkt: 1,
   period: 1,
   player: 0n,
   operator: "BqQKZKbnYMpmQEtoCjvaDVTdhfpbaCQuBiSngNKu6YQW" as Address,
   mint: "Gh9ZwEmdLJ8DscKNTkTqPbNwLNNBjuSzaG9Vp2KGtKJr" as Address,
};
const marketId2 = {
   eventId: {
      event: 2n,
      league: 1,
      sport,
   },
   mkt: 1,
   period: 1,
   player: 0n,
   operator: "BqQKZKbnYMpmQEtoCjvaDVTdhfpbaCQuBiSngNKu6YQW" as Address,
   mint: "Gh9ZwEmdLJ8DscKNTkTqPbNwLNNBjuSzaG9Vp2KGtKJr" as Address,
};
const side = 0;
const eventStateSequence = 1;
const eventGameState = getEventGameState('PG', 0, 0, 0, 0);
const amount = 5n * 10n ** 6n;
const maxStake = 50n * 10n ** 6n;
const oddsScaled = 20_000n; // 2.0x
/** Unix seconds; far future for manual testing. */
const offerExpiry = BigInt(Math.floor(Date.now() / 1000) + 3600);

const legOdds = 20_000n;

/** Product of per-leg odds / ODDS_SCALE^(n-1), matching on-chain `ensure_parlay_odds_product_matches`. */
function combinedParlayOdds(legOddsScaled: bigint, numLegs: number): bigint {
   let p = ODDS_SCALE;
   for (let i = 0; i < numLegs; i++) {
      p = (p * legOddsScaled) / ODDS_SCALE;
   }
   return p;
}

const legs: ParlayLegQuoted[] = [
   {
      marketId,
      side: 0,
      eventStateSequence,
      eventGameState,
      oddsScaled: legOdds,
   },
   {
      marketId: marketId2,
      side: 0,
      eventStateSequence,
      eventGameState,
      oddsScaled: legOdds,
   },
];

/** Confirm local RFQ signer matches on-chain MM config (throws if mismatch / missing). */
export async function assertRfqSignerMatchesMm(mmProgram: Address = DumbMarketMaker): Promise<void> {
   const cfg = await getMmAccountConfigData(clients.rpc, mmProgram);
   if (cfg.rfqSigner !== RFQ_SIGNER.address) {
      throw new Error(
         `RFQ signer mismatch: keypair=${RFQ_SIGNER.address} on-chain=${cfg.rfqSigner} (mm=${mmProgram})`,
      );
   }
   console.log('rfqSigner ok:', cfg.rfqSigner);
}

/**
 * MM-side: encode + ed25519-sign an RFQ bet quote, return fill ix body ready for the user.
 */
export async function makeSignedBetQuote(params?: {
   user?: Address;
   betId?: bigint;
   amount?: bigint;
   maxStake?: bigint;
   oddsScaled?: bigint;
   offerExpiry?: bigint | number;
   mmProgram?: Address;
}): Promise<FillRfqBetIxData> {
   const mmProgram = params?.mmProgram ?? DumbMarketMaker;
   return makeSignedRfqBetFill(RFQ_SIGNER, {
      networkDomain: RFQ_NETWORK_DOMAIN,
      user: params?.user ?? USER_SIGNER.address,
      betId: params?.betId ?? betId,
      marketId,
      eventGameState,
      eventStateSequence,
      side,
      maxStake: params?.maxStake ?? maxStake,
      oddsScaled: params?.oddsScaled ?? oddsScaled,
      offerExpiry: BigInt(params?.offerExpiry ?? offerExpiry),
      makerSalt: newRfqMakerSalt(),
      mmProgramId: mmProgram,
      amount: params?.amount ?? amount,
   });
}

/**
 * MM-side: encode + ed25519-sign an RFQ parlay quote.
 * Combined `oddsScaled` should match the product of per-leg odds (scaled).
 */
export async function makeSignedParlayQuote(params?: {
   user?: Address;
   betId?: bigint;
   amount?: bigint;
   maxStake?: bigint;
   oddsScaled?: bigint;
   offerExpiry?: bigint | number;
   mmProgram?: Address;
   isNegated?: boolean;
}): Promise<FillRfqParlayIxData> {
   const mmProgram = params?.mmProgram ?? DumbMarketMaker;
   const combinedOdds = params?.oddsScaled ?? combinedParlayOdds(legOdds, legs.length);
   return makeSignedRfqParlayFill(RFQ_SIGNER, {
      networkDomain: RFQ_NETWORK_DOMAIN,
      user: params?.user ?? USER_SIGNER.address,
      betId: params?.betId ?? betId,
      isNegated: params?.isNegated ?? false,
      numLegs: legs.length,
      legs,
      maxStake: params?.maxStake ?? maxStake,
      oddsScaled: combinedOdds,
      offerExpiry: BigInt(params?.offerExpiry ?? offerExpiry),
      makerSalt: newRfqMakerSalt(),
      mmProgramId: mmProgram,
      amount: params?.amount ?? amount,
   });
}

/** User-side: build `fill_rfq_bet` from a signed quote and simulate (or send). */
export async function placeRfqBet(
   fill: FillRfqBetIxData,
   mmProgram: Address = DumbMarketMaker,
   opts?: { send?: boolean },
) {
   const ix = await getFillRfqBetIx(fill, USER_SIGNER.address, USER_SIGNER.address, mmProgram, false);
   // console.log('fill_rfq_bet ix:', ix);
   if (opts?.send) {
      const sig = await sendAndConfirmInstructions([ix], [USER_SIGNER]);
      console.log('fill_rfq_bet signature:', sig);
      return sig;
   }
   const sim = await simulateTransaction(clients.rpc, [ix], [USER_SIGNER]);
   console.log('fill_rfq_bet sim returnData:', sim);
   return sim;
}

/** User-side: build `fill_rfq_parlay` from a signed quote and simulate (or send). */
export async function placeRfqParlay(
   fill: FillRfqParlayIxData,
   mmProgram: Address = DumbMarketMaker,
   opts?: { send?: boolean },
) {
   const ix = await getFillRfqParlayIx(fill, USER_SIGNER.address, USER_SIGNER.address, mmProgram);
   if (opts?.send) {
      const sig = await sendAndConfirmInstructions([ix], [USER_SIGNER]);
      console.log('fill_rfq_parlay signature:', sig);
      return sig;
   }
   const sim = await simulateTransaction(clients.rpc, [ix], [USER_SIGNER]);
   console.log('fill_rfq_parlay sim returnData:', sim);
   return sim;
}

/** End-to-end: sign as MM, then place as user (sim by default). */
async function signAndPlaceRfqBet(send = false) {
   await assertRfqSignerMatchesMm();
   const fill = await makeSignedBetQuote();
   console.log('signed fill:', {
      betId: fill.betId,
      amount: fill.amount,
      maxStake: fill.maxStake,
      oddsScaled: fill.oddsScaled,
      offerExpiry: fill.offerExpiry,
      makerSalt: fill.makerSalt,
      signature: Buffer.from(fill.signature).toString('base64'),
   });
   await placeRfqBet(fill, DumbMarketMaker, { send });
}

async function signAndPlaceRfqParlay(send = false) {
   await assertRfqSignerMatchesMm();
   const fill = await makeSignedParlayQuote();
   console.log('signed parlay fill:', {
      betId: fill.betId,
      amount: fill.amount,
      maxStake: fill.maxStake,
      oddsScaled: fill.oddsScaled,
      offerExpiry: fill.offerExpiry,
      makerSalt: fill.makerSalt,
      numLegs: fill.numLegs,
      signature: Buffer.from(fill.signature).toString('base64'),
   });
   await placeRfqParlay(fill, DumbMarketMaker, { send });
}

function localRfqApiUrl(): string {
   if (process.env.RFQ_HTTP_URL) {
      return process.env.RFQ_HTTP_URL;
   }
   const port = process.env.PORT ?? '8787';
   return `http://127.0.0.1:${port}/api/rfq`;
}

/** Build a single-leg POST `/api/rfq` body from the scratch-pad defaults. */
export function defaultLocalRfqRequest(
   overrides?: Partial<{ betId: bigint; amount: bigint; user: Address }>,
): RfqHttpRequestJson {
   return {
      user: overrides?.user ?? USER_SIGNER.address,
      betId: (overrides?.betId ?? betId).toString(),
      amount: (overrides?.amount ?? amount).toString(),
      isNegated: false,
      selections: [{
         marketId: marketIdToJson(marketId),
         side,
         eventStateSequence,
         eventGameState,
      }],
   };
}

/** POST to the local RFQ hub; returns the raw response (quotes from connected MMs). */
export async function requestRfqFromLocalApi(
   body: RfqHttpRequestJson = defaultLocalRfqRequest(),
): Promise<RfqHttpResponseJson> {
   const url = localRfqApiUrl();
   const res = await fetch(url, {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify(body),
   });
   if (!res.ok) {
      throw new Error(`RFQ HTTP ${res.status}: ${await res.text()}`);
   }
   return await res.json() as RfqHttpResponseJson;
}

function pickBestQuote(quotes: RfqQuoteJson[]): RfqQuoteJson {
   if (quotes.length === 0) {
      throw new Error('no RFQ quotes (is the MM backend connected to the local API?)');
   }
   let best = quotes[0]!;
   for (let i = 1; i < quotes.length; i++) {
      const q = quotes[i]!;
      if (BigInt(q.oddsScaled) > BigInt(best.oddsScaled)) {
         best = q;
      }
   }
   return best;
}

/**
 * Local e2e: POST `/api/rfq` → pick best quote → build fill ix → sim (or send).
 * Requires API + MM WS running; RFQ register PDA must already exist for the quoting MM.
 */
export async function requestAndPlaceRfqFromLocalApi(opts?: {
   body?: RfqHttpRequestJson;
   send?: boolean;
   hasActiveNetting?: boolean;
}) {
   const body = opts?.body ?? defaultLocalRfqRequest();
   const response = await requestRfqFromLocalApi(body);
   console.log('rfq response:', {
      requestId: response.requestId,
      mmCount: response.mmCount,
      timedOut: response.timedOut,
      quotes: response.quotes.map((q) => ({
         mm: q.mmProgramId,
         odds: q.oddsScaled,
         makerSalt: q.makerSalt,
         expiry: q.offerExpiry,
      })),
   });
   const quote = pickBestQuote(response.quotes);
   const fill = rfqRequestAndQuoteToFillIxData(body, quote);
   const ix = await getFillRfqIxFromData(
      fill,
      USER_SIGNER.address,
      USER_SIGNER.address,
      opts?.hasActiveNetting ?? false,
   );
   if (opts?.send) {
      const sig = await sendAndConfirmInstructions([ix], [USER_SIGNER]);
      console.log('fill_rfq from local API signature:', sig);
      return { response, quote, fill, sig };
   }
   const sim = await simulateTransaction(clients.rpc, [ix], [USER_SIGNER]);
   console.log('fill_rfq from local API sim:', sim);
   return { response, quote, fill, sim };
}

// Uncomment to run:
// assertRfqSignerMatchesMm().catch(console.error);
// signAndPlaceRfqBet(false).catch(console.error);
// signAndPlaceRfqParlay(false).catch(console.error);
// requestRfqFromLocalApi().then(console.log).catch(console.error);
// requestAndPlaceRfqFromLocalApi({ send: false }).catch(console.error);
