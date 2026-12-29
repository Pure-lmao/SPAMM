import { resolveBackendConfig } from './constants';
import { defaultRfqPricer } from './pricing';
import { runRfqWorker } from './rfqClient';
import { createRpcClients, loadKeypairSignerFromJsonFile } from './rpc';

async function main(): Promise<void> {
   const config = resolveBackendConfig();
   const clients = createRpcClients(config.rpcHttpUrl, config.rpcWsUrl);
   const rfqSigner = await loadKeypairSignerFromJsonFile(config.rfqSignerKeypairPath);

   const controller = new AbortController();
   for (const signal of ['SIGINT', 'SIGTERM'] as const) {
      process.on(signal, () => {
         console.log(`Received ${signal}, shutting down RFQ worker`);
         controller.abort();
      });
   }

   await runRfqWorker({
      clients,
      mmProgramId: config.mmProgramId,
      rfqSigner,
      network: config.network,
      rfqNetworkDomain: config.rfqNetworkDomain,
      rfqWsUrl: config.rfqWsUrl,
      pricer: defaultRfqPricer,
      signal: controller.signal,
   });
}

if (import.meta.main) {
   await main();
}
