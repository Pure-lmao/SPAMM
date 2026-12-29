import type { Address } from '@solana/kit';

import {
   AGGREGATOR_PROGRAM_ID,
   CONFIG_PDA,
   CONFIG_PDA_BUMP,
   MM_LIST_BUMP,
   MM_LIST_PDA,
   RFQ_NETWORK_DEVNET,
   RFQ_NETWORK_MAINNET,
   STAGING_AGGREGATOR_PROGRAM_ID,
   STAGING_CONFIG_PDA,
   STAGING_CONFIG_PDA_BUMP,
   STAGING_MM_LIST_BUMP,
   STAGING_MM_LIST_PDA,
} from './constants';

/** Cluster presets supported by the aggregator SDK. */
export type Network = 'mainnet' | 'devnet' | 'staging';

/** Explicit network preset or aggregator program address (avoids relying on global `activeNetwork`). */
export type NetworkOrProgramId = Network | Address;

/** Solana RPC cluster a {@link Network} is served by. */
export type RpcCluster = 'mainnet' | 'devnet';

export type NetworkConfig = {
   readonly network: Network;
   readonly rpcCluster: RpcCluster;
   readonly defaultRpcUrl: string;
   readonly aggregatorProgramId: Address;
   readonly configPda: Address;
   readonly configPdaBump: number;
   readonly mmListPda: Address;
   readonly mmListBump: number;
   readonly rfqNetworkDomain: number;
};

/** Network used when a caller does not pass one. */
export const DEFAULT_NETWORK: Network = 'mainnet';

/**
 * Per-network aggregator deployments. `staging` runs on devnet RPCs with the staging program
 * id/PDAs from `aggregator/program/src/constants.rs` and the devnet RFQ domain.
 */
export const NETWORK_CONFIGS: Record<Network, NetworkConfig> = {
   mainnet: {
      network: 'mainnet',
      rpcCluster: 'mainnet',
      defaultRpcUrl: 'https://api.mainnet-beta.solana.com',
      aggregatorProgramId: AGGREGATOR_PROGRAM_ID,
      configPda: CONFIG_PDA,
      configPdaBump: CONFIG_PDA_BUMP,
      mmListPda: MM_LIST_PDA,
      mmListBump: MM_LIST_BUMP,
      rfqNetworkDomain: RFQ_NETWORK_MAINNET,
   },
   devnet: {
      network: 'devnet',
      rpcCluster: 'devnet',
      defaultRpcUrl: 'https://api.devnet.solana.com',
      aggregatorProgramId: AGGREGATOR_PROGRAM_ID,
      configPda: CONFIG_PDA,
      configPdaBump: CONFIG_PDA_BUMP,
      mmListPda: MM_LIST_PDA,
      mmListBump: MM_LIST_BUMP,
      rfqNetworkDomain: RFQ_NETWORK_DEVNET,
   },
   staging: {
      network: 'staging',
      rpcCluster: 'devnet',
      defaultRpcUrl: 'https://api.devnet.solana.com',
      aggregatorProgramId: STAGING_AGGREGATOR_PROGRAM_ID,
      configPda: STAGING_CONFIG_PDA,
      configPdaBump: STAGING_CONFIG_PDA_BUMP,
      mmListPda: STAGING_MM_LIST_PDA,
      mmListBump: STAGING_MM_LIST_BUMP,
      rfqNetworkDomain: RFQ_NETWORK_DEVNET,
   },
};

const envNetwork =
   'process' in globalThis
      ? (globalThis as { process?: { env?: Record<string, string | undefined> } }).process?.env
           ?.SPAMM_NETWORK
      : undefined;

let activeNetwork: Network = parseNetwork(envNetwork, DEFAULT_NETWORK);

export function getActiveNetwork(): Network {
   return activeNetwork;
}

export function setActiveNetwork(network: Network): NetworkConfig {
   activeNetwork = network;
   return NETWORK_CONFIGS[network];
}

export function getAggregatorProgramId(network: Network = activeNetwork): Address {
   return NETWORK_CONFIGS[network].aggregatorProgramId;
}

export function resolveAggregatorProgramId(
   networkOrProgramId?: NetworkOrProgramId,
): Address {
   if (networkOrProgramId === undefined) {
      return getAggregatorProgramId();
   }
   switch (networkOrProgramId) {
      case 'mainnet':
         return NETWORK_CONFIGS.mainnet.aggregatorProgramId;
      case 'devnet':
         return NETWORK_CONFIGS.devnet.aggregatorProgramId;
      case 'staging':
         return NETWORK_CONFIGS.staging.aggregatorProgramId;
      default:
         return networkOrProgramId;
   }
}

export function getNetworkConfig(network: Network = activeNetwork): NetworkConfig {
   return NETWORK_CONFIGS[network];
}

export function getDefaultRpcUrl(network: Network = activeNetwork): string {
   return NETWORK_CONFIGS[network].defaultRpcUrl;
}

/** RFQ signed-message domain baked into the program build for `network`. */
export function getRfqNetworkDomain(network: Network = activeNetwork): number {
   return NETWORK_CONFIGS[network].rfqNetworkDomain;
}

/** Normalizes an env/CLI string (`mainnet-beta`, `DEVNET`, …) to a {@link Network}. */
export function parseNetwork(raw: string | undefined, fallback: Network = DEFAULT_NETWORK): Network {
   const value = raw?.trim().toLowerCase();
   if (value === 'mainnet' || value === 'mainnet-beta') {
      return 'mainnet';
   }
   if (value === 'staging') {
      return 'staging';
   }
   if (value === 'devnet') {
      return 'devnet';
   }
   return fallback;
}