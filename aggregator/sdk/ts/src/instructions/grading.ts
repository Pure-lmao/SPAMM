import {
   type Address,
   AccountRole,
   type Instruction,
} from '@solana/kit';
import {
   SYSVAR_RENT_ID,
   SYSTEM_PROGRAM_ID,
   CLOCK_ID,
} from '../constants';
import { resolveAggregatorProgramId, type NetworkOrProgramId } from '../network';
import {
   getAta,
   getConfigPda,
   getEventResultPda,
   getEventSeqPda,
   getMarketResultPda,
   getMmEncumbrancePda,
} from '../helpers/index';
import {
   type CloseOldResultTarget,
   type PostEventResultIxData,
   type PostEventSeqIxData,
   type PostMarketResultIxData,
} from '../types';
import {
   validateEventId,
   validateU8,
} from '../validate';

import {
   encodeAggregatorInstructionData,
   ro,
   rs,
   rw,
   ws,
} from './shared';


export async function getPostEventResultIx(
   authority: Address,
   data: PostEventResultIxData,
   networkOrProgramId?: NetworkOrProgramId,
): Promise<Instruction> {
   validateEventId(data.eventId, 'data.eventId');
   validateU8(data.period, 'data.period');
   const programAddress = resolveAggregatorProgramId(networkOrProgramId);
   const [configPda] = await getConfigPda(programAddress);
   const [eventResultPda] = await getEventResultPda(
      data.operator,
      data.eventId,
      data.period,
      programAddress,
   );
   return {
      programAddress,
      accounts: [
         ws(authority),
         ro(configPda),
         rw(eventResultPda),
         ro(SYSVAR_RENT_ID),
         ro(SYSTEM_PROGRAM_ID),
         ro(CLOCK_ID),
      ],
      data: encodeAggregatorInstructionData({ kind: 'postEventResult', data }),
   };
}

/**
 * **`post_market_result`** — post a write-once `MarketResultPda` for player props / non-score markets.
 */
export async function getPostMarketResultIx(
   authority: Address,
   data: PostMarketResultIxData,
   networkOrProgramId?: NetworkOrProgramId,
): Promise<Instruction> {
   validateEventId(data.eventId, 'data.eventId');
   validateU8(data.period, 'data.period');
   const programAddress = resolveAggregatorProgramId(networkOrProgramId);
   const [configPda] = await getConfigPda(programAddress);
   const [marketResultPda] = await getMarketResultPda(
      data.operator,
      data.eventId,
      data.player,
      data.mkt,
      data.period,
      programAddress,
   );
   return {
      programAddress,
      accounts: [
         ws(authority),
         ro(configPda),
         rw(marketResultPda),
         ro(SYSVAR_RENT_ID),
         ro(SYSTEM_PROGRAM_ID),
         ro(CLOCK_ID),
      ],
      data: encodeAggregatorInstructionData({ kind: 'postMarketResult', data }),
   };
}

/**
 * **`post_event_seq`** — strictly append-only creation/append of sorted `(seq, maxValidTs)` cutoffs on `EventSeqPDA`.
 */
export async function getPostEventSeqIx(
   authority: Address,
   data: PostEventSeqIxData,
   networkOrProgramId?: NetworkOrProgramId,
): Promise<Instruction> {
   validateEventId(data.eventId, 'data.eventId');
   if (data.entries.length === 0) {
      throw new RangeError('postEventSeq requires at least one entry');
   }
   const programAddress = resolveAggregatorProgramId(networkOrProgramId);
   const [configPda] = await getConfigPda(programAddress);
   const [eventSeqPda] = await getEventSeqPda(data.operator, data.eventId, programAddress);
   return {
      programAddress,
      accounts: [
         ws(authority),
         ro(configPda),
         rw(eventSeqPda),
         ro(SYSVAR_RENT_ID),
         ro(SYSTEM_PROGRAM_ID),
         ro(CLOCK_ID),
      ],
      data: encodeAggregatorInstructionData({ kind: 'postEventSeq', data }),
   };
}

/**
 * **`rollback_bet`** — mark a live bet/cashout or live parlay leg(s) as `BetResult.RolledBack`.
 * Accounts: 6 fixed (`authority, configPda, aggregatorProgram, ticketAccount, clockSysvar, cashoutEscrowPda`) +
 * `4 × F` `filler_accounts` (`mmProgram, mmEncumbrancePda, mmLiabilityAta, mmNettingPda`).
 * Pass `fillers` whenever a finite-deadline filler update is needed; pass `escrowPda` when rolling
 * back a pregame-origin live cashout (defaults to `SYSTEM_PROGRAM_ID`).
 */
export async function getRollbackBetIx(
   authority: Address,
   ticketAccount: Address,
   legIndices: Uint8Array = new Uint8Array(0),
   fillers: readonly { mmProgram: Address; mint: Address; nettingPda?: Address }[] = [],
   escrowPda?: Address,
   networkOrProgramId?: NetworkOrProgramId,
): Promise<Instruction> {
   const programAddress = resolveAggregatorProgramId(networkOrProgramId);
   const [configPda] = await getConfigPda(programAddress);
   const accounts: { address: Address; role: AccountRole }[] = [
      rs(authority),
      ro(configPda),
      ro(programAddress),
      rw(ticketAccount),
      ro(CLOCK_ID),
      ro(escrowPda ?? SYSTEM_PROGRAM_ID),
   ];
   for (const f of fillers) {
      const [mmEncumbrancePda] = await getMmEncumbrancePda(f.mmProgram, f.mint, programAddress);
      const mmLiabilityAta = await getAta(mmEncumbrancePda, f.mint);
      accounts.push(
         ro(f.mmProgram),
         rw(mmEncumbrancePda),
         ro(mmLiabilityAta),
         f.nettingPda !== undefined ? rw(f.nettingPda) : ro(SYSTEM_PROGRAM_ID),
      );
   }
   return {
      programAddress,
      accounts,
      data: encodeAggregatorInstructionData({ kind: 'rollbackBet', legIndices }),
   };
}

/**
 * **`apply_results_to_parlay`** — permissionlessly stamp posted Result PDAs onto a parlay / cashout-parlay.
 */
export async function getApplyResultsToParlayIx(
   parlayAccount: Address,
   legIndices: Uint8Array,
   resultPdas: readonly Address[],
   networkOrProgramId?: NetworkOrProgramId,
): Promise<Instruction> {
   if (legIndices.length === 0 || legIndices.length !== resultPdas.length) {
      throw new RangeError('legIndices.length must be non-empty and match resultPdas.length');
   }
   const programAddress = resolveAggregatorProgramId(networkOrProgramId);
   const [configPda] = await getConfigPda(programAddress);
   return {
      programAddress,
      accounts: [ro(configPda), rw(parlayAccount), ...resultPdas.map((a) => ro(a))],
      data: encodeAggregatorInstructionData({ kind: 'applyResultsToParlay', legIndices }),
   };
}

/**
 * **`close_old_result`** — close an `EventResultPda`, `MarketResultPda`, or `EventSeqPda` after hold-open cooldown and return rent to `operator`.
 */
export async function getCloseOldResultIx(
   operator: Address,
   resultPda: Address,
   target: CloseOldResultTarget,
   networkOrProgramId?: NetworkOrProgramId,
): Promise<Instruction> {
   validateEventId(target.eventId, 'target.eventId');
   if (target.kind !== 'eventSeq') {
      validateU8(target.period, 'target.period');
   }
   const programAddress = resolveAggregatorProgramId(networkOrProgramId);
   const [configPda] = await getConfigPda(programAddress);
   return {
      programAddress,
      accounts: [ws(operator), ro(configPda), rw(resultPda), ro(CLOCK_ID), ro(SYSTEM_PROGRAM_ID)],
      data: encodeAggregatorInstructionData({ kind: 'closeOldResult', target }),
   };
}

/**
 * **`settle_bet`** — evaluate Result PDA (or `RolledBack`), pay winner, unwind encumbrance, close bet PDA.
 */
