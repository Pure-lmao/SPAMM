import path from 'node:path';
import {
   BetResult,
   EventResultStatus,
   MarketResultStatus,
   getApplyResultsToParlayIx,
   getBetData,
   getCloseNettingAccountIx,
   getEventResultData,
   getEventResultPda,
   getMarketResultData,
   getMarketResultPda,
   getMmEncumbranceData,
   getMmLiabilityAtaBalance,
   getMmTokenAtaBalance,
   getNettingPda,
   getParlayData,
   getPostEventResultIx,
   getPostMarketResultIx,
   getSettleBetIx,
   getSettleParlayIx,
   getWalletUsdcTokenBalance,
   getWithdrawFromLiabilityAccountIx,
   readAccountDataRaw,
   setActiveNetwork,
   type EventId,
   type Sport,
} from '../../aggregator/sdk/ts/src/index.ts';
import {
   DEVNET_USDC_MINT,
   MM_PROGRAM_ID,
   REPO_ROOT,
   createDevnetClients,
   fmtUsdc,
   loadSigners,
   sendAndConfirm,
} from './common.ts';
import type { StagingState } from './02_seed_mode0_markets.ts';

const STATE_PATH = path.join(REPO_ROOT, 'scripts/devnet-e2e/staging_state.json');

function assertEq<T>(label: string, actual: T, expected: T) {
   if (actual !== expected) {
      throw new Error(`ASSERTION FAILED [${label}]: expected ${String(expected)}, got ${String(actual)}`);
   }
   console.log(`  [OK] ${label}: ${String(actual)}`);
}

async function main() {
   setActiveNetwork('staging');
   const clients = await createDevnetClients();
   const { marketOperator, mmAdmin, user } = await loadSigners();

   const state = JSON.parse(await Bun.file(STATE_PATH).text()) as StagingState;
   if (!state.mode0Bets) {
      throw new Error('Missing mode0Bets in staging_state.json; run 03_test_mode0_netting.ts first');
   }

   const eventA: EventId = {
      sport: state.eventA.sport as Sport,
      league: state.eventA.league,
      event: BigInt(state.eventA.event),
   };
   const eventB: EventId = {
      sport: state.eventB.sport as Sport,
      league: state.eventB.league,
      event: BigInt(state.eventB.event),
   };

   // =========================================================================
   // 1. Post Event & Market Results
   // =========================================================================
   console.log('=== 1. Post Event & Market Results ===');
   const [resAPda] = await getEventResultPda(marketOperator.address, eventA, 0);
   if ((await getEventResultData(clients.rpc, marketOperator.address, eventA, 0)) === null) {
      const ix = await getPostEventResultIx(marketOperator.address, {
         eventId: eventA,
         operator: marketOperator.address,
         period: 0,
         status: EventResultStatus.Final,
         homeScore: 3,
         awayScore: 1,
      });
      console.log('  postEventResult(A, 3-1) tx:', await sendAndConfirm(clients, [ix], [marketOperator]));
   } else {
      console.log('  Event A result already posted:', resAPda);
   }

   const [resBPda] = await getEventResultPda(marketOperator.address, eventB, 0);
   if ((await getEventResultData(clients.rpc, marketOperator.address, eventB, 0)) === null) {
      const ix = await getPostEventResultIx(marketOperator.address, {
         eventId: eventB,
         operator: marketOperator.address,
         period: 0,
         status: EventResultStatus.Final,
         homeScore: 105,
         awayScore: 98,
      });
      console.log('  postEventResult(B, 105-98) tx:', await sendAndConfirm(clients, [ix], [marketOperator]));
   } else {
      console.log('  Event B result already posted:', resBPda);
   }

   const [resA2Pda] = await getMarketResultPda(marketOperator.address, eventA, 0n, 12, 0);
   if ((await getMarketResultData(clients.rpc, marketOperator.address, eventA, 0n, 12, 0)) === null) {
      const ix = await getPostMarketResultIx(marketOperator.address, {
         eventId: eventA,
         operator: marketOperator.address,
         player: 0n,
         mkt: 12,
         period: 0,
         status: MarketResultStatus.Resolved,
         winningSide: 0,
      });
      console.log('  postMarketResult(A2 mkt=12, side 0) tx:', await sendAndConfirm(clients, [ix], [marketOperator]));
   } else {
      console.log('  Market A2 result already posted:', resA2Pda);
   }

   const [resA4Pda] = await getMarketResultPda(marketOperator.address, eventA, 1n, 1000, 0);
   if ((await getMarketResultData(clients.rpc, marketOperator.address, eventA, 1n, 1000, 0)) === null) {
      const ix = await getPostMarketResultIx(marketOperator.address, {
         eventId: eventA,
         operator: marketOperator.address,
         player: 1n,
         mkt: 1000,
         period: 0,
         status: MarketResultStatus.Resolved,
         winningSide: 0,
      });
      console.log('  postMarketResult(A4, side 0) tx:', await sendAndConfirm(clients, [ix], [marketOperator]));
   } else {
      console.log('  Market A4 result already posted:', resA4Pda);
   }

   // =========================================================================
   // 2. Apply Results to Parlay
   // =========================================================================
   console.log('\n=== 2. Apply Results to Parlay ===');
   const parlayPda = state.mode0Bets.parlayPda as Parameters<typeof getParlayData>[1];
   if ((await readAccountDataRaw(clients.rpc, parlayPda)) !== null) {
      const parlayBefore = await getParlayData(clients.rpc, parlayPda);
      if (parlayBefore.result === BetResult.Pending) {
         const ix = await getApplyResultsToParlayIx(
            parlayPda,
            new Uint8Array([0, 1]),
            [resA2Pda, resBPda],
         );
         console.log('  applyResultsToParlay tx:', await sendAndConfirm(clients, [ix], [user]));
      }
      const parlayAfter = await getParlayData(clients.rpc, parlayPda);
      assertEq('parlay.result after applyResults', parlayAfter.result, BetResult.Won);
   }

   // =========================================================================
   // 3. Settle Single Bets & Parlay
   // =========================================================================
   console.log('\n=== 3. Settle Mode 0 Bets ===');
   const settleCases = [
      { label: 'Bet 1 (Home 1X2 Won)', pda: state.mode0Bets.bet1Pda, expectedUserDelta: 4_000_000n },
      { label: 'Bet 2 (Away 1X2 Lost)', pda: state.mode0Bets.bet2Pda, expectedUserDelta: 0n },
      { label: 'Bet 3 (Player Prop Won)', pda: state.mode0Bets.bet3Pda, expectedUserDelta: 1_800_000n },
   ];

   for (const c of settleCases) {
      const pda = c.pda as Parameters<typeof getBetData>[1];
      if ((await readAccountDataRaw(clients.rpc, pda)) === null) {
         console.log(`  ${c.label} already settled/closed`);
         continue;
      }
      const bet = await getBetData(clients.rpc, pda);
      const userBefore = await getWalletUsdcTokenBalance(clients.rpc, user.address, DEVNET_USDC_MINT);
      const ix = await getSettleBetIx(user.address, pda, bet);
      const sig = await sendAndConfirm(clients, [ix], [user]);
      const userAfter = await getWalletUsdcTokenBalance(clients.rpc, user.address, DEVNET_USDC_MINT);
      console.log(`  ${c.label} settle tx: ${sig}`);
      assertEq(`${c.label} user USDC delta`, userAfter - userBefore, c.expectedUserDelta);
      assertEq(`${c.label} PDA closed`, await readAccountDataRaw(clients.rpc, pda), null);
   }

   if ((await readAccountDataRaw(clients.rpc, parlayPda)) !== null) {
      const parlay = await getParlayData(clients.rpc, parlayPda);
      const userBefore = await getWalletUsdcTokenBalance(clients.rpc, user.address, DEVNET_USDC_MINT);
      const ix = await getSettleParlayIx(user.address, parlayPda, parlay);
      const sig = await sendAndConfirm(clients, [ix], [user]);
      const userAfter = await getWalletUsdcTokenBalance(clients.rpc, user.address, DEVNET_USDC_MINT);
      console.log(`  Parlay settle tx: ${sig}`);
      assertEq('Parlay user USDC delta', userAfter - userBefore, 3_610_000n);
      assertEq('Parlay PDA closed', await readAccountDataRaw(clients.rpc, parlayPda), null);
   } else {
      console.log('  Parlay already settled/closed');
   }

   // =========================================================================
   // 4. Verify Vault Empty & Close Mode 0 Netting Accounts
   // =========================================================================
   console.log('\n=== 4. Verify Vault Empty & Close Netting Accounts ===');
   const enc = await getMmEncumbranceData(clients.rpc, MM_PROGRAM_ID, DEVNET_USDC_MINT);
   const liab = await getMmLiabilityAtaBalance(clients.rpc, MM_PROGRAM_ID, DEVNET_USDC_MINT);
   const mmToken = await getMmTokenAtaBalance(clients.rpc, MM_PROGRAM_ID, DEVNET_USDC_MINT);
   console.log('  Post-settle balances:', {
      encumbrance: fmtUsdc(enc.encumbrance),
      mmLiab: fmtUsdc(liab),
      mmToken: fmtUsdc(mmToken),
   });
   assertEq('encumbrance === 0', enc.encumbrance, 0n);
   assertEq('mmLiabilityAta === 3.6M (unwithdrawn MM profit from netted Bet 2)', liab, 3_600_000n);
   if (liab > 0n) {
      const wIx = await getWithdrawFromLiabilityAccountIx(
         mmAdmin.address,
         MM_PROGRAM_ID,
         DEVNET_USDC_MINT,
         liab,
      );
      console.log('  withdrawFromLiabilityAccount tx:', await sendAndConfirm(clients, [wIx], [mmAdmin]));
      const liabAfter = await getMmLiabilityAtaBalance(clients.rpc, MM_PROGRAM_ID, DEVNET_USDC_MINT);
      const mmTokenAfter = await getMmTokenAtaBalance(clients.rpc, MM_PROGRAM_ID, DEVNET_USDC_MINT);
      assertEq('mmLiabilityAta after withdraw === 0', liabAfter, 0n);
      console.log('  mmToken after withdraw:', fmtUsdc(mmTokenAfter));
   }

   for (const [label, ev] of [['Event A', eventA], ['Event B', eventB]] as const) {
      const [netPda] = await getNettingPda(MM_PROGRAM_ID, ev, 0, marketOperator.address, DEVNET_USDC_MINT);
      if ((await readAccountDataRaw(clients.rpc, netPda)) !== null) {
         const ix = await getCloseNettingAccountIx(
            ev,
            0,
            marketOperator.address,
            DEVNET_USDC_MINT,
            mmAdmin.address,
            MM_PROGRAM_ID,
         );
         console.log(`  closeNettingAccount(${label}) tx:`, await sendAndConfirm(clients, [ix], [mmAdmin]));
      }
   }
}

main().catch((err) => {
   console.error(err);
   process.exit(1);
});
