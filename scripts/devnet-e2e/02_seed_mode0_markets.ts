import path from 'node:path';
import { getU32Encoder } from '../../aggregator/sdk/ts/node_modules/@solana/kit/dist/index.node.mjs';
import {
   NettingKind,
   Sport,
   decodeProxyQuoteReturnData,
   getCreateNettingAccountIx,
   getEventStatePda,
   getGetQuoteProxyIx,
   getMmMarketDataPda,
   getNettingAccountData,
   getNettingPda,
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
   simulateTx,
   decodeBase64,
} from './common.ts';

const STATE_PATH = path.join(REPO_ROOT, 'scripts/devnet-e2e/staging_state.json');

export type StagingState = {
   eventA: { sport: number; league: number; event: string };
   eventB: { sport: number; league: number; event: string };
   mode0Bets?: {
      bet1Id: string;
      bet1Pda: string;
      bet2Id: string;
      bet2Pda: string;
      bet3Id: string;
      bet3Pda: string;
      parlayId: string;
      parlayPda: string;
   };
   mode1Events?: {
      eventC: { sport: number; league: number; event: string };
      eventD: { sport: number; league: number; event: string };
   };
};

function encodeOracleBody(odds0: bigint, odds1: bigint, odds2: bigint): Uint8Array {
   const enc = getU32Encoder();
   return new Uint8Array([
      ...enc.encode(odds0),
      ...enc.encode(odds1),
      ...enc.encode(odds2),
   ]);
}

async function ensureEventAndNetting(
   clients: Awaited<ReturnType<typeof createDevnetClients>>,
   mmAdmin: Awaited<ReturnType<typeof loadSigners>>['mmAdmin'],
   operator: Awaited<ReturnType<typeof loadSigners>>['marketOperator']['address'],
   eventId: EventId,
   period: number,
   nettingKind: NettingKind,
   label: string,
) {
   const [eventPda] = await getEventStatePda(MM_PROGRAM_ID, eventId);
   const [nettingPda] = await getNettingPda(MM_PROGRAM_ID, eventId, period, operator, DEVNET_USDC_MINT);

   const ixs = [];
   const eventExists = (await readAccountDataRaw(clients.rpc, eventPda)) !== null;
   if (!eventExists) {
      ixs.push(await getInitEventIx(mmAdmin.address, eventId, MM_PROGRAM_ID));
   }
   const nettingExists = (await readAccountDataRaw(clients.rpc, nettingPda)) !== null;
   if (!nettingExists) {
      ixs.push(
         await getCreateNettingAccountIx(
            eventId,
            period,
            operator,
            DEVNET_USDC_MINT,
            nettingKind,
            mmAdmin.address,
            MM_PROGRAM_ID,
         ),
      );
   }
   const currentSeq = eventExists
      ? (await getMmEventStateData(clients.rpc, MM_PROGRAM_ID, eventId)).sequence
      : 0;
   if (currentSeq === 0) {
      ixs.push(await getUpdateEventStateIx(mmAdmin.address, MM_PROGRAM_ID, eventId, 1, PREGAME_STATE));
   }

   if (ixs.length > 0) {
      const sig = await sendAndConfirm(clients, ixs, [mmAdmin]);
      console.log(`[${label}] event + netting tx: ${sig}`);
   } else {
      console.log(`[${label}] event + netting already initialized`);
   }

   const netting = await getNettingAccountData(
      clients.rpc,
      MM_PROGRAM_ID,
      eventId,
      period,
      operator,
      DEVNET_USDC_MINT,
   );
   console.log(`[${label}] netting (${nettingPda}):`, {
      nettingKind: netting.nettingKind,
      period: netting.period,
   });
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
   const { mmAdmin, marketOperator, user } = await loadSigners();

   const fresh = process.argv.includes('--fresh');
   let state: StagingState;
   const stateFile = Bun.file(STATE_PATH);
   if (!fresh && (await stateFile.exists())) {
      state = JSON.parse(await stateFile.text()) as StagingState;
   } else {
      const base = BigInt(Math.floor(Date.now() / 1000));
      state = {
         eventA: { sport: Sport.Soccer, league: 999, event: (base * 10n + 1n).toString() },
         eventB: { sport: Sport.Basketball, league: 999, event: (base * 10n + 2n).toString() },
      };
      await Bun.write(STATE_PATH, JSON.stringify(state, null, 2));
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

   console.log('=== Step 2: Seed Mode 0 Events & Markets ===');
   console.log('Event A (Soccer):', eventA);
   console.log('Event B (Basketball):', eventB);

   await ensureEventAndNetting(
      clients,
      mmAdmin,
      marketOperator.address,
      eventA,
      0,
      NettingKind.FixedScorelineGrid,
      'Event A (Soccer)',
   );
   await ensureEventAndNetting(
      clients,
      mmAdmin,
      marketOperator.address,
      eventB,
      0,
      NettingKind.Separate1DStaircases,
      'Event B (Basketball)',
   );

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
   const mktA3 = mk(eventA, 55);
   const mktA4 = mk(eventA, 1000, 1n);
   const mktB1 = mk(eventB, 0);
   const mktB2 = mk(eventB, 10);

   await ensureMarket(clients, mmAdmin, mktA1, [20_000n, 35_000n, 38_000n], 'A1 Soccer 1X2');
   await ensureMarket(clients, mmAdmin, mktA2, [19_000n, 19_000n, 0n], 'A2 Soccer Margin/Outright (mkt=12, MarketResult)');
   await ensureMarket(clients, mmAdmin, mktA3, [19_000n, 19_000n, 0n], 'A3 Soccer Total (mkt=55, O/U 1.25)');
   await ensureMarket(clients, mmAdmin, mktA4, [18_000n, 20_000n, 0n], 'A4 Soccer Player Prop');
   await ensureMarket(clients, mmAdmin, mktB1, [19_000n, 19_000n, 0n], 'B1 Basket ML');
   await ensureMarket(clients, mmAdmin, mktB2, [19_000n, 19_000n, 0n], 'B2 Basket Margin/Outright (mkt=10, MarketResult)');

   // Verify quote proxy works on staging
   const quoteIx = await getGetQuoteProxyIx(
      {
         betId: 1n,
         marketId: mktA1,
         side: 0,
         amount: 1_000_000n,
         minOddsScaled: 11_000n,
         eventStateSequence: 1,
         eventGameState: PREGAME_STATE,
      },
      user.address,
      [MM_PROGRAM_ID],
   );
   const ret = await simulateTx(clients.rpc, [quoteIx], [user]);
   if (ret.err || !ret.returnData) {
      throw new Error(`Quote proxy sim failed: ${JSON.stringify(ret.err)} logs=${ret.logs?.join('\n')}`);
   }
   const quotes = decodeProxyQuoteReturnData(decodeBase64(ret.returnData[0]));
   console.log('Proxy quote for A1 side 0:', quotes);
}

main().catch((err) => {
   console.error(err);
   process.exit(1);
});
