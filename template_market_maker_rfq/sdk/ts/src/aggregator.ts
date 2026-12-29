import type { Address } from '@solana/kit';
import type { Instruction } from '@solana/instructions';

import {
   getAbortDeltaStageIx as aggGetAbortDeltaStageIx,
   getAbortProofSessionIx as aggGetAbortProofSessionIx,
   getApplyLogDeltaIx as aggGetApplyLogDeltaIx,
   getCacheLastIslandIx as aggGetCacheLastIslandIx,
   getCarryCleanIslandsIx as aggGetCarryCleanIslandsIx,
   getCloseActiveBookIx as aggGetCloseActiveBookIx,
   getCloseMmMintVaultIx,
   getCloseNettingAccountIx,
   getCloseProofSessionIx as aggGetCloseProofSessionIx,
   getCommitStagedDeltasIx as aggGetCommitStagedDeltasIx,
   getCompactActiveBookIx as aggGetCompactActiveBookIx,
   getCreateNettingAccountIx,
   getDeregisterMmIx,
   getFinalizeProofSessionIx as aggGetFinalizeProofSessionIx,
   getGrowActiveBookIx as aggGetGrowActiveBookIx,
   getGrowMode1LogBufIx as aggGetGrowMode1LogBufIx,
   getGrowProofSessionIx as aggGetGrowProofSessionIx,
   getInitMmMintVaultIx,
   getMigrateBetMode0ToMode1Ix as aggGetMigrateBetMode0ToMode1Ix,
   getMigrateBetMode1ToMode0Ix as aggGetMigrateBetMode1ToMode0Ix,
   getMigrateParlayMode0ToMode1Ix as aggGetMigrateParlayMode0ToMode1Ix,
   getMigrateParlayMode1ToMode0Ix as aggGetMigrateParlayMode1ToMode0Ix,
   getRegisterMmIx,
   getSetNettingRouteFreezeIx as aggGetSetNettingRouteFreezeIx,
   getSetVaultPortfolioModeIx as aggGetSetVaultPortfolioModeIx,
   getSnapshotPortfolioIx as aggGetSnapshotPortfolioIx,
   getStageLogDeltaIx as aggGetStageLogDeltaIx,
   getStartIslandIx as aggGetStartIslandIx,
   getStartProofSessionIx as aggGetStartProofSessionIx,
   getStepVerifyTreeIx as aggGetStepVerifyTreeIx,
   getWithdrawFromLiabilityAccountIx,
} from 'spamm-aggregator-sdk';

import type {
   CarryCleanIslandsIxData,
   DeltaOp,
   EventId,
   GrowActiveBookIxData,
   NettingKind,
   StartIslandIxData,
   TreeOp,
} from './types';
import { assertU64 } from './validate';

export function getRegisterIx(mmProgram: Address, mmAdmin: Address): Promise<Instruction> {
   return getRegisterMmIx(mmAdmin, mmProgram);
}

export function getInitMintVaultIx(
   mmProgram: Address,
   mmAdmin: Address,
   mint: Address,
): Promise<Instruction> {
   return getInitMmMintVaultIx(mmAdmin, mmProgram, mint);
}

export function getCloseMintVaultIx(
   mmProgram: Address,
   authority: Address,
   mmAdmin: Address,
   mint: Address,
): Promise<Instruction> {
   return getCloseMmMintVaultIx(
      authority,
      mmAdmin,
      mmProgram,
      mint,
   );
}

export function getDeregisterIx(
   mmProgram: Address,
   aggregatorAdmin: Address,
   mmAdmin: Address,
   signer: 'aggregator' | 'mm' = 'aggregator',
): Promise<Instruction> {
   return getDeregisterMmIx(
      aggregatorAdmin,
      mmAdmin,
      mmProgram,
      signer,
   );
}

export function getCreateNettingIx(
   mmProgram: Address,
   eventId: EventId,
   period: number,
   operator: Address,
   mint: Address,
   nettingKind: NettingKind,
   mmAdmin: Address,
): Promise<Instruction> {
   return getCreateNettingAccountIx(
      eventId,
      period,
      operator,
      mint,
      nettingKind,
      mmAdmin,
      mmProgram,
   );
}

export function getCloseNettingIx(
   mmProgram: Address,
   eventId: EventId,
   period: number,
   operator: Address,
   mint: Address,
   mmAdmin: Address,
): Promise<Instruction> {
   return getCloseNettingAccountIx(
      eventId,
      period,
      operator,
      mint,
      mmAdmin,
      mmProgram,
   );
}

export function getSetNettingRouteFreezeIx(
   mmProgram: Address,
   eventId: EventId,
   period: number,
   operator: Address,
   mint: Address,
   frozen: boolean,
   authority: Address,
): Promise<Instruction> {
   return aggGetSetNettingRouteFreezeIx(
      eventId,
      period,
      operator,
      mint,
      frozen,
      authority,
      mmProgram,
   );
}

export function getMigrateBetMode0ToMode1Ix(params: {
   mmProgram: Address;
   authority: Address;
   ticketAccount: Address;
   cashoutEscrowPda: Address;
   nettingPda: Address;
   mint: Address;
   fillerIndex: number;
}): Promise<Instruction> {
   return aggGetMigrateBetMode0ToMode1Ix(params);
}

export function getMigrateBetMode1ToMode0Ix(params: {
   mmProgram: Address;
   authority: Address;
   ticketAccount: Address;
   cashoutEscrowPda: Address;
   nettingPda: Address;
   mint: Address;
   fillerIndex: number;
}): Promise<Instruction> {
   return aggGetMigrateBetMode1ToMode0Ix(params);
}

export function getMigrateParlayMode0ToMode1Ix(params: {
   mmProgram: Address;
   authority: Address;
   ticketAccount: Address;
   cashoutEscrowPda: Address;
   nettingPda: Address;
   mint: Address;
}): Promise<Instruction> {
   return aggGetMigrateParlayMode0ToMode1Ix(params);
}

export function getMigrateParlayMode1ToMode0Ix(params: {
   mmProgram: Address;
   authority: Address;
   ticketAccount: Address;
   cashoutEscrowPda: Address;
   nettingPda: Address;
   mint: Address;
}): Promise<Instruction> {
   return aggGetMigrateParlayMode1ToMode0Ix(params);
}

export function getSetVaultPortfolioModeIx(
   mmProgram: Address,
   mmAdmin: Address,
   mint: Address,
   portfolioMode: 0 | 1 | 2,
): Promise<Instruction> {
   return aggGetSetVaultPortfolioModeIx(
      mmAdmin,
      mmProgram,
      mint,
      portfolioMode,
   );
}

export function getGrowMode1LogBufIx(
   mmProgram: Address,
   payer: Address,
   mint: Address,
   addBytes: number,
): Promise<Instruction> {
   return aggGetGrowMode1LogBufIx(
      payer,
      mmProgram,
      mint,
      addBytes,
   );
}

export function getGrowActiveBookIx(
   mmProgram: Address,
   payer: Address,
   mint: Address,
   data: GrowActiveBookIxData,
): Promise<Instruction> {
   return aggGetGrowActiveBookIx(
      payer,
      mmProgram,
      mint,
      data,
   );
}

export function getCompactActiveBookIx(
   mmProgram: Address,
   authority: Address,
   rentRecipient: Address,
   mint: Address,
   maxRows?: number,
   maxLegs?: number,
): Promise<Instruction> {
   return aggGetCompactActiveBookIx(
      authority,
      rentRecipient,
      mmProgram,
      mint,
      maxRows,
      maxLegs,
   );
}

export function getCloseActiveBookIx(
   mmProgram: Address,
   authority: Address,
   rentRecipient: Address,
   mint: Address,
): Promise<Instruction> {
   return aggGetCloseActiveBookIx(
      authority,
      rentRecipient,
      mmProgram,
      mint,
   );
}

export function getSnapshotPortfolioIx(
   mmProgram: Address,
   authority: Address,
   mint: Address,
): Promise<Instruction> {
   return aggGetSnapshotPortfolioIx(authority, mmProgram, mint);
}

export function getApplyLogDeltaIx(
   mmProgram: Address,
   authority: Address,
   mint: Address,
   ops: readonly DeltaOp[],
): Promise<Instruction> {
   return aggGetApplyLogDeltaIx(
      authority,
      mmProgram,
      mint,
      ops,
   );
}

export function getStageLogDeltaIx(
   mmProgram: Address,
   payer: Address,
   mint: Address,
   ops: readonly DeltaOp[],
): Promise<Instruction> {
   return aggGetStageLogDeltaIx(
      payer,
      mmProgram,
      mint,
      ops,
   );
}

export function getCommitStagedDeltasIx(
   mmProgram: Address,
   authority: Address,
   payer: Address,
   mint: Address,
   maxOps?: number,
): Promise<Instruction> {
   return aggGetCommitStagedDeltasIx(
      authority,
      payer,
      mmProgram,
      mint,
      maxOps,
   );
}

export function getAbortDeltaStageIx(
   mmProgram: Address,
   authority: Address,
   payer: Address,
   mint: Address,
): Promise<Instruction> {
   return aggGetAbortDeltaStageIx(
      authority,
      payer,
      mmProgram,
      mint,
   );
}

export function getStartProofSessionIx(
   mmProgram: Address,
   payer: Address,
   mint: Address,
): Promise<Instruction> {
   return aggGetStartProofSessionIx(payer, mmProgram, mint);
}

export function getGrowProofSessionIx(
   mmProgram: Address,
   payer: Address,
   mint: Address,
   addBytes: number,
): Promise<Instruction> {
   return aggGetGrowProofSessionIx(
      payer,
      mmProgram,
      mint,
      addBytes,
   );
}

export function getCloseProofSessionIx(
   mmProgram: Address,
   authority: Address,
   rentRecipient: Address,
   mint: Address,
): Promise<Instruction> {
   return aggGetCloseProofSessionIx(
      authority,
      rentRecipient,
      mmProgram,
      mint,
   );
}

export function getStartIslandIx(
   mmProgram: Address,
   authority: Address,
   mint: Address,
   data: StartIslandIxData,
): Promise<Instruction> {
   return aggGetStartIslandIx(
      authority,
      mmProgram,
      mint,
      data,
   );
}

export function getStepVerifyTreeIx(
   mmProgram: Address,
   authority: Address,
   mint: Address,
   ops: readonly TreeOp[],
): Promise<Instruction> {
   return aggGetStepVerifyTreeIx(
      authority,
      mmProgram,
      mint,
      ops,
   );
}

export function getCarryCleanIslandsIx(
   mmProgram: Address,
   authority: Address,
   mint: Address,
   data: CarryCleanIslandsIxData,
): Promise<Instruction> {
   return aggGetCarryCleanIslandsIx(
      authority,
      mmProgram,
      mint,
      data,
   );
}

export function getCacheLastIslandIx(
   mmProgram: Address,
   authority: Address,
   mint: Address,
   slot?: number,
): Promise<Instruction> {
   return aggGetCacheLastIslandIx(
      authority,
      mmProgram,
      mint,
      slot,
   );
}

export function getFinalizeProofSessionIx(
   mmProgram: Address,
   authority: Address,
   payer: Address,
   mint: Address,
   maxRows?: number,
): Promise<Instruction> {
   return aggGetFinalizeProofSessionIx(
      authority,
      payer,
      mmProgram,
      mint,
      maxRows,
   );
}

export function getAbortProofSessionIx(
   mmProgram: Address,
   authority: Address,
   payer: Address,
   mint: Address,
): Promise<Instruction> {
   return aggGetAbortProofSessionIx(
      authority,
      payer,
      mmProgram,
      mint,
   );
}

export function getWithdrawLiabilityIx(
   mmProgram: Address,
   amount: bigint,
   mmAdmin: Address,
   mint: Address,
): Promise<Instruction> {
   assertU64(amount, 'amount');
   return getWithdrawFromLiabilityAccountIx(
      mmAdmin,
      mmProgram,
      mint,
      amount,
   );
}
