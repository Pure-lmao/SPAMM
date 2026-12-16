import {
   getAggregatorConfigData,
   getChangeConfigStatusIx,
   getInitMmMintVaultIx,
   getInitProgramIx,
   getMmEncumbranceData,
   getMmEncumbrancePda,
   getMmInfoData,
   getMmInfoPda,
   getMmListData,
   getNetworkConfig,
   getRegisterMmIx,
   getSetMmBlacklistIx,
   getSetNettingOperatorApprovedIx,
   readAccountDataRaw,
   setActiveNetwork,
} from '../../aggregator/sdk/ts/src/index.ts';
import { getCreateTokenAccountIx } from '../../market_maker/sdk/ts/src/index.ts';
import {
   DEVNET_USDC_MINT,
   MM_PROGRAM_ID,
   createDevnetClients,
   loadSigners,
   sendAndConfirm,
} from './common.ts';

async function main() {
   setActiveNetwork('staging');
   const net = getNetworkConfig();
   const clients = await createDevnetClients();
   const { routerAdmin, marketOperator, mmAdmin } = await loadSigners();

   console.log('=== Step 1b: Setup Staging Aggregator & Register MM ===');
   console.log('Aggregator:', net.aggregatorProgramId);
   console.log('MM:', MM_PROGRAM_ID);

   // 1. Init aggregator program if config PDA does not exist
   const configRaw = await readAccountDataRaw(clients.rpc, net.configPda);
   if (configRaw === null) {
      console.log('Initializing staging aggregator program...');
      const ix = await getInitProgramIx(routerAdmin.address);
      const sig = await sendAndConfirm(clients, [ix], [routerAdmin]);
      console.log('  initProgram tx:', sig);
   } else {
      console.log('  Aggregator config already exists:', net.configPda);
   }

   // 2. Ensure aggregator status is live (1) and marketOperator is approved for netting
   const config = await getAggregatorConfigData(clients.rpc);
   console.log('  Current aggregator config:', config);

   const adminIxs = [];
   if (config.status !== 1) {
      console.log('  Setting aggregator status = 1 (live)...');
      adminIxs.push(await getChangeConfigStatusIx(routerAdmin.address, 1));
   }
   const isOpApproved = config.nettingOperators.includes(marketOperator.address);
   if (!isOpApproved) {
      console.log(`  Approving netting operator ${marketOperator.address}...`);
      adminIxs.push(await getSetNettingOperatorApprovedIx(routerAdmin.address, marketOperator.address, true));
   }
   if (adminIxs.length > 0) {
      const sig = await sendAndConfirm(clients, adminIxs, [routerAdmin]);
      console.log('  Aggregator admin config tx:', sig);
   }

   // 3. Register MM if not in mm_list or mm_info PDA missing
   const mmList = await getMmListData(clients.rpc);
   const [mmInfoPda] = await getMmInfoPda(MM_PROGRAM_ID);
   const mmInfoRaw = await readAccountDataRaw(clients.rpc, mmInfoPda);
   if (!mmList.mmProgramAddresses.includes(MM_PROGRAM_ID) || mmInfoRaw === null) {
      console.log('  Registering MM on staging aggregator...');
      const ix = await getRegisterMmIx(mmAdmin.address, MM_PROGRAM_ID);
      const sig = await sendAndConfirm(clients, [ix], [mmAdmin]);
      console.log('  registerMm tx:', sig);
   } else {
      console.log('  MM already registered:', MM_PROGRAM_ID);
   }

   // 3b. Ensure MM is unblacklisted (register_mm initializes blacklisted = 1)
   const mmInfo = await getMmInfoData(clients.rpc, { mmProgram: MM_PROGRAM_ID });
   if (mmInfo.blacklisted) {
      console.log('  Unblacklisting MM on staging aggregator...');
      const ix = await getSetMmBlacklistIx(routerAdmin.address, MM_PROGRAM_ID, false);
      const sig = await sendAndConfirm(clients, [ix], [routerAdmin]);
      console.log('  setMmBlacklist(false) tx:', sig);
   } else {
      console.log('  MM is not blacklisted');
   }

   // 4. Ensure MM token ATA + MM mint vault (encumbrance + liability ATA) exist
   const [mmEncPda] = await getMmEncumbrancePda(MM_PROGRAM_ID, DEVNET_USDC_MINT);
   const mmEncRaw = await readAccountDataRaw(clients.rpc, mmEncPda);
   if (mmEncRaw === null) {
      console.log('  Initializing MM mint vault for USDC...');
      const tokenIx = await getCreateTokenAccountIx(mmAdmin.address, MM_PROGRAM_ID, DEVNET_USDC_MINT);
      const vaultIx = await getInitMmMintVaultIx(mmAdmin.address, MM_PROGRAM_ID, DEVNET_USDC_MINT);
      // Try vaultIx alone first if token ATA already exists; fall back if needed
      try {
         const sig = await sendAndConfirm(clients, [vaultIx], [mmAdmin]);
         console.log('  initMmMintVault tx:', sig);
      } catch {
         const sig = await sendAndConfirm(clients, [tokenIx, vaultIx], [mmAdmin]);
         console.log('  createTokenAccount + initMmMintVault tx:', sig);
      }
   } else {
      const enc = await getMmEncumbranceData(clients.rpc, MM_PROGRAM_ID, DEVNET_USDC_MINT);
      console.log('  MM mint vault already exists. portfolioMode =', enc.portfolioMode);
   }

   const finalConfig = await getAggregatorConfigData(clients.rpc);
   const finalMmList = await getMmListData(clients.rpc);
   const finalEnc = await getMmEncumbranceData(clients.rpc, MM_PROGRAM_ID, DEVNET_USDC_MINT);
   console.log('\n=== Setup Complete ===');
   console.log('  config.status:', finalConfig.status);
   console.log('  nettingOperators:', finalConfig.nettingOperators);
   console.log('  mmList:', finalMmList.mmProgramAddresses);
   console.log('  encumbrance:', finalEnc);
}

main().catch((err) => {
   console.error(err);
   process.exit(1);
});
