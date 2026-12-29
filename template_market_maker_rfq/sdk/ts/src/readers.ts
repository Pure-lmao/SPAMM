import type { Address } from '@solana/kit';
import type { Rpc } from '@solana/rpc-spec';
import type { SolanaRpcApi } from '@solana/rpc-api';

import {
   decodeMmAccountConfig,
   decodeMmEncumbranceAccountData,
   decodeNettingAccountData,
   getActiveBookLegsData,
   getActiveBookRowsData,
   getMmEncumbrancePda,
   getMmInfoData,
   getNettingPda,
   getProofSessionData,
   readAccountDataRaw,
} from 'spamm-aggregator-sdk';

import { collateralAta, configPda, liabilityAta } from './instructions';
import type {
   ActiveBookLegsAccountData,
   ActiveBookRowsAccountData,
   EventId,
   MMConfigAccountData,
   MmEncumbranceAccountData,
   MmInfoAccountData,
   NettingAccountData,
   ProofSessionAccountData,
} from './types';

async function read(
   rpc: Rpc<SolanaRpcApi>,
   address: Address,
   label: string,
): Promise<Uint8Array> {
   const raw = await readAccountDataRaw(rpc, address);
   if (raw === null) {
      throw new Error(`${label} not found: ${address}`);
   }
   return raw;
}

export async function readConfig(
   rpc: Rpc<SolanaRpcApi>,
   mmProgram: Address,
): Promise<MMConfigAccountData> {
   return decodeMmAccountConfig(await read(rpc, await configPda(mmProgram), 'config'));
}

export async function readMmInfo(
   rpc: Rpc<SolanaRpcApi>,
   mmProgram: Address,
): Promise<MmInfoAccountData> {
   return getMmInfoData(rpc, { mmProgram });
}

export async function readEncumbrance(
   rpc: Rpc<SolanaRpcApi>,
   mmProgram: Address,
   mint: Address,
): Promise<MmEncumbranceAccountData> {
   const [pda] = await getMmEncumbrancePda(mmProgram, mint);
   return decodeMmEncumbranceAccountData(await read(rpc, pda, 'encumbrance'));
}

export async function readNetting(
   rpc: Rpc<SolanaRpcApi>,
   mmProgram: Address,
   eventId: EventId,
   period: number,
   operator: Address,
   mint: Address,
): Promise<NettingAccountData> {
   const [pda] = await getNettingPda(
      mmProgram,
      eventId,
      period,
      operator,
      mint,
   );
   return decodeNettingAccountData(await read(rpc, pda, 'netting'));
}

export async function readActiveBookRows(
   rpc: Rpc<SolanaRpcApi>,
   mmProgram: Address,
   mint: Address,
): Promise<ActiveBookRowsAccountData | null> {
   return getActiveBookRowsData(rpc, mmProgram, mint);
}

export async function readActiveBookLegs(
   rpc: Rpc<SolanaRpcApi>,
   mmProgram: Address,
   mint: Address,
   legPoolLen?: number,
): Promise<ActiveBookLegsAccountData | null> {
   return getActiveBookLegsData(
      rpc,
      mmProgram,
      mint,
      legPoolLen,
   );
}

export async function readProofSession(
   rpc: Rpc<SolanaRpcApi>,
   mmProgram: Address,
   mint: Address,
): Promise<ProofSessionAccountData | null> {
   return getProofSessionData(rpc, mmProgram, mint);
}

export async function readTokenBalance(rpc: Rpc<SolanaRpcApi>, ata: Address): Promise<bigint> {
   const balance = await rpc.getTokenAccountBalance(ata).send();
   return BigInt(balance.value.amount);
}

export async function readCollateralBalance(
   rpc: Rpc<SolanaRpcApi>,
   mmProgram: Address,
   mint: Address,
): Promise<bigint> {
   return readTokenBalance(rpc, await collateralAta(mmProgram, mint));
}

export async function readLiabilityBalance(
   rpc: Rpc<SolanaRpcApi>,
   mmProgram: Address,
   mint: Address,
): Promise<bigint> {
   return readTokenBalance(rpc, await liabilityAta(mmProgram, mint));
}

export async function encumbranceAddress(mmProgram: Address, mint: Address): Promise<Address> {
   const [pda] = await getMmEncumbrancePda(mmProgram, mint);
   return pda;
}
