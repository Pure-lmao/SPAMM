import type { Address } from '@solana/kit';
import type { Instruction } from '@solana/instructions';

import {
   getAbortProofSessionIx as aggGetAbortProofSessionIx,
   getApplyLogDeltaIx as aggGetApplyLogDeltaIx,
   getCloseActiveBookIx as aggGetCloseActiveBookIx,
   getCloseMmMintVaultIx,
   getCloseNettingAccountIx,
   getCompactActiveBookIx as aggGetCompactActiveBookIx,
   getCreateNettingAccountIx,
   getDeregisterMmIx,
   getFinalizeProofSessionIx as aggGetFinalizeProofSessionIx,
   getGrowActiveBookIx as aggGetGrowActiveBookIx,
   getInitMmMintVaultIx,
   getRegisterMmIx,
   getSetVaultPortfolioModeIx as aggGetSetVaultPortfolioModeIx,
   getSnapshotPortfolioIx as aggGetSnapshotPortfolioIx,
   getStartIslandIx as aggGetStartIslandIx,
   getStartProofSessionIx as aggGetStartProofSessionIx,
   getStepVerifyTreeIx as aggGetStepVerifyTreeIx,
   getWithdrawFromLiabilityAccountIx,
} from 'spamm-aggregator-sdk';

import { PINOCCHIO_TEMPLATE_MM_PROGRAM_ID } from './constants.js';
import type {
   DeltaOp,
   EventId,
   GrowActiveBookIxData,
   NettingKind,
   StartIslandIxData,
   TreeOp,
} from './types.js';
import { assertU64 } from './validate.js';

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

export function getSetVaultPortfolioModeIx(
   mmAdmin: Address,
   mint: Address,
   portfolioMode: 0 | 1,
): Promise<Instruction> {
   return aggGetSetVaultPortfolioModeIx(mmAdmin, PROGRAM, mint, portfolioMode);
}

export function getGrowActiveBookIx(
   payer: Address,
   mint: Address,
   data: GrowActiveBookIxData,
): Promise<Instruction> {
   return aggGetGrowActiveBookIx(payer, PROGRAM, mint, data);
}

export function getCompactActiveBookIx(authority: Address, mint: Address): Promise<Instruction> {
   return aggGetCompactActiveBookIx(authority, PROGRAM, mint);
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

export function getStartProofSessionIx(payer: Address, mint: Address): Promise<Instruction> {
   return aggGetStartProofSessionIx(payer, PROGRAM, mint);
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

export function getFinalizeProofSessionIx(
   authority: Address,
   payer: Address,
   mint: Address,
): Promise<Instruction> {
   return aggGetFinalizeProofSessionIx(authority, payer, PROGRAM, mint);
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
   return getWithdrawFromLiabilityAccountIx(amount, mmAdmin, PROGRAM, mint);
}
