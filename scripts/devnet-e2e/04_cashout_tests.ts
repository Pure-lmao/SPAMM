import { getU32Encoder } from '../../aggregator/sdk/ts/node_modules/@solana/kit/dist/index.node.mjs';
import {
   BetResult,
   decodeProxyCashoutQuoteReturnData,
   getAggregatorConfigData,
   getBetData,
   getBetPda,
   getCashoutData,
   getCashoutEscrowData,
   getCashoutEscrowPda,
   getCashoutPda,
   getClaimCashoutEscrowIx,
   getCreateNettingAccountIx,
   getEventStatePda,
   getFillBetIx,
   getFillCashoutIx,
   getGetCashoutQuoteProxyIx,
   getGradeBetsIx,
   getMmEncumbranceData,
   getMmLiabilityAtaBalance,
   getMmMarketDataPda,
   getNettingPda,
   getRevertCashoutIx,
   getWalletUsdcTokenBalance,
   readAccountDataRaw,
   type EventId,
} from '../../aggregator/sdk/ts/src/index.ts';
import {
   getInitEventIx,
   getInitMarketIx,
   getMmEventStateData,
   getUpdateEventStateIx,
} from '../../market_maker/sdk/ts/src/index.ts';
import {
   DEVNET_USDC_MINT,
   LIVE_STATE,
   MM_PROGRAM_ID,
   PREGAME_STATE,
   TEST_EVENT_1,
   TEST_LEAGUE,
   TEST_SPORT,
   createDevnetClients,
   decodeBase64,
   fmtUsdc,
   loadSigners,
   makeTestMarketId,
   sendAndConfirm,
   simulateTx,
} from './common.ts';

const TEST_EVENT_LIVE: EventId = { sport: TEST_SPORT, league: TEST_LEAGUE, event: 900013n };

function assertEq<T>(label: string, actual: T, expected: T) {
   if (actual !== expected) {
      throw new Error(`ASSERTION FAILED [${label}]: expected ${String(expected)}, got ${String(actual)}`);
   }
   console.log(`  [OK] ${label}: ${String(actual)}`);
}

function encodeOracleBody(odds0: bigint, odds1: bigint, odds2: bigint): Uint8Array {
   const enc = getU32Encoder();
   return new Uint8Array([
      ...enc.encode(odds0),
      ...enc.encode(odds1),
      ...enc.encode(odds2),
   ]);
}

async function ensureLiveMarket(
   clients: Awaited<ReturnType<typeof createDevnetClients>>,
   mmAdmin: Awaited<ReturnType<typeof loadSigners>>['mmAdmin'],
   marketOperatorAddr: Awaited<ReturnType<typeof loadSigners>>['marketOperator']['address'],
) {
   const mktLive = makeTestMarketId(TEST_EVENT_LIVE, marketOperatorAddr, false);
   const [eventPda] = await getEventStatePda(MM_PROGRAM_ID, TEST_EVENT_LIVE);
   const [nettingPda] = await getNettingPda(MM_PROGRAM_ID, TEST_EVENT_LIVE, marketOperatorAddr, DEVNET_USDC_MINT);
   const [marketPda] = await getMmMarketDataPda(MM_PROGRAM_ID, mktLive);

   const ixs = [];
   const eventExists = (await readAccountDataRaw(clients.rpc, eventPda)) !== null;
   if (!eventExists) {
      ixs.push(await getInitEventIx(mmAdmin.address, TEST_EVENT_LIVE, MM_PROGRAM_ID));
   }
   const nettingExists = (await readAccountDataRaw(clients.rpc, nettingPda)) !== null;
   if (!nettingExists) {
      ixs.push(await getCreateNettingAccountIx(TEST_EVENT_LIVE, marketOperatorAddr, DEVNET_USDC_MINT, mmAdmin.address, MM_PROGRAM_ID));
   }
   const currentSeq = eventExists
      ? (await getMmEventStateData(clients.rpc, MM_PROGRAM_ID, TEST_EVENT_LIVE)).sequence
      : 0;
   if (currentSeq < 2) {
      ixs.push(await getUpdateEventStateIx(mmAdmin.address, MM_PROGRAM_ID, TEST_EVENT_LIVE, 2, LIVE_STATE));
   }
   if ((await readAccountDataRaw(clients.rpc, marketPda)) === null) {
      ixs.push(await getInitMarketIx(mmAdmin.address, MM_PROGRAM_ID, mktLive, encodeOracleBody(20_000n, 19_000n, 21_000n)));
   }
   if (ixs.length > 0) {
      const sig = await sendAndConfirm(clients, ixs, [mmAdmin]);
      console.log('Live market setup tx:', sig);
   }
   const ev = await getMmEventStateData(clients.rpc, MM_PROGRAM_ID, TEST_EVENT_LIVE);
   console.log('Live eventState:', { sequence: ev.sequence, gameState: ev.gameState });
   return { mktLive, liveSeq: ev.sequence };
}

async function waitForChainTime(
   clients: Awaited<ReturnType<typeof createDevnetClients>>,
   targetUnixSec: number,
   delaySec: number,
) {
   console.log(`  Waiting for devnet clock >= ${targetUnixSec} (delay ~${delaySec}s)...`);
   const deadline = Date.now() + 90_000;
   while (Date.now() < deadline) {
      const slot = await clients.rpc.getSlot({ commitment: 'confirmed' }).send();
      const bt = await clients.rpc.getBlockTime(slot).send();
      if (bt !== null && Number(bt) > targetUnixSec) {
         console.log(`  Devnet blockTime=${bt} > ${targetUnixSec}`);
         return;
      }
      await Bun.sleep(3000);
   }
   throw new Error(`Timed out waiting for devnet blockTime > ${targetUnixSec}`);
}

async function main() {
   const clients = await createDevnetClients();
   const { mmAdmin, marketOperator, user } = await loadSigners();

   const mkt1 = makeTestMarketId(TEST_EVENT_1, marketOperator.address, true);
   const baseId = BigInt(Math.floor(Date.now() / 1000)) * 100n;
   const stake = 2_000_000n; // 2 USDC

   // =========================================================================
   // 1. PREGAME CASHOUT (instant, no escrow)
   // =========================================================================
   const pgBetId = baseId + 10n;
   const pgCashoutId = baseId + 11n;
   console.log(`\n=== 1. Pregame Cashout (betId=${pgBetId}, cashoutId=${pgCashoutId}) ===`);

   const placePgIx = await getFillBetIx(
      {
         betId: pgBetId,
         marketId: mkt1,
         side: 0,
         amount: stake,
         minOddsScaled: 11_000n,
         eventStateSequence: 1,
         eventGameState: PREGAME_STATE,
      },
      user.address,
      user.address,
      [MM_PROGRAM_ID],
      true,
   );
   await sendAndConfirm(clients, [placePgIx], [user]);
   const [pgBetPda] = await getBetPda(user.address, pgBetId);
   const pgBet = await getBetData(clients.rpc, pgBetPda);

   const quoteIx = await getGetCashoutQuoteProxyIx(
      {
         origBetId: pgBetId,
         cashoutId: pgCashoutId,
         amount: stake,
         minPayout: 0n,
         eventGameState: PREGAME_STATE,
         eventStateSequence: 1,
      },
      user.address,
      mkt1,
      [MM_PROGRAM_ID],
   );
   const qSim = await simulateTx(clients.rpc, [quoteIx], [user]);
   if (qSim.err || !qSim.returnData) {
      throw new Error(`Cashout quote sim failed: ${JSON.stringify(qSim.err)}\n${qSim.logs?.join('\n')}`);
   }
   const quotes = decodeProxyCashoutQuoteReturnData(decodeBase64(qSim.returnData[0]));
   console.log('  Pregame cashout quote:', quotes);

   const userBalBeforePg = await getWalletUsdcTokenBalance(clients.rpc, user.address, DEVNET_USDC_MINT);
   const encBeforePg = await getMmEncumbranceData(clients.rpc, MM_PROGRAM_ID, DEVNET_USDC_MINT);

   const pgCashoutIx = await getFillCashoutIx(
      {
         origBetId: pgBetId,
         cashoutId: pgCashoutId,
         amount: stake,
         minPayout: 0n,
         eventGameState: PREGAME_STATE,
         eventStateSequence: 1,
      },
      user.address,
      pgBet,
      mkt1,
      MM_PROGRAM_ID,
      [MM_PROGRAM_ID],
   );
   const pgCashoutSig = await sendAndConfirm(clients, [pgCashoutIx], [user]);
   console.log('  Pregame cashout tx:', pgCashoutSig);

   const userBalAfterPg = await getWalletUsdcTokenBalance(clients.rpc, user.address, DEVNET_USDC_MINT);
   const pgBetAfter = await readAccountDataRaw(clients.rpc, pgBetPda);
   const pgCashoutTicket = await getCashoutData(clients.rpc, { fillingMm: MM_PROGRAM_ID, cashoutId: pgCashoutId });
   const [pgEscrowPda] = await getCashoutEscrowPda(user.address, pgBetId, false);
   const pgEscrowAfter = await readAccountDataRaw(clients.rpc, pgEscrowPda);
   const encAfterPg = await getMmEncumbranceData(clients.rpc, MM_PROGRAM_ID, DEVNET_USDC_MINT);

   assertEq('pregame origBet closed', pgBetAfter, null);
   assertEq('pregame escrow absent', pgEscrowAfter, null);
   assertEq('pregame cashout ticket origBetId', pgCashoutTicket.origBetId, pgBetId);
   assertEq('pregame user USDC received', userBalAfterPg - userBalBeforePg, quotes[0]!.maxPayment);
   assertEq('pregame openCashoutTickets +1', encAfterPg.openCashoutTickets, encBeforePg.openCashoutTickets + 1);

   // =========================================================================
   // 2. LIVE CASHOUT + CLAIM ESCROW
   // =========================================================================
   console.log('\n=== 2. Live Cashout + Claim Escrow ===');
   const { mktLive, liveSeq } = await ensureLiveMarket(clients, mmAdmin, marketOperator.address);

   const liveBetId = baseId + 20n;
   const liveCashoutId = baseId + 21n;
   const placeLiveIx = await getFillBetIx(
      {
         betId: liveBetId,
         marketId: mktLive,
         side: 0,
         amount: stake,
         minOddsScaled: 11_000n,
         eventStateSequence: liveSeq,
         eventGameState: LIVE_STATE,
      },
      user.address,
      user.address,
      [MM_PROGRAM_ID],
      true,
   );
   await sendAndConfirm(clients, [placeLiveIx], [user]);
   const [liveBetPda] = await getBetPda(user.address, liveBetId);
   const liveBet = await getBetData(clients.rpc, liveBetPda);

   const liveCashoutIx = await getFillCashoutIx(
      {
         origBetId: liveBetId,
         cashoutId: liveCashoutId,
         amount: stake,
         minPayout: 0n,
         eventGameState: LIVE_STATE,
         eventStateSequence: liveSeq,
      },
      user.address,
      liveBet,
      mktLive,
      MM_PROGRAM_ID,
      [MM_PROGRAM_ID],
   );
   const liveCashoutSig = await sendAndConfirm(clients, [liveCashoutIx], [user]);
   console.log('  Live cashout tx:', liveCashoutSig);

   const liveEscrow = await getCashoutEscrowData(clients.rpc, {
      user: user.address,
      origBetId: liveBetId,
      isParlay: false,
   });
   const liveCashoutTicket = await getCashoutData(clients.rpc, { fillingMm: MM_PROGRAM_ID, cashoutId: liveCashoutId });
   const config = await getAggregatorConfigData(clients.rpc);
   const claimAfter = liveEscrow.timestamp + config.liveCashoutDelay;
   console.log('  Decoded live escrow:', {
      origBetId: liveEscrow.origBetId,
      cashoutId: liveEscrow.cashoutId,
      payment: fmtUsdc(liveEscrow.payment),
      timestamp: liveEscrow.timestamp,
      claimAfter,
      amount: fmtUsdc(liveEscrow.amount),
   });
   assertEq('live escrow cashoutId', liveEscrow.cashoutId, liveCashoutId);
   assertEq('live cashout ticket origBetId', liveCashoutTicket.origBetId, liveBetId);

   await waitForChainTime(clients, claimAfter, config.liveCashoutDelay);

   const userBalBeforeClaim = await getWalletUsdcTokenBalance(clients.rpc, user.address, DEVNET_USDC_MINT);
   const claimIx = await getClaimCashoutEscrowIx(user.address, liveEscrow, liveBet, DEVNET_USDC_MINT);
   const claimSig = await sendAndConfirm(clients, [claimIx], [user]);
   console.log('  Claim cashout escrow tx:', claimSig);

   const userBalAfterClaim = await getWalletUsdcTokenBalance(clients.rpc, user.address, DEVNET_USDC_MINT);
   const [liveEscrowPda] = await getCashoutEscrowPda(user.address, liveBetId, false);
   assertEq('live escrow closed after claim', await readAccountDataRaw(clients.rpc, liveEscrowPda), null);
   assertEq('live origBet closed after claim', await readAccountDataRaw(clients.rpc, liveBetPda), null);
   assertEq('user USDC received from escrow', userBalAfterClaim - userBalBeforeClaim, liveEscrow.payment);

   // =========================================================================
   // 3. LIVE CASHOUT + ROLLBACK (REVERT)
   // =========================================================================
   console.log('\n=== 3. Live Cashout + Rollback (revert_cashout) ===');
   const rbBetId = baseId + 30n;
   const rbCashoutId = baseId + 31n;

   const placeRbIx = await getFillBetIx(
      {
         betId: rbBetId,
         marketId: mktLive,
         side: 0,
         amount: stake,
         minOddsScaled: 11_000n,
         eventStateSequence: liveSeq,
         eventGameState: LIVE_STATE,
      },
      user.address,
      user.address,
      [MM_PROGRAM_ID],
      true,
   );
   await sendAndConfirm(clients, [placeRbIx], [user]);
   const [rbBetPda] = await getBetPda(user.address, rbBetId);
   const rbBet = await getBetData(clients.rpc, rbBetPda);

   const rbCashoutIx = await getFillCashoutIx(
      {
         origBetId: rbBetId,
         cashoutId: rbCashoutId,
         amount: stake,
         minPayout: 0n,
         eventGameState: LIVE_STATE,
         eventStateSequence: liveSeq,
      },
      user.address,
      rbBet,
      mktLive,
      MM_PROGRAM_ID,
      [MM_PROGRAM_ID],
   );
   const rbCashoutSig = await sendAndConfirm(clients, [rbCashoutIx], [user]);
   console.log('  Live cashout (to revert) tx:', rbCashoutSig);

   const rbEscrow = await getCashoutEscrowData(clients.rpc, {
      user: user.address,
      origBetId: rbBetId,
      isParlay: false,
   });
   const [rbCashoutPda] = await getCashoutPda(MM_PROGRAM_ID, rbCashoutId);
   const [rbEscrowPda] = await getCashoutEscrowPda(user.address, rbBetId, false);

   const gradeRollbackIx = await getGradeBetsIx(
      marketOperator.address,
      new Uint8Array([BetResult.RolledBack]),
      [rbCashoutPda],
   );
   const gradeRbSig = await sendAndConfirm(clients, [gradeRollbackIx], [marketOperator]);
   console.log('  Grade cashout RolledBack tx:', gradeRbSig);

   const liabBeforeRevert = await getMmLiabilityAtaBalance(clients.rpc, MM_PROGRAM_ID, DEVNET_USDC_MINT);
   const revertIx = await getRevertCashoutIx(user.address, rbEscrow, DEVNET_USDC_MINT);
   const revertSig = await sendAndConfirm(clients, [revertIx], [user]);
   console.log('  Revert cashout tx:', revertSig);

   const liabAfterRevert = await getMmLiabilityAtaBalance(clients.rpc, MM_PROGRAM_ID, DEVNET_USDC_MINT);
   const rbBetRestored = await getBetData(clients.rpc, rbBetPda);
   assertEq('reverted escrow closed', await readAccountDataRaw(clients.rpc, rbEscrowPda), null);
   assertEq('reverted cashout ticket closed', await readAccountDataRaw(clients.rpc, rbCashoutPda), null);
   assertEq('origBet restored amount', rbBetRestored.amount, stake);
   assertEq('origBet restored result=Pending(0)', rbBetRestored.result, BetResult.Pending);
   assertEq('MM liability ATA refunded escrow payment', liabAfterRevert - liabBeforeRevert, rbEscrow.payment);

   console.log('\nALL CASHOUT TESTS PASSED!');
}

main().catch((err) => {
   console.error(err);
   process.exit(1);
});
