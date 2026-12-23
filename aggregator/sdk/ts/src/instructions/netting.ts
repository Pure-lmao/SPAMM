import {
   type Address,
   type Instruction
} from '@solana/kit';
import {
   CLOCK_ID,
   SYSVAR_RENT_ID,
   SYSTEM_PROGRAM_ID,
} from '../constants.js';
import { getAggregatorProgramId } from '../network.js';
import {
   getConfigPda,
   getMmConfigPda,
   getMmEncumbrancePda,
   getNettingPda,
} from '../helpers/index.js';
import {
   NettingKind,
   type EventId,
} from '../types.js';
import {
   validateEventId,
   validateU8,
} from '../validate.js';

import {
   encodeAggregatorInstructionData,
   ro,
   rw,
   ws,
} from './shared.js';


export async function getCreateNettingAccountIx(
   eventId: EventId,
   period: number,
   operator: Address,
   mint: Address,
   nettingKind: NettingKind,
   mmAdmin: Address,
   mmProgram: Address,
): Promise<Instruction> {
   validateEventId(eventId, 'eventId');
   validateU8(period, 'period');
   const [mmConfigPda] = await getMmConfigPda(mmProgram);
   const [configPda] = await getConfigPda();
   const [mmEncumbrancePda] = await getMmEncumbrancePda(mmProgram, mint);
   const [nettingPda] = await getNettingPda(mmProgram, eventId, period, operator, mint);
   return {
      programAddress: getAggregatorProgramId(),
      accounts: [
         ws(mmAdmin),
         ro(mmProgram),
         ro(mmConfigPda),
         ro(configPda),
         ro(mmEncumbrancePda),
         rw(nettingPda),
         ro(SYSVAR_RENT_ID),
         ro(SYSTEM_PROGRAM_ID),
      ],
      data: encodeAggregatorInstructionData({
         kind: 'createNettingAccount',
         data: { eventId, period, operator, mint, nettingKind },
      }),
   };
}

/**
 * **`close_netting_account`** — MM admin closes empty Mode 0 netting PDA and recovers rent.
 */
export async function getCloseNettingAccountIx(
   eventId: EventId,
   period: number,
   operator: Address,
   mint: Address,
   admin: Address,
   mmProgram: Address,
): Promise<Instruction> {
   validateEventId(eventId, 'eventId');
   validateU8(period, 'period');
   const [mmConfigPda] = await getMmConfigPda(mmProgram);
   const [nettingPda] = await getNettingPda(mmProgram, eventId, period, operator, mint);
   return {
      programAddress: getAggregatorProgramId(),
      accounts: [ws(admin), ro(mmProgram), ro(mmConfigPda), rw(nettingPda), ro(SYSTEM_PROGRAM_ID)],
      data: encodeAggregatorInstructionData({
         kind: 'closeNettingAccount',
         data: { eventId, period, operator, mint },
      }),
   };
}

/**
 * **`crank_live_netting`** — permissionlessly drop the live-rollback reserve on a Mode 0
 * `NettingPda` for a single `Bet` or `Cashout` ticket once `now > rollbackDeadline`.
 * Pass one entry per active Mode 0 netted filler (`isPotentiallyNetted && amount > 0`) in filler order.
 */
export async function getCrankLiveNettingIx(
   ticketAccount: Address,
   fillers: readonly { mmProgram: Address; mint: Address; nettingPda: Address }[],
): Promise<Instruction> {
   const accounts = [rw(ticketAccount), ro(CLOCK_ID)];
   for (const f of fillers) {
      const [mmEncumbrancePda] = await getMmEncumbrancePda(f.mmProgram, f.mint);
      accounts.push(
         ro(f.mmProgram),
         rw(mmEncumbrancePda),
         rw(f.nettingPda),
      );
   }
   return {
      programAddress: getAggregatorProgramId(),
      accounts,
      data: encodeAggregatorInstructionData({ kind: 'crankLiveNetting' }),
   };
}

/**
 * **`set_netting_operator_approved`** — aggregator authority approves/revokes an operator for netting.
 */
