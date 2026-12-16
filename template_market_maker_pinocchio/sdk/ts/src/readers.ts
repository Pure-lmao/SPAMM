import type { Address } from '@solana/kit';
import type { Rpc } from '@solana/rpc-spec';
import type { SolanaRpcApi } from '@solana/rpc-api';

import {
   decodeEventStateData,
   decodeMmAccountConfig,
   decodeMmEncumbranceAccountData,
   decodeMmMarketDataAccountData,
   decodeNettingAccountData,
   getActiveBookLegsData,
   getActiveBookRowsData,
   getEventStatePda,
   getMmEncumbrancePda,
   getMmMarketDataPda,
   getNettingPda,
   getProofSessionData,
   readAccountDataRaw,
} from 'spamm-aggregator-sdk';

import {
   PINOCCHIO_TEMPLATE_MM_CONFIG_PDA,
   PINOCCHIO_TEMPLATE_MM_PROGRAM_ID,
} from './constants.js';
import { collateralAta, liabilityAta } from './instructions.js';
import type {
   ActiveBookLegsAccountData,
   ActiveBookRowsAccountData,
   EventId,
   EventStateData,
   MarketId,
   MMConfigAccountData,
   MmEncumbranceAccountData,
   MmMarketDataAccountData,
   NettingAccountData,
   ProofSessionAccountData,
} from './types.js';

const PROGRAM = PINOCCHIO_TEMPLATE_MM_PROGRAM_ID;

async function read(rpc: Rpc<SolanaRpcApi>, address: Address, label: string): Promise<Uint8Array> {
   const raw = await readAccountDataRaw(rpc, address);
   if (raw === null) {
      throw new Error(`${label} not found: ${address}`);
   }
   return raw;
}

export async function readConfig(rpc: Rpc<SolanaRpcApi>): Promise<MMConfigAccountData> {
   return decodeMmAccountConfig(await read(rpc, PINOCCHIO_TEMPLATE_MM_CONFIG_PDA, 'config'));
}

export async function readEventState(rpc: Rpc<SolanaRpcApi>, eventId: EventId): Promise<EventStateData> {
   const [pda] = await getEventStatePda(PROGRAM, eventId);
   return decodeEventStateData(await read(rpc, pda, 'event state'));
}

export async function readMarket(rpc: Rpc<SolanaRpcApi>, marketId: MarketId): Promise<MmMarketDataAccountData> {
   const [pda] = await getMmMarketDataPda(PROGRAM, marketId);
   return decodeMmMarketDataAccountData(await read(rpc, pda, 'market'));
}

export async function readEncumbrance(rpc: Rpc<SolanaRpcApi>, mint: Address): Promise<MmEncumbranceAccountData> {
   const [pda] = await getMmEncumbrancePda(PROGRAM, mint);
   return decodeMmEncumbranceAccountData(await read(rpc, pda, 'encumbrance'));
}

export async function readNetting(
   rpc: Rpc<SolanaRpcApi>,
   eventId: EventId,
   period: number,
   operator: Address,
   mint: Address,
): Promise<NettingAccountData> {
   const [pda] = await getNettingPda(PROGRAM, eventId, period, operator, mint);
   return decodeNettingAccountData(await read(rpc, pda, 'netting'));
}

export async function readActiveBookRows(
   rpc: Rpc<SolanaRpcApi>,
   mint: Address,
): Promise<ActiveBookRowsAccountData | null> {
   return getActiveBookRowsData(rpc, PROGRAM, mint);
}

export async function readActiveBookLegs(
   rpc: Rpc<SolanaRpcApi>,
   mint: Address,
   legPoolLen?: number,
): Promise<ActiveBookLegsAccountData | null> {
   return getActiveBookLegsData(rpc, PROGRAM, mint, legPoolLen);
}

export async function readProofSession(
   rpc: Rpc<SolanaRpcApi>,
   mint: Address,
): Promise<ProofSessionAccountData | null> {
   return getProofSessionData(rpc, PROGRAM, mint);
}

export async function readTokenBalance(rpc: Rpc<SolanaRpcApi>, ata: Address): Promise<bigint> {
   const balance = await rpc.getTokenAccountBalance(ata).send();
   return BigInt(balance.value.amount);
}

export async function readCollateralBalance(rpc: Rpc<SolanaRpcApi>, mint: Address): Promise<bigint> {
   return readTokenBalance(rpc, await collateralAta(mint));
}

export async function readLiabilityBalance(rpc: Rpc<SolanaRpcApi>, mint: Address): Promise<bigint> {
   return readTokenBalance(rpc, await liabilityAta(mint));
}

export async function encumbranceAddress(mint: Address): Promise<Address> {
   const [pda] = await getMmEncumbrancePda(PROGRAM, mint);
   return pda;
}
