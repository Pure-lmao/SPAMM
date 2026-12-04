import { getU32Encoder } from '../../aggregator/sdk/ts/node_modules/@solana/kit/dist/index.node.mjs';
import {
   ODDS_SCALE,
   decodeProxyParlayQuoteReturnData,
   decodeProxyQuoteReturnData,
   getCreateNettingAccountIx,
   getEventStatePda,
   getGetParlayQuoteProxyIx,
   getGetQuoteProxyIx,
   getMmMarketDataPda,
   getNettingPda,
   readAccountDataRaw,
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
   TEST_EVENT_1,
   TEST_EVENT_2,
   createDevnetClients,
   decodeBase64,
   loadSigners,
   makeTestMarketId,
   sendAndConfirm,
   simulateTx,
} from './common.ts';

function encodeOracleBody(odds0: bigint, odds1: bigint, odds2: bigint): Uint8Array {
   const enc = getU32Encoder();
   return new Uint8Array([
      ...enc.encode(odds0),
      ...enc.encode(odds1),
      ...enc.encode(odds2),
   ]);
}

async function ensureEventAndMarket(
   clients: Awaited<ReturnType<typeof createDevnetClients>>,
   mmAdmin: Awaited<ReturnType<typeof loadSigners>>['mmAdmin'],
   marketOperatorAddr: Awaited<ReturnType<typeof loadSigners>>['marketOperator']['address'],
   eventId: EventId,
   odds: readonly [bigint, bigint, bigint],
   label: string,
): Promise<MarketId> {
   const marketId = makeTestMarketId(eventId, marketOperatorAddr, true);
   const [eventPda] = await getEventStatePda(MM_PROGRAM_ID, eventId);
   const [nettingPda] = await getNettingPda(MM_PROGRAM_ID, eventId, marketOperatorAddr, DEVNET_USDC_MINT);
   const [marketPda] = await getMmMarketDataPda(MM_PROGRAM_ID, marketId);

   const ixs = [];
   const eventExists = (await readAccountDataRaw(clients.rpc, eventPda)) !== null;
   if (!eventExists) {
      ixs.push(await getInitEventIx(mmAdmin.address, eventId, MM_PROGRAM_ID));
   }
   const nettingExists = (await readAccountDataRaw(clients.rpc, nettingPda)) !== null;
   if (!nettingExists) {
      ixs.push(await getCreateNettingAccountIx(eventId, marketOperatorAddr, DEVNET_USDC_MINT, mmAdmin.address, MM_PROGRAM_ID));
   }

   const currentSeq = eventExists
      ? (await getMmEventStateData(clients.rpc, MM_PROGRAM_ID, eventId)).sequence
      : 0;
   if (currentSeq === 0) {
      ixs.push(await getUpdateEventStateIx(mmAdmin.address, MM_PROGRAM_ID, eventId, 1, PREGAME_STATE));
   }

   const marketExists = (await readAccountDataRaw(clients.rpc, marketPda)) !== null;
   if (!marketExists) {
      ixs.push(await getInitMarketIx(mmAdmin.address, MM_PROGRAM_ID, marketId, encodeOracleBody(...odds)));
   } else {
      const mktData = await getMmMarketData(clients.rpc, MM_PROGRAM_ID, marketId);
      ixs.push(await getUpdateOracleIx(
         mmAdmin.address,
         MM_PROGRAM_ID,
         marketId,
         mktData.sequence + 1n,
         odds[0],
         odds[1],
         odds[2],
      ));
   }

   const sig = await sendAndConfirm(clients, ixs, [mmAdmin]);
   console.log(`[${label}] setup tx: ${sig}`);

   const eventData = await getMmEventStateData(clients.rpc, MM_PROGRAM_ID, eventId);
   const marketData = await getMmMarketData(clients.rpc, MM_PROGRAM_ID, marketId);
   console.log(`[${label}] eventState:`, { pda: eventPda, sequence: eventData.sequence, gameState: eventData.gameState });
   console.log(`[${label}] marketData:`, {
      pda: marketPda,
      sequence: marketData.sequence,
      odds0: marketData.odds0,
      odds1: marketData.odds1,
      odds2: marketData.odds2,
   });
   return marketId;
}

async function main() {
   const clients = await createDevnetClients();
   const { mmAdmin, marketOperator, user } = await loadSigners();

   const mkt1 = await ensureEventAndMarket(
      clients,
      mmAdmin,
      marketOperator.address,
      TEST_EVENT_1,
      [20_000n, 19_000n, 21_000n],
      'Market 1',
   );
   const mkt2 = await ensureEventAndMarket(
      clients,
      mmAdmin,
      marketOperator.address,
      TEST_EVENT_2,
      [25_000n, 18_000n, 22_000n],
      'Market 2',
   );

   const ev1 = await getMmEventStateData(clients.rpc, MM_PROGRAM_ID, TEST_EVENT_1);
   const ev2 = await getMmEventStateData(clients.rpc, MM_PROGRAM_ID, TEST_EVENT_2);

   console.log('\n=== Verify Single Quote Proxy ===');
   const singleQuoteIx = await getGetQuoteProxyIx(
      {
         betId: 1n,
         marketId: mkt1,
         side: 0,
         amount: 5_000_000n,
         minOddsScaled: 11_000n,
         eventGameState: PREGAME_STATE,
         eventStateSequence: ev1.sequence,
      },
      user.address,
      [MM_PROGRAM_ID],
   );
   const singleSim = await simulateTx(clients.rpc, [singleQuoteIx], [user]);
   if (singleSim.err || !singleSim.returnData) {
      throw new Error(`Single quote sim failed: ${JSON.stringify(singleSim.err)}\n${singleSim.logs?.join('\n')}`);
   }
   console.log('Single quote:', decodeProxyQuoteReturnData(decodeBase64(singleSim.returnData[0])));

   console.log('\n=== Verify Parlay Quote Proxy ===');
   const parlayQuoteIx = await getGetParlayQuoteProxyIx(
      {
         betId: 2n,
         amount: 5_000_000n,
         minOddsScaled: 11_000n,
         numLegs: 2,
         legs: [
            {
               marketId: mkt1,
               side: 0,
               eventStateSequence: ev1.sequence,
               eventGameState: PREGAME_STATE,
               oddsScaled: 20_000n,
            },
            {
               marketId: mkt2,
               side: 0,
               eventStateSequence: ev2.sequence,
               eventGameState: PREGAME_STATE,
               oddsScaled: 25_000n,
            },
         ],
      },
      user.address,
      [MM_PROGRAM_ID],
   );
   const parlaySim = await simulateTx(clients.rpc, [parlayQuoteIx], [user]);
   if (parlaySim.err || !parlaySim.returnData) {
      throw new Error(`Parlay quote sim failed: ${JSON.stringify(parlaySim.err)}\n${parlaySim.logs?.join('\n')}`);
   }
   console.log('Parlay quote:', decodeProxyParlayQuoteReturnData(decodeBase64(parlaySim.returnData[0])));
}

main().catch((err) => {
   console.error(err);
   process.exit(1);
});
