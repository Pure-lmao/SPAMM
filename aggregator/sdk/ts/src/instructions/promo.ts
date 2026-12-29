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
} from '../constants';
import { resolveAggregatorProgramId, type NetworkOrProgramId } from '../network';
import {
   getAta,
   getBoostPda,
   getFreebetIssuerPda,
   getFreebetPda,
} from '../helpers/index';
import {
   type IssueBoostIxData,
   type IssueFreebetIxData,
} from '../types';
import {
   validateIssueBoostIxData,
   validateIssueFreebetIxData,
   validatePositiveU64,
   validateU32Number,
} from '../validate';

import {
   encodeAggregatorInstructionData,
   ro,
   rs,
   rw,
   ws,
} from './shared';


export async function getInitFreebetIssuerIx(
   auth: Address,
   networkOrProgramId?: NetworkOrProgramId,
): Promise<Instruction> {
   const programAddress = resolveAggregatorProgramId(networkOrProgramId);
   const [issuerPda] = await getFreebetIssuerPda(auth, programAddress);
   return {
      programAddress,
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
   networkOrProgramId?: NetworkOrProgramId,
): Promise<Instruction> {
   const programAddress = resolveAggregatorProgramId(networkOrProgramId);
   const [issuerPda] = await getFreebetIssuerPda(auth, programAddress);
   return {
      programAddress,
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
   networkOrProgramId?: NetworkOrProgramId,
): Promise<Instruction> {
   const programAddress = resolveAggregatorProgramId(networkOrProgramId);
   const [issuerPda] = await getFreebetIssuerPda(auth, programAddress);
   const issuerAta = await getAta(issuerPda, mint, SPL_TOKEN_PROGRAM_ID, SPL_ASSOCIATED_TOKEN_PROGRAM_ID);
   return {
      programAddress,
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
   networkOrProgramId?: NetworkOrProgramId,
): Promise<Instruction> {
   const programAddress = resolveAggregatorProgramId(networkOrProgramId);
   const [issuerPda] = await getFreebetIssuerPda(auth, programAddress);
   const issuerAta = await getAta(issuerPda, mint, SPL_TOKEN_PROGRAM_ID, SPL_ASSOCIATED_TOKEN_PROGRAM_ID);
   const destAta = await getAta(auth, mint, SPL_TOKEN_PROGRAM_ID, SPL_ASSOCIATED_TOKEN_PROGRAM_ID);
   return {
      programAddress,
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
   networkOrProgramId?: NetworkOrProgramId,
): Promise<Instruction> {
   validatePositiveU64(amount, 'amount');
   const programAddress = resolveAggregatorProgramId(networkOrProgramId);
   const [issuerPda] = await getFreebetIssuerPda(auth, programAddress);
   const issuerAta = await getAta(issuerPda, mint, SPL_TOKEN_PROGRAM_ID, SPL_ASSOCIATED_TOKEN_PROGRAM_ID);
   const destAta = await getAta(auth, mint, SPL_TOKEN_PROGRAM_ID, SPL_ASSOCIATED_TOKEN_PROGRAM_ID);
   return {
      programAddress,
      accounts: [
         rs(auth),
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
   networkOrProgramId?: NetworkOrProgramId,
): Promise<Instruction> {
   validateIssueFreebetIxData(data);
   const programAddress = resolveAggregatorProgramId(networkOrProgramId);
   const [issuerPda] = await getFreebetIssuerPda(auth, programAddress);
   const [freebetPda] = await getFreebetPda(auth, mint, data.freebetId, programAddress);
   return {
      programAddress,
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
   networkOrProgramId?: NetworkOrProgramId,
): Promise<Instruction> {
   validateU32Number(freebetId, 'freebetId');
   if (freebetId === 0) {
      throw new RangeError('freebetId 0 is reserved');
   }
   const programAddress = resolveAggregatorProgramId(networkOrProgramId);
   const [issuerPda] = await getFreebetIssuerPda(auth, programAddress);
   const [freebetPda] = await getFreebetPda(auth, mint, freebetId, programAddress);
   return {
      programAddress,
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
   networkOrProgramId?: NetworkOrProgramId,
): Promise<Instruction> {
   validateIssueBoostIxData(data);
   const programAddress = resolveAggregatorProgramId(networkOrProgramId);
   const [issuerPda] = await getFreebetIssuerPda(auth, programAddress);
   const [boostPda] = await getBoostPda(auth, mint, data.boostId, programAddress);
   return {
      programAddress,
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
   networkOrProgramId?: NetworkOrProgramId,
): Promise<Instruction> {
   validateU32Number(boostId, 'boostId');
   if (boostId === 0) {
      throw new RangeError('boostId 0 is reserved');
   }
   const programAddress = resolveAggregatorProgramId(networkOrProgramId);
   const [issuerPda] = await getFreebetIssuerPda(auth, programAddress);
   const [boostPda] = await getBoostPda(auth, mint, boostId, programAddress);
   return {
      programAddress,
      accounts: [ws(auth), rw(issuerPda), rw(boostPda), ro(mint)],
      data: encodeAggregatorInstructionData({ kind: 'revokeBoost', boostId }),
   };
}
