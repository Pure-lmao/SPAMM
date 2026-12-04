import {
   RFQ_NETWORK_DOMAIN,
   getFillRfqBetIx,
   getMmInfoData,
   makeSignedRfqBetFill,
   newRfqMakerSalt,
} from '../../aggregator/sdk/ts/src/index.ts';
import {
   MM_PROGRAM_ID,
   PREGAME_STATE,
   TEST_EVENT_1,
   createDevnetClients,
   loadSigners,
   makeTestMarketId,
   sendAndConfirm,
} from './common.ts';

async function main() {
   const clients = await createDevnetClients();
   const { mmAdmin, marketOperator, user } = await loadSigners();

   const slot = await clients.rpc.getSlot({ commitment: 'confirmed' }).send();
   const chainNow = Number(await clients.rpc.getBlockTime(slot).send());
   console.log('Devnet clock now:', chainNow);

   const regBefore = await getMmInfoData(clients.rpc, { mmProgram: MM_PROGRAM_ID });
   const nonZeroBefore = regBefore.lines
      .map((l, idx) => ({ idx, ...l, expired: l.expiry > 0 && l.expiry < chainNow }))
      .filter((l) => l.makerSalt !== 0n || l.expiry !== 0);
   console.log(`Register BEFORE (${nonZeroBefore.length}/${regBefore.lines.length} non-zero):`, nonZeroBefore);

   const mkt1 = makeTestMarketId(TEST_EVENT_1, marketOperator.address, true);
   const betId = BigInt(Math.floor(Date.now() / 1000)) * 100n + 80n;
   const offerExpiry = chainNow + 30;
   const makerSalt = newRfqMakerSalt();

   const fill = await makeSignedRfqBetFill(mmAdmin, {
      networkDomain: RFQ_NETWORK_DOMAIN,
      user: user.address,
      betId,
      marketId: mkt1,
      eventGameState: PREGAME_STATE,
      eventStateSequence: 1,
      side: 0,
      maxStake: 2_000_000n,
      oddsScaled: 20_000n,
      offerExpiry,
      makerSalt,
      mmProgramId: MM_PROGRAM_ID,
      amount: 2_000_000n,
   });
   const ix = await getFillRfqBetIx(fill, user.address, user.address, MM_PROGRAM_ID, true);
   const sig = await sendAndConfirm(clients, [ix], [user]);
   console.log('\nNew fill_rfq_bet tx:', sig);
   console.log('New quote:', { betId, makerSalt, offerExpiry });

   const regAfter = await getMmInfoData(clients.rpc, { mmProgram: MM_PROGRAM_ID });
   const nonZeroAfter = regAfter.lines
      .map((l, idx) => ({ idx, ...l }))
      .filter((l) => l.makerSalt !== 0n || l.expiry !== 0);
   console.log(`\nRegister AFTER (${nonZeroAfter.length}/${regAfter.lines.length} non-zero):`, nonZeroAfter);

   const hasNew = nonZeroAfter.some((l) => l.makerSalt === makerSalt && l.expiry === offerExpiry);
   const remainingExpired = nonZeroAfter.filter((l) => l.expiry < chainNow);
   console.log('\nSummary:');
   console.log('  New entry present:', hasNew);
   console.log('  Expired entries still in register:', remainingExpired.length);
}

main().catch((err) => {
   console.error(err);
   process.exit(1);
});
