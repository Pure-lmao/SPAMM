import path from 'node:path';
import type { Address } from '../../aggregator/sdk/ts/node_modules/@solana/kit/dist/index.node.mjs';
import {
   BetResult,
   getBetData,
   getGradeBetsIx,
   getGradeParlayIx,
   getMmEncumbranceData,
   getParlayData,
   getSettleBetIx,
   getSettleParlayIx,
   getWalletUsdcTokenBalance,
   readAccountDataRaw,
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

function assertEq<T>(label: string, actual: T, expected: T) {
   if (actual !== expected) {
      throw new Error(`ASSERTION FAILED [${label}]: expected ${String(expected)}, got ${String(actual)}`);
   }
   console.log(`  [OK] ${label}: ${String(actual)}`);
}

async function main() {
   const clients = await createDevnetClients();
   const { marketOperator, user } = await loadSigners();

   const statePath = path.join(REPO_ROOT, 'scripts/devnet-e2e/state.json');
   const state = JSON.parse(await Bun.file(statePath).text()) as {
      singleBetId: string;
      singleBetPda: Address;
      parlayBetId: string;
      parlayBetPda: Address;
   };

   // =========================================================================
   // 1. GRADE & CLAIM SINGLE BET (WON)
   // =========================================================================
   console.log(`\n=== 1. Grade & Claim Single Bet (${state.singleBetPda}) ===`);
   const singleBefore = await getBetData(clients.rpc, state.singleBetPda);
   console.log('  Single bet before grade:', {
      betId: singleBefore.betId,
      amount: fmtUsdc(singleBefore.amount),
      payout: fmtUsdc(singleBefore.payout),
      result: singleBefore.result,
   });

   const gradeSingleIx = await getGradeBetsIx(
      marketOperator.address,
      new Uint8Array([BetResult.Won]),
      [state.singleBetPda],
   );
   const gradeSingleSig = await sendAndConfirm(clients, [gradeSingleIx], [marketOperator]);
   console.log('  Grade single bet tx:', gradeSingleSig);

   const singleGraded = await getBetData(clients.rpc, state.singleBetPda);
   assertEq('single bet result=Won', singleGraded.result, BetResult.Won);

   const userBalBeforeSingle = await getWalletUsdcTokenBalance(clients.rpc, user.address, DEVNET_USDC_MINT);
   const encBeforeSingle = await getMmEncumbranceData(clients.rpc, MM_PROGRAM_ID, DEVNET_USDC_MINT);

   const settleSingleIx = await getSettleBetIx(user.address, state.singleBetPda, singleGraded);
   const settleSingleSig = await sendAndConfirm(clients, [settleSingleIx], [user]);
   console.log('  Settle single bet tx:', settleSingleSig);

   const userBalAfterSingle = await getWalletUsdcTokenBalance(clients.rpc, user.address, DEVNET_USDC_MINT);
   const encAfterSingle = await getMmEncumbranceData(clients.rpc, MM_PROGRAM_ID, DEVNET_USDC_MINT);

   assertEq('single bet closed after settle', await readAccountDataRaw(clients.rpc, state.singleBetPda), null);
   assertEq('user USDC received from single win', userBalAfterSingle - userBalBeforeSingle, singleGraded.payout);
   assertEq(
      'MM encumbrance released for single',
      encBeforeSingle.encumbrance - encAfterSingle.encumbrance,
      singleGraded.payout - singleGraded.amount,
   );

   // =========================================================================
   // 2. GRADE & CLAIM PARLAY BET (WON)
   // =========================================================================
   console.log(`\n=== 2. Grade & Claim Parlay Bet (${state.parlayBetPda}) ===`);
   const parlayBefore = await getParlayData(clients.rpc, state.parlayBetPda);
   console.log('  Parlay bet before grade:', {
      betId: parlayBefore.betId,
      amount: fmtUsdc(parlayBefore.amount),
      payout: fmtUsdc(parlayBefore.payout),
      result: parlayBefore.result,
      numLegs: parlayBefore.numLegs,
   });

   const gradeParlayIx = await getGradeParlayIx(
      marketOperator.address,
      new Uint8Array([BetResult.Won, BetResult.Won]),
      state.parlayBetPda,
   );
   const gradeParlaySig = await sendAndConfirm(clients, [gradeParlayIx], [marketOperator]);
   console.log('  Grade parlay bet tx:', gradeParlaySig);

   const parlayGraded = await getParlayData(clients.rpc, state.parlayBetPda);
   assertEq('parlay bet result=Won', parlayGraded.result, BetResult.Won);

   const userBalBeforeParlay = await getWalletUsdcTokenBalance(clients.rpc, user.address, DEVNET_USDC_MINT);
   const encBeforeParlay = await getMmEncumbranceData(clients.rpc, MM_PROGRAM_ID, DEVNET_USDC_MINT);

   const settleParlayIx = await getSettleParlayIx(user.address, state.parlayBetPda, parlayGraded);
   const settleParlaySig = await sendAndConfirm(clients, [settleParlayIx], [user]);
   console.log('  Settle parlay bet tx:', settleParlaySig);

   const userBalAfterParlay = await getWalletUsdcTokenBalance(clients.rpc, user.address, DEVNET_USDC_MINT);
   const encAfterParlay = await getMmEncumbranceData(clients.rpc, MM_PROGRAM_ID, DEVNET_USDC_MINT);

   assertEq('parlay bet closed after settle', await readAccountDataRaw(clients.rpc, state.parlayBetPda), null);
   assertEq('user USDC received from parlay win', userBalAfterParlay - userBalBeforeParlay, parlayGraded.payout);
   assertEq(
      'MM encumbrance released for parlay',
      encBeforeParlay.encumbrance - encAfterParlay.encumbrance,
      parlayGraded.payout - parlayGraded.amount,
   );

   console.log('\nALL GRADE & CLAIM TESTS PASSED!');
}

main().catch((err) => {
   console.error(err);
   process.exit(1);
});
