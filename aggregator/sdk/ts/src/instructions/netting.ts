import {
   type Address,
   type Instruction
} from '@solana/kit';
import {
   CLOCK_ID,
   SPL_TOKEN_PROGRAM_ID,
   SYSVAR_RENT_ID,
   SYSTEM_PROGRAM_ID,
} from '../constants';
import { resolveAggregatorProgramId, type NetworkOrProgramId } from '../network';
import {
   getAta,
   getConfigPda,
   getMmConfigPda,
   getMmEncumbrancePda,
   getMmInfoPda,
   getNettingPda,
} from '../helpers/index';
import {
   NettingKind,
   type EventId,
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


export async function getCreateNettingAccountIx(
   eventId: EventId,
   period: number,
   operator: Address,
   mint: Address,
   nettingKind: NettingKind,
   mmAdmin: Address,
   mmProgram: Address,
   networkOrProgramId?: NetworkOrProgramId,
): Promise<Instruction> {
   validateEventId(eventId, 'eventId');
   validateU8(period, 'period');
   const programAddress = resolveAggregatorProgramId(networkOrProgramId);
   const [mmConfigPda] = await getMmConfigPda(mmProgram);
   const [configPda] = await getConfigPda(programAddress);
   const [mmEncumbrancePda] = await getMmEncumbrancePda(mmProgram, mint, programAddress);
   const [nettingPda] = await getNettingPda(
      mmProgram,
      eventId,
      period,
      operator,
      mint,
      programAddress,
   );
   return {
      programAddress,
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
   networkOrProgramId?: NetworkOrProgramId,
): Promise<Instruction> {
   validateEventId(eventId, 'eventId');
   validateU8(period, 'period');
   const programAddress = resolveAggregatorProgramId(networkOrProgramId);
   const [mmConfigPda] = await getMmConfigPda(mmProgram);
   const [nettingPda] = await getNettingPda(
      mmProgram,
      eventId,
      period,
      operator,
      mint,
      programAddress,
   );
   return {
      programAddress,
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
   networkOrProgramId?: NetworkOrProgramId,
): Promise<Instruction> {
   const programAddress = resolveAggregatorProgramId(networkOrProgramId);
   const accounts = [rw(ticketAccount), ro(CLOCK_ID)];
   for (const f of fillers) {
      const [mmEncumbrancePda] = await getMmEncumbrancePda(f.mmProgram, f.mint, programAddress);
      accounts.push(
         ro(f.mmProgram),
         rw(mmEncumbrancePda),
         rw(f.nettingPda),
      );
   }
   return {
      programAddress,
      accounts,
      data: encodeAggregatorInstructionData({ kind: 'crankLiveNetting' }),
   };
}

/**
 * **`set_netting_route_freeze`** (disc `132`) — toggle `NettingCommonHeader.route_new_to_mode1`
 * on a Mode 0 `NettingPda` in a Mode 2 (Hybrid) vault. When frozen, new fills automatically route
 * to Mode 1 even if the taker passes the `NettingPda`.
 */
export async function getSetNettingRouteFreezeIx(
   eventId: EventId,
   period: number,
   operator: Address,
   mint: Address,
   frozen: boolean,
   authority: Address,
   mmProgram: Address,
   networkOrProgramId?: NetworkOrProgramId,
): Promise<Instruction> {
   validateEventId(eventId, 'eventId');
   validateU8(period, 'period');
   const programAddress = resolveAggregatorProgramId(networkOrProgramId);
   const [configPda] = await getConfigPda(programAddress);
   const [mmConfigPda] = await getMmConfigPda(mmProgram);
   const [mmEncumbrancePda] = await getMmEncumbrancePda(mmProgram, mint, programAddress);
   const [nettingPda] = await getNettingPda(
      mmProgram,
      eventId,
      period,
      operator,
      mint,
      programAddress,
   );
   return {
      programAddress,
      accounts: [
         rs(authority),
         ro(configPda),
         ro(mmProgram),
         ro(mmConfigPda),
         ro(mmEncumbrancePda),
         rw(nettingPda),
      ],
      data: encodeAggregatorInstructionData({
         kind: 'setNettingRouteFreeze',
         data: { eventId, period, operator, mint },
         frozen,
      }),
   };
}

async function buildMigrateTicketIx(
   params: {
      authority: Address;
      authorityWritable: boolean;
      mmProgram: Address;
      ticketAccount: Address;
      cashoutEscrowPda: Address;
      nettingPda: Address;
      mint: Address;
      includeRent: boolean;
      data: Uint8Array;
   },
   networkOrProgramId?: NetworkOrProgramId,
): Promise<Instruction> {
   const programAddress = resolveAggregatorProgramId(networkOrProgramId);
   const [configPda] = await getConfigPda(programAddress);
   const [mmInfoPda] = await getMmInfoPda(params.mmProgram, programAddress);
   const [mmConfigPda] = await getMmConfigPda(params.mmProgram);
   const [mmEncumbrancePda] = await getMmEncumbrancePda(params.mmProgram, params.mint, programAddress);
   const mmTokenAccount = await getAta(mmConfigPda, params.mint);
   const mmLiabilityTokenAccount = await getAta(mmEncumbrancePda, params.mint);
   const accounts = [
      params.authorityWritable ? ws(params.authority) : rs(params.authority),
      ro(configPda),
      ro(programAddress),
      rw(params.ticketAccount),
      ro(params.cashoutEscrowPda),
      ro(params.mmProgram),
      ro(mmInfoPda),
      rw(mmConfigPda),
      rw(mmEncumbrancePda),
      rw(mmTokenAccount),
      rw(mmLiabilityTokenAccount),
      rw(params.nettingPda),
      ro(params.mint),
      ro(SPL_TOKEN_PROGRAM_ID),
      ro(SYSTEM_PROGRAM_ID),
   ];
   if (params.includeRent) {
      accounts.push(ro(SYSVAR_RENT_ID));
   }
   return {
      programAddress,
      accounts,
      data: params.data,
   };
}

/** **`migrate_bet_mode0_to_mode1`** (disc `156`) — move a single filler from Mode 0 to Mode 1. */
export async function getMigrateBetMode0ToMode1Ix(
   params: {
      authority: Address;
      mmProgram: Address;
      ticketAccount: Address;
      cashoutEscrowPda: Address;
      nettingPda: Address;
      mint: Address;
      fillerIndex: number;
   },
   networkOrProgramId?: NetworkOrProgramId,
): Promise<Instruction> {
   validateU8(params.fillerIndex, 'fillerIndex');
   return buildMigrateTicketIx(
      {
         ...params,
         authorityWritable: false,
         includeRent: false,
         data: encodeAggregatorInstructionData({
            kind: 'migrateBetMode0ToMode1',
            fillerIndex: params.fillerIndex,
         }),
      },
      networkOrProgramId,
   );
}

/** **`migrate_bet_mode1_to_mode0`** (disc `157`) — move a single filler from Mode 1 to Mode 0 (bypasses freeze). */
export async function getMigrateBetMode1ToMode0Ix(
   params: {
      authority: Address;
      mmProgram: Address;
      ticketAccount: Address;
      cashoutEscrowPda: Address;
      nettingPda: Address;
      mint: Address;
      fillerIndex: number;
   },
   networkOrProgramId?: NetworkOrProgramId,
): Promise<Instruction> {
   validateU8(params.fillerIndex, 'fillerIndex');
   return buildMigrateTicketIx(
      {
         ...params,
         authorityWritable: true,
         includeRent: true,
         data: encodeAggregatorInstructionData({
            kind: 'migrateBetMode1ToMode0',
            fillerIndex: params.fillerIndex,
         }),
      },
      networkOrProgramId,
   );
}

/** **`migrate_parlay_mode0_to_mode1`** (disc `158`) — move an SGP/parlay from Mode 0 to Mode 1. */
export async function getMigrateParlayMode0ToMode1Ix(
   params: {
      authority: Address;
      mmProgram: Address;
      ticketAccount: Address;
      cashoutEscrowPda: Address;
      nettingPda: Address;
      mint: Address;
   },
   networkOrProgramId?: NetworkOrProgramId,
): Promise<Instruction> {
   return buildMigrateTicketIx(
      {
         ...params,
         authorityWritable: false,
         includeRent: false,
         data: encodeAggregatorInstructionData({ kind: 'migrateParlayMode0ToMode1' }),
      },
      networkOrProgramId,
   );
}

/** **`migrate_parlay_mode1_to_mode0`** (disc `159`) — move a grid-eligible SGP from Mode 1 to Mode 0 (bypasses freeze). */
export async function getMigrateParlayMode1ToMode0Ix(
   params: {
      authority: Address;
      mmProgram: Address;
      ticketAccount: Address;
      cashoutEscrowPda: Address;
      nettingPda: Address;
      mint: Address;
   },
   networkOrProgramId?: NetworkOrProgramId,
): Promise<Instruction> {
   return buildMigrateTicketIx(
      {
         ...params,
         authorityWritable: true,
         includeRent: true,
         data: encodeAggregatorInstructionData({ kind: 'migrateParlayMode1ToMode0' }),
      },
      networkOrProgramId,
   );
}

/**
 * **`set_netting_operator_approved`** — aggregator authority approves/revokes an operator for netting.
 */
