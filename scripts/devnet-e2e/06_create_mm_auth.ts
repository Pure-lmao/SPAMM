import { address } from '../../aggregator/sdk/ts/node_modules/@solana/kit/dist/index.node.mjs';
import {
   getCreateMmAuthIx,
   getLegacyRfqRegisterPda,
   getMmEncumbrancePda,
   getMmInfoData,
   getMmInfoPda,
   getSetMmBlacklistIx,
   readAccountDataRaw,
} from '../../aggregator/sdk/ts/src/index.ts';
import {
   DEVNET_USDC_MINT,
   MM_PROGRAM_ID,
   createDevnetClients,
   loadSigners,
   sendAndConfirm,
} from './common.ts';

async function main() {
   const clients = await createDevnetClients();
   const { routerAdmin } = await loadSigners();
   const mmProgram = process.argv[2] ? address(process.argv[2]) : MM_PROGRAM_ID;

   const [mmInfoPda] = await getMmInfoPda(mmProgram);
   const existing = await readAccountDataRaw(clients.rpc, mmInfoPda);
   if (existing === null) {
      const [legacyRfqPda] = await getLegacyRfqRegisterPda(mmProgram);
      const hasLegacyRfqRegister = (await readAccountDataRaw(clients.rpc, legacyRfqPda)) !== null;
      const [usdcEncPda] = await getMmEncumbrancePda(mmProgram, DEVNET_USDC_MINT);
      const hasUsdcVault = (await readAccountDataRaw(clients.rpc, usdcEncPda)) !== null;
      const mints = hasUsdcVault ? [DEVNET_USDC_MINT] : [];

      console.log(`Migrating MM ${mmProgram} -> mm_info PDA (${mmInfoPda})...`, {
         hasLegacyRfqRegister,
         mints,
      });
      const ix = await getCreateMmAuthIx(
         routerAdmin.address,
         mmProgram,
         false,
         mints,
         hasLegacyRfqRegister,
      );
      const sig = await sendAndConfirm(clients, [ix], [routerAdmin]);
      console.log('create_mm_auth tx:', sig);
   } else {
      console.log(`mm_info PDA (${mmInfoPda}) already exists (${existing.length} bytes).`);
      const current = await getMmInfoData(clients.rpc, { mmProgram });
      if (current.blacklisted) {
         console.log(`Unblacklisting MM ${mmProgram}...`);
         const ix = await getSetMmBlacklistIx(routerAdmin.address, mmProgram, false);
         const sig = await sendAndConfirm(clients, [ix], [routerAdmin]);
         console.log('set_mm_blacklist(false) tx:', sig);
      }
   }

   const info = await getMmInfoData(clients.rpc, { mmProgram });
   const nonZero = info.lines.filter((e) => e.makerSalt !== 0n || e.expiry !== 0);
   console.log('Decoded mm_info:', {
      pda: mmInfoPda,
      discriminator: info.discriminator,
      bump: info.bump,
      blacklisted: info.blacklisted,
      openVaults: info.openVaults,
      totalSlots: info.lines.length,
      nonZeroEntries: nonZero.length,
   });
}

main().catch((err) => {
   console.error(err);
   process.exit(1);
});
