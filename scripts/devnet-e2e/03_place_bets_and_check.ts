import path from 'node:path';
import {
   getBetData,
   getBetPda,
   getBetsData,
   getFillBetIx,
   getFillParlayIx,
   getMmEncumbranceData,
   getMmLiabilityAtaBalance,
   getParlayBetPda,
   getParlayData,
   getParlaysData,
} from '../../aggregator/sdk/ts/src/index.ts';
import {
   DEVNET_USDC_MINT,
   MM_PROGRAM_ID,
   PREGAME_STATE,
   REPO_ROOT,
   TEST_EVENT_1,
   TEST_EVENT_2,
   createDevnetClients,
   fmtUsdc,
   loadSigners,
   makeTestMarketId,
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

   const mkt1 = makeTestMarketId(TEST_EVENT_1, marketOperator.address, true);
   const mkt2 = makeTestMarketId(TEST_EVENT_2, marketOperator.address, true);

   const baseId = BigInt(Math.floor(Date.now() / 1000)) * 100n;
   const singleBetId = baseId + 1n;
   const parlayBetId = baseId + 2n;
   const stake = 2_000_000n; // 2 USDC

   const encBefore = await getMmEncumbranceData(clients.rpc, MM_PROGRAM_ID, DEVNET_USDC_MINT);
   const liabBefore = await getMmLiabilityAtaBalance(clients.rpc, MM_PROGRAM_ID, DEVNET_USDC_MINT);
   console.log('Before bets:', {
      encumbrance: fmtUsdc(encBefore.encumbrance),
      liabilityAta: fmtUsdc(liabBefore),
   });

   console.log(`\n=== 1. Place Single Bet (betId=${singleBetId}) ===`);
   const singleIx = await getFillBetIx(
      {
         betId: singleBetId,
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
      true, // hasActiveNetting
   );
   const singleSig = await sendAndConfirm(clients, [singleIx], [user]);
   console.log('Single bet tx:', singleSig);

   const [singleBetPda] = await getBetPda(user.address, singleBetId);
   const singleBet = await getBetData(clients.rpc, singleBetPda);
   console.log('Decoded single bet:', {
      pda: singleBetPda,
      betId: singleBet.betId,
      owner: singleBet.owner,
      side: singleBet.side,
      amount: fmtUsdc(singleBet.amount),
      payout: fmtUsdc(singleBet.payout),
      result: singleBet.result,
      fillers: singleBet.fillers,
   });
   assertEq('single.betId', singleBet.betId, singleBetId);
   assertEq('single.owner', singleBet.owner, user.address);
   assertEq('single.amount', singleBet.amount, stake);
   assertEq('single.payout', singleBet.payout, 4_000_000n);
   assertEq('single.numFillers', singleBet.numFillers, 1);

   const betsByFilter = await getBetsData(clients.gpaRpc, { user: user.address, betId: singleBetId });
   assertEq('getBetsData filtered count', betsByFilter.length, 1);
   assertEq('getBetsData filtered pda', betsByFilter[0]!.address, singleBetPda);

   const encAfterSingle = await getMmEncumbranceData(clients.rpc, MM_PROGRAM_ID, DEVNET_USDC_MINT);
   const liabAfterSingle = await getMmLiabilityAtaBalance(clients.rpc, MM_PROGRAM_ID, DEVNET_USDC_MINT);
   console.log('After single bet:', {
      encumbrance: fmtUsdc(encAfterSingle.encumbrance),
      encDelta: fmtUsdc(encAfterSingle.encumbrance - encBefore.encumbrance),
      liabDelta: fmtUsdc(liabAfterSingle - liabBefore),
   });
   const expectedSingleEncDelta = singleBet.payout - singleBet.amount;
   assertEq('encumbrance delta after single (reservedProfit)', encAfterSingle.encumbrance - encBefore.encumbrance, expectedSingleEncDelta);
   const expectedLiabAfterSingle = encAfterSingle.encumbrance > liabBefore ? encAfterSingle.encumbrance : liabBefore;
   assertEq('liability ATA after single', liabAfterSingle, expectedLiabAfterSingle);

   console.log(`\n=== 2. Place Parlay Bet (betId=${parlayBetId}) ===`);
   const parlayIx = await getFillParlayIx(
      {
         betId: parlayBetId,
         amount: stake,
         minOddsScaled: 11_000n,
         numLegs: 2,
         legs: [
            {
               marketId: mkt1,
               side: 0,
               eventStateSequence: 1,
               eventGameState: PREGAME_STATE,
               oddsScaled: 20_000n,
            },
            {
               marketId: mkt2,
               side: 0,
               eventStateSequence: 1,
               eventGameState: PREGAME_STATE,
               oddsScaled: 25_000n,
            },
         ],
      },
      user.address,
      user.address,
      MM_PROGRAM_ID,
   );
   const parlaySig = await sendAndConfirm(clients, [parlayIx], [user]);
   console.log('Parlay bet tx:', parlaySig);

   const [parlayBetPda] = await getParlayBetPda(user.address, parlayBetId);
   const parlayBet = await getParlayData(clients.rpc, parlayBetPda);
   console.log('Decoded parlay bet:', {
      pda: parlayBetPda,
      betId: parlayBet.betId,
      owner: parlayBet.owner,
      amount: fmtUsdc(parlayBet.amount),
      payout: fmtUsdc(parlayBet.payout),
      result: parlayBet.result,
      fillerAddress: parlayBet.fillerAddress,
      numLegs: parlayBet.numLegs,
      legOdds: parlayBet.legs.map((l) => l.oddsScaled),
   });
   assertEq('parlay.betId', parlayBet.betId, parlayBetId);
   assertEq('parlay.owner', parlayBet.owner, user.address);
   assertEq('parlay.amount', parlayBet.amount, stake);
   assertEq('parlay.payout', parlayBet.payout, 10_000_000n);
   assertEq('parlay.numLegs', parlayBet.numLegs, 2);

   const parlaysByFilter = await getParlaysData(clients.gpaRpc, { user: user.address, betId: parlayBetId });
   assertEq('getParlaysData filtered count', parlaysByFilter.length, 1);
   assertEq('getParlaysData filtered pda', parlaysByFilter[0]!.address, parlayBetPda);

   const encAfterParlay = await getMmEncumbranceData(clients.rpc, MM_PROGRAM_ID, DEVNET_USDC_MINT);
   const liabAfterParlay = await getMmLiabilityAtaBalance(clients.rpc, MM_PROGRAM_ID, DEVNET_USDC_MINT);
   console.log('After parlay bet:', {
      encumbrance: fmtUsdc(encAfterParlay.encumbrance),
      encDeltaFromSingle: fmtUsdc(encAfterParlay.encumbrance - encAfterSingle.encumbrance),
      liabDeltaFromSingle: fmtUsdc(liabAfterParlay - liabAfterSingle),
      totalEncDelta: fmtUsdc(encAfterParlay.encumbrance - encBefore.encumbrance),
   });
   const expectedParlayEncDelta = parlayBet.payout - parlayBet.amount;
   assertEq(
      'encumbrance delta after parlay (liability)',
      encAfterParlay.encumbrance - encAfterSingle.encumbrance,
      expectedParlayEncDelta,
   );
   const expectedLiabAfterParlay = encAfterParlay.encumbrance > liabAfterSingle ? encAfterParlay.encumbrance : liabAfterSingle;
   assertEq('liability ATA after parlay', liabAfterParlay, expectedLiabAfterParlay);

   const statePath = path.join(REPO_ROOT, 'scripts/devnet-e2e/state.json');
   await Bun.write(
      statePath,
      JSON.stringify(
         {
            singleBetId: singleBetId.toString(),
            singleBetPda,
            parlayBetId: parlayBetId.toString(),
            parlayBetPda,
         },
         null,
         2,
      ),
   );
   console.log('\nSaved bet IDs to scripts/devnet-e2e/state.json');
}

main().catch((err) => {
   console.error(err);
   process.exit(1);
});
