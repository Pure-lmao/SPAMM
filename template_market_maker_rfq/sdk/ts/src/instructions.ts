import { AccountRole, type Instruction } from '@solana/instructions';
import type { Address } from '@solana/kit';

import {
   getAta,
   getMmConfigPda,
   getMmEncumbrancePda,
   getMmInfoPda,
   MM_FILL_BET_RFQ_IX_DISCRIMINATOR,
   MM_FILL_CASHOUT_PARLAY_RFQ_IX_DISCRIMINATOR,
   MM_FILL_CASHOUT_RFQ_IX_DISCRIMINATOR,
   MM_FILL_PARLAY_RFQ_IX_DISCRIMINATOR,
   SPL_ASSOCIATED_TOKEN_PROGRAM_ID,
   SPL_TOKEN_PROGRAM_ID,
   SYSTEM_PROGRAM_ID,
   SYSVAR_RENT_ID,
} from 'spamm-aggregator-sdk';

import {
   encodeCreateTokenAccountIxData,
   encodeFillRfqIxData,
   encodeInitProgramIxData,
   encodePullLiabilityShortfallIxData,
   encodeSetAllowRfqWithoutPdasIxData,
   encodeSetRfqSignerIxData,
   encodeWithdrawIxData,
} from './codex';
import { assertPositiveU64, assertU64 } from './validate';

const ro = (address: Address) => ({ address, role: AccountRole.READONLY });
const rs = (address: Address) => ({ address, role: AccountRole.READONLY_SIGNER });
const rw = (address: Address) => ({ address, role: AccountRole.WRITABLE });
const ws = (address: Address) => ({ address, role: AccountRole.WRITABLE_SIGNER });
const frontendMeta = (frontend: Address = SYSTEM_PROGRAM_ID) => ro(frontend);

function ix(
   programAddress: Address,
   accounts: Instruction['accounts'],
   data: Uint8Array,
): Instruction {
   return { programAddress, accounts, data };
}

export async function configPda(mmProgram: Address): Promise<Address> {
   const [pda] = await getMmConfigPda(mmProgram);
   return pda;
}

export async function collateralAta(mmProgram: Address, mint: Address): Promise<Address> {
   return getAta(await configPda(mmProgram), mint);
}

export async function liabilityAta(mmProgram: Address, mint: Address): Promise<Address> {
   const [encumbrance] = await getMmEncumbrancePda(mmProgram, mint);
   return getAta(encumbrance, mint);
}

/** Creates the config PDA with `allow_rfq_without_pdas = true`. */
export async function getInitProgramIx(
   mmProgram: Address,
   admin: Address,
   rfqSigner: Address = admin,
): Promise<Instruction> {
   return ix(
      mmProgram,
      [
         ws(admin),
         rw(await configPda(mmProgram)),
         ro(SYSVAR_RENT_ID),
         ro(SYSTEM_PROGRAM_ID),
      ],
      encodeInitProgramIxData(admin, rfqSigner),
   );
}

export async function getSetRfqSignerIx(
   mmProgram: Address,
   admin: Address,
   rfqSigner: Address,
): Promise<Instruction> {
   return ix(
      mmProgram,
      [ws(admin), rw(await configPda(mmProgram)), ro(rfqSigner)],
      encodeSetRfqSignerIxData(),
   );
}

/** Creates the config PDA's collateral ATA for one mint. */
export async function getCreateTokenAccountIx(
   mmProgram: Address,
   admin: Address,
   mint: Address,
): Promise<Instruction> {
   const config = await configPda(mmProgram);
   return ix(
      mmProgram,
      [
         ws(admin),
         ro(config),
         rw(await getAta(config, mint)),
         ro(mint),
         ro(SPL_TOKEN_PROGRAM_ID),
         ro(SPL_ASSOCIATED_TOKEN_PROGRAM_ID),
         ro(SYSTEM_PROGRAM_ID),
      ],
      encodeCreateTokenAccountIxData(),
   );
}

export async function getSetAllowRfqWithoutPdasIx(
   mmProgram: Address,
   admin: Address,
   allowRfqWithoutPdas: boolean,
): Promise<Instruction> {
   return ix(
      mmProgram,
      [ws(admin), rw(await configPda(mmProgram))],
      encodeSetAllowRfqWithoutPdasIxData(allowRfqWithoutPdas),
   );
}

/** Withdraws `amount` (or full balance when omitted) from the collateral ATA to `destination`. */
export async function getWithdrawIx(
   mmProgram: Address,
   admin: Address,
   destination: Address,
   mint: Address,
   amount?: bigint,
): Promise<Instruction> {
   if (amount !== undefined) {
      assertPositiveU64(amount, 'amount');
   }
   const config = await configPda(mmProgram);
   return ix(
      mmProgram,
      [
         ws(admin),
         ro(config),
         rw(await getAta(config, mint)),
         ro(mint),
         ro(SPL_TOKEN_PROGRAM_ID),
         rw(destination),
      ],
      encodeWithdrawIxData(amount),
   );
}

export async function getFillBetRfqIx(
   mmProgram: Address,
   user: Address,
   mint: Address,
   amountToSend: bigint,
   frontend: Address = SYSTEM_PROGRAM_ID,
): Promise<Instruction> {
   assertU64(amountToSend, 'amountToSend');
   const config = await configPda(mmProgram);
   const [mmInfo] = await getMmInfoPda(mmProgram);
   return ix(
      mmProgram,
      [
         ro(user),
         frontendMeta(frontend),
         rs(mmInfo),
         ro(SYSTEM_PROGRAM_ID),
         ro(SYSTEM_PROGRAM_ID),
         rw(config),
         rw(await getAta(config, mint)),
         rw(await liabilityAta(mmProgram, mint)),
         ro(mint),
         ro(SPL_TOKEN_PROGRAM_ID),
      ],
      encodeFillRfqIxData(MM_FILL_BET_RFQ_IX_DISCRIMINATOR, amountToSend),
   );
}

export async function getFillParlayRfqIx(
   mmProgram: Address,
   user: Address,
   mint: Address,
   amountToSend: bigint,
   frontend: Address = SYSTEM_PROGRAM_ID,
): Promise<Instruction> {
   assertU64(amountToSend, 'amountToSend');
   const config = await configPda(mmProgram);
   const [mmInfo] = await getMmInfoPda(mmProgram);
   return ix(
      mmProgram,
      [
         ro(user),
         frontendMeta(frontend),
         rs(mmInfo),
         rw(config),
         rw(await getAta(config, mint)),
         rw(await liabilityAta(mmProgram, mint)),
         ro(mint),
         ro(SPL_TOKEN_PROGRAM_ID),
      ],
      encodeFillRfqIxData(MM_FILL_PARLAY_RFQ_IX_DISCRIMINATOR, amountToSend),
   );
}

export async function getFillCashoutRfqIx(
   mmProgram: Address,
   user: Address,
   paymentDest: Address,
   mint: Address,
   amountToSend: bigint,
   frontend: Address = SYSTEM_PROGRAM_ID,
): Promise<Instruction> {
   assertU64(amountToSend, 'amountToSend');
   const config = await configPda(mmProgram);
   const [mmInfo] = await getMmInfoPda(mmProgram);
   return ix(
      mmProgram,
      [
         ro(user),
         frontendMeta(frontend),
         rs(mmInfo),
         ro(SYSTEM_PROGRAM_ID),
         ro(SYSTEM_PROGRAM_ID),
         ro(config),
         rw(await getAta(config, mint)),
         rw(paymentDest),
         ro(mint),
         ro(SPL_TOKEN_PROGRAM_ID),
      ],
      encodeFillRfqIxData(MM_FILL_CASHOUT_RFQ_IX_DISCRIMINATOR, amountToSend),
   );
}

export async function getFillCashoutParlayRfqIx(
   mmProgram: Address,
   user: Address,
   paymentDest: Address,
   mint: Address,
   amountToSend: bigint,
   frontend: Address = SYSTEM_PROGRAM_ID,
): Promise<Instruction> {
   assertU64(amountToSend, 'amountToSend');
   const config = await configPda(mmProgram);
   const [mmInfo] = await getMmInfoPda(mmProgram);
   return ix(
      mmProgram,
      [
         ro(user),
         frontendMeta(frontend),
         rs(mmInfo),
         ro(config),
         rw(await getAta(config, mint)),
         rw(paymentDest),
         ro(mint),
         ro(SPL_TOKEN_PROGRAM_ID),
      ],
      encodeFillRfqIxData(MM_FILL_CASHOUT_PARLAY_RFQ_IX_DISCRIMINATOR, amountToSend),
   );
}

export async function getPullLiabilityShortfallIx(
   mmProgram: Address,
   mint: Address,
   amount: bigint,
): Promise<Instruction> {
   assertU64(amount, 'amount');
   const config = await configPda(mmProgram);
   const [mmInfo] = await getMmInfoPda(mmProgram);
   return ix(
      mmProgram,
      [
         rs(mmInfo),
         rw(config),
         rw(await getAta(config, mint)),
         rw(await liabilityAta(mmProgram, mint)),
         ro(mint),
         ro(SPL_TOKEN_PROGRAM_ID),
      ],
      encodePullLiabilityShortfallIxData(amount),
   );
}
