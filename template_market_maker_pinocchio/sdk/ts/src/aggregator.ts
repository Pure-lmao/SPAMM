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

import { PINOCCHIO_TEMPLATE_MM_PROGRAM_ID } from './constants';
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

const PROGRAM = PINOCCHIO_TEMPLATE_MM_PROGRAM_ID;

/** Aggregator `register_mm` — append this program to `mm_list` (does not open a mint vault). */
export function getRegisterIx(mmAdmin: Address): Promise<Instruction> {
   return getRegisterMmIx(mmAdmin, PROGRAM);
}

/** Aggregator `init_mm_mint_vault` — open encumbrance + liability ATA for one mint (after `create_token_account`). */
export function getInitMintVaultIx(mmAdmin: Address, mint: Address): Promise<Instruction> {
   return getInitMmMintVaultIx(mmAdmin, PROGRAM, mint);
}

/**
 * Aggregator `close_mm_mint_vault`.
 * `authority` is the MM admin or aggregator config authority; rent/dust go to `mmAdmin`.
 */
export function getCloseMintVaultIx(
   authority: Address,
   mmAdmin: Address,
   mint: Address,
): Promise<Instruction> {
   return getCloseMmMintVaultIx(authority, mmAdmin, PROGRAM, mint);
}

/**
 * Aggregator `deregister_mm` — remove from `mm_list` and close `mm_info` (close mint vaults first).
 * @param signer - which account signs (`'aggregator'` default, or `'mm'` for self-deregister)
 */
export function getDeregisterIx(
   aggregatorAdmin: Address,
   mmAdmin: Address,
   signer: 'aggregator' | 'mm' = 'aggregator',
): Promise<Instruction> {
   return getDeregisterMmIx(aggregatorAdmin, mmAdmin, PROGRAM, signer);
}

export function getCreateNettingIx(
   eventId: EventId,
   period: number,
   operator: Address,
   mint: Address,
   nettingKind: NettingKind,
   mmAdmin: Address,
): Promise<Instruction> {
   return getCreateNettingAccountIx(eventId, period, operator, mint, nettingKind, mmAdmin, PROGRAM);
}

export function getCloseNettingIx(
   eventId: EventId,
   period: number,
   operator: Address,
   mint: Address,
   mmAdmin: Address,
): Promise<Instruction> {
   return getCloseNettingAccountIx(eventId, period, operator, mint, mmAdmin, PROGRAM);
}

export function getSetNettingRouteFreezeIx(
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
      PROGRAM,
   );
}

export function getMigrateBetMode0ToMode1Ix(params: {
   authority: Address;
   ticketAccount: Address;
   cashoutEscrowPda: Address;
   nettingPda: Address;
   mint: Address;
   fillerIndex: number;
}): Promise<Instruction> {
   return aggGetMigrateBetMode0ToMode1Ix({ ...params, mmProgram: PROGRAM });
}

export function getMigrateBetMode1ToMode0Ix(params: {
   authority: Address;
   ticketAccount: Address;
   cashoutEscrowPda: Address;
   nettingPda: Address;
   mint: Address;
   fillerIndex: number;
}): Promise<Instruction> {
   return aggGetMigrateBetMode1ToMode0Ix({ ...params, mmProgram: PROGRAM });
}

export function getMigrateParlayMode0ToMode1Ix(params: {
   authority: Address;
   ticketAccount: Address;
   cashoutEscrowPda: Address;
   nettingPda: Address;
   mint: Address;
}): Promise<Instruction> {
   return aggGetMigrateParlayMode0ToMode1Ix({ ...params, mmProgram: PROGRAM });
}

export function getMigrateParlayMode1ToMode0Ix(params: {
   authority: Address;
   ticketAccount: Address;
   cashoutEscrowPda: Address;
   nettingPda: Address;
   mint: Address;
}): Promise<Instruction> {
   return aggGetMigrateParlayMode1ToMode0Ix({ ...params, mmProgram: PROGRAM });
}

export function getSetVaultPortfolioModeIx(
   mmAdmin: Address,
   mint: Address,
   portfolioMode: 0 | 1 | 2,
): Promise<Instruction> {
   return aggGetSetVaultPortfolioModeIx(mmAdmin, PROGRAM, mint, portfolioMode);
}

export function getGrowMode1LogBufIx(
   payer: Address,
   mint: Address,
   addBytes: number,
): Promise<Instruction> {
   return aggGetGrowMode1LogBufIx(payer, PROGRAM, mint, addBytes);
}

export function getGrowActiveBookIx(
   payer: Address,
   mint: Address,
   data: GrowActiveBookIxData,
): Promise<Instruction> {
   return aggGetGrowActiveBookIx(payer, PROGRAM, mint, data);
}

export function getCompactActiveBookIx(
   authority: Address,
   rentRecipient: Address,
   mint: Address,
   maxRows?: number,
   maxLegs?: number,
): Promise<Instruction> {
   return aggGetCompactActiveBookIx(
      authority,
      rentRecipient,
      PROGRAM,
      mint,
      maxRows,
      maxLegs,
   );
}

export function getCloseActiveBookIx(
   authority: Address,
   rentRecipient: Address,
   mint: Address,
): Promise<Instruction> {
   return aggGetCloseActiveBookIx(authority, rentRecipient, PROGRAM, mint);
}

export function getSnapshotPortfolioIx(authority: Address, mint: Address): Promise<Instruction> {
   return aggGetSnapshotPortfolioIx(authority, PROGRAM, mint);
}

export function getApplyLogDeltaIx(
   authority: Address,
   mint: Address,
   ops: readonly DeltaOp[],
): Promise<Instruction> {
   return aggGetApplyLogDeltaIx(authority, PROGRAM, mint, ops);
}

export function getStageLogDeltaIx(
   payer: Address,
   mint: Address,
   ops: readonly DeltaOp[],
): Promise<Instruction> {
   return aggGetStageLogDeltaIx(payer, PROGRAM, mint, ops);
}

export function getCommitStagedDeltasIx(
   authority: Address,
   payer: Address,
   mint: Address,
   maxOps?: number,
): Promise<Instruction> {
   return aggGetCommitStagedDeltasIx(
      authority,
      payer,
      PROGRAM,
      mint,
      maxOps,
   );
}

export function getAbortDeltaStageIx(
   authority: Address,
   payer: Address,
   mint: Address,
): Promise<Instruction> {
   return aggGetAbortDeltaStageIx(authority, payer, PROGRAM, mint);
}

export function getStartProofSessionIx(payer: Address, mint: Address): Promise<Instruction> {
   return aggGetStartProofSessionIx(payer, PROGRAM, mint);
}

export function getGrowProofSessionIx(
   payer: Address,
   mint: Address,
   addBytes: number,
): Promise<Instruction> {
   return aggGetGrowProofSessionIx(payer, PROGRAM, mint, addBytes);
}

export function getCloseProofSessionIx(
   authority: Address,
   rentRecipient: Address,
   mint: Address,
): Promise<Instruction> {
   return aggGetCloseProofSessionIx(authority, rentRecipient, PROGRAM, mint);
}

export function getStartIslandIx(
   authority: Address,
   mint: Address,
   data: StartIslandIxData,
): Promise<Instruction> {
   return aggGetStartIslandIx(authority, PROGRAM, mint, data);
}

export function getStepVerifyTreeIx(
   authority: Address,
   mint: Address,
   ops: readonly TreeOp[],
): Promise<Instruction> {
   return aggGetStepVerifyTreeIx(authority, PROGRAM, mint, ops);
}

export function getCarryCleanIslandsIx(
   authority: Address,
   mint: Address,
   data: CarryCleanIslandsIxData,
): Promise<Instruction> {
   return aggGetCarryCleanIslandsIx(authority, PROGRAM, mint, data);
}

export function getCacheLastIslandIx(
   authority: Address,
   mint: Address,
   slot?: number,
): Promise<Instruction> {
   return aggGetCacheLastIslandIx(authority, PROGRAM, mint, slot);
}

export function getFinalizeProofSessionIx(
   authority: Address,
   payer: Address,
   mint: Address,
   maxRows?: number,
): Promise<Instruction> {
   return aggGetFinalizeProofSessionIx(
      authority,
      payer,
      PROGRAM,
      mint,
      maxRows,
   );
}

export function getAbortProofSessionIx(
   authority: Address,
   payer: Address,
   mint: Address,
): Promise<Instruction> {
   return aggGetAbortProofSessionIx(authority, payer, PROGRAM, mint);
}

export function getWithdrawLiabilityIx(amount: bigint, mmAdmin: Address, mint: Address): Promise<Instruction> {
   assertU64(amount, 'amount');
   return getWithdrawFromLiabilityAccountIx(mmAdmin, PROGRAM, mint, amount);
}
