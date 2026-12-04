import { address } from '../../aggregator/sdk/ts/node_modules/@solana/kit/dist/index.node.mjs';
import {
   decodeRfqSignatureBase64,
   getBetData,
   getBetPda,
   getCashoutData,
   getCashoutParlayData,
   getFillRfqCashoutIx,
   getFillRfqIxFromData,
   getFillRfqParlayCashoutIx,
   getMmInfoData,
   getParlayBetPda,
   getParlayData,
   getWalletUsdcTokenBalance,
   marketIdToJson,
   readAccountDataRaw,
   rfqRequestAndQuoteToFillIxData,
   type RfqCashoutHttpRequestJson,
   type RfqCashoutHttpResponseJson,
   type RfqHttpRequestJson,
   type RfqHttpResponseJson,
} from '../../aggregator/sdk/ts/src/index.ts';
import {
   DEVNET_USDC_MINT,
   MM_PROGRAM_ID,
   PREGAME_STATE,
   TEST_EVENT_1,
   TEST_EVENT_2,
   createDevnetClients,
   fmtUsdc,
   loadSigners,
   makeTestMarketId,
   sendAndConfirm,
} from './common.ts';

const API_BASE = process.env.RFQ_API_BASE ?? 'http://127.0.0.1:8787';

function assertEq<T>(label: string, actual: T, expected: T) {
   if (actual !== expected) {
      throw new Error(`ASSERTION FAILED [${label}]: expected ${String(expected)}, got ${String(actual)}`);
   }
   console.log(`  [OK] ${label}: ${String(actual)}`);
}

async function postJson<Req, Res>(url: string, body: Req): Promise<Res> {
   const res = await fetch(url, {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify(body),
   });
   if (!res.ok) {
      throw new Error(`POST ${url} failed (${res.status}): ${await res.text()}`);
   }
   return (await res.json()) as Res;
}

async function assertRfqRegisterHasSalt(
   clients: Awaited<ReturnType<typeof createDevnetClients>>,
   expectedSalt: bigint,
   expectedExpiry: number,
   label: string,
) {
   const reg = await getMmInfoData(clients.rpc, { mmProgram: MM_PROGRAM_ID });
   const nonZero = reg.lines.filter((l) => l.makerSalt !== 0n || l.expiry !== 0);
   const found = reg.lines.find((l) => l.makerSalt === expectedSalt && l.expiry === expectedExpiry);
   console.log(`  [${label}] mm_info RFQ entries (${nonZero.length}/${reg.lines.length}):`, nonZero);
   if (!found) {
      throw new Error(
         `ASSERTION FAILED [${label}]: makerSalt=${expectedSalt} expiry=${expectedExpiry} not found in mm_info`,
      );
   }
   console.log(`  [OK] ${label}: found makerSalt=${expectedSalt} expiry=${expectedExpiry} in mm_info`);
}

async function main() {
   const clients = await createDevnetClients();
   const { marketOperator, user } = await loadSigners();

   const mkt1 = makeTestMarketId(TEST_EVENT_1, marketOperator.address, true);
   const mkt2 = makeTestMarketId(TEST_EVENT_2, marketOperator.address, true);
   const baseId = BigInt(Math.floor(Date.now() / 1000)) * 100n;
   const stake = 2_000_000n; // 2 USDC

   // =========================================================================
   // 1. RFQ SINGLE BET via Hub + MM Server
   // =========================================================================
   const rfqSingleBetId = baseId + 50n;
   console.log(`\n=== 1. RFQ Single Bet (betId=${rfqSingleBetId}) ===`);
   const singleReq: RfqHttpRequestJson = {
      user: user.address,
      betId: rfqSingleBetId.toString(),
      amount: stake.toString(),
      selections: [
         {
            marketId: marketIdToJson(mkt1),
            side: 0,
            eventStateSequence: 1,
            eventGameState: PREGAME_STATE,
         },
      ],
   };
   const singleRes = await postJson<RfqHttpRequestJson, RfqHttpResponseJson>(`${API_BASE}/api/rfq`, singleReq);
   console.log('  RFQ single response:', {
      requestId: singleRes.requestId,
      mmCount: singleRes.mmCount,
      quotes: singleRes.quotes.length,
   });
   if (singleRes.quotes.length === 0) {
      throw new Error('No RFQ quotes received for single bet');
   }
   const singleQuote = singleRes.quotes[0]!;
   const singleFill = rfqRequestAndQuoteToFillIxData(singleReq, singleQuote);
   const singleIx = await getFillRfqIxFromData(singleFill, user.address, user.address, true);
   const singleSig = await sendAndConfirm(clients, [singleIx], [user]);
   console.log('  fill_rfq_bet tx:', singleSig);

   const [singleBetPda] = await getBetPda(user.address, rfqSingleBetId);
   const singleBet = await getBetData(clients.rpc, singleBetPda);
   assertEq('rfq single betId', singleBet.betId, rfqSingleBetId);
   assertEq('rfq single payout', singleBet.payout, 4_000_000n);
   await assertRfqRegisterHasSalt(
      clients,
      BigInt(singleQuote.makerSalt),
      singleQuote.offerExpiry,
      'after fill_rfq_bet',
   );

   // =========================================================================
   // 2. RFQ PARLAY BET via Hub + MM Server
   // =========================================================================
   const rfqParlayBetId = baseId + 51n;
   console.log(`\n=== 2. RFQ Parlay Bet (betId=${rfqParlayBetId}) ===`);
   const parlayReq: RfqHttpRequestJson = {
      user: user.address,
      betId: rfqParlayBetId.toString(),
      amount: stake.toString(),
      selections: [
         {
            marketId: marketIdToJson(mkt1),
            side: 0,
            eventStateSequence: 1,
            eventGameState: PREGAME_STATE,
         },
         {
            marketId: marketIdToJson(mkt2),
            side: 0,
            eventStateSequence: 1,
            eventGameState: PREGAME_STATE,
         },
      ],
   };
   const parlayRes = await postJson<RfqHttpRequestJson, RfqHttpResponseJson>(`${API_BASE}/api/rfq`, parlayReq);
   console.log('  RFQ parlay response:', {
      requestId: parlayRes.requestId,
      mmCount: parlayRes.mmCount,
      quotes: parlayRes.quotes.length,
   });
   if (parlayRes.quotes.length === 0) {
      throw new Error('No RFQ quotes received for parlay bet');
   }
   const parlayQuote = parlayRes.quotes[0]!;
   const parlayFill = rfqRequestAndQuoteToFillIxData(parlayReq, parlayQuote);
   const parlayIx = await getFillRfqIxFromData(parlayFill, user.address, user.address, false);
   const parlaySig = await sendAndConfirm(clients, [parlayIx], [user]);
   console.log('  fill_rfq_parlay tx:', parlaySig);

   const [parlayBetPda] = await getParlayBetPda(user.address, rfqParlayBetId);
   const parlayBet = await getParlayData(clients.rpc, parlayBetPda);
   assertEq('rfq parlay betId', parlayBet.betId, rfqParlayBetId);
   assertEq('rfq parlay payout', parlayBet.payout, 10_000_000n);
   await assertRfqRegisterHasSalt(
      clients,
      BigInt(parlayQuote.makerSalt),
      parlayQuote.offerExpiry,
      'after fill_rfq_parlay',
   );

   // =========================================================================
   // 3. RFQ SINGLE CASHOUT via Hub + MM Server
   // =========================================================================
   const rfqCashoutId = baseId + 52n;
   console.log(`\n=== 3. RFQ Single Cashout (origBetId=${rfqSingleBetId}, cashoutId=${rfqCashoutId}) ===`);
   const cashoutReq: RfqCashoutHttpRequestJson = {
      user: user.address,
      origBetId: rfqSingleBetId.toString(),
      cashoutId: rfqCashoutId.toString(),
      amount: stake.toString(),
      minPayout: '0',
      snapshots: [{ eventStateSequence: 1, eventGameState: PREGAME_STATE }],
      marketId: marketIdToJson(mkt1),
      side: 0,
   };
   const cashoutRes = await postJson<RfqCashoutHttpRequestJson, RfqCashoutHttpResponseJson>(
      `${API_BASE}/api/rfq/cashout`,
      cashoutReq,
   );
   console.log('  RFQ single cashout response:', {
      requestId: cashoutRes.requestId,
      mmCount: cashoutRes.mmCount,
      quotes: cashoutRes.quotes.length,
   });
   if (cashoutRes.quotes.length === 0) {
      throw new Error('No RFQ cashout quotes received for single bet');
   }
   const cashoutQuote = cashoutRes.quotes[0]!;
   const userBalBeforeCo = await getWalletUsdcTokenBalance(clients.rpc, user.address, DEVNET_USDC_MINT);
   const cashoutIx = await getFillRfqCashoutIx(
      {
         origBetId: rfqSingleBetId,
         cashoutId: rfqCashoutId,
         amount: stake,
         minPayout: 0n,
         maxPayment: BigInt(cashoutQuote.maxPayment),
         offerExpiry: cashoutQuote.offerExpiry,
         makerSalt: BigInt(cashoutQuote.makerSalt),
         eventStateSequence: 1,
         eventGameState: PREGAME_STATE,
         signature: decodeRfqSignatureBase64(cashoutQuote.signature),
      },
      user.address,
      singleBet,
      mkt1,
      address(cashoutQuote.mmProgramId),
   );
   const cashoutSig = await sendAndConfirm(clients, [cashoutIx], [user]);
   console.log('  fill_rfq_cashout tx:', cashoutSig);

   const userBalAfterCo = await getWalletUsdcTokenBalance(clients.rpc, user.address, DEVNET_USDC_MINT);
   const coTicket = await getCashoutData(clients.rpc, { fillingMm: MM_PROGRAM_ID, cashoutId: rfqCashoutId });
   assertEq('rfq cashout origBet closed', await readAccountDataRaw(clients.rpc, singleBetPda), null);
   assertEq('rfq cashout ticket origBetId', coTicket.origBetId, rfqSingleBetId);
   assertEq('rfq cashout user USDC received', userBalAfterCo - userBalBeforeCo, BigInt(cashoutQuote.maxPayment));
   console.log('  User received:', fmtUsdc(userBalAfterCo - userBalBeforeCo));
   await assertRfqRegisterHasSalt(
      clients,
      BigInt(cashoutQuote.makerSalt),
      cashoutQuote.offerExpiry,
      'after fill_rfq_cashout',
   );

   // =========================================================================
   // 4. RFQ PARLAY CASHOUT via Hub + MM Server
   // =========================================================================
   const rfqParlayCashoutId = baseId + 53n;
   console.log(`\n=== 4. RFQ Parlay Cashout (origBetId=${rfqParlayBetId}, cashoutId=${rfqParlayCashoutId}) ===`);
   const parlayCoReq: RfqCashoutHttpRequestJson = {
      user: user.address,
      origBetId: rfqParlayBetId.toString(),
      cashoutId: rfqParlayCashoutId.toString(),
      amount: stake.toString(),
      minPayout: '0',
      snapshots: [
         { eventStateSequence: 1, eventGameState: PREGAME_STATE },
         { eventStateSequence: 1, eventGameState: PREGAME_STATE },
      ],
   };
   const parlayCoRes = await postJson<RfqCashoutHttpRequestJson, RfqCashoutHttpResponseJson>(
      `${API_BASE}/api/rfq/cashout`,
      parlayCoReq,
   );
   console.log('  RFQ parlay cashout response:', {
      requestId: parlayCoRes.requestId,
      mmCount: parlayCoRes.mmCount,
      quotes: parlayCoRes.quotes.length,
   });
   if (parlayCoRes.quotes.length === 0) {
      throw new Error('No RFQ cashout quotes received for parlay bet');
   }
   const parlayCoQuote = parlayCoRes.quotes[0]!;
   const userBalBeforePco = await getWalletUsdcTokenBalance(clients.rpc, user.address, DEVNET_USDC_MINT);
   const parlayCoIx = await getFillRfqParlayCashoutIx(
      {
         origBetId: rfqParlayBetId,
         cashoutId: rfqParlayCashoutId,
         amount: stake,
         minPayout: 0n,
         maxPayment: BigInt(parlayCoQuote.maxPayment),
         offerExpiry: parlayCoQuote.offerExpiry,
         makerSalt: BigInt(parlayCoQuote.makerSalt),
         numLegs: 2,
         snapshots: [
            { eventStateSequence: 1, eventGameState: PREGAME_STATE },
            { eventStateSequence: 1, eventGameState: PREGAME_STATE },
         ],
         signature: decodeRfqSignatureBase64(parlayCoQuote.signature),
      },
      user.address,
      parlayBet,
      [mkt1, mkt2],
      address(parlayCoQuote.mmProgramId),
   );
   const parlayCoSig = await sendAndConfirm(clients, [parlayCoIx], [user]);
   console.log('  fill_rfq_parlay_cashout tx:', parlayCoSig);

   const userBalAfterPco = await getWalletUsdcTokenBalance(clients.rpc, user.address, DEVNET_USDC_MINT);
   const pcoTicket = await getCashoutParlayData(clients.rpc, { fillingMm: MM_PROGRAM_ID, cashoutId: rfqParlayCashoutId });
   assertEq('rfq parlay cashout origParlay closed', await readAccountDataRaw(clients.rpc, parlayBetPda), null);
   assertEq('rfq parlay cashout ticket origBetId', pcoTicket.origBetId, rfqParlayBetId);
   assertEq(
      'rfq parlay cashout user USDC received',
      userBalAfterPco - userBalBeforePco,
      BigInt(parlayCoQuote.maxPayment),
   );
   await assertRfqRegisterHasSalt(
      clients,
      BigInt(parlayCoQuote.makerSalt),
      parlayCoQuote.offerExpiry,
      'after fill_rfq_parlay_cashout',
   );

   console.log('\nALL RFQ E2E TESTS PASSED!');
}

main().catch((err) => {
   console.error(err);
   process.exit(1);
});
