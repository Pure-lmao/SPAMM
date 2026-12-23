import {
   type Address,
   type Instruction
} from '@solana/kit';
import {
   SYSVAR_RENT_ID,
   SYSTEM_PROGRAM_ID,
   SPL_TOKEN_PROGRAM_ID,
   CLOCK_ID,
} from '../constants.js';
import { getAggregatorProgramId } from '../network.js';
import {
   getActiveBookLegsPda,
   getActiveBookRowsPda,
   getAta,
   getConfigPda,
   getMmConfigPda,
   getMmEncumbrancePda,
   getMmInfoPda,
   getProofSessionPda,
} from '../helpers/index.js';
import {
   type DeltaOp,
   type GrowActiveBookIxData,
   type StartIslandIxData,
   type TreeOp,
} from '../types.js';

import {
   encodeAggregatorInstructionData,
   ro,
   rs,
   rw,
   ws,
} from './shared.js';


export async function getGrowActiveBookIx(
   payer: Address,
   mmProgram: Address,
   mint: Address,
   data: GrowActiveBookIxData,
): Promise<Instruction> {
   const [mmConfigPda] = await getMmConfigPda(mmProgram);
   const [configPda] = await getConfigPda();
   const [mmEncumbrancePda] = await getMmEncumbrancePda(mmProgram, mint);
   const [activeBookRowsPda] = await getActiveBookRowsPda(mmProgram, mint);
   const [activeBookLegsPda] = await getActiveBookLegsPda(mmProgram, mint);
   return {
      programAddress: getAggregatorProgramId(),
      accounts: [
         ws(payer),
         ro(mmProgram),
         ro(mmConfigPda),
         ro(configPda),
         ro(mmEncumbrancePda),
         ro(mint),
         rw(activeBookRowsPda),
         rw(activeBookLegsPda),
         ro(SYSVAR_RENT_ID),
         ro(SYSTEM_PROGRAM_ID),
         ro(CLOCK_ID),
      ],
      data: encodeAggregatorInstructionData({ kind: 'growActiveBook', data }),
   };
}

/**
 * **`compact_active_book`** — strip zeroed rows and compact leg pool in place.
 */
export async function getCompactActiveBookIx(
   authority: Address,
   mmProgram: Address,
   mint: Address,
): Promise<Instruction> {
   const [mmConfigPda] = await getMmConfigPda(mmProgram);
   const [configPda] = await getConfigPda();
   const [mmEncumbrancePda] = await getMmEncumbrancePda(mmProgram, mint);
   const [activeBookRowsPda] = await getActiveBookRowsPda(mmProgram, mint);
   const [activeBookLegsPda] = await getActiveBookLegsPda(mmProgram, mint);
   return {
      programAddress: getAggregatorProgramId(),
      accounts: [
         rs(authority),
         ro(mmProgram),
         ro(mmConfigPda),
         ro(configPda),
         ro(mmEncumbrancePda),
         ro(mint),
         rw(activeBookRowsPda),
         rw(activeBookLegsPda),
         ro(CLOCK_ID),
      ],
      data: encodeAggregatorInstructionData({ kind: 'compactActiveBook' }),
   };
}

/**
 * **`close_active_book`** — close empty Mode 1 active book PDAs and refund rent.
 */
export async function getCloseActiveBookIx(
   authority: Address,
   rentRecipient: Address,
   mmProgram: Address,
   mint: Address,
): Promise<Instruction> {
   const [mmConfigPda] = await getMmConfigPda(mmProgram);
   const [configPda] = await getConfigPda();
   const [mmEncumbrancePda] = await getMmEncumbrancePda(mmProgram, mint);
   const [activeBookRowsPda] = await getActiveBookRowsPda(mmProgram, mint);
   const [activeBookLegsPda] = await getActiveBookLegsPda(mmProgram, mint);
   return {
      programAddress: getAggregatorProgramId(),
      accounts: [
         rs(authority),
         rw(rentRecipient),
         ro(mmProgram),
         ro(mmConfigPda),
         ro(configPda),
         ro(mmEncumbrancePda),
         ro(mint),
         rw(activeBookRowsPda),
         rw(activeBookLegsPda),
         ro(SYSTEM_PROGRAM_ID),
      ],
      data: encodeAggregatorInstructionData({ kind: 'closeActiveBook' }),
   };
}

/**
 * **`snapshot_portfolio`** — bookmark `(seq, logHash, cumGrossAdded, cumWinsPaid)` on `MmEncumbrancePda`.
 */
export async function getSnapshotPortfolioIx(
   authority: Address,
   mmProgram: Address,
   mint: Address,
): Promise<Instruction> {
   const [mmConfigPda] = await getMmConfigPda(mmProgram);
   const [configPda] = await getConfigPda();
   const [mmEncumbrancePda] = await getMmEncumbrancePda(mmProgram, mint);
   const [activeBookRowsPda] = await getActiveBookRowsPda(mmProgram, mint);
   return {
      programAddress: getAggregatorProgramId(),
      accounts: [
         rs(authority),
         ro(mmProgram),
         ro(mmConfigPda),
         ro(configPda),
         rw(mmEncumbrancePda),
         ro(mint),
         ro(activeBookRowsPda),
         ro(CLOCK_ID),
      ],
      data: encodeAggregatorInstructionData({ kind: 'snapshotPortfolio' }),
   };
}

/**
 * **`apply_log_delta`** — replay packed `DeltaOp`s into `ActiveBookRowsPda` + `ActiveBookLegsPda`.
 */
export async function getApplyLogDeltaIx(
   authority: Address,
   mmProgram: Address,
   mint: Address,
   ops: readonly DeltaOp[],
): Promise<Instruction> {
   const [mmConfigPda] = await getMmConfigPda(mmProgram);
   const [configPda] = await getConfigPda();
   const [mmEncumbrancePda] = await getMmEncumbrancePda(mmProgram, mint);
   const [activeBookRowsPda] = await getActiveBookRowsPda(mmProgram, mint);
   const [activeBookLegsPda] = await getActiveBookLegsPda(mmProgram, mint);
   return {
      programAddress: getAggregatorProgramId(),
      accounts: [
         rs(authority),
         ro(mmProgram),
         ro(mmConfigPda),
         ro(configPda),
         ro(mmEncumbrancePda),
         ro(mint),
         rw(activeBookRowsPda),
         rw(activeBookLegsPda),
         ro(CLOCK_ID),
      ],
      data: encodeAggregatorInstructionData({ kind: 'applyLogDelta', ops: [...ops] }),
   };
}

/**
 * **`start_proof_session`** — lock synced active book and open temporary `ProofSessionPda`.
 */
export async function getStartProofSessionIx(
   payer: Address,
   mmProgram: Address,
   mint: Address,
): Promise<Instruction> {
   const [mmConfigPda] = await getMmConfigPda(mmProgram);
   const [configPda] = await getConfigPda();
   const [mmEncumbrancePda] = await getMmEncumbrancePda(mmProgram, mint);
   const [activeBookRowsPda] = await getActiveBookRowsPda(mmProgram, mint);
   const [proofSessionPda] = await getProofSessionPda(mmProgram, mint);
   return {
      programAddress: getAggregatorProgramId(),
      accounts: [
         ws(payer),
         ro(mmProgram),
         ro(mmConfigPda),
         ro(configPda),
         ro(mmEncumbrancePda),
         ro(mint),
         rw(activeBookRowsPda),
         rw(proofSessionPda),
         ro(SYSVAR_RENT_ID),
         ro(SYSTEM_PROGRAM_ID),
         ro(CLOCK_ID),
      ],
      data: encodeAggregatorInstructionData({ kind: 'startProofSession' }),
   };
}

/**
 * **`start_island`** — declare an island of uncovered rows and claimed cap `islandCapC`.
 */
export async function getStartIslandIx(
   authority: Address,
   mmProgram: Address,
   mint: Address,
   data: StartIslandIxData,
): Promise<Instruction> {
   const [mmConfigPda] = await getMmConfigPda(mmProgram);
   const [configPda] = await getConfigPda();
   const [mmEncumbrancePda] = await getMmEncumbrancePda(mmProgram, mint);
   const [activeBookRowsPda] = await getActiveBookRowsPda(mmProgram, mint);
   const [proofSessionPda] = await getProofSessionPda(mmProgram, mint);
   return {
      programAddress: getAggregatorProgramId(),
      accounts: [
         rs(authority),
         ro(mmProgram),
         ro(mmConfigPda),
         ro(configPda),
         ro(mmEncumbrancePda),
         ro(mint),
         ro(activeBookRowsPda),
         rw(proofSessionPda),
         ro(CLOCK_ID),
      ],
      data: encodeAggregatorInstructionData({ kind: 'startIsland', data }),
   };
}

/**
 * **`step_verify_tree`** — execute a batch of DFS `TreeOp`s on the active island.
 */
export async function getStepVerifyTreeIx(
   authority: Address,
   mmProgram: Address,
   mint: Address,
   ops: readonly TreeOp[],
): Promise<Instruction> {
   const [mmConfigPda] = await getMmConfigPda(mmProgram);
   const [configPda] = await getConfigPda();
   const [mmEncumbrancePda] = await getMmEncumbrancePda(mmProgram, mint);
   const [activeBookRowsPda] = await getActiveBookRowsPda(mmProgram, mint);
   const [activeBookLegsPda] = await getActiveBookLegsPda(mmProgram, mint);
   const [proofSessionPda] = await getProofSessionPda(mmProgram, mint);
   return {
      programAddress: getAggregatorProgramId(),
      accounts: [
         rs(authority),
         ro(mmProgram),
         ro(mmConfigPda),
         ro(configPda),
         ro(mmEncumbrancePda),
         ro(mint),
         ro(activeBookRowsPda),
         ro(activeBookLegsPda),
         rw(proofSessionPda),
         ro(CLOCK_ID),
      ],
      data: encodeAggregatorInstructionData({ kind: 'stepVerifyTree', ops: [...ops] }),
   };
}

/**
 * **`finalize_proof_session`** — check full coverage, update vault encumbrance with async catch-up, unlock book & close session.
 */
export async function getFinalizeProofSessionIx(
   authority: Address,
   payer: Address,
   mmProgram: Address,
   mint: Address,
): Promise<Instruction> {
   const [mmConfigPda] = await getMmConfigPda(mmProgram);
   const [configPda] = await getConfigPda();
   const [mmInfoPda] = await getMmInfoPda(mmProgram);
   const [mmEncumbrancePda] = await getMmEncumbrancePda(mmProgram, mint);
   const mmTokenAccount = await getAta(mmConfigPda, mint);
   const mmLiabilityTokenAccount = await getAta(mmEncumbrancePda, mint);
   const [activeBookRowsPda] = await getActiveBookRowsPda(mmProgram, mint);
   const [proofSessionPda] = await getProofSessionPda(mmProgram, mint);
   return {
      programAddress: getAggregatorProgramId(),
      accounts: [
         rs(authority),
         rw(payer),
         ro(mmProgram),
         rw(mmConfigPda),
         ro(configPda),
         rw(mmEncumbrancePda),
         ro(mint),
         rw(activeBookRowsPda),
         rw(proofSessionPda),
         ro(CLOCK_ID),
         ro(SYSTEM_PROGRAM_ID),
         ro(mmInfoPda),
         rw(mmTokenAccount),
         rw(mmLiabilityTokenAccount),
         ro(SPL_TOKEN_PROGRAM_ID),
      ],
      data: encodeAggregatorInstructionData({ kind: 'finalizeProofSession' }),
   };
}

/**
 * **`abort_proof_session`** — cancel an in-flight or stale proof session, unlock book & refund rent to `payer`.
 */
export async function getAbortProofSessionIx(
   authority: Address,
   payer: Address,
   mmProgram: Address,
   mint: Address,
): Promise<Instruction> {
   const [mmConfigPda] = await getMmConfigPda(mmProgram);
   const [configPda] = await getConfigPda();
   const [mmEncumbrancePda] = await getMmEncumbrancePda(mmProgram, mint);
   const [activeBookRowsPda] = await getActiveBookRowsPda(mmProgram, mint);
   const [proofSessionPda] = await getProofSessionPda(mmProgram, mint);
   return {
      programAddress: getAggregatorProgramId(),
      accounts: [
         rs(authority),
         rw(payer),
         ro(mmProgram),
         ro(mmConfigPda),
         ro(configPda),
         ro(mmEncumbrancePda),
         ro(mint),
         rw(activeBookRowsPda),
         rw(proofSessionPda),
         ro(CLOCK_ID),
         ro(SYSTEM_PROGRAM_ID),
      ],
      data: encodeAggregatorInstructionData({ kind: 'abortProofSession' }),
   };
}

/**
 * **`grow_proof_session`** — allocate or grow persistent `ProofSessionPda` by `addBytes` (`<= 10_240`).
 */
export async function getGrowProofSessionIx(
   payer: Address,
   mmProgram: Address,
   mint: Address,
   addBytes: number,
): Promise<Instruction> {
   const [mmConfigPda] = await getMmConfigPda(mmProgram);
   const [configPda] = await getConfigPda();
   const [mmEncumbrancePda] = await getMmEncumbrancePda(mmProgram, mint);
   const [activeBookRowsPda] = await getActiveBookRowsPda(mmProgram, mint);
   const [proofSessionPda] = await getProofSessionPda(mmProgram, mint);
   return {
      programAddress: getAggregatorProgramId(),
      accounts: [
         ws(payer),
         ro(mmProgram),
         ro(mmConfigPda),
         ro(configPda),
         ro(mmEncumbrancePda),
         ro(mint),
         ro(activeBookRowsPda),
         rw(proofSessionPda),
         ro(SYSVAR_RENT_ID),
         ro(SYSTEM_PROGRAM_ID),
         ro(CLOCK_ID),
      ],
      data: encodeAggregatorInstructionData({ kind: 'growProofSession', addBytes }),
   };
}

/**
 * **`close_proof_session`** — close an idle `ProofSessionPda` and return rent to `rentRecipient`.
 */
export async function getCloseProofSessionIx(
   authority: Address,
   rentRecipient: Address,
   mmProgram: Address,
   mint: Address,
): Promise<Instruction> {
   const [mmConfigPda] = await getMmConfigPda(mmProgram);
   const [configPda] = await getConfigPda();
   const [mmEncumbrancePda] = await getMmEncumbrancePda(mmProgram, mint);
   const [proofSessionPda] = await getProofSessionPda(mmProgram, mint);
   return {
      programAddress: getAggregatorProgramId(),
      accounts: [
         rs(authority),
         rw(rentRecipient),
         ro(mmProgram),
         ro(mmConfigPda),
         ro(configPda),
         ro(mmEncumbrancePda),
         ro(mint),
         rw(proofSessionPda),
         ro(SYSTEM_PROGRAM_ID),
      ],
      data: encodeAggregatorInstructionData({ kind: 'closeProofSession' }),
   };
}
