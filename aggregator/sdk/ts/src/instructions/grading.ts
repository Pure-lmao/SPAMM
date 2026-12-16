import {
   type Address,
   AccountRole,
   type Instruction
} from '@solana/kit';
import {
   SYSVAR_RENT_ID,
   SYSTEM_PROGRAM_ID,
   CLOCK_ID,
} from '../constants.js';
import { getAggregatorProgramId } from '../network.js';
import {
   getAta,
   getConfigPda,
   getEventResultPda,
   getMarketResultPda,
   getMmEncumbrancePda,
} from '../helpers/index.js';
import {
   type PostEventResultIxData,
   type PostMarketResultIxData,
} from '../types.js';
import {
   validateEventId,
   validateU8,
} from '../validate.js';

import {
   encodeAggregatorInstructionData,
   ro,
   rs,
   rw,
   ws,
} from './shared.js';


export async function getPostEventResultIx(
   authority: Address,
   data: PostEventResultIxData,
): Promise<Instruction> {
   validateEventId(data.eventId, 'data.eventId');
   validateU8(data.period, 'data.period');
   const [configPda] = await getConfigPda();
   const [eventResultPda] = await getEventResultPda(data.operator, data.eventId, data.period);
   return {
      programAddress: getAggregatorProgramId(),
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
): Promise<Instruction> {
   validateEventId(data.eventId, 'data.eventId');
   validateU8(data.period, 'data.period');
   const [configPda] = await getConfigPda();
   const [marketResultPda] = await getMarketResultPda(
      data.operator,
      data.eventId,
      data.player,
      data.mkt,
      data.period,
   );
   return {
      programAddress: getAggregatorProgramId(),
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
 * **`rollback_bet`** — mark a live bet/cashout or live parlay leg(s) as `BetResult.RolledBack`.
 * Pass `fillers` (one `{ mmProgram, mint }` per active filler) whenever the ticket has a finite `rollbackDeadline` (live bets).
 */
export async function getRollbackBetIx(
   authority: Address,
   ticketAccount: Address,
   legIndices: Uint8Array = new Uint8Array(0),
   fillers: readonly { mmProgram: Address; mint: Address }[] = [],
): Promise<Instruction> {
   const [configPda] = await getConfigPda();
   const accounts: { address: Address; role: AccountRole }[] = [
      rs(authority),
      ro(configPda),
      rw(ticketAccount),
      ro(CLOCK_ID),
   ];
   for (const f of fillers) {
      const [mmEncumbrancePda] = await getMmEncumbrancePda(f.mmProgram, f.mint);
      const mmLiabilityAta = await getAta(mmEncumbrancePda, f.mint);
      accounts.push(ro(f.mmProgram), rw(mmEncumbrancePda), ro(mmLiabilityAta));
   }
   return {
      programAddress: getAggregatorProgramId(),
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
): Promise<Instruction> {
   if (legIndices.length === 0 || legIndices.length !== resultPdas.length) {
      throw new RangeError('legIndices.length must be non-empty and match resultPdas.length');
   }
   const [configPda] = await getConfigPda();
   return {
      programAddress: getAggregatorProgramId(),
      accounts: [ro(configPda), rw(parlayAccount), ...resultPdas.map((a) => ro(a))],
      data: encodeAggregatorInstructionData({ kind: 'applyResultsToParlay', legIndices }),
   };
}

/**
 * **`close_old_result`** — close an `EventResultPda` or `MarketResultPda` after hold-open cooldown.
 */
export async function getCloseOldResultIx(
   authority: Address,
   resultPda: Address,
): Promise<Instruction> {
   const [configPda] = await getConfigPda();
   return {
      programAddress: getAggregatorProgramId(),
      accounts: [ws(authority), ro(configPda), rw(resultPda), ro(CLOCK_ID), ro(SYSTEM_PROGRAM_ID)],
      data: encodeAggregatorInstructionData({ kind: 'closeOldResult' }),
   };
}

/**
 * **`settle_bet`** — evaluate Result PDA (or `RolledBack`), pay winner, unwind encumbrance, close bet PDA.
 */
