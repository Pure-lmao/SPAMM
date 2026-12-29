import {
   type Address,
   type Instruction
} from '@solana/kit';
import {
   SYSVAR_RENT_ID,
   SYSTEM_PROGRAM_ID,
   SPL_TOKEN_PROGRAM_ID,
   CLOCK_ID,
} from '../constants';
import { resolveAggregatorProgramId, type NetworkOrProgramId } from '../network';
import {
   getActiveBookLegsPda,
   getActiveBookRowsPda,
   getAta,
   getConfigPda,
   getDeltaStagePda,
   getMmConfigPda,
   getMmEncumbrancePda,
   getMmInfoPda,
   getProofSessionPda,
} from '../helpers/index';
import {
   type CarryCleanIslandsIxData,
   type DeltaOp,
   type GrowActiveBookIxData,
   type StartIslandIxData,
   type TreeOp,
} from '../types';

import {
   encodeAggregatorInstructionData,
   ro,
   rs,
   rw,
   ws,
} from './shared';

/**
 * **`grow_mode1_log_buf`** (disc `139`) — initialize or expand the trailing `NRB1` ring buffer
 * inside `MmEncumbrancePdaData` (Mode 1 or Mode 2 vaults).
 */
export async function getGrowMode1LogBufIx(
   payer: Address,
   mmProgram: Address,
   mint: Address,
   addBytes: number,
   networkOrProgramId?: NetworkOrProgramId,
): Promise<Instruction> {
   const programAddress = resolveAggregatorProgramId(networkOrProgramId);
   const [mmConfigPda] = await getMmConfigPda(mmProgram);
   const [configPda] = await getConfigPda(programAddress);
   const [mmEncumbrancePda] = await getMmEncumbrancePda(mmProgram, mint, programAddress);
   return {
      programAddress,
      accounts: [
         ws(payer),
         ro(mmProgram),
         ro(mmConfigPda),
         ro(configPda),
         rw(mmEncumbrancePda),
         ro(mint),
         ro(SYSVAR_RENT_ID),
         ro(SYSTEM_PROGRAM_ID),
         ro(CLOCK_ID),
      ],
      data: encodeAggregatorInstructionData({ kind: 'growMode1LogBuf', addBytes }),
   };
}


export async function getGrowActiveBookIx(
   payer: Address,
   mmProgram: Address,
   mint: Address,
   data: GrowActiveBookIxData,
   networkOrProgramId?: NetworkOrProgramId,
): Promise<Instruction> {
   const programAddress = resolveAggregatorProgramId(networkOrProgramId);
   const [mmConfigPda] = await getMmConfigPda(mmProgram);
   const [configPda] = await getConfigPda(programAddress);
   const [mmEncumbrancePda] = await getMmEncumbrancePda(mmProgram, mint, programAddress);
   const [activeBookRowsPda] = await getActiveBookRowsPda(mmProgram, mint, programAddress);
   const [activeBookLegsPda] = await getActiveBookLegsPda(mmProgram, mint, programAddress);
   return {
      programAddress,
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
 * **`compact_active_book`** — strip zeroed rows, compact leg pool in place, shrink PDAs,
 * and refund excess rent to `mm_admin`.
 */
export async function getCompactActiveBookIx(
   authority: Address,
   rentRecipient: Address,
   mmProgram: Address,
   mint: Address,
   maxRows?: number,
   maxLegs?: number,
   networkOrProgramId?: NetworkOrProgramId,
): Promise<Instruction> {
   const programAddress = resolveAggregatorProgramId(networkOrProgramId);
   const [mmConfigPda] = await getMmConfigPda(mmProgram);
   const [configPda] = await getConfigPda(programAddress);
   const [mmEncumbrancePda] = await getMmEncumbrancePda(mmProgram, mint, programAddress);
   const [activeBookRowsPda] = await getActiveBookRowsPda(mmProgram, mint, programAddress);
   const [activeBookLegsPda] = await getActiveBookLegsPda(mmProgram, mint, programAddress);
   return {
      programAddress,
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
         ro(SYSVAR_RENT_ID),
         ro(CLOCK_ID),
      ],
      data: encodeAggregatorInstructionData({ kind: 'compactActiveBook', maxRows, maxLegs }),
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
   networkOrProgramId?: NetworkOrProgramId,
): Promise<Instruction> {
   const programAddress = resolveAggregatorProgramId(networkOrProgramId);
   const [mmConfigPda] = await getMmConfigPda(mmProgram);
   const [configPda] = await getConfigPda(programAddress);
   const [mmEncumbrancePda] = await getMmEncumbrancePda(mmProgram, mint, programAddress);
   const [activeBookRowsPda] = await getActiveBookRowsPda(mmProgram, mint, programAddress);
   const [activeBookLegsPda] = await getActiveBookLegsPda(mmProgram, mint, programAddress);
   return {
      programAddress,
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
   networkOrProgramId?: NetworkOrProgramId,
): Promise<Instruction> {
   const programAddress = resolveAggregatorProgramId(networkOrProgramId);
   const [mmConfigPda] = await getMmConfigPda(mmProgram);
   const [configPda] = await getConfigPda(programAddress);
   const [mmEncumbrancePda] = await getMmEncumbrancePda(mmProgram, mint, programAddress);
   const [activeBookRowsPda] = await getActiveBookRowsPda(mmProgram, mint, programAddress);
   return {
      programAddress,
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
   networkOrProgramId?: NetworkOrProgramId,
): Promise<Instruction> {
   const programAddress = resolveAggregatorProgramId(networkOrProgramId);
   const [mmConfigPda] = await getMmConfigPda(mmProgram);
   const [configPda] = await getConfigPda(programAddress);
   const [mmEncumbrancePda] = await getMmEncumbrancePda(mmProgram, mint, programAddress);
   const [activeBookRowsPda] = await getActiveBookRowsPda(mmProgram, mint, programAddress);
   const [activeBookLegsPda] = await getActiveBookLegsPda(mmProgram, mint, programAddress);
   return {
      programAddress,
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
   networkOrProgramId?: NetworkOrProgramId,
): Promise<Instruction> {
   const programAddress = resolveAggregatorProgramId(networkOrProgramId);
   const [mmConfigPda] = await getMmConfigPda(mmProgram);
   const [configPda] = await getConfigPda(programAddress);
   const [mmEncumbrancePda] = await getMmEncumbrancePda(mmProgram, mint, programAddress);
   const [activeBookRowsPda] = await getActiveBookRowsPda(mmProgram, mint, programAddress);
   const [proofSessionPda] = await getProofSessionPda(mmProgram, mint, programAddress);
   return {
      programAddress,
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
   networkOrProgramId?: NetworkOrProgramId,
): Promise<Instruction> {
   const programAddress = resolveAggregatorProgramId(networkOrProgramId);
   const [mmConfigPda] = await getMmConfigPda(mmProgram);
   const [configPda] = await getConfigPda(programAddress);
   const [mmEncumbrancePda] = await getMmEncumbrancePda(mmProgram, mint, programAddress);
   const [activeBookRowsPda] = await getActiveBookRowsPda(mmProgram, mint, programAddress);
   const [proofSessionPda] = await getProofSessionPda(mmProgram, mint, programAddress);
   return {
      programAddress,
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
   networkOrProgramId?: NetworkOrProgramId,
): Promise<Instruction> {
   const programAddress = resolveAggregatorProgramId(networkOrProgramId);
   const [mmConfigPda] = await getMmConfigPda(mmProgram);
   const [configPda] = await getConfigPda(programAddress);
   const [mmEncumbrancePda] = await getMmEncumbrancePda(mmProgram, mint, programAddress);
   const [activeBookRowsPda] = await getActiveBookRowsPda(mmProgram, mint, programAddress);
   const [activeBookLegsPda] = await getActiveBookLegsPda(mmProgram, mint, programAddress);
   const [proofSessionPda] = await getProofSessionPda(mmProgram, mint, programAddress);
   return {
      programAddress,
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
 * **`finalize_proof_session`** — check full coverage, update vault encumbrance with async catch-up, unlock book & mark session idle.
 */
export async function getFinalizeProofSessionIx(
   authority: Address,
   payer: Address,
   mmProgram: Address,
   mint: Address,
   maxRows?: number,
   networkOrProgramId?: NetworkOrProgramId,
): Promise<Instruction> {
   const programAddress = resolveAggregatorProgramId(networkOrProgramId);
   const [mmConfigPda] = await getMmConfigPda(mmProgram);
   const [configPda] = await getConfigPda(programAddress);
   const [mmInfoPda] = await getMmInfoPda(mmProgram, programAddress);
   const [mmEncumbrancePda] = await getMmEncumbrancePda(mmProgram, mint, programAddress);
   const mmTokenAccount = await getAta(mmConfigPda, mint);
   const mmLiabilityTokenAccount = await getAta(mmEncumbrancePda, mint);
   const [activeBookRowsPda] = await getActiveBookRowsPda(mmProgram, mint, programAddress);
   const [proofSessionPda] = await getProofSessionPda(mmProgram, mint, programAddress);
   return {
      programAddress,
      accounts: [
         rs(authority),
         ro(payer),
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
      data: encodeAggregatorInstructionData({ kind: 'finalizeProofSession', maxRows }),
   };
}

/**
 * **`abort_proof_session`** — cancel an in-flight or stale proof session, unlock book & mark session idle.
 */
export async function getAbortProofSessionIx(
   authority: Address,
   payer: Address,
   mmProgram: Address,
   mint: Address,
   networkOrProgramId?: NetworkOrProgramId,
): Promise<Instruction> {
   const programAddress = resolveAggregatorProgramId(networkOrProgramId);
   const [mmConfigPda] = await getMmConfigPda(mmProgram);
   const [configPda] = await getConfigPda(programAddress);
   const [mmEncumbrancePda] = await getMmEncumbrancePda(mmProgram, mint, programAddress);
   const [activeBookRowsPda] = await getActiveBookRowsPda(mmProgram, mint, programAddress);
   const [proofSessionPda] = await getProofSessionPda(mmProgram, mint, programAddress);
   return {
      programAddress,
      accounts: [
         rs(authority),
         ro(payer),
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
   networkOrProgramId?: NetworkOrProgramId,
): Promise<Instruction> {
   const programAddress = resolveAggregatorProgramId(networkOrProgramId);
   const [mmConfigPda] = await getMmConfigPda(mmProgram);
   const [configPda] = await getConfigPda(programAddress);
   const [mmEncumbrancePda] = await getMmEncumbrancePda(mmProgram, mint, programAddress);
   const [activeBookRowsPda] = await getActiveBookRowsPda(mmProgram, mint, programAddress);
   const [proofSessionPda] = await getProofSessionPda(mmProgram, mint, programAddress);
   return {
      programAddress,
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
   networkOrProgramId?: NetworkOrProgramId,
): Promise<Instruction> {
   const programAddress = resolveAggregatorProgramId(networkOrProgramId);
   const [mmConfigPda] = await getMmConfigPda(mmProgram);
   const [configPda] = await getConfigPda(programAddress);
   const [mmEncumbrancePda] = await getMmEncumbrancePda(mmProgram, mint, programAddress);
   const [proofSessionPda] = await getProofSessionPda(mmProgram, mint, programAddress);
   return {
      programAddress,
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

/**
 * **`stage_log_delta`** (disc `147`) — append & hash-verify packed `DeltaOp`s in `DeltaStagePda`.
 */
export async function getStageLogDeltaIx(
   payer: Address,
   mmProgram: Address,
   mint: Address,
   ops: readonly DeltaOp[],
   networkOrProgramId?: NetworkOrProgramId,
): Promise<Instruction> {
   const programAddress = resolveAggregatorProgramId(networkOrProgramId);
   const [mmConfigPda] = await getMmConfigPda(mmProgram);
   const [configPda] = await getConfigPda(programAddress);
   const [mmEncumbrancePda] = await getMmEncumbrancePda(mmProgram, mint, programAddress);
   const [activeBookRowsPda] = await getActiveBookRowsPda(mmProgram, mint, programAddress);
   const [deltaStagePda] = await getDeltaStagePda(mmProgram, mint, programAddress);
   return {
      programAddress,
      accounts: [
         ws(payer),
         ro(mmProgram),
         ro(mmConfigPda),
         ro(configPda),
         ro(mmEncumbrancePda),
         ro(mint),
         ro(activeBookRowsPda),
         rw(deltaStagePda),
         ro(SYSVAR_RENT_ID),
         ro(SYSTEM_PROGRAM_ID),
         ro(CLOCK_ID),
      ],
      data: encodeAggregatorInstructionData({ kind: 'stageLogDelta', ops: [...ops] }),
   };
}

/**
 * **`commit_staged_deltas`** (disc `148`) — apply verified ops from `DeltaStagePda` into the active book.
 */
export async function getCommitStagedDeltasIx(
   authority: Address,
   payer: Address,
   mmProgram: Address,
   mint: Address,
   maxOps?: number,
   networkOrProgramId?: NetworkOrProgramId,
): Promise<Instruction> {
   const programAddress = resolveAggregatorProgramId(networkOrProgramId);
   const [mmConfigPda] = await getMmConfigPda(mmProgram);
   const [configPda] = await getConfigPda(programAddress);
   const [mmEncumbrancePda] = await getMmEncumbrancePda(mmProgram, mint, programAddress);
   const [activeBookRowsPda] = await getActiveBookRowsPda(mmProgram, mint, programAddress);
   const [activeBookLegsPda] = await getActiveBookLegsPda(mmProgram, mint, programAddress);
   const [deltaStagePda] = await getDeltaStagePda(mmProgram, mint, programAddress);
   return {
      programAddress,
      accounts: [
         rs(authority),
         rw(payer),
         ro(mmProgram),
         ro(mmConfigPda),
         ro(configPda),
         ro(mmEncumbrancePda),
         ro(mint),
         rw(activeBookRowsPda),
         rw(activeBookLegsPda),
         rw(deltaStagePda),
         ro(CLOCK_ID),
      ],
      data: encodeAggregatorInstructionData({ kind: 'commitStagedDeltas', maxOps }),
   };
}

/**
 * **`abort_delta_stage`** (disc `149`) — close an unapplied `DeltaStagePda` and refund rent to `payer`.
 */
export async function getAbortDeltaStageIx(
   authority: Address,
   payer: Address,
   mmProgram: Address,
   mint: Address,
   networkOrProgramId?: NetworkOrProgramId,
): Promise<Instruction> {
   const programAddress = resolveAggregatorProgramId(networkOrProgramId);
   const [mmConfigPda] = await getMmConfigPda(mmProgram);
   const [configPda] = await getConfigPda(programAddress);
   const [mmEncumbrancePda] = await getMmEncumbrancePda(mmProgram, mint, programAddress);
   const [activeBookRowsPda] = await getActiveBookRowsPda(mmProgram, mint, programAddress);
   const [deltaStagePda] = await getDeltaStagePda(mmProgram, mint, programAddress);
   return {
      programAddress,
      accounts: [
         rs(authority),
         rw(payer),
         ro(mmProgram),
         ro(mmConfigPda),
         ro(configPda),
         ro(mmEncumbrancePda),
         ro(mint),
         ro(activeBookRowsPda),
         rw(deltaStagePda),
         ro(CLOCK_ID),
      ],
      data: encodeAggregatorInstructionData({ kind: 'abortDeltaStage' }),
   };
}

/**
 * **`carry_clean_islands`** (disc `154`) — carry forward a valid clean cached island into the active proof session.
 */
export async function getCarryCleanIslandsIx(
   authority: Address,
   mmProgram: Address,
   mint: Address,
   data: CarryCleanIslandsIxData,
   networkOrProgramId?: NetworkOrProgramId,
): Promise<Instruction> {
   const programAddress = resolveAggregatorProgramId(networkOrProgramId);
   const [mmConfigPda] = await getMmConfigPda(mmProgram);
   const [configPda] = await getConfigPda(programAddress);
   const [mmEncumbrancePda] = await getMmEncumbrancePda(mmProgram, mint, programAddress);
   const [activeBookRowsPda] = await getActiveBookRowsPda(mmProgram, mint, programAddress);
   const [proofSessionPda] = await getProofSessionPda(mmProgram, mint, programAddress);
   return {
      programAddress,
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
      data: encodeAggregatorInstructionData({ kind: 'carryCleanIslands', data }),
   };
}

/**
 * **`cache_last_island`** (disc `155`) — cache the most recently verified island into `ActiveBookHeader.cached_islands`.
 */
export async function getCacheLastIslandIx(
   authority: Address,
   mmProgram: Address,
   mint: Address,
   slot?: number,
   networkOrProgramId?: NetworkOrProgramId,
): Promise<Instruction> {
   const programAddress = resolveAggregatorProgramId(networkOrProgramId);
   const [mmConfigPda] = await getMmConfigPda(mmProgram);
   const [configPda] = await getConfigPda(programAddress);
   const [mmEncumbrancePda] = await getMmEncumbrancePda(mmProgram, mint, programAddress);
   const [activeBookRowsPda] = await getActiveBookRowsPda(mmProgram, mint, programAddress);
   const [activeBookLegsPda] = await getActiveBookLegsPda(mmProgram, mint, programAddress);
   const [proofSessionPda] = await getProofSessionPda(mmProgram, mint, programAddress);
   return {
      programAddress,
      accounts: [
         rs(authority),
         ro(mmProgram),
         ro(mmConfigPda),
         ro(configPda),
         ro(mmEncumbrancePda),
         ro(mint),
         rw(activeBookRowsPda),
         ro(activeBookLegsPda),
         rw(proofSessionPda),
         ro(CLOCK_ID),
      ],
      data: encodeAggregatorInstructionData({ kind: 'cacheLastIsland', slot }),
   };
}
