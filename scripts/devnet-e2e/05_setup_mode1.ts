import path from 'node:path';
import { getU32Encoder } from '../../aggregator/sdk/ts/node_modules/@solana/kit/dist/index.node.mjs';
import {
   Sport,
   getActiveBookLegsPda,
   getActiveBookRowsPda,
   getEventStatePda,
   getGrowActiveBookIx,
   getMmEncumbranceData,
   getMmMarketDataPda,
   getSetVaultPortfolioModeIx,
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
   loadSigners,
   sendAndConfirm,
} from './common.ts';
import type { StagingState } from './02_seed_mode0_markets.ts';

const STATE_PATH = path.join(REPO_ROOT, 'scripts/devnet-e2e/staging_state.json');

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
      const sig = await sendAndConfirm(clients, ixs, [mmAdmin]);
      console.log(`[${label}] event tx: ${sig}`);
   } else {
      console.log(`[${label}] event already initialized`);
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
      const sig = await sendAndConfirm(clients, ixs, [mmAdmin]);
      console.log(`[${label}] market tx: ${sig}`);
   } else {
      console.log(`[${label}] market already at target odds`);
   }
}

async function main() {
   setActiveNetwork('staging');
   const clients = await createDevnetClients();
   const { mmAdmin, marketOperator } = await loadSigners();

   console.log('=== Step 5: Switch MM Vault to Mode 1 & Seed Mode 1 Markets ===');

   const encBefore = await getMmEncumbranceData(clients.rpc, MM_PROGRAM_ID, DEVNET_USDC_MINT);
   if (encBefore.portfolioMode !== 1) {
      console.log('  Switching portfolioMode 0 -> 1...');
      const ix = await getSetVaultPortfolioModeIx(mmAdmin.address, MM_PROGRAM_ID, DEVNET_USDC_MINT, 1);
      console.log('  setVaultPortfolioMode(1) tx:', await sendAndConfirm(clients, [ix], [mmAdmin]));
   } else {
      console.log('  portfolioMode is already 1');
   }

   const [rowsPda] = await getActiveBookRowsPda(MM_PROGRAM_ID, DEVNET_USDC_MINT);
   const [legsPda] = await getActiveBookLegsPda(MM_PROGRAM_ID, DEVNET_USDC_MINT);
   if (
      (await readAccountDataRaw(clients.rpc, rowsPda)) === null ||
      (await readAccountDataRaw(clients.rpc, legsPda)) === null
   ) {
      console.log('  Creating & growing ActiveBookRows + ActiveBookLegs...');
      const ix = await getGrowActiveBookIx(mmAdmin.address, MM_PROGRAM_ID, DEVNET_USDC_MINT, {
         addRowsBytes: 4096,
         addLegsBytes: 4096,
      });
      console.log('  growActiveBook tx:', await sendAndConfirm(clients, [ix], [mmAdmin]));
   } else {
      console.log('  ActiveBook PDAs already exist:', { rowsPda, legsPda });
   }

   const state = JSON.parse(await Bun.file(STATE_PATH).text()) as StagingState;
   if (!state.mode1Events || process.argv.includes('--fresh')) {
      const base = BigInt(Math.floor(Date.now() / 1000));
      state.mode1Events = {
         eventC: { sport: Sport.Basketball, league: 999, event: (base * 10n + 3n).toString() },
         eventD: { sport: Sport.Soccer, league: 999, event: (base * 10n + 4n).toString() },
      };
      await Bun.write(STATE_PATH, JSON.stringify(state, null, 2));
   }

   const eventC: EventId = {
      sport: state.mode1Events.eventC.sport as Sport,
      league: state.mode1Events.eventC.league,
      event: BigInt(state.mode1Events.eventC.event),
   };
   const eventD: EventId = {
      sport: state.mode1Events.eventD.sport as Sport,
      league: state.mode1Events.eventD.league,
      event: BigInt(state.mode1Events.eventD.event),
   };

   await ensureEvent(clients, mmAdmin, eventC, 'Event C (Basketball)');
   await ensureEvent(clients, mmAdmin, eventD, 'Event D (Soccer)');

   const mk = (eventId: EventId, mkt: number): MarketId => ({
      eventId,
      mkt,
      period: 0,
      isPregame: true,
      player: 0n,
      operator: marketOperator.address,
      mint: DEVNET_USDC_MINT,
   });

   await ensureMarket(clients, mmAdmin, mk(eventC, 0), [19_000n, 19_000n, 0n], 'C1 Basket ML (1.9 / 1.9)');
   await ensureMarket(clients, mmAdmin, mk(eventC, 199), [19_000n, 19_000n, 0n], 'C2 Basket AH -0.5/+0.5 (1.9 / 1.9)');
   await ensureMarket(clients, mmAdmin, mk(eventC, 1401), [19_000n, 19_000n, 0n], 'C3 Basket O/U 200.5 (1.9 / 1.9)');
   await ensureMarket(clients, mmAdmin, mk(eventD, 1), [20_000n, 35_000n, 38_000n], 'D1 Soccer 1X2 (2.0 / 3.5 / 3.8)');
   await ensureMarket(clients, mmAdmin, mk(eventD, 398), [19_000n, 19_000n, 0n], 'D2 Soccer AH -0.5/+0.5 (mkt=398, 1.9 / 1.9)');
   await ensureMarket(clients, mmAdmin, mk(eventD, 60), [19_000n, 19_000n, 0n], 'D3 Soccer O/U 2.5 (mkt=60, 1.9 / 1.9)');

   const encAfter = await getMmEncumbranceData(clients.rpc, MM_PROGRAM_ID, DEVNET_USDC_MINT);
   console.log('  Final encumbrance.portfolioMode =', encAfter.portfolioMode);
}

main().catch((err) => {
   console.error(err);
   process.exit(1);
});
