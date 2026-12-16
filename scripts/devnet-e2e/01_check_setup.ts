import {
   getAggregatorConfigData,
   getAggregatorProgramId,
   getAta,
   getMmAccountConfigData,
   getMmEncumbranceData,
   getMmInfoData,
   getMmInfoPda,
   getMmLiabilityAtaBalance,
   getMmListData,
   getMmTokenAtaBalance,
   getNetworkConfig,
   getTokenAccountBalance,
   readAccountDataRaw,
   setActiveNetwork,
} from '../../aggregator/sdk/ts/src/index.ts';
import { getMmConfigData } from '../../market_maker/sdk/ts/src/index.ts';
import {
   DEVNET_USDC_MINT,
   MM_PROGRAM_ID,
   createDevnetClients,
   fmtSol,
   fmtUsdc,
   loadSigners,
} from './common.ts';

async function safe<T>(label: string, fn: () => Promise<T>): Promise<T | null> {
   try {
      return await fn();
   } catch (err) {
      console.log(`  [MISSING/ERR] ${label}:`, err instanceof Error ? err.message : String(err));
      return null;
   }
}

async function main() {
   setActiveNetwork('staging');
   const net = getNetworkConfig();
   const clients = await createDevnetClients();
   const signers = await loadSigners();

   console.log('=== Devnet RPC (Staging) ===');
   console.log('HTTP:', clients.httpUrl.replace(/api-key=[^&]+/, 'api-key=***'));
   console.log('Aggregator program:', getAggregatorProgramId());
   console.log('MM program:', MM_PROGRAM_ID);
   console.log('USDC mint:', DEVNET_USDC_MINT);

   console.log('\n=== Signers & Balances ===');
   for (const [name, signer] of Object.entries(signers)) {
      const lamports = (await clients.rpc.getBalance(signer.address).send()).value;
      const ata = await getAta(signer.address, DEVNET_USDC_MINT);
      let usdcStr = 'no ATA';
      try {
         const bal = await getTokenAccountBalance(clients.rpc, ata);
         usdcStr = fmtUsdc(bal);
      } catch {
         // no ATA
      }
      console.log(`  ${name.padEnd(15)} ${signer.address} | ${fmtSol(lamports).padEnd(14)} | ${usdcStr}`);
   }

   console.log('\n=== Aggregator State ===');
   const aggConfig = await safe(`config (${net.configPda})`, () => getAggregatorConfigData(clients.rpc));
   if (aggConfig) {
      console.log('  config:', aggConfig);
   }
   const mmList = await safe(`mm_list (${net.mmListPda})`, () => getMmListData(clients.rpc));
   if (mmList) {
      const isReg = mmList.mmProgramAddresses.includes(MM_PROGRAM_ID);
      console.log('  mm_list count:', mmList.mmProgramAddresses.length, '| DUMB MM registered:', isReg);
      console.log('  mm_list addresses:', mmList.mmProgramAddresses);
   }

   console.log('\n=== Market Maker State ===');
   const mmCfgAgg = await safe('MM config (aggregator SDK)', () => getMmAccountConfigData(clients.rpc, MM_PROGRAM_ID));
   if (mmCfgAgg) {
      console.log('  MM config (agg SDK):', mmCfgAgg);
   }
   const mmCfgMm = await safe('MM config (MM SDK)', () => getMmConfigData(clients.rpc, MM_PROGRAM_ID));
   if (mmCfgMm) {
      console.log('  MM config (MM SDK):', mmCfgMm);
   }

   const encumbrance = await safe('MM encumbrance', () => getMmEncumbranceData(clients.rpc, MM_PROGRAM_ID, DEVNET_USDC_MINT));
   if (encumbrance) {
      console.log('  MM encumbrance:', { ...encumbrance, encumbranceUsdc: fmtUsdc(encumbrance.encumbrance) });
   }
   const liabBal = await safe('MM liability ATA', () => getMmLiabilityAtaBalance(clients.rpc, MM_PROGRAM_ID, DEVNET_USDC_MINT));
   if (liabBal !== null) {
      console.log('  MM liability ATA balance:', fmtUsdc(liabBal));
   }
   const tokenBal = await safe('MM token ATA', () => getMmTokenAtaBalance(clients.rpc, MM_PROGRAM_ID, DEVNET_USDC_MINT));
   if (tokenBal !== null) {
      console.log('  MM token ATA balance:', fmtUsdc(tokenBal));
   }

   const [mmInfoPda] = await getMmInfoPda(MM_PROGRAM_ID);
   const mmInfoRaw = await readAccountDataRaw(clients.rpc, mmInfoPda);
   console.log(`  MM info PDA (${mmInfoPda}):`, mmInfoRaw === null ? 'NOT CREATED' : `${mmInfoRaw.length} bytes`);
   if (mmInfoRaw !== null) {
      const mmInfo = await safe('MM info decode', () => getMmInfoData(clients.rpc, { mmProgram: MM_PROGRAM_ID }));
      if (mmInfo) {
         console.log('  MM info decoded:', {
            bump: mmInfo.bump,
            blacklisted: mmInfo.blacklisted,
            openVaults: mmInfo.openVaults,
            totalSlots: mmInfo.lines.length,
            activeEntries: mmInfo.lines.filter((e) => e.makerSalt !== 0n || e.expiry !== 0).length,
         });
      }
   }
}

main().catch((err) => {
   console.error(err);
   process.exit(1);
});
