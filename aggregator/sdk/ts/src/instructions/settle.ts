import {
   type Address,
   AccountRole,
   type Instruction
} from '@solana/kit';
import {
   NETTING_ROUTE_MODE0_NETTED,
   PROMO_BOOST,
   PROMO_FREEBET,
   SPL_ASSOCIATED_TOKEN_PROGRAM_ID,
   SPL_TOKEN_PROGRAM_ID,
   SYSTEM_PROGRAM_ID,
   CLOCK_ID,
} from '../constants';
import { resolveAggregatorProgramId, type NetworkOrProgramId } from '../network';
import {
   getAta,
   getCashoutEscrowPda,
   getConfigPda,
   getEventSeqPda,
   getFreebetIssuerPda,
   getMmConfigPda,
   getMmEncumbrancePda,
   getNettingPda,
   getParlayLiveEventSeqPdas,
   getResultPdaForMarket,
} from '../helpers/index';
import {
   BetResult,
   type BetAccountData,
   type ParlayBetAccountData,
} from '../types';
import {
   validatePositiveU64,
} from '../validate';

import {
   encodeAggregatorInstructionData,
   ro,
   rs,
   rw,
   settleFillerAccountRow,
} from './shared';


export async function getSettleBetIx(
   signer: Address,
   betPda: Address,
   bet: BetAccountData,
   networkOrProgramId?: NetworkOrProgramId,
): Promise<Instruction> {
   validatePositiveU64(bet.betId, 'bet.betId');
   if (bet.result === BetResult.CashedOut) {
      throw new Error('bet.result CashedOut is not settleable');
   }
   if (bet.promoType === PROMO_FREEBET) {
      throw new Error('use getSettleFreebetIx for freebet tickets');
   }
   if (bet.promoType === PROMO_BOOST) {
      throw new Error('use getSettleBoostedBetIx for boosted tickets');
   }
   const programAddress = resolveAggregatorProgramId(networkOrProgramId);
   const mint = bet.marketId.mint;
   const user = bet.owner;
   const userAta = await getAta(user, mint, SPL_TOKEN_PROGRAM_ID, SPL_ASSOCIATED_TOKEN_PROGRAM_ID);
   const [configPda] = await getConfigPda(programAddress);
   const [cashoutEscrowPda] = await getCashoutEscrowPda(user, bet.betId, false, programAddress);
   const resultPda =
      bet.result === BetResult.RolledBack
         ? SYSTEM_PROGRAM_ID
         : (await getResultPdaForMarket(bet.marketId, programAddress))[0];
   const eventSeqPda =
      bet.result === BetResult.RolledBack || bet.eventStateSequence < 2
         ? SYSTEM_PROGRAM_ID
         : (await getEventSeqPda(bet.marketId.operator, bet.marketId.eventId, programAddress))[0];
   const baseAccounts = [
      rs(signer),
      rw(betPda),
      rw(bet.feepayer),
      ro(user),
      rw(userAta),
      ro(configPda),
      ro(programAddress),
      ro(mint),
      ro(SPL_TOKEN_PROGRAM_ID),
      ro(cashoutEscrowPda),
      ro(SYSTEM_PROGRAM_ID),
      ro(resultPda),
      ro(eventSeqPda),
   ];
   const fillerAccounts: { address: Address; role: AccountRole }[] = [];
   if (bet.fillers.length === 0 || bet.fillers.length !== bet.numFillers) {
      throw new RangeError(`bet.fillers.length must equal bet.numFillers (${bet.numFillers})`);
   }
   for (const filler of bet.fillers) {
      const row = await settleFillerAccountRow(
         filler,
         bet.marketId.eventId,
         bet.marketId.period,
         bet.marketId.operator,
         mint,
         programAddress,
      );
      const nettingRole = filler.nettingRoute === NETTING_ROUTE_MODE0_NETTED ? rw(row[4]!) : ro(row[4]!);
      fillerAccounts.push(ro(row[0]!), ro(row[1]!), rw(row[2]!), rw(row[3]!), nettingRole);
   }
   return {
      programAddress,
      accounts: [...baseAccounts, ...fillerAccounts],
      data: encodeAggregatorInstructionData({ kind: 'settleBet' }),
   };
}

/**
 * **`settle_parlay`** — settle a folded parlay, or settle an early-losing parlay directly via `earlyLossLegIdx`.
 */
export async function getSettleParlayIx(
   signer: Address,
   betPda: Address,
   parlay: ParlayBetAccountData,
   earlyLossLegIdx?: number,
   networkOrProgramId?: NetworkOrProgramId,
): Promise<Instruction> {
   validatePositiveU64(parlay.betId, 'parlay.betId');
   if (earlyLossLegIdx === undefined && parlay.result === BetResult.Pending) {
      throw new Error('parlay.result must be not Pending unless earlyLossLegIdx is provided');
   }
   if (parlay.result === BetResult.CashedOut) {
      throw new Error('parlay.result CashedOut is not settleable');
   }
   if (parlay.promoType === PROMO_FREEBET) {
      throw new Error('use getSettleFreebetParlayIx for freebet parlays');
   }
   if (parlay.promoType === PROMO_BOOST) {
      throw new Error('use getSettleBoostedParlayIx for boosted parlays');
   }
   const programAddress = resolveAggregatorProgramId(networkOrProgramId);
   const firstLeg = parlay.legs[0]!.marketId;
   const mint = firstLeg.mint;
   const user = parlay.owner;
   const userAta = await getAta(user, mint, SPL_TOKEN_PROGRAM_ID, SPL_ASSOCIATED_TOKEN_PROGRAM_ID);
   const [configPda] = await getConfigPda(programAddress);
   const [mmConfigPda] = await getMmConfigPda(parlay.fillerAddress);
   const [mmEncumbrancePda] = await getMmEncumbrancePda(parlay.fillerAddress, mint, programAddress);
   const mmLiabilityTokenAccount = await getAta(
      mmEncumbrancePda,
      mint,
      SPL_TOKEN_PROGRAM_ID,
      SPL_ASSOCIATED_TOKEN_PROGRAM_ID,
   );
   const [cashoutEscrowPda] = await getCashoutEscrowPda(user, parlay.betId, true, programAddress);
   const sgpNetted = parlay.nettingModeFlags === NETTING_ROUTE_MODE0_NETTED;
   const mmNettingPdaMeta = sgpNetted
      ? rw((
         await getNettingPda(
            parlay.fillerAddress,
            firstLeg.eventId,
            firstLeg.period,
            firstLeg.operator,
            mint,
            programAddress,
         ))[0],
      )
      : ro(SYSTEM_PROGRAM_ID);
   const resultPda =
      earlyLossLegIdx !== undefined
         ? (await getResultPdaForMarket(parlay.legs[earlyLossLegIdx]!.marketId, programAddress))[0]
         : SYSTEM_PROGRAM_ID;
   const eventSeqPdas = await getParlayLiveEventSeqPdas(parlay.legs, earlyLossLegIdx, programAddress);
   const accounts = [
      rs(signer),
      rw(betPda),
      rw(parlay.feepayer),
      ro(user),
      rw(userAta),
      ro(configPda),
      ro(programAddress),
      ro(mint),
      ro(SPL_TOKEN_PROGRAM_ID),
      ro(parlay.fillerAddress),
      ro(mmConfigPda),
      rw(mmEncumbrancePda),
      rw(mmLiabilityTokenAccount),
      ro(cashoutEscrowPda),
      ro(SYSTEM_PROGRAM_ID),
      mmNettingPdaMeta,
      ro(resultPda),
      ...eventSeqPdas.map((pda) => ro(pda)),
   ];
   return {
      programAddress,
      accounts,
      data: encodeAggregatorInstructionData({ kind: 'settleParlay', earlyLossLegIdx }),
   };
}

/**
 * **`settle_freebet`** — same math as `settle_bet`, but leftover stake/dust goes to the issuer ATA.
 */
export async function getSettleFreebetIx(
   signer: Address,
   betPda: Address,
   bet: BetAccountData,
   issuerAuth: Address,
   networkOrProgramId?: NetworkOrProgramId,
): Promise<Instruction> {
   if (bet.promoType !== PROMO_FREEBET) {
      throw new Error('bet is not a freebet ticket');
   }
   const mint = bet.marketId.mint;
   validatePositiveU64(bet.betId, 'bet.betId');
   if (bet.result === BetResult.CashedOut) {
      throw new Error('bet.result CashedOut is not settleable');
   }
   const programAddress = resolveAggregatorProgramId(networkOrProgramId);
   const user = bet.owner;
   const userAta = await getAta(user, mint);
   const [issuerPda] = await getFreebetIssuerPda(issuerAuth, programAddress);
   const issuerAta = await getAta(issuerPda, mint);
   const freebetPda = bet.promoAccount;
   const [configPda] = await getConfigPda(programAddress);
   const resultPda =
      bet.result === BetResult.RolledBack
         ? SYSTEM_PROGRAM_ID
         : (await getResultPdaForMarket(bet.marketId, programAddress))[0];
   const eventSeqPda =
      bet.result === BetResult.RolledBack || bet.eventStateSequence < 2
         ? SYSTEM_PROGRAM_ID
         : (await getEventSeqPda(bet.marketId.operator, bet.marketId.eventId, programAddress))[0];
   const baseAccounts = [
      rs(signer),
      rw(betPda),
      rw(bet.feepayer),
      ro(user),
      rw(userAta),
      rw(issuerAuth),
      rw(issuerPda),
      rw(issuerAta),
      rw(freebetPda),
      ro(configPda),
      ro(programAddress),
      ro(mint),
      ro(SPL_TOKEN_PROGRAM_ID),
      ro(CLOCK_ID),
      ro(resultPda),
      ro(eventSeqPda),
   ];
   const fillerAccounts: { address: Address; role: AccountRole }[] = [];
   if (bet.fillers.length === 0 || bet.fillers.length !== bet.numFillers) {
      throw new RangeError(`bet.fillers.length must equal bet.numFillers (${bet.numFillers})`);
   }
   for (const filler of bet.fillers) {
      const row = await settleFillerAccountRow(
         filler,
         bet.marketId.eventId,
         bet.marketId.period,
         bet.marketId.operator,
         mint,
         programAddress,
      );
      const nettingRole = filler.nettingRoute === NETTING_ROUTE_MODE0_NETTED ? rw(row[4]!) : ro(row[4]!);
      fillerAccounts.push(ro(row[0]!), ro(row[1]!), rw(row[2]!), rw(row[3]!), nettingRole);
   }
   return {
      programAddress,
      accounts: [...baseAccounts, ...fillerAccounts],
      data: encodeAggregatorInstructionData({ kind: 'settleFreebet' }),
   };
}

/**
 * **`settle_freebet_parlay`** — same math as `settle_parlay`, but leftover stake/dust goes to the issuer ATA.
 */
export async function getSettleFreebetParlayIx(
   signer: Address,
   betPda: Address,
   parlay: ParlayBetAccountData,
   issuerAuth: Address,
   earlyLossLegIdx?: number,
   networkOrProgramId?: NetworkOrProgramId,
): Promise<Instruction> {
   if (parlay.promoType !== PROMO_FREEBET) {
      throw new Error('parlay is not a freebet ticket');
   }
   const firstLeg = parlay.legs[0]!.marketId;
   const mint = firstLeg.mint;
   validatePositiveU64(parlay.betId, 'parlay.betId');
   if (earlyLossLegIdx === undefined && parlay.result === BetResult.Pending) {
      throw new Error('parlay.result must be not Pending unless earlyLossLegIdx is provided');
   }
   if (parlay.result === BetResult.CashedOut) {
      throw new Error('parlay.result CashedOut is not settleable');
   }
   const programAddress = resolveAggregatorProgramId(networkOrProgramId);
   const user = parlay.owner;
   const userAta = await getAta(user, mint);
   const [issuerPda] = await getFreebetIssuerPda(issuerAuth, programAddress);
   const issuerAta = await getAta(issuerPda, mint);
   const freebetPda = parlay.promoAccount;
   const [configPda] = await getConfigPda(programAddress);
   const [mmConfigPda] = await getMmConfigPda(parlay.fillerAddress);
   const [mmEncumbrancePda] = await getMmEncumbrancePda(parlay.fillerAddress, mint, programAddress);
   const mmLiabilityAta = await getAta(mmEncumbrancePda, mint);
   const sgpNetted = parlay.nettingModeFlags === NETTING_ROUTE_MODE0_NETTED;
   const mmNettingPdaMeta = sgpNetted
      ? rw((
         await getNettingPda(
            parlay.fillerAddress,
            firstLeg.eventId,
            firstLeg.period,
            firstLeg.operator,
            mint,
            programAddress,
         ))[0],
      )
      : ro(SYSTEM_PROGRAM_ID);
   const resultPda =
      earlyLossLegIdx !== undefined
         ? (await getResultPdaForMarket(parlay.legs[earlyLossLegIdx]!.marketId, programAddress))[0]
         : SYSTEM_PROGRAM_ID;
   const eventSeqPdas = await getParlayLiveEventSeqPdas(parlay.legs, earlyLossLegIdx, programAddress);
   return {
      programAddress,
      accounts: [
         rs(signer),
         rw(betPda),
         rw(parlay.feepayer),
         ro(user),
         rw(userAta),
         rw(issuerAuth),
         rw(issuerPda),
         rw(issuerAta),
         rw(freebetPda),
         ro(configPda),
         ro(programAddress),
         ro(mint),
         ro(SPL_TOKEN_PROGRAM_ID),
         ro(CLOCK_ID),
         ro(parlay.fillerAddress),
         ro(mmConfigPda),
         rw(mmEncumbrancePda),
         rw(mmLiabilityAta),
         mmNettingPdaMeta,
         ro(resultPda),
         ...eventSeqPdas.map((pda) => ro(pda)),
      ],
      data: encodeAggregatorInstructionData({ kind: 'settleFreebetParlay', earlyLossLegIdx }),
   };
}

/**
 * **`settle_boosted_bet`** — normal stake and market-maker profit, then the issuer ATA pays the boost top-up.
 */
export async function getSettleBoostedBetIx(
   signer: Address,
   betPda: Address,
   bet: BetAccountData,
   issuerAuth: Address,
   networkOrProgramId?: NetworkOrProgramId,
): Promise<Instruction> {
   if (bet.promoType !== PROMO_BOOST) {
      throw new Error('bet is not a boost ticket');
   }
   const mint = bet.marketId.mint;
   validatePositiveU64(bet.betId, 'bet.betId');
   if (bet.result === BetResult.CashedOut) {
      throw new Error('bet.result CashedOut is not settleable');
   }
   const programAddress = resolveAggregatorProgramId(networkOrProgramId);
   const user = bet.owner;
   const userAta = await getAta(user, mint);
   const [issuerPda] = await getFreebetIssuerPda(issuerAuth, programAddress);
   const issuerAta = await getAta(issuerPda, mint);
   const boostPda = bet.promoAccount;
   const [configPda] = await getConfigPda(programAddress);
   const resultPda =
      bet.result === BetResult.RolledBack
         ? SYSTEM_PROGRAM_ID
         : (await getResultPdaForMarket(bet.marketId, programAddress))[0];
   const eventSeqPda =
      bet.result === BetResult.RolledBack || bet.eventStateSequence < 2
         ? SYSTEM_PROGRAM_ID
         : (await getEventSeqPda(bet.marketId.operator, bet.marketId.eventId, programAddress))[0];
   const baseAccounts = [
      rs(signer),
      rw(betPda),
      rw(bet.feepayer),
      ro(user),
      rw(userAta),
      rw(issuerAuth),
      rw(issuerPda),
      rw(issuerAta),
      rw(boostPda),
      ro(configPda),
      ro(programAddress),
      ro(mint),
      ro(SPL_TOKEN_PROGRAM_ID),
      ro(CLOCK_ID),
      ro(resultPda),
      ro(eventSeqPda),
   ];
   const fillerAccounts: { address: Address; role: AccountRole }[] = [];
   if (bet.fillers.length === 0 || bet.fillers.length !== bet.numFillers) {
      throw new RangeError(`bet.fillers.length must equal bet.numFillers (${bet.numFillers})`);
   }
   for (const filler of bet.fillers) {
      const row = await settleFillerAccountRow(
         filler,
         bet.marketId.eventId,
         bet.marketId.period,
         bet.marketId.operator,
         mint,
         programAddress,
      );
      const nettingRole = filler.nettingRoute === NETTING_ROUTE_MODE0_NETTED ? rw(row[4]!) : ro(row[4]!);
      fillerAccounts.push(ro(row[0]!), ro(row[1]!), rw(row[2]!), rw(row[3]!), nettingRole);
   }
   return {
      programAddress,
      accounts: [...baseAccounts, ...fillerAccounts],
      data: encodeAggregatorInstructionData({ kind: 'settleBoostedBet' }),
   };
}

/**
 * **`settle_boosted_parlay`** — normal parlay settle, then the issuer ATA pays the boost top-up.
 */
export async function getSettleBoostedParlayIx(
   signer: Address,
   betPda: Address,
   parlay: ParlayBetAccountData,
   issuerAuth: Address,
   earlyLossLegIdx?: number,
   networkOrProgramId?: NetworkOrProgramId,
): Promise<Instruction> {
   if (parlay.promoType !== PROMO_BOOST) {
      throw new Error('parlay is not a boost ticket');
   }
   const firstLeg = parlay.legs[0]!.marketId;
   const mint = firstLeg.mint;
   validatePositiveU64(parlay.betId, 'parlay.betId');
   if (earlyLossLegIdx === undefined && parlay.result === BetResult.Pending) {
      throw new Error('parlay.result must be not Pending unless earlyLossLegIdx is provided');
   }
   if (parlay.result === BetResult.CashedOut) {
      throw new Error('parlay.result CashedOut is not settleable');
   }
   const programAddress = resolveAggregatorProgramId(networkOrProgramId);
   const user = parlay.owner;
   const userAta = await getAta(user, mint);
   const [issuerPda] = await getFreebetIssuerPda(issuerAuth, programAddress);
   const issuerAta = await getAta(issuerPda, mint);
   const boostPda = parlay.promoAccount;
   const [configPda] = await getConfigPda(programAddress);
   const [mmConfigPda] = await getMmConfigPda(parlay.fillerAddress);
   const [mmEncumbrancePda] = await getMmEncumbrancePda(parlay.fillerAddress, mint, programAddress);
   const mmLiabilityAta = await getAta(mmEncumbrancePda, mint);
   const sgpNetted = parlay.nettingModeFlags === NETTING_ROUTE_MODE0_NETTED;
   const mmNettingPdaMeta = sgpNetted
      ? rw((
         await getNettingPda(
            parlay.fillerAddress,
            firstLeg.eventId,
            firstLeg.period,
            firstLeg.operator,
            mint,
            programAddress,
         ))[0],
      )
      : ro(SYSTEM_PROGRAM_ID);
   const resultPda =
      earlyLossLegIdx !== undefined
         ? (await getResultPdaForMarket(parlay.legs[earlyLossLegIdx]!.marketId, programAddress))[0]
         : SYSTEM_PROGRAM_ID;
   const eventSeqPdas = await getParlayLiveEventSeqPdas(parlay.legs, earlyLossLegIdx, programAddress);
   return {
      programAddress,
      accounts: [
         rs(signer),
         rw(betPda),
         rw(parlay.feepayer),
         ro(user),
         rw(userAta),
         rw(issuerAuth),
         rw(issuerPda),
         rw(issuerAta),
         rw(boostPda),
         ro(configPda),
         ro(programAddress),
         ro(mint),
         ro(SPL_TOKEN_PROGRAM_ID),
         ro(CLOCK_ID),
         ro(parlay.fillerAddress),
         ro(mmConfigPda),
         rw(mmEncumbrancePda),
         rw(mmLiabilityAta),
         mmNettingPdaMeta,
         ro(resultPda),
         ...eventSeqPdas.map((pda) => ro(pda)),
      ],
      data: encodeAggregatorInstructionData({ kind: 'settleBoostedParlay', earlyLossLegIdx }),
   };
}

/**
 * **`create_netting_account`** — MM admin creates Mode 0 netting PDA for `(mmProgram, eventId, period, operator, mint)`.
 */
