import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { address, type Address } from '@solana/kit';
import {
   getDefaultRpcUrl,
   getRfqNetworkDomain,
   parseNetwork,
   RFQ_MM_WS_PATH,
   setActiveNetwork,
   type Network,
} from 'spamm-aggregator-sdk';

export const OFFER_TTL_SECS = 30;
export const RECONNECT_MS = 2_000;
export const HELLO_TIMEOUT_MS = 10_000;
export const RPC_MAX_RETRY_ATTEMPTS = 6;
export const RPC_RETRY_BASE_DELAY_MS = 1_000;

export const DEVNET_USDC_MINT: Address = address('Gh9ZwEmdLJ8DscKNTkTqPbNwLNNBjuSzaG9Vp2KGtKJr');
export const MAINNET_USDC_MINT: Address = address('EPjFWdd5AufqSSqeM2qN1xzybapC8G4wEGGkZwyTDt1v');

export const DEFAULT_MINT_BY_NETWORK: Record<Network, Address> = {
   devnet: DEVNET_USDC_MINT,
   staging: DEVNET_USDC_MINT,
   mainnet: MAINNET_USDC_MINT,
};

export const DEFAULT_RFQ_WS_URL_BY_NETWORK: Record<Network, string> = {
   devnet: `wss://devapi.yanolabs.com${RFQ_MM_WS_PATH}`,
   staging: `wss://devapi.yanolabs.com${RFQ_MM_WS_PATH}`,
   mainnet: `wss://api.yanolabs.com${RFQ_MM_WS_PATH}`,
};

const BACKEND_DIR = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const DEFAULT_ADMIN_KEYPAIR_PATH = '../program/keys/admin-keypair.json';
const DEFAULT_RFQ_SIGNER_KEYPAIR_PATH = '../program/keys/rfq-signer-keypair.json';

export type BackendConfig = Readonly<{
   network: Network;
   rfqNetworkDomain: number;
   mmProgramId: Address;
   defaultMint: Address;
   rpcHttpUrl: string;
   rpcWsUrl: string;
   rfqWsUrl: string;
   adminKeypairPath: string;
   rfqSignerKeypairPath: string;
}>;

function deriveWsUrl(httpUrl: string): string {
   if (httpUrl.startsWith('https://')) {
      return `wss://${httpUrl.slice('https://'.length)}`;
   }
   return httpUrl.replace(/^http:/, 'ws:');
}

function resolvePathFromBackend(rawPath: string): string {
   return path.isAbsolute(rawPath) ? rawPath : path.resolve(BACKEND_DIR, rawPath);
}

export function resolveBackendConfig(): BackendConfig {
   const network = parseNetwork(process.env.SPAMM_NETWORK, 'devnet');
   setActiveNetwork(network);

   const rawProgramId = process.env.MM_PROGRAM_ID?.trim();
   if (!rawProgramId) {
      throw new Error('MM_PROGRAM_ID is required in .env (set it to your deployed program address)');
   }

   const rpcHttpUrl = process.env.SOLANA_RPC_URL?.trim() || getDefaultRpcUrl(network);
   const rpcWsUrl = process.env.SOLANA_WS_URL?.trim() || deriveWsUrl(rpcHttpUrl);
   const rfqWsUrl = process.env.RFQ_WS_URL?.trim() || DEFAULT_RFQ_WS_URL_BY_NETWORK[network];
   const adminKeypairPath = resolvePathFromBackend(
      process.env.ADMIN_KEYPAIR_PATH?.trim() || DEFAULT_ADMIN_KEYPAIR_PATH,
   );
   const rfqSignerKeypairPath = resolvePathFromBackend(
      process.env.RFQ_SIGNER_KEYPAIR_PATH?.trim() || DEFAULT_RFQ_SIGNER_KEYPAIR_PATH,
   );

   return {
      network,
      rfqNetworkDomain: getRfqNetworkDomain(network),
      mmProgramId: address(rawProgramId),
      defaultMint: DEFAULT_MINT_BY_NETWORK[network],
      rpcHttpUrl,
      rpcWsUrl,
      rfqWsUrl,
      adminKeypairPath,
      rfqSignerKeypairPath,
   };
}
