import type { Address } from '@solana/kit';
import type { Instruction } from '@solana/instructions';

import {
   getAddLineToNettingAccountIx,
   getCloseMmMintVaultIx,
   getCloseNettingAccountIx,
   getCreateNettingAccountIx,
   getDeregisterMmIx,
   getInitMmMintVaultIx,
   getRegisterMmIx,
   getRemoveLineFromNettingAccountIx,
   getWithdrawFromLiabilityAccountIx,
} from 'spamm-aggregator-sdk';

import { PINOCCHIO_TEMPLATE_MM_PROGRAM_ID } from './constants.js';
import type { EventId } from './types.js';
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

export function getCreateNettingIx(eventId: EventId, operator: Address, mint: Address, mmAdmin: Address): Promise<Instruction> {
   return getCreateNettingAccountIx(eventId, operator, mint, mmAdmin, PROGRAM);
}

export function getAddNettingLineIx(
   eventId: EventId,
   operator: Address,
   mint: Address,
   period: number,
   mkt: number,
   admin: Address,
): Promise<Instruction> {
   return getAddLineToNettingAccountIx(eventId, operator, mint, period, mkt, admin, PROGRAM);
}

export function getRemoveNettingLineIx(
   eventId: EventId,
   operator: Address,
   mint: Address,
   period: number,
   mkt: number,
   admin: Address,
): Promise<Instruction> {
   return getRemoveLineFromNettingAccountIx(eventId, operator, mint, period, mkt, admin, PROGRAM);
}

export function getCloseNettingIx(eventId: EventId, operator: Address, mint: Address, mmAdmin: Address): Promise<Instruction> {
   return getCloseNettingAccountIx(eventId, operator, mint, mmAdmin, PROGRAM);
}

export function getWithdrawLiabilityIx(amount: bigint, mmAdmin: Address, mint: Address): Promise<Instruction> {
   assertU64(amount, 'amount');
   return getWithdrawFromLiabilityAccountIx(amount, mmAdmin, PROGRAM, mint);
}
