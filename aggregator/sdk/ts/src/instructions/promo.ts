import {
   type Address,
   type Instruction
} from '@solana/kit';
import {
   SPL_ASSOCIATED_TOKEN_PROGRAM_ID,
   SPL_TOKEN_PROGRAM_ID,
   SYSVAR_RENT_ID,
   SYSTEM_PROGRAM_ID,
   CLOCK_ID,
} from '../constants.js';
import { getAggregatorProgramId } from '../network.js';
import {
   getAta,
   getBoostPda,
   getFreebetIssuerPda,
   getFreebetPda,
} from '../helpers/index.js';
import {
   type IssueBoostIxData,
   type IssueFreebetIxData,
} from '../types.js';
import {
   validateIssueBoostIxData,
   validateIssueFreebetIxData,
   validatePositiveU64,
   validateU32Number,
} from '../validate.js';

import {
   encodeAggregatorInstructionData,
   ro,
   rw,
   ws,
} from './shared.js';


export async function getInitFreebetIssuerIx(
   auth: Address,
): Promise<Instruction> {
   const [issuerPda] = await getFreebetIssuerPda(auth);
   return {
      programAddress: getAggregatorProgramId(),
      accounts: [
         ws(auth),
         rw(issuerPda),
         ro(SYSVAR_RENT_ID),
         ro(SYSTEM_PROGRAM_ID),
      ],
      data: encodeAggregatorInstructionData({ kind: 'initFreebetIssuer' }),
   };
}

/**
 * **`remove_freebet_issuer`** — close the issuer PDA when `open_count` is 0.
 *
 * **Rust:** `promo_issuer::process_remove` (`REMOVE_FREEBET_ISSUER_IX_DISCRIMINATOR` = 161). No payload.
 * Close every issuer ATA with {@link getClosePromoIssuerAtaIx} first.
 */
export async function getRemoveFreebetIssuerIx(
   auth: Address,
): Promise<Instruction> {
   const [issuerPda] = await getFreebetIssuerPda(auth);
   return {
      programAddress: getAggregatorProgramId(),
      accounts: [ws(auth), rw(issuerPda), ro(SYSTEM_PROGRAM_ID)],
      data: encodeAggregatorInstructionData({ kind: 'removeFreebetIssuer' }),
   };
}

/**
 * **`create_promo_issuer_ata`** — create the issuer ATA for one mint.
 *
 * **Rust:** `promo_issuer::process_create_ata` (`CREATE_PROMO_ISSUER_ATA_IX_DISCRIMINATOR` = 163). No payload.
 */
export async function getCreatePromoIssuerAtaIx(
   auth: Address,
   mint: Address,
): Promise<Instruction> {
   const [issuerPda] = await getFreebetIssuerPda(auth);
   const issuerAta = await getAta(issuerPda, mint, SPL_TOKEN_PROGRAM_ID, SPL_ASSOCIATED_TOKEN_PROGRAM_ID);
   return {
      programAddress: getAggregatorProgramId(),
      accounts: [
         ws(auth),
         ro(issuerPda),
         rw(issuerAta),
         ro(mint),
         ro(SPL_TOKEN_PROGRAM_ID),
         ro(SPL_ASSOCIATED_TOKEN_PROGRAM_ID),
         ro(SYSTEM_PROGRAM_ID),
      ],
      data: encodeAggregatorInstructionData({ kind: 'createPromoIssuerAta' }),
   };
}

/**
 * **`close_promo_issuer_ata`** — drain and close one issuer ATA.
 *
 * **Rust:** `promo_issuer::process_close_ata` (`CLOSE_PROMO_ISSUER_ATA_IX_DISCRIMINATOR` = 164).
 * Accounts: auth, issuer PDA, issuer ATA, dest ATA, mint, token program.
 */
export async function getClosePromoIssuerAtaIx(
   auth: Address,
   mint: Address,
): Promise<Instruction> {
   const [issuerPda] = await getFreebetIssuerPda(auth);
   const issuerAta = await getAta(issuerPda, mint, SPL_TOKEN_PROGRAM_ID, SPL_ASSOCIATED_TOKEN_PROGRAM_ID);
   const destAta = await getAta(auth, mint, SPL_TOKEN_PROGRAM_ID, SPL_ASSOCIATED_TOKEN_PROGRAM_ID);
   return {
      programAddress: getAggregatorProgramId(),
      accounts: [
         ws(auth),
         ro(issuerPda),
         rw(issuerAta),
         rw(destAta),
         ro(mint),
         ro(SPL_TOKEN_PROGRAM_ID),
      ],
      data: encodeAggregatorInstructionData({ kind: 'closePromoIssuerAta' }),
   };
}

/**
 * **`withdraw_freebet_funds`** — transfer `amount` from issuer ATA to auth ATA (PDA signer).
 */
export async function getWithdrawFreebetFundsIx(
   auth: Address,
   mint: Address,
   amount: bigint,
): Promise<Instruction> {
   validatePositiveU64(amount, 'amount');
   const [issuerPda] = await getFreebetIssuerPda(auth);
   const issuerAta = await getAta(issuerPda, mint, SPL_TOKEN_PROGRAM_ID, SPL_ASSOCIATED_TOKEN_PROGRAM_ID);
   const destAta = await getAta(auth, mint, SPL_TOKEN_PROGRAM_ID, SPL_ASSOCIATED_TOKEN_PROGRAM_ID);
   return {
      programAddress: getAggregatorProgramId(),
      accounts: [
         ws(auth),
         ro(issuerPda),
         rw(issuerAta),
         rw(destAta),
         ro(mint),
         ro(SPL_TOKEN_PROGRAM_ID),
      ],
      data: encodeAggregatorInstructionData({ kind: 'withdrawFreebetFunds', amount }),
   };
}

/**
 * **`issue_freebet`** — create a freebet PDA for `user` (not a signer). Increments issuer `open_count`.
 */
export async function getIssueFreebetIx(
   auth: Address,
   user: Address,
   data: IssueFreebetIxData,
   mint: Address,
): Promise<Instruction> {
   validateIssueFreebetIxData(data);
   const [issuerPda] = await getFreebetIssuerPda(auth);
   const [freebetPda] = await getFreebetPda(auth, mint, data.freebetId);
   return {
      programAddress: getAggregatorProgramId(),
      accounts: [
         ws(auth),
         rw(issuerPda),
         ro(user),
         rw(freebetPda),
         ro(mint),
         ro(SYSVAR_RENT_ID),
         ro(SYSTEM_PROGRAM_ID),
         ro(CLOCK_ID),
      ],
      data: encodeAggregatorInstructionData({ kind: 'issueFreebet', data }),
   };
}

/**
 * **`revoke_freebet`** — close an Available freebet PDA; rent to auth.
 */
export async function getRevokeFreebetIx(
   auth: Address,
   mint: Address,
   freebetId: number,
): Promise<Instruction> {
   validateU32Number(freebetId, 'freebetId');
   if (freebetId === 0) {
      throw new RangeError('freebetId 0 is reserved');
   }
   const [issuerPda] = await getFreebetIssuerPda(auth);
   const [freebetPda] = await getFreebetPda(auth, mint, freebetId);
   return {
      programAddress: getAggregatorProgramId(),
      accounts: [ws(auth), rw(issuerPda), rw(freebetPda)],
      data: encodeAggregatorInstructionData({ kind: 'revokeFreebet', freebetId }),
   };
}

/**
 * **`issue_boost`** — create a boost PDA for `user`. Increments issuer `open_count`.
 */
export async function getIssueBoostIx(
   auth: Address,
   user: Address,
   data: IssueBoostIxData,
   mint: Address,
): Promise<Instruction> {
   validateIssueBoostIxData(data);
   const [issuerPda] = await getFreebetIssuerPda(auth);
   const [boostPda] = await getBoostPda(auth, mint, data.boostId);
   return {
      programAddress: getAggregatorProgramId(),
      accounts: [
         ws(auth),
         rw(issuerPda),
         ro(user),
         rw(boostPda),
         ro(mint),
         ro(SYSVAR_RENT_ID),
         ro(SYSTEM_PROGRAM_ID),
         ro(CLOCK_ID),
      ],
      data: encodeAggregatorInstructionData({ kind: 'issueBoost', data }),
   };
}

/**
 * **`revoke_boost`** — close an Available boost PDA; rent to auth.
 */
export async function getRevokeBoostIx(
   auth: Address,
   mint: Address,
   boostId: number,
): Promise<Instruction> {
   validateU32Number(boostId, 'boostId');
   if (boostId === 0) {
      throw new RangeError('boostId 0 is reserved');
   }
   const [issuerPda] = await getFreebetIssuerPda(auth);
   const [boostPda] = await getBoostPda(auth, mint, boostId);
   return {
      programAddress: getAggregatorProgramId(),
      accounts: [ws(auth), rw(issuerPda), rw(boostPda)],
      data: encodeAggregatorInstructionData({ kind: 'revokeBoost', boostId }),
   };
}
