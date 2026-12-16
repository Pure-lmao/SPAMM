import path from 'node:path';
import {
   getBetData,
   getBetPda,
   getFillBetIx,
   getFillParlayIx,
   getMmEncumbranceData,
   getMmLiabilityAtaBalance,
   getMmTokenAtaBalance,
   getNettingAccountData,
   getParlayBetPda,
   getParlayData,
   getWalletUsdcTokenBalance,
   NettingKind,
   setActiveNetwork,
   type EventId,
   type MarketId,
   type Sport,
} from '../../aggregator/sdk/ts/src/index.ts';
import {
   DEVNET_USDC_MINT,
   MM_PROGRAM_ID,
   PREGAME_STATE,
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

async function snapshotBalances(
   clients: Awaited<ReturnType<typeof createDevnetClients>>,
   userAddr: Parameters<typeof getWalletUsdcTokenBalance>[1],
) {
   const [userUsdc, mmToken, mmLiab, enc] = await Promise.all([
      getWalletUsdcTokenBalance(clients.rpc, userAddr, DEVNET_USDC_MINT),
      getMmTokenAtaBalance(clients.rpc, MM_PROGRAM_ID, DEVNET_USDC_MINT),
      getMmLiabilityAtaBalance(clients.rpc, MM_PROGRAM_ID, DEVNET_USDC_MINT),
      getMmEncumbranceData(clients.rpc, MM_PROGRAM_ID, DEVNET_USDC_MINT),
   ]);
   return { userUsdc, mmToken, mmLiab, encumbrance: enc.encumbrance, portfolioMode: enc.portfolioMode };
}

async function main() {
   setActiveNetwork('staging');
   const clients = await createDevnetClients();
   const { marketOperator, user } = await loadSigners();

   const state = JSON.parse(await Bun.file(STATE_PATH).text()) as StagingState;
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
   const mk = (eventId: EventId, mkt: number, player = 0n): MarketId => ({
      eventId,
      mkt,
      period: 0,
      isPregame: true,
      player,
      operator: marketOperator.address,
      mint: DEVNET_USDC_MINT,
   });

   const mktA1 = mk(eventA, 1);
   const mktA2 = mk(eventA, 12);
   const mktA4 = mk(eventA, 1000, 1n);
   const mktB1 = mk(eventB, 0);

   const b0 = await snapshotBalances(clients, user.address);
   assertEq('portfolioMode === 0', b0.portfolioMode, 0);
   console.log('Initial balances:', {
      userUsdc: fmtUsdc(b0.userUsdc),
      mmToken: fmtUsdc(b0.mmToken),
      mmLiab: fmtUsdc(b0.mmLiab),
      encumbrance: fmtUsdc(b0.encumbrance),
   });

   const baseId = BigInt(Math.floor(Date.now() / 1000)) * 100n;
   state.mode0Bets ??= {
      bet1Id: (baseId + 1n).toString(),
      bet1Pda: (await getBetPda(user.address, baseId + 1n))[0],
      bet2Id: (baseId + 2n).toString(),
      bet2Pda: (await getBetPda(user.address, baseId + 2n))[0],
      bet3Id: (baseId + 3n).toString(),
      bet3Pda: (await getBetPda(user.address, baseId + 3n))[0],
      parlayId: (baseId + 4n).toString(),
      parlayPda: (await getParlayBetPda(user.address, baseId + 4n))[0],
   };

   const bet1Id = BigInt(state.mode0Bets.bet1Id);
   const bet2Id = BigInt(state.mode0Bets.bet2Id);
   const bet3Id = BigInt(state.mode0Bets.bet3Id);
   const parlayId = BigInt(state.mode0Bets.parlayId);

   // =========================================================================
   // Bet 1: Soccer 1X2 Home (2 USDC @ 2.0x -> payout 4 USDC)
   // =========================================================================
   console.log(`\n=== Bet 1: Soccer 1X2 Home (betId=${bet1Id}) ===`);
   const [bet1Pda] = await getBetPda(user.address, bet1Id);
   const stake1 = 2_000_000n;
   let b1 = b0;
   const existingBet1 = await clients.rpc.getAccountInfo(bet1Pda, { encoding: 'base64' }).send();
   if (!existingBet1.value) {
      const ix1 = await getFillBetIx(
         {
            betId: bet1Id,
            marketId: mktA1,
            side: 0,
            amount: stake1,
            minOddsScaled: 11_000n,
            eventStateSequence: 1,
            eventGameState: PREGAME_STATE,
         },
         user.address,
         user.address,
         [MM_PROGRAM_ID],
         true,
      );
      console.log('  tx:', await sendAndConfirm(clients, [ix1], [user]));
      b1 = await snapshotBalances(clients, user.address);
      assertEq('userUsdc delta after Bet 1', b0.userUsdc - b1.userUsdc, stake1);
      assertEq('encumbrance delta after Bet 1 (payout)', b1.encumbrance - b0.encumbrance, 4_000_000n);
      assertEq('mmToken delta after Bet 1 (profit)', b0.mmToken - b1.mmToken, 2_000_000n);
      assertEq('mmLiab delta after Bet 1 (stake+profit)', b1.mmLiab - b0.mmLiab, 4_000_000n);
   } else {
      console.log('  Bet 1 already placed:', bet1Pda);
   }
   const bet1 = await getBetData(clients.rpc, bet1Pda);
   assertEq('bet1.payout', bet1.payout, 4_000_000n);
   const netA1 = await getNettingAccountData(clients.rpc, MM_PROGRAM_ID, eventA, 0, marketOperator.address, DEVNET_USDC_MINT);
   if (netA1.nettingKind !== NettingKind.FixedScorelineGrid) {
      throw new Error(`Expected FixedScorelineGrid, got ${netA1.nettingKind}`);
   }
   assertEq('netA.peakLiability after Bet 1', netA1.peakLiability, 4_000_000n);

   // =========================================================================
   // Bet 2: Soccer 1X2 Away (2 USDC @ 3.8x -> payout 7.6 USDC)
   // Mutually exclusive with Bet 1 (Home), so netA.peakLiability = 7.6 USDC
   // (instead of 4 + 7.6 = 11.6 USDC). User sends 2 USDC, MM sends 1.6 USDC.
   // =========================================================================
   console.log(`\n=== Bet 2: Soccer 1X2 Away opposing (betId=${bet2Id}) ===`);
   const [bet2Pda] = await getBetPda(user.address, bet2Id);
   const stake2 = 2_000_000n;
   const ix2 = await getFillBetIx(
      {
         betId: bet2Id,
         marketId: mktA1,
         side: 2,
         amount: stake2,
         minOddsScaled: 11_000n,
         eventStateSequence: 1,
         eventGameState: PREGAME_STATE,
      },
      user.address,
      user.address,
      [MM_PROGRAM_ID],
      true,
   );
   console.log('  tx:', await sendAndConfirm(clients, [ix2], [user]));
   const bet2 = await getBetData(clients.rpc, bet2Pda);
   assertEq('bet2.payout', bet2.payout, 7_600_000n);

   const b2 = await snapshotBalances(clients, user.address);
   const netA2 = await getNettingAccountData(clients.rpc, MM_PROGRAM_ID, eventA, 0, marketOperator.address, DEVNET_USDC_MINT);
   if (netA2.nettingKind !== NettingKind.FixedScorelineGrid) {
      throw new Error(`Expected FixedScorelineGrid, got ${netA2.nettingKind}`);
   }
   assertEq('userUsdc delta after Bet 2', b1.userUsdc - b2.userUsdc, stake2);
   assertEq('netA.peakLiability after Bet 2 (netted)', netA2.peakLiability, 7_600_000n);
   assertEq('encumbrance delta after Bet 2 (netted +3.6 USDC)', b2.encumbrance - b1.encumbrance, 3_600_000n);
   assertEq('mmToken delta after Bet 2 (MM only locks +1.6 USDC)', b1.mmToken - b2.mmToken, 1_600_000n);
   assertEq('mmLiab delta after Bet 2 (2M user + 1.6M MM)', b2.mmLiab - b1.mmLiab, 3_600_000n);

   // =========================================================================
   // Bet 3: Soccer Player Prop (1 USDC @ 1.8x -> payout 1.8 USDC)
   // Grades via MarketResultPda, does NOT net in FixedScorelineGrid
   // =========================================================================
   console.log(`\n=== Bet 3: Soccer Player Prop (betId=${bet3Id}) ===`);
   const [bet3Pda] = await getBetPda(user.address, bet3Id);
   const stake3 = 1_000_000n;
   const ix3 = await getFillBetIx(
      {
         betId: bet3Id,
         marketId: mktA4,
         side: 0,
         amount: stake3,
         minOddsScaled: 11_000n,
         eventStateSequence: 1,
         eventGameState: PREGAME_STATE,
      },
      user.address,
      user.address,
      [MM_PROGRAM_ID],
      true,
   );
   console.log('  tx:', await sendAndConfirm(clients, [ix3], [user]));
   const bet3 = await getBetData(clients.rpc, bet3Pda);
   assertEq('bet3.payout', bet3.payout, 1_800_000n);

   const b3 = await snapshotBalances(clients, user.address);
   assertEq('userUsdc delta after Bet 3', b2.userUsdc - b3.userUsdc, stake3);
   assertEq('encumbrance delta after Bet 3 (full payout)', b3.encumbrance - b2.encumbrance, 1_800_000n);
   assertEq('mmToken delta after Bet 3 (profit)', b2.mmToken - b3.mmToken, 800_000n);
   assertEq('mmLiab delta after Bet 3 (payout)', b3.mmLiab - b2.mmLiab, 1_800_000n);

   // =========================================================================
   // Bet 4: 2-leg Parlay (A2 Spread + B1 ML, 1 USDC @ 1.9 * 1.9 = 3.61x)
   // =========================================================================
   console.log(`\n=== Bet 4: 2-leg Parlay (betId=${parlayId}) ===`);
   const [parlayPda] = await getParlayBetPda(user.address, parlayId);
   const stake4 = 1_000_000n;
   const ix4 = await getFillParlayIx(
      {
         betId: parlayId,
         amount: stake4,
         minOddsScaled: 11_000n,
         numLegs: 2,
         legs: [
            {
               marketId: mktA2,
               side: 0,
               eventStateSequence: 1,
               eventGameState: PREGAME_STATE,
               oddsScaled: 19_000n,
            },
            {
               marketId: mktB1,
               side: 0,
               eventStateSequence: 1,
               eventGameState: PREGAME_STATE,
               oddsScaled: 19_000n,
            },
         ],
      },
      user.address,
      user.address,
      MM_PROGRAM_ID,
   );
   console.log('  tx:', await sendAndConfirm(clients, [ix4], [user]));
   const parlay = await getParlayData(clients.rpc, parlayPda);
   assertEq('parlay.payout', parlay.payout, 3_610_000n);

   const b4 = await snapshotBalances(clients, user.address);
   assertEq('userUsdc delta after Parlay', b3.userUsdc - b4.userUsdc, stake4);
   assertEq('encumbrance delta after Parlay (full payout)', b4.encumbrance - b3.encumbrance, 3_610_000n);
   assertEq('mmToken delta after Parlay (profit)', b3.mmToken - b4.mmToken, 2_610_000n);
   assertEq('mmLiab delta after Parlay (payout)', b4.mmLiab - b3.mmLiab, 3_610_000n);

   await Bun.write(STATE_PATH, JSON.stringify(state, null, 2));
   console.log('\nSaved Mode 0 bet IDs to staging_state.json');
}

main().catch((err) => {
   console.error(err);
   process.exit(1);
});
