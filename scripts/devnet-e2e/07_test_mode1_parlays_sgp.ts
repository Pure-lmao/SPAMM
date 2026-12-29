import path from 'node:path';
import { getU32Encoder } from '../../aggregator/sdk/ts/node_modules/@solana/kit/dist/index.node.mjs';
import {
   EventResultStatus,
   Sport,
   getActiveBookLegsData,
   getActiveBookRowsData,
   getApplyResultsToParlayIx,
   getBetData,
   getBetPda,
   getEventResultData,
   getEventResultPda,
   getEventStatePda,
   getFillBetIx,
   getFillParlayIx,
   getMmEncumbranceData,
   getMmLiabilityAtaBalance,
   getMmMarketDataPda,
   getMmTokenAtaBalance,
   getParlayBetPda,
   getParlayData,
   getPostEventResultIx,
   getSettleBetIx,
   getSettleParlayIx,
   getWalletUsdcTokenBalance,
   getWithdrawFromLiabilityAccountIx,
   readAccountDataRaw,
   setActiveNetwork,
   type EventId,
   type MarketId,
} from '../../aggregator/sdk/ts/src/index.ts';
import {
   getInitEventIx,
   getInitMarketIx,
   getMmEventStateData,
   getMmMarketData,
   getUpdateEventStateIx,
   getUpdateOracleIx,
} from '../../market_maker/sdk/ts/src/index.ts';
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

type ComplexMode1State = StagingState & {
   mode1Complex?: {
      eventE: { sport: number; league: number; event: string };
      eventF: { sport: number; league: number; event: string };
      s1Id: string;
      s1Pda: string;
      s2Id: string;
      s2Pda: string;
      s3Id: string;
      s3Pda: string;
      p1Id: string;
      p1Pda: string;
      p2Id: string;
      p2Pda: string;
      p3Id: string;
      p3Pda: string;
   };
};

function assertEq<T>(label: string, actual: T, expected: T) {
   if (actual !== expected) {
      throw new Error(`ASSERTION FAILED [${label}]: expected ${String(expected)}, got ${String(actual)}`);
   }
   console.log(`  [OK] ${label}: ${String(actual)}`);
}

function assertTrue(label: string, cond: boolean) {
   if (!cond) {
      throw new Error(`ASSERTION FAILED [${label}]`);
   }
   console.log(`  [OK] ${label}`);
}

function encodeOracleBody(odds0: bigint, odds1: bigint, odds2: bigint): Uint8Array {
   const enc = getU32Encoder();
   return new Uint8Array([
      ...enc.encode(odds0),
      ...enc.encode(odds1),
      ...enc.encode(odds2),
   ]);
}

async function ensureEvent(
   clients: Awaited<ReturnType<typeof createDevnetClients>>,
   mmAdmin: Awaited<ReturnType<typeof loadSigners>>['mmAdmin'],
   eventId: EventId,
   label: string,
) {
   const [eventPda] = await getEventStatePda(MM_PROGRAM_ID, eventId);
   const ixs = [];
   const eventExists = (await readAccountDataRaw(clients.rpc, eventPda)) !== null;
   if (!eventExists) {
      ixs.push(await getInitEventIx(mmAdmin.address, eventId, MM_PROGRAM_ID));
   }
   const currentSeq = eventExists
      ? (await getMmEventStateData(clients.rpc, MM_PROGRAM_ID, eventId)).sequence
      : 0;
   if (currentSeq === 0) {
      ixs.push(await getUpdateEventStateIx(mmAdmin.address, MM_PROGRAM_ID, eventId, 1, PREGAME_STATE));
   }
   if (ixs.length > 0) {
      console.log(`  [${label}] event tx:`, await sendAndConfirm(clients, ixs, [mmAdmin]));
   }
}

async function ensureMarket(
   clients: Awaited<ReturnType<typeof createDevnetClients>>,
   mmAdmin: Awaited<ReturnType<typeof loadSigners>>['mmAdmin'],
   marketId: MarketId,
   odds: readonly [bigint, bigint, bigint],
   label: string,
) {
   const [marketPda] = await getMmMarketDataPda(MM_PROGRAM_ID, marketId);
   const marketExists = (await readAccountDataRaw(clients.rpc, marketPda)) !== null;
   const ixs = [];
   if (!marketExists) {
      ixs.push(await getInitMarketIx(mmAdmin.address, MM_PROGRAM_ID, marketId, encodeOracleBody(...odds)));
   } else {
      const mktData = await getMmMarketData(clients.rpc, MM_PROGRAM_ID, marketId);
      if (mktData.odds0 !== odds[0] || mktData.odds1 !== odds[1] || mktData.odds2 !== odds[2]) {
         ixs.push(
            await getUpdateOracleIx(
               mmAdmin.address,
               MM_PROGRAM_ID,
               marketId,
               mktData.sequence + 1n,
               odds[0],
               odds[1],
               odds[2],
            ),
         );
      }
   }
   if (ixs.length > 0) {
      console.log(`  [${label}] market tx:`, await sendAndConfirm(clients, ixs, [mmAdmin]));
   }
}

function runProverOnce(rpcUrl: string, programId: string) {
   const proverPath = path.join(REPO_ROOT, 'portfolio_prover/target/debug/spamm-prover.exe');
   const keypairPath = path.join(REPO_ROOT, 'market_maker/client/admin_keypair.json');
   const proc = Bun.spawnSync(
      [
         proverPath,
         'run',
         '--once',
         '--mm',
         MM_PROGRAM_ID,
         '--mint',
         DEVNET_USDC_MINT,
         '--keypair',
         keypairPath,
         '--rpc',
         rpcUrl,
         '--program-id',
         programId,
         '--min-savings',
         '1',
      ],
      { stdout: 'pipe', stderr: 'pipe' },
   );
   const stdout = proc.stdout.toString().trim();
   const stderr = proc.stderr.toString().trim();
   if (stdout) console.log('  [prover stdout]\n' + stdout);
   if (stderr) console.log('  [prover stderr]\n' + stderr);
   if (proc.exitCode !== 0) {
      throw new Error(`spamm-prover exited with code ${proc.exitCode}`);
   }
   return stdout ? (JSON.parse(stdout) as {
      executed: boolean;
      previous_encumbrance: number;
      projected_encumbrance: number;
      estimated_savings: number;
      transactions_sent: number;
      compacted: boolean;
   }) : null;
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
   return {
      userUsdc,
      mmToken,
      mmLiab,
      encumbrance: enc.encumbranceMode0 + enc.encumbranceMode1,
      openTotalPayout: enc.openTotalPayout,
      seq: enc.seq,
      verifiedSeq: enc.verifiedSeq,
      portfolioMode: enc.portfolioMode,
   };
}

async function main() {
   setActiveNetwork('staging');
   const clients = await createDevnetClients();
   const { marketOperator, mmAdmin, user } = await loadSigners();

   const state = JSON.parse(await Bun.file(STATE_PATH).text()) as ComplexMode1State;
   const fresh = process.argv.includes('--fresh');
   if (!state.mode1Complex || fresh) {
      const base = BigInt(Math.floor(Date.now() / 1000));
      const baseId = base * 100n;
      state.mode1Complex = {
         eventE: { sport: Sport.Basketball, league: 999, event: (base * 10n + 5n).toString() },
         eventF: { sport: Sport.Soccer, league: 999, event: (base * 10n + 6n).toString() },
         s1Id: (baseId + 1n).toString(),
         s1Pda: (await getBetPda(user.address, baseId + 1n))[0],
         s2Id: (baseId + 2n).toString(),
         s2Pda: (await getBetPda(user.address, baseId + 2n))[0],
         s3Id: (baseId + 3n).toString(),
         s3Pda: (await getBetPda(user.address, baseId + 3n))[0],
         p1Id: (baseId + 4n).toString(),
         p1Pda: (await getParlayBetPda(user.address, baseId + 4n))[0],
         p2Id: (baseId + 5n).toString(),
         p2Pda: (await getParlayBetPda(user.address, baseId + 5n))[0],
         p3Id: (baseId + 6n).toString(),
         p3Pda: (await getParlayBetPda(user.address, baseId + 6n))[0],
      };
      await Bun.write(STATE_PATH, JSON.stringify(state, null, 2));
   }

   const c = state.mode1Complex;
   const eventE: EventId = {
      sport: c.eventE.sport as Sport,
      league: c.eventE.league,
      event: BigInt(c.eventE.event),
   };
   const eventF: EventId = {
      sport: c.eventF.sport as Sport,
      league: c.eventF.league,
      event: BigInt(c.eventF.event),
   };

   console.log('=== Step 7: Seed Event E (Basketball) & Event F (Soccer) ===');
   await ensureEvent(clients, mmAdmin, eventE, 'Event E');
   await ensureEvent(clients, mmAdmin, eventF, 'Event F');

   const mk = (eventId: EventId, mkt: number): MarketId => ({
      eventId,
      mkt,
      period: 0,
      player: 0n,
      operator: marketOperator.address,
      mint: DEVNET_USDC_MINT,
   });

   const mktE_ML = mk(eventE, 0);    // 2-way ML: 1.9 / 1.9
   const mktE_OU = mk(eventE, 1401); // O/U 200.5 (half-line 1000..1999): 1.9 / 1.9
   const mktF_1X2 = mk(eventF, 1);   // 1X2: 2.0 / 3.5 / 3.8
   const mktF_OU = mk(eventF, 60);   // Soccer O/U 2.5 (quarter-line 51..99): 1.9 / 1.9

   await ensureMarket(clients, mmAdmin, mktE_ML, [19_000n, 19_000n, 0n], 'E ML');
   await ensureMarket(clients, mmAdmin, mktE_OU, [19_000n, 19_000n, 0n], 'E O/U 200.5');
   await ensureMarket(clients, mmAdmin, mktF_1X2, [20_000n, 35_000n, 38_000n], 'F 1X2');
   await ensureMarket(clients, mmAdmin, mktF_OU, [19_000n, 19_000n, 0n], 'F O/U 2.5');

   const b0 = await snapshotBalances(clients, user.address);
   assertEq('portfolioMode === 1', b0.portfolioMode, 1);
   if (b0.mmLiab > b0.encumbrance) {
      const leftover = b0.mmLiab - b0.encumbrance;
      console.log(`Withdrawing leftover ${fmtUsdc(leftover)} from mmLiabilityAta...`);
      const wIx = await getWithdrawFromLiabilityAccountIx(
         mmAdmin.address,
         MM_PROGRAM_ID,
         DEVNET_USDC_MINT,
         leftover,
      );
      await sendAndConfirm(clients, [wIx], [mmAdmin]);
   }

   // =========================================================================
   // Place 6 Complex Bets (Singles + SGP + Cross-Event Parlays)
   // =========================================================================
   console.log('\n=== Placing Complex Singles, SGP, & Cross-Event Parlays ===');

   const placeSingleIfMissing = async (label: string, betIdStr: string, pdaStr: string, marketId: MarketId, side: number, amount: bigint) => {
      const pda = pdaStr as Parameters<typeof getBetData>[1];
      if ((await readAccountDataRaw(clients.rpc, pda)) !== null) {
         console.log(`  [${label}] already placed (${pda})`);
         return;
      }
      const ix = await getFillBetIx(
         {
            betId: BigInt(betIdStr),
            marketId,
            side,
            amount,
            minOddsScaled: 11_000n,
            eventStateSequence: 1,
            eventGameState: PREGAME_STATE,
         },
         user.address,
         user.address,
         [MM_PROGRAM_ID],
         false,
      );
      console.log(`  [${label}] tx:`, await sendAndConfirm(clients, [ix], [user]));
   };

   const placeParlayIfMissing = async (
      label: string,
      betIdStr: string,
      pdaStr: string,
      amount: bigint,
      legs: { marketId: MarketId; side: number; oddsScaled: bigint }[],
   ) => {
      const pda = pdaStr as Parameters<typeof getParlayData>[1];
      if ((await readAccountDataRaw(clients.rpc, pda)) !== null) {
         console.log(`  [${label}] already placed (${pda})`);
         return;
      }
      const ix = await getFillParlayIx(
         {
            betId: BigInt(betIdStr),
            amount,
            minOddsScaled: 11_000n,
            numLegs: legs.length,
            legs: legs.map((l) => ({
               marketId: l.marketId,
               side: l.side,
               eventStateSequence: 1,
               eventGameState: PREGAME_STATE,
               oddsScaled: l.oddsScaled,
            })),
         },
         user.address,
         user.address,
         MM_PROGRAM_ID,
      );
      console.log(`  [${label}] tx:`, await sendAndConfirm(clients, [ix], [user]));
   };

   // S1: Event E ML Home (10 USDC @ 1.9 -> 19 USDC)
   await placeSingleIfMissing('S1: E ML Home', c.s1Id, c.s1Pda, mktE_ML, 0, 10_000_000n);
   // S2: Event E ML Away (10 USDC @ 1.9 -> 19 USDC) [opposes S1 and P1]
   await placeSingleIfMissing('S2: E ML Away', c.s2Id, c.s2Pda, mktE_ML, 1, 10_000_000n);
   // S3: Event F 1X2 Draw (5 USDC @ 3.8 -> 19 USDC) [opposes P2 leg 2 and P3 leg 1]
   await placeSingleIfMissing('S3: F 1X2 Draw', c.s3Id, c.s3Pda, mktF_1X2, 2, 5_000_000n);

   // P1 (SGP on Event E): ML Home (1.9) + O/U 200.5 Over (1.9) -> 5 USDC @ 3.61 = 18.05 USDC
   await placeParlayIfMissing('P1 (SGP E): ML Home + O200.5', c.p1Id, c.p1Pda, 5_000_000n, [
      { marketId: mktE_ML, side: 0, oddsScaled: 19_000n },
      { marketId: mktE_OU, side: 0, oddsScaled: 19_000n },
   ]);

   // P2 (Cross-Event): Event E ML Away (1.9) + Event F 1X2 Home (2.0) -> 5 USDC @ 3.8 = 19 USDC
   await placeParlayIfMissing('P2 (Cross E+F): E Away + F Home', c.p2Id, c.p2Pda, 5_000_000n, [
      { marketId: mktE_ML, side: 1, oddsScaled: 19_000n },
      { marketId: mktF_1X2, side: 0, oddsScaled: 20_000n },
   ]);

   // P3 (SGP on Event F): 1X2 Home (2.0) + O/U 2.5 Over (1.9) -> 5 USDC @ 3.8 = 19 USDC
   await placeParlayIfMissing('P3 (SGP F): 1X2 Home + O2.5', c.p3Id, c.p3Pda, 5_000_000n, [
      { marketId: mktF_1X2, side: 0, oddsScaled: 20_000n },
      { marketId: mktF_OU, side: 0, oddsScaled: 19_000n },
   ]);

   // Gross openTotalPayout = 19 + 19 + 19 + 18.05 + 19 + 19 = 113.05 USDC
   const bOpen = await snapshotBalances(clients, user.address);
   const rowsOpen = await getActiveBookRowsData(clients.rpc, MM_PROGRAM_ID, DEVNET_USDC_MINT);
   const legsOpen = await getActiveBookLegsData(clients.rpc, MM_PROGRAM_ID, DEVNET_USDC_MINT, rowsOpen?.legPoolLen ?? 0);
   console.log('\nBefore prover:', {
      openTotalPayout: fmtUsdc(bOpen.openTotalPayout),
      encumbrance: fmtUsdc(bOpen.encumbrance),
      mmLiab: fmtUsdc(bOpen.mmLiab),
      activeRows: rowsOpen?.rows.filter((r) => r.payout > 0n).length,
      activeLegs: legsOpen?.legs.length,
   });

   // =========================================================================
   // Run spamm-prover across the 6-bet island (E + F coupled via P2!)
   // =========================================================================
   console.log('\n=== Running spamm-prover on coupled E+F island ===');
   runProverOnce(clients.httpUrl, 'yanoStmikzCUsSNt5womtptWKsGTu2Cf6H1tugkzXo3');

   const bNetted = await snapshotBalances(clients, user.address);
   console.log('After prover:', {
      openTotalPayout: fmtUsdc(bNetted.openTotalPayout),
      encumbrance: fmtUsdc(bNetted.encumbrance),
      savings: fmtUsdc(bNetted.openTotalPayout - bNetted.encumbrance),
      verifiedSeq: bNetted.verifiedSeq,
      seq: bNetted.seq,
   });
   assertEq('verifiedSeq === seq', bNetted.verifiedSeq, bNetted.seq);
   assertTrue('encumbrance < openTotalPayout (significant netting savings)', bNetted.encumbrance < bNetted.openTotalPayout);

   // Withdraw excess collateral
   const excess = bNetted.mmLiab - bNetted.encumbrance;
   if (excess > 0n) {
      console.log(`Withdrawing ${fmtUsdc(excess)} excess from mmLiabilityAta...`);
      const wIx = await getWithdrawFromLiabilityAccountIx(
         mmAdmin.address,
         MM_PROGRAM_ID,
         DEVNET_USDC_MINT,
         excess,
      );
      console.log('  withdraw tx:', await sendAndConfirm(clients, [wIx], [mmAdmin]));
   }

   // =========================================================================
   // Grade Event E (105-98: Home wins, Total=203 Over 200.5)
   // Grade Event F (2-1: Home wins, Total=3 Over 2.5)
   // Expected winners: S1 (19), P1 (18.05), P3 (19). Losers: S2, S3, P2.
   // =========================================================================
   console.log('\n=== Grading Event E (105-98) & Event F (2-1) ===');
   const [resEPda] = await getEventResultPda(marketOperator.address, eventE, 0);
   if ((await getEventResultData(clients.rpc, marketOperator.address, eventE, 0)) === null) {
      const ix = await getPostEventResultIx(marketOperator.address, {
         eventId: eventE,
         operator: marketOperator.address,
         period: 0,
         status: EventResultStatus.Final,
         homeScore: 105,
         awayScore: 98,
      });
      console.log('  postEventResult(E, 105-98) tx:', await sendAndConfirm(clients, [ix], [marketOperator]));
   }
   const [resFPda] = await getEventResultPda(marketOperator.address, eventF, 0);
   if ((await getEventResultData(clients.rpc, marketOperator.address, eventF, 0)) === null) {
      const ix = await getPostEventResultIx(marketOperator.address, {
         eventId: eventF,
         operator: marketOperator.address,
         period: 0,
         status: EventResultStatus.Final,
         homeScore: 2,
         awayScore: 1,
      });
      console.log('  postEventResult(F, 2-1) tx:', await sendAndConfirm(clients, [ix], [marketOperator]));
   }

   // Apply results to parlays
   for (const [label, pdaStr, resPdas] of [
      ['P1 (SGP E Won)', c.p1Pda, [resEPda, resEPda]],
      ['P2 (Cross E+F Lost)', c.p2Pda, [resEPda, resFPda]],
      ['P3 (SGP F Won)', c.p3Pda, [resFPda, resFPda]],
   ] as const) {
      const pda = pdaStr as Parameters<typeof getParlayData>[1];
      if ((await readAccountDataRaw(clients.rpc, pda)) !== null) {
         const parlay = await getParlayData(clients.rpc, pda);
         if (parlay.result === 0) {
            const ix = await getApplyResultsToParlayIx(pda, new Uint8Array([0, 1]), [...resPdas]);
            console.log(`  applyResults(${label}) tx:`, await sendAndConfirm(clients, [ix], [user]));
         }
      }
   }

   // Settle all singles & parlays
   console.log('\n=== Settling Singles & Parlays ===');
   for (const [label, pdaStr, expectedDelta] of [
      ['S1 (Won)', c.s1Pda, 19_000_000n],
      ['S2 (Lost)', c.s2Pda, 0n],
      ['S3 (Lost)', c.s3Pda, 0n],
   ] as const) {
      const pda = pdaStr as Parameters<typeof getBetData>[1];
      if ((await readAccountDataRaw(clients.rpc, pda)) !== null) {
         const bet = await getBetData(clients.rpc, pda);
         const u0 = await getWalletUsdcTokenBalance(clients.rpc, user.address, DEVNET_USDC_MINT);
         const ix = await getSettleBetIx(user.address, pda, bet);
         console.log(`  ${label} settle tx:`, await sendAndConfirm(clients, [ix], [user]));
         const u1 = await getWalletUsdcTokenBalance(clients.rpc, user.address, DEVNET_USDC_MINT);
         assertEq(`${label} user USDC delta`, u1 - u0, expectedDelta);
      }
   }

   for (const [label, pdaStr, expectedDelta] of [
      ['P1 (SGP E Won)', c.p1Pda, 18_050_000n],
      ['P2 (Cross E+F Lost)', c.p2Pda, 0n],
      ['P3 (SGP F Won)', c.p3Pda, 19_000_000n],
   ] as const) {
      const pda = pdaStr as Parameters<typeof getParlayData>[1];
      if ((await readAccountDataRaw(clients.rpc, pda)) !== null) {
         const parlay = await getParlayData(clients.rpc, pda);
         const u0 = await getWalletUsdcTokenBalance(clients.rpc, user.address, DEVNET_USDC_MINT);
         const ix = await getSettleParlayIx(user.address, pda, parlay);
         console.log(`  ${label} settle tx:`, await sendAndConfirm(clients, [ix], [user]));
         const u1 = await getWalletUsdcTokenBalance(clients.rpc, user.address, DEVNET_USDC_MINT);
         assertEq(`${label} user USDC delta`, u1 - u0, expectedDelta);
      }
   }

   // Sync prover after settlement
   console.log('\n=== Post-settlement spamm-prover sync ===');
   runProverOnce(clients.httpUrl, 'yanoStmikzCUsSNt5womtptWKsGTu2Cf6H1tugkzXo3');

   const bFinal = await snapshotBalances(clients, user.address);
   console.log('Final Mode 1 Complex state:', {
      encumbrance: fmtUsdc(bFinal.encumbrance),
      openTotalPayout: fmtUsdc(bFinal.openTotalPayout),
      mmLiab: fmtUsdc(bFinal.mmLiab),
      seq: bFinal.seq,
      verifiedSeq: bFinal.verifiedSeq,
   });
   assertEq('final encumbrance === 0', bFinal.encumbrance, 0n);
   assertEq('final openTotalPayout === 0', bFinal.openTotalPayout, 0n);
}

main().catch((err) => {
   console.error(err);
   process.exit(1);
});
