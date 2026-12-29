import { address, type Address, type KeyPairSigner } from '@solana/kit';
import {
   BetResult,
   encodeRfqSignatureBase64,
   getBetData,
   getParlayData,
   marketIdFromJson,
   newRfqMakerSalt,
   ODDS_SCALE,
   productParlayOdds,
   signMmHelloAuth,
   signRfqBetQuote,
   signRfqCashoutParlayQuote,
   signRfqCashoutQuote,
   signRfqParlayQuote,
   type Network,
   type RfqCashoutSnapshotJson,
   type RfqSelectionJson,
   type RfqWsCashoutRequestMessage,
   type RfqWsRequestMessage,
} from 'spamm-aggregator-sdk';
import { readConfig, readMmInfo } from 'spamm-template-market-maker-rfq-sdk';

import { HELLO_TIMEOUT_MS, OFFER_TTL_SECS, RECONNECT_MS } from './constants';
import type {
   CashoutQuoteDecision,
   ParlayQuoteDecision,
   PricingContext,
   RfqPricer,
   SingleBetQuoteDecision,
} from './pricing';
import { withRpcRetry, type RpcClients } from './rpc';

export type RfqWorkerOptions = Readonly<{
   clients: RpcClients;
   mmProgramId: Address;
   rfqSigner: KeyPairSigner;
   network: Network;
   rfqNetworkDomain: number;
   rfqWsUrl: string;
   pricer: RfqPricer;
   offerTtlSecs?: number;
   reconnectMs?: number;
   helloTimeoutMs?: number;
   signal?: AbortSignal;
}>;

type HubMessage =
   | { type: 'mm.hello.ack'; mmProgramId: string; rfqSigner: string }
   | { type: 'error'; error: string }
   | RfqWsRequestMessage
   | RfqWsCashoutRequestMessage;

export async function verifyOnChainRfqConfig(
   rpc: RpcClients['rpc'],
   mmProgramId: Address,
   rfqSignerAddress: Address,
): Promise<void> {
   const cfg = await withRpcRetry(() => readConfig(rpc, mmProgramId));
   if (cfg.rfqSigner !== rfqSignerAddress) {
      throw new Error(
         `rfqSigner mismatch: keypair=${rfqSignerAddress} on-chain=${cfg.rfqSigner} (run set-rfq-signer)`,
      );
   }
   if (!cfg.allowRfqWithoutPdas) {
      console.warn(
         'Warning: allowRfqWithoutPdas is false on-chain. Run `bun run setup set-allow-rfq-without-pdas true` for PDA-less single RFQ fills.',
      );
   }
   try {
      const info = await withRpcRetry(() => readMmInfo(rpc, mmProgramId));
      if (info.blacklisted) {
         console.warn('Warning: MM is currently blacklisted on the aggregator; fills will reject until activated.');
      }
   } catch {
      console.warn('Warning: mm_info PDA not found; run `bun run setup register` before quoting.');
   }
}

export async function runRfqWorker(options: RfqWorkerOptions): Promise<void> {
   await verifyOnChainRfqConfig(
      options.clients.rpc,
      options.mmProgramId,
      options.rfqSigner.address,
   );
   console.log(
      `RFQ worker ready: mm=${options.mmProgramId} signer=${options.rfqSigner.address} network=${options.network}`,
   );

   const reconnectMs = options.reconnectMs ?? RECONNECT_MS;
   while (!options.signal?.aborted) {
      try {
         await runRfqSession(options);
      } catch (error) {
         if (options.signal?.aborted) {
            break;
         }
         console.error('RFQ session ended:', error instanceof Error ? error.message : error);
      }
      if (options.signal?.aborted) {
         break;
      }
      console.log(`Reconnecting in ${reconnectMs}ms`);
      await Bun.sleep(reconnectMs);
   }
}

function decodeWsMessage(data: string | ArrayBuffer | Uint8Array): HubMessage | null {
   const text = typeof data === 'string' ? data : new TextDecoder().decode(data);
   let parsed: HubMessage;
   try {
      parsed = JSON.parse(text) as HubMessage;
   } catch {
      console.error('Received invalid JSON from RFQ hub');
      return null;
   }
   if (parsed === null || typeof parsed !== 'object' || typeof parsed.type !== 'string') {
      return null;
   }
   return parsed;
}

async function runRfqSession(options: RfqWorkerOptions): Promise<void> {
   console.log('Connecting to RFQ hub:', options.rfqWsUrl);
   const ws = new WebSocket(options.rfqWsUrl);

   const onAbort = () => {
      ws.close();
   };
   options.signal?.addEventListener('abort', onAbort, { once: true });

   try {
      await new Promise<void>((resolve, reject) => {
         ws.addEventListener('open', () => resolve(), { once: true });
         ws.addEventListener('error', () => reject(new Error('WebSocket connection error')), { once: true });
         ws.addEventListener('close', () => reject(new Error('WebSocket closed before open')), { once: true });
      });

      const hello = await signMmHelloAuth(options.rfqSigner, {
         mmProgramId: options.mmProgramId,
      });
      ws.send(
         JSON.stringify({
            ...hello,
            timestamp: Number(hello.timestamp),
         }),
      );

      await waitForHelloAck(ws, options.helloTimeoutMs ?? HELLO_TIMEOUT_MS);
      console.log('RFQ hello accepted; listening for quote requests');

      const ctx: PricingContext = {
         rpc: options.clients.rpc,
         mmProgramId: options.mmProgramId,
         rfqSignerAddress: options.rfqSigner.address,
         network: options.network,
      };

      await new Promise<void>((resolve) => {
         ws.addEventListener('close', () => resolve(), { once: true });
         ws.addEventListener('message', (ev) => {
            const msg = decodeWsMessage(ev.data);
            if (!msg) {
               return;
            }
            void handleHubMessage(
               ws,
               msg,
               ctx,
               options,
            ).catch((error) => {
               console.error('RFQ handler error:', error instanceof Error ? error.message : error);
            });
         });
      });
   } finally {
      options.signal?.removeEventListener('abort', onAbort);
   }
}

function waitForHelloAck(ws: WebSocket, timeoutMs: number): Promise<void> {
   return new Promise<void>((resolve, reject) => {
      const timeout = setTimeout(() => {
         ws.close();
         reject(new Error('RFQ hello timed out'));
      }, timeoutMs);

      const cleanup = () => {
         clearTimeout(timeout);
         ws.removeEventListener('message', onMessage);
         ws.removeEventListener('close', onClose);
      };

      const onClose = () => {
         cleanup();
         reject(new Error('WebSocket closed before mm.hello.ack'));
      };

      const onMessage = (ev: MessageEvent) => {
         const msg = decodeWsMessage(ev.data);
         if (!msg) {
            return;
         }
         if (msg.type === 'mm.hello.ack') {
            cleanup();
            resolve();
            return;
         }
         if (msg.type === 'error') {
            cleanup();
            reject(new Error(msg.error || 'mm.hello rejected by hub'));
         }
      };

      ws.addEventListener('message', onMessage);
      ws.addEventListener('close', onClose, { once: true });
   });
}

async function handleHubMessage(
   ws: WebSocket,
   msg: HubMessage,
   ctx: PricingContext,
   options: RfqWorkerOptions,
): Promise<void> {
   if (msg.type === 'error') {
      console.error('RFQ hub error:', msg.error);
      return;
   }
   if (msg.type === 'rfq.request') {
      await handleBetRequest(
         ws,
         msg,
         ctx,
         options,
      );
      return;
   }
   if (msg.type === 'rfq.cashout.request') {
      await handleCashoutRequest(
         ws,
         msg,
         ctx,
         options,
      );
   }
}

function resolveOfferExpiry(ttlSecs?: number, fallbackTtlSecs: number = OFFER_TTL_SECS): bigint {
   const ttl = ttlSecs ?? fallbackTtlSecs;
   return BigInt(Math.floor(Date.now() / 1000) + ttl);
}

function parseSelection(sel: RfqSelectionJson) {
   return {
      marketId: marketIdFromJson(sel.marketId),
      side: sel.side,
      eventStateSequence: sel.eventStateSequence,
      eventGameState: sel.eventGameState,
   };
}

function validateSingleDecision(decision: SingleBetQuoteDecision, requestedAmount: bigint): boolean {
   if (decision.maxStake < requestedAmount) {
      console.warn('Skipping single quote: maxStake < requested amount');
      return false;
   }
   if (decision.oddsScaled <= ODDS_SCALE) {
      console.warn('Skipping single quote: oddsScaled must be > ODDS_SCALE');
      return false;
   }
   return true;
}

function validateParlayDecision(
   decision: ParlayQuoteDecision,
   requestedAmount: bigint,
   legCount: number,
   isNegated: boolean,
): boolean {
   if (decision.maxStake < requestedAmount) {
      console.warn('Skipping parlay quote: maxStake < requested amount');
      return false;
   }
   if (decision.oddsScaled <= ODDS_SCALE) {
      console.warn('Skipping parlay quote: oddsScaled must be > ODDS_SCALE');
      return false;
   }
   if (decision.legOddsScaled.length !== legCount) {
      console.warn('Skipping parlay quote: legOddsScaled length mismatch');
      return false;
   }
   if (isNegated) {
      if (decision.legOddsScaled.some((o) => o !== 0n)) {
         console.warn('Skipping negated parlay quote: all legOddsScaled must be 0n');
         return false;
      }
      return true;
   }
   const expected = productParlayOdds(decision.legOddsScaled.map((oddsScaled) => ({ oddsScaled })));
   if (expected !== decision.oddsScaled) {
      console.warn(
         `Skipping parlay quote: productParlayOdds (${expected}) != oddsScaled (${decision.oddsScaled})`,
      );
      return false;
   }
   return true;
}

function validateCashoutDecision(
   decision: CashoutQuoteDecision,
   minPayout: bigint,
   proportionalPayout: bigint,
): boolean {
   if (decision.maxPayment <= 0n) {
      return false;
   }
   if (decision.maxPayment < minPayout) {
      console.warn('Skipping cashout quote: maxPayment < minPayout');
      return false;
   }
   if (decision.maxPayment > proportionalPayout) {
      console.warn('Skipping cashout quote: maxPayment > proportionalPayout');
      return false;
   }
   return true;
}

async function handleBetRequest(
   ws: WebSocket,
   req: RfqWsRequestMessage,
   ctx: PricingContext,
   options: RfqWorkerOptions,
): Promise<void> {
   const user = address(req.user);
   const betId = BigInt(req.betId);
   const amount = BigInt(req.amount);
   const selections = req.selections.map(parseSelection);

   if (selections.length === 1) {
      const selection = selections[0]!;
      const decision = await options.pricer.priceSingleBet(
         {
            requestId: req.requestId,
            user,
            betId,
            amount,
            selection,
         },
         ctx,
      );
      if (!decision || !validateSingleDecision(decision, amount)) {
         return;
      }
      const offerExpiry = resolveOfferExpiry(decision.offerTtlSecs, options.offerTtlSecs);
      const makerSalt = newRfqMakerSalt();
      const signed = await signRfqBetQuote(options.rfqSigner, {
         networkDomain: options.rfqNetworkDomain,
         user,
         betId,
         marketId: selection.marketId,
         eventGameState: selection.eventGameState,
         eventStateSequence: selection.eventStateSequence,
         side: selection.side,
         maxStake: decision.maxStake,
         oddsScaled: decision.oddsScaled,
         offerExpiry,
         makerSalt,
         mmProgramId: options.mmProgramId,
      });
      ws.send(
         JSON.stringify({
            type: 'rfq.quote',
            requestId: req.requestId,
            mmProgramId: options.mmProgramId,
            maxStake: decision.maxStake.toString(),
            oddsScaled: decision.oddsScaled.toString(),
            offerExpiry: Number(offerExpiry),
            makerSalt: makerSalt.toString(),
            signature: encodeRfqSignatureBase64(signed.signature),
            legOddsScaled: [decision.oddsScaled.toString()],
         }),
      );
      console.log(`Quoted single ${req.requestId}: odds=${decision.oddsScaled}`);
      return;
   }

   if (selections.length < 2) {
      return;
   }

   const decision = await options.pricer.priceParlay(
      {
         requestId: req.requestId,
         user,
         betId,
         amount,
         isNegated: req.isNegated,
         legs: selections,
      },
      ctx,
   );
   if (
      !decision ||
      !validateParlayDecision(
         decision,
         amount,
         selections.length,
         req.isNegated,
      )
   ) {
      return;
   }

   const offerExpiry = resolveOfferExpiry(decision.offerTtlSecs, options.offerTtlSecs);
   const makerSalt = newRfqMakerSalt();
   const legs = selections.map((sel, i) => ({
      ...sel,
      oddsScaled: decision.legOddsScaled[i]!,
   }));
   const signed = await signRfqParlayQuote(options.rfqSigner, {
      networkDomain: options.rfqNetworkDomain,
      user,
      betId,
      maxStake: decision.maxStake,
      oddsScaled: decision.oddsScaled,
      offerExpiry,
      makerSalt,
      mmProgramId: options.mmProgramId,
      isNegated: req.isNegated,
      numLegs: legs.length,
      legs,
   });
   ws.send(
      JSON.stringify({
         type: 'rfq.quote',
         requestId: req.requestId,
         mmProgramId: options.mmProgramId,
         maxStake: decision.maxStake.toString(),
         oddsScaled: decision.oddsScaled.toString(),
         offerExpiry: Number(offerExpiry),
         makerSalt: makerSalt.toString(),
         signature: encodeRfqSignatureBase64(signed.signature),
         legOddsScaled: decision.legOddsScaled.map((o) => o.toString()),
      }),
   );
   console.log(
      `Quoted parlay ${req.requestId}: odds=${decision.oddsScaled} legs=${legs.length} negated=${req.isNegated}`,
   );
}

function parseSnapshot(snap: RfqCashoutSnapshotJson) {
   return {
      eventStateSequence: snap.eventStateSequence,
      eventGameState: snap.eventGameState,
   };
}

async function handleCashoutRequest(
   ws: WebSocket,
   req: RfqWsCashoutRequestMessage,
   ctx: PricingContext,
   options: RfqWorkerOptions,
): Promise<void> {
   const user = address(req.user);
   const origBetId = BigInt(req.origBetId);
   const cashoutId = BigInt(req.cashoutId);
   const amount = BigInt(req.amount);
   const minPayout = BigInt(req.minPayout);
   const snapshots = req.snapshots.map(parseSnapshot);

   if (snapshots.length === 1) {
      const snapshot = snapshots[0]!;
      const bet = await withRpcRetry(() => getBetData(options.clients.rpc, { user, betId: origBetId }));
      if (bet.result !== BetResult.Pending || amount <= 0n || amount > bet.amount) {
         return;
      }
      const proportionalPayout = (bet.payout * amount) / bet.amount;
      const decision = await options.pricer.priceCashoutSingle(
         {
            requestId: req.requestId,
            user,
            origBetId,
            cashoutId,
            amount,
            minPayout,
            proportionalPayout,
            bet,
            snapshot,
         },
         ctx,
      );
      if (!decision || !validateCashoutDecision(decision, minPayout, proportionalPayout)) {
         return;
      }
      const offerExpiry = resolveOfferExpiry(decision.offerTtlSecs, options.offerTtlSecs);
      const makerSalt = newRfqMakerSalt();
      const signed = await signRfqCashoutQuote(options.rfqSigner, {
         networkDomain: options.rfqNetworkDomain,
         user,
         origBetId,
         cashoutId,
         amount,
         maxPayment: decision.maxPayment,
         offerExpiry,
         makerSalt,
         eventStateSequence: snapshot.eventStateSequence,
         eventGameState: snapshot.eventGameState,
         marketId: bet.marketId,
         side: bet.side,
         origAmount: bet.amount,
         origPayout: bet.payout,
         origTimestamp: bet.timestamp,
         mmProgramId: options.mmProgramId,
      });
      ws.send(
         JSON.stringify({
            type: 'rfq.cashout.quote',
            requestId: req.requestId,
            mmProgramId: options.mmProgramId,
            maxPayment: decision.maxPayment.toString(),
            offerExpiry: Number(offerExpiry),
            makerSalt: makerSalt.toString(),
            signature: encodeRfqSignatureBase64(signed.signature),
         }),
      );
      console.log(`Quoted single cashout ${req.requestId}: payment=${decision.maxPayment}`);
      return;
   }

   if (snapshots.length < 2) {
      return;
   }

   const parlay = await withRpcRetry(() =>
      getParlayData(options.clients.rpc, { user, betId: origBetId }),
   );
   if (
      parlay.result !== BetResult.Pending ||
      amount <= 0n ||
      amount > parlay.amount ||
      snapshots.length !== parlay.numLegs
   ) {
      return;
   }
   const proportionalPayout = (parlay.payout * amount) / parlay.amount;
   const decision = await options.pricer.priceCashoutParlay(
      {
         requestId: req.requestId,
         user,
         origBetId,
         cashoutId,
         amount,
         minPayout,
         proportionalPayout,
         parlay,
         snapshots,
      },
      ctx,
   );
   if (!decision || !validateCashoutDecision(decision, minPayout, proportionalPayout)) {
      return;
   }
   const offerExpiry = resolveOfferExpiry(decision.offerTtlSecs, options.offerTtlSecs);
   const makerSalt = newRfqMakerSalt();
   const legs = parlay.legs.map((leg, i) => ({
      marketId: leg.marketId,
      side: leg.side,
      eventStateSequence: snapshots[i]!.eventStateSequence,
      eventGameState: snapshots[i]!.eventGameState,
      oddsScaled: leg.oddsScaled,
   }));
   const signed = await signRfqCashoutParlayQuote(options.rfqSigner, {
      networkDomain: options.rfqNetworkDomain,
      user,
      origBetId,
      cashoutId,
      amount,
      maxPayment: decision.maxPayment,
      offerExpiry,
      makerSalt,
      fillerAddress: parlay.fillerAddress,
      origAmount: parlay.amount,
      origPayout: parlay.payout,
      origTimestamp: parlay.timestamp,
      mmProgramId: options.mmProgramId,
      isNegated: parlay.isNegated,
      numLegs: parlay.numLegs,
      legs,
   });
   ws.send(
      JSON.stringify({
         type: 'rfq.cashout.quote',
         requestId: req.requestId,
         mmProgramId: options.mmProgramId,
         maxPayment: decision.maxPayment.toString(),
         offerExpiry: Number(offerExpiry),
         makerSalt: makerSalt.toString(),
         signature: encodeRfqSignatureBase64(signed.signature),
      }),
   );
   console.log(
      `Quoted parlay cashout ${req.requestId}: payment=${decision.maxPayment} legs=${parlay.numLegs}`,
   );
}
