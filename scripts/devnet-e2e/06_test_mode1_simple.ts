import path from 'node:path';
import {
   EventResultStatus,
   getActiveBookLegsData,
   getActiveBookRowsData,
   getBetData,
   getBetPda,
   getEventResultData,
   getEventResultPda,
   getFillBetIx,
   getMmEncumbranceData,
   getMmLiabilityAtaBalance,
   getMmTokenAtaBalance,
   getPostEventResultIx,
   getSettleBetIx,
   getWalletUsdcTokenBalance,
   getWithdrawFromLiabilityAccountIx,
   readAccountDataRaw,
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
         '--legacy',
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

   const state = JSON.parse(await Bun.file(STATE_PATH).text()) as StagingState & {
      mode1Simple?: {
         bet1Id: string;
         bet1Pda: string;
         bet2Id: string;
         bet2Pda: string;
      };
   };
   if (!state.mode1Events) {
      throw new Error('Missing mode1Events in staging_state.json; run 05_setup_mode1.ts first');
   }

   const eventC: EventId = {
      sport: state.mode1Events.eventC.sport as Sport,
      league: state.mode1Events.eventC.league,
      event: BigInt(state.mode1Events.eventC.event),
   };
   const mktC2: MarketId = {
      eventId: eventC,
      mkt: 199, // Basketball AH -0.5 / +0.5 (no push)
      period: 0,
      player: 0n,
      operator: marketOperator.address,
      mint: DEVNET_USDC_MINT,
   };

   const b0Raw = await snapshotBalances(clients, user.address);
   assertEq('portfolioMode === 1', b0Raw.portfolioMode, 1);
   if (b0Raw.mmLiab > b0Raw.encumbrance) {
      const leftover = b0Raw.mmLiab - b0Raw.encumbrance;
      console.log(`Withdrawing leftover ${fmtUsdc(leftover)} from mmLiabilityAta before starting...`);
      const wIx = await getWithdrawFromLiabilityAccountIx(
         mmAdmin.address,
         MM_PROGRAM_ID,
         DEVNET_USDC_MINT,
         leftover,
      );
      await sendAndConfirm(clients, [wIx], [mmAdmin]);
   }
   const b0 = await snapshotBalances(clients, user.address);
   console.log('Initial balances:', {
      userUsdc: fmtUsdc(b0.userUsdc),
      mmToken: fmtUsdc(b0.mmToken),
      mmLiab: fmtUsdc(b0.mmLiab),
      encumbrance: fmtUsdc(b0.encumbrance),
      seq: b0.seq,
   });

   const baseId = BigInt(Math.floor(Date.now() / 1000)) * 100n;
   if (!state.mode1Simple) {
      state.mode1Simple = {
         bet1Id: (baseId + 1n).toString(),
         bet1Pda: (await getBetPda(user.address, baseId + 1n))[0],
         bet2Id: (baseId + 2n).toString(),
         bet2Pda: (await getBetPda(user.address, baseId + 2n))[0],
      };
      await Bun.write(STATE_PATH, JSON.stringify(state, null, 2));
   }

   const bet1Id = BigInt(state.mode1Simple.bet1Id);
   const bet2Id = BigInt(state.mode1Simple.bet2Id);
   const [bet1Pda] = await getBetPda(user.address, bet1Id);
   const [bet2Pda] = await getBetPda(user.address, bet2Id);
   const stake = 10_000_000n; // 10 USDC @ 1.9 = 19 USDC payout

   // 1. Place Bet 1 (Side 0)
   console.log(`\n=== 1. Place Bet 1: C2 Side 0 (10 USDC @ 1.9, betId=${bet1Id}) ===`);
   let b1 = b0;
   if ((await readAccountDataRaw(clients.rpc, bet1Pda)) === null) {
      const ix1 = await getFillBetIx(
         {
            betId: bet1Id,
            marketId: mktC2,
            side: 0,
            amount: stake,
            minOddsScaled: 11_000n,
            eventStateSequence: 1,
            eventGameState: PREGAME_STATE,
         },
         user.address,
         user.address,
         [MM_PROGRAM_ID],
         false, // Mode 1 uses SystemProgram placeholder for nettingPda
      );
      console.log('  tx:', await sendAndConfirm(clients, [ix1], [user]));
      b1 = await snapshotBalances(clients, user.address);
      assertEq('userUsdc delta after Bet 1', b0.userUsdc - b1.userUsdc, 10_000_000n);
      assertEq('mmToken delta after Bet 1', b0.mmToken - b1.mmToken, 9_000_000n);
      assertEq('mmLiab delta after Bet 1', b1.mmLiab - b0.mmLiab, 19_000_000n);
      assertEq('encumbrance delta after Bet 1', b1.encumbrance - b0.encumbrance, 19_000_000n);
      assertEq('openTotalPayout delta after Bet 1', b1.openTotalPayout - b0.openTotalPayout, 19_000_000n);
      assertEq('seq after Bet 1', b1.seq, b0.seq + 1n);
   } else {
      console.log('  Bet 1 already placed:', bet1Pda);
      b1 = await snapshotBalances(clients, user.address);
   }

   // 2. Place Bet 2 (Side 1 - Opposing)
   console.log(`\n=== 2. Place Bet 2: C2 Side 1 Opposing (10 USDC @ 1.9, betId=${bet2Id}) ===`);
   let b2 = b1;
   if ((await readAccountDataRaw(clients.rpc, bet2Pda)) === null) {
      const ix2 = await getFillBetIx(
         {
            betId: bet2Id,
            marketId: mktC2,
            side: 1,
            amount: stake,
            minOddsScaled: 11_000n,
            eventStateSequence: 1,
            eventGameState: PREGAME_STATE,
         },
         user.address,
         user.address,
         [MM_PROGRAM_ID],
         false,
      );
      console.log('  tx:', await sendAndConfirm(clients, [ix2], [user]));
      b2 = await snapshotBalances(clients, user.address);
      assertEq('userUsdc delta after Bet 2', b1.userUsdc - b2.userUsdc, 10_000_000n);
      assertEq('mmToken delta after Bet 2', b1.mmToken - b2.mmToken, 9_000_000n);
      assertEq('mmLiab delta after Bet 2', b2.mmLiab - b1.mmLiab, 19_000_000n);
      assertEq('encumbrance delta after Bet 2', b2.encumbrance - b1.encumbrance, 19_000_000n);
      assertEq('openTotalPayout delta after Bet 2', b2.openTotalPayout - b1.openTotalPayout, 19_000_000n);
      assertEq('seq after Bet 2', b2.seq, b1.seq + 1n);
   } else {
      console.log('  Bet 2 already placed:', bet2Pda);
      b2 = await snapshotBalances(clients, user.address);
   }

   // 3. Run spamm-prover to prove opposing bets net to 19 USDC max payout
   console.log('\n=== 3. Run spamm-prover (Mode 1) ===');
   runProverOnce(clients.httpUrl, 'yanoStmikzCUsSNt5womtptWKsGTu2Cf6H1tugkzXo3');

   const b3 = await snapshotBalances(clients, user.address);
   const rows = await getActiveBookRowsData(clients.rpc, MM_PROGRAM_ID, DEVNET_USDC_MINT);
   const legs = await getActiveBookLegsData(clients.rpc, MM_PROGRAM_ID, DEVNET_USDC_MINT, rows?.legPoolLen ?? 0);
   console.log('  After prover:', {
      encumbrance: fmtUsdc(b3.encumbrance),
      openTotalPayout: fmtUsdc(b3.openTotalPayout),
      verifiedSeq: b3.verifiedSeq,
      numRows: rows?.rows.length,
      numLegs: legs?.legs.length,
   });
   assertEq('encumbrance reduced to 20 USDC (user stakes)', b3.encumbrance, 20_000_000n);
   assertEq('openTotalPayout still 38 USDC', b3.openTotalPayout, 38_000_000n);
   assertEq('verifiedSeq === seq', b3.verifiedSeq, b3.seq);

   // 4. Withdraw excess collateral (38 - 20 = 18 USDC) -> MM has 0 of its own funds locked!
   const excess = b3.mmLiab - b3.encumbrance;
   if (excess > 0n) {
      console.log(`\n=== 4. Withdraw excess ${fmtUsdc(excess)} from Liability ATA ===`);
      const wIx = await getWithdrawFromLiabilityAccountIx(
         mmAdmin.address,
         MM_PROGRAM_ID,
         DEVNET_USDC_MINT,
         excess,
      );
      console.log('  withdraw tx:', await sendAndConfirm(clients, [wIx], [mmAdmin]));
      const b4 = await snapshotBalances(clients, user.address);
      console.log('  MM Token after withdraw:', fmtUsdc(b4.mmToken), '(started at', fmtUsdc(b0.mmToken), ')');
      assertEq('mmLiab === encumbrance (20 USDC)', b4.mmLiab, 20_000_000n);
      assertEq('MM recovered all excess funds', b4.mmToken - b3.mmToken, excess);
   }

   // 5. Grade Event C (105 - 98, Home wins) & Settle both bets
   console.log('\n=== 5. Grade Event C (105-98) & Settle Bets ===');
   if ((await getEventResultData(clients.rpc, marketOperator.address, eventC, 0)) === null) {
      const resIx = await getPostEventResultIx(marketOperator.address, {
         eventId: eventC,
         operator: marketOperator.address,
         period: 0,
         status: EventResultStatus.Final,
         homeScore: 105,
         awayScore: 98,
      });
      console.log('  postEventResult(C, 105-98) tx:', await sendAndConfirm(clients, [resIx], [marketOperator]));
   }

   for (const [label, pda, expectedDelta] of [
      ['Bet 1 (Won)', bet1Pda, 19_000_000n],
      ['Bet 2 (Lost)', bet2Pda, 0n],
   ] as const) {
      if ((await readAccountDataRaw(clients.rpc, pda)) !== null) {
         const bet = await getBetData(clients.rpc, pda);
         const u0 = await getWalletUsdcTokenBalance(clients.rpc, user.address, DEVNET_USDC_MINT);
         const sIx = await getSettleBetIx(user.address, pda, bet);
         console.log(`  ${label} settle tx:`, await sendAndConfirm(clients, [sIx], [user]));
         const u1 = await getWalletUsdcTokenBalance(clients.rpc, user.address, DEVNET_USDC_MINT);
         assertEq(`${label} user USDC delta`, u1 - u0, expectedDelta);
      }
   }

   // 6. Sync prover after settlements to clear ActiveBook
   console.log('\n=== 6. Run spamm-prover after settlement ===');
   runProverOnce(clients.httpUrl, 'yanoStmikzCUsSNt5womtptWKsGTu2Cf6H1tugkzXo3');

   const bFinal = await snapshotBalances(clients, user.address);
   console.log('  Final Mode 1 Simple state:', {
      encumbrance: fmtUsdc(bFinal.encumbrance),
      openTotalPayout: fmtUsdc(bFinal.openTotalPayout),
      mmLiab: fmtUsdc(bFinal.mmLiab),
      seq: bFinal.seq,
      verifiedSeq: bFinal.verifiedSeq,
   });
   assertEq('final encumbrance === 0', bFinal.encumbrance, 0n);
   assertEq('final openTotalPayout === 0', bFinal.openTotalPayout, 0n);
   assertEq('final mmLiab === 1 USDC (MM profit)', bFinal.mmLiab, 1_000_000n);
   if (bFinal.mmLiab > 0n) {
      const wIx = await getWithdrawFromLiabilityAccountIx(
         mmAdmin.address,
         MM_PROGRAM_ID,
         DEVNET_USDC_MINT,
         bFinal.mmLiab,
      );
      console.log('  withdraw MM profit tx:', await sendAndConfirm(clients, [wIx], [mmAdmin]));
      const bClean = await snapshotBalances(clients, user.address);
      assertEq('mmLiab after profit withdraw === 0', bClean.mmLiab, 0n);
   }
}

main().catch((err) => {
   console.error(err);
   process.exit(1);
});
