import {
   type Address,
   AccountRole,
   type Instruction
} from '@solana/kit';
import {
   NETTING_MODE_FLAG_SGP_NETTED,
   PROMO_BOOST,
   PROMO_FREEBET,
   SPL_ASSOCIATED_TOKEN_PROGRAM_ID,
   SPL_TOKEN_PROGRAM_ID,
   SYSTEM_PROGRAM_ID,
   CLOCK_ID,
} from '../constants.js';
import { getAggregatorProgramId } from '../network.js';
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
} from '../helpers/index.js';
import {
   BetResult,
   type BetAccountData,
   type ParlayBetAccountData,
} from '../types.js';
import {
   validatePositiveU64,
} from '../validate.js';

import {
   encodeAggregatorInstructionData,
   ro,
   rs,
   rw,
   settleFillerAccountRow,
} from './shared.js';


export async function getSettleBetIx(
   signer: Address,
   betPda: Address,
   bet: BetAccountData,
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
   const mint = bet.marketId.mint;
   const user = bet.owner;
   const userAta = await getAta(user, mint, SPL_TOKEN_PROGRAM_ID, SPL_ASSOCIATED_TOKEN_PROGRAM_ID);
   const [configPda] = await getConfigPda();
   const [cashoutEscrowPda] = await getCashoutEscrowPda(user, bet.betId, false);
   const resultPda =
      bet.result === BetResult.RolledBack
         ? SYSTEM_PROGRAM_ID
         : (await getResultPdaForMarket(bet.marketId))[0];
   const eventSeqPda =
      bet.result === BetResult.RolledBack || bet.marketId.isPregame
         ? SYSTEM_PROGRAM_ID
         : (await getEventSeqPda(bet.marketId.operator, bet.marketId.eventId))[0];
   const baseAccounts = [
      rs(signer),
      rw(betPda),
      rw(bet.feepayer),
      ro(user),
      rw(userAta),
      ro(configPda),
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
      );
      const nettingRole = filler.isPotentiallyNetted ? rw(row[4]!) : ro(row[4]!);
      fillerAccounts.push(ro(row[0]!), ro(row[1]!), rw(row[2]!), rw(row[3]!), nettingRole);
   }
   return {
      programAddress: getAggregatorProgramId(),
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
   const firstLeg = parlay.legs[0]!.marketId;
   const mint = firstLeg.mint;
   const user = parlay.owner;
   const userAta = await getAta(user, mint, SPL_TOKEN_PROGRAM_ID, SPL_ASSOCIATED_TOKEN_PROGRAM_ID);
   const [configPda] = await getConfigPda();
   const [mmConfigPda] = await getMmConfigPda(parlay.fillerAddress);
   const [mmEncumbrancePda] = await getMmEncumbrancePda(parlay.fillerAddress, mint);
   const mmLiabilityTokenAccount = await getAta(
      mmEncumbrancePda,
      mint,
      SPL_TOKEN_PROGRAM_ID,
      SPL_ASSOCIATED_TOKEN_PROGRAM_ID,
   );
   const [cashoutEscrowPda] = await getCashoutEscrowPda(user, parlay.betId, true);
   const sgpNetted = (parlay.nettingModeFlags & NETTING_MODE_FLAG_SGP_NETTED) !== 0;
   const mmNettingPdaMeta = sgpNetted
      ? rw((
         await getNettingPda(
            parlay.fillerAddress,
            firstLeg.eventId,
            firstLeg.period,
            firstLeg.operator,
            mint,
         ))[0],
      )
      : ro(SYSTEM_PROGRAM_ID);
   const resultPda =
      earlyLossLegIdx !== undefined
         ? (await getResultPdaForMarket(parlay.legs[earlyLossLegIdx]!.marketId))[0]
         : SYSTEM_PROGRAM_ID;
   const eventSeqPdas = await getParlayLiveEventSeqPdas(parlay.legs, earlyLossLegIdx);
   const accounts = [
      rs(signer),
      rw(betPda),
      rw(parlay.feepayer),
      ro(user),
      rw(userAta),
      ro(configPda),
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
      programAddress: getAggregatorProgramId(),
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
): Promise<Instruction> {
   if (bet.promoType !== PROMO_FREEBET) {
      throw new Error('bet is not a freebet ticket');
   }
   const mint = bet.marketId.mint;
   validatePositiveU64(bet.betId, 'bet.betId');
   if (bet.result === BetResult.CashedOut) {
      throw new Error('bet.result CashedOut is not settleable');
   }
   const user = bet.owner;
   const userAta = await getAta(user, mint);
   const [issuerPda] = await getFreebetIssuerPda(issuerAuth);
   const issuerAta = await getAta(issuerPda, mint);
   const freebetPda = bet.promoAccount;
   const [configPda] = await getConfigPda();
   const resultPda =
      bet.result === BetResult.RolledBack
         ? SYSTEM_PROGRAM_ID
         : (await getResultPdaForMarket(bet.marketId))[0];
   const eventSeqPda =
      bet.result === BetResult.RolledBack || bet.marketId.isPregame
         ? SYSTEM_PROGRAM_ID
         : (await getEventSeqPda(bet.marketId.operator, bet.marketId.eventId))[0];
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
      );
      const nettingRole = filler.isPotentiallyNetted ? rw(row[4]!) : ro(row[4]!);
      fillerAccounts.push(ro(row[0]!), ro(row[1]!), rw(row[2]!), rw(row[3]!), nettingRole);
   }
   return {
      programAddress: getAggregatorProgramId(),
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
   const user = parlay.owner;
   const userAta = await getAta(user, mint);
   const [issuerPda] = await getFreebetIssuerPda(issuerAuth);
   const issuerAta = await getAta(issuerPda, mint);
   const freebetPda = parlay.promoAccount;
   const [configPda] = await getConfigPda();
   const [mmConfigPda] = await getMmConfigPda(parlay.fillerAddress);
   const [mmEncumbrancePda] = await getMmEncumbrancePda(parlay.fillerAddress, mint);
   const mmLiabilityAta = await getAta(mmEncumbrancePda, mint);
   const sgpNetted = (parlay.nettingModeFlags & NETTING_MODE_FLAG_SGP_NETTED) !== 0;
   const mmNettingPdaMeta = sgpNetted
      ? rw((
         await getNettingPda(
            parlay.fillerAddress,
            firstLeg.eventId,
            firstLeg.period,
            firstLeg.operator,
            mint,
         ))[0],
      )
      : ro(SYSTEM_PROGRAM_ID);
   const resultPda =
      earlyLossLegIdx !== undefined
         ? (await getResultPdaForMarket(parlay.legs[earlyLossLegIdx]!.marketId))[0]
         : SYSTEM_PROGRAM_ID;
   const eventSeqPdas = await getParlayLiveEventSeqPdas(parlay.legs, earlyLossLegIdx);
   return {
      programAddress: getAggregatorProgramId(),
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
): Promise<Instruction> {
   if (bet.promoType !== PROMO_BOOST) {
      throw new Error('bet is not a boost ticket');
   }
   const mint = bet.marketId.mint;
   validatePositiveU64(bet.betId, 'bet.betId');
   if (bet.result === BetResult.CashedOut) {
      throw new Error('bet.result CashedOut is not settleable');
   }
   const user = bet.owner;
   const userAta = await getAta(user, mint);
   const [issuerPda] = await getFreebetIssuerPda(issuerAuth);
   const issuerAta = await getAta(issuerPda, mint);
   const boostPda = bet.promoAccount;
   const [configPda] = await getConfigPda();
   const resultPda =
      bet.result === BetResult.RolledBack
         ? SYSTEM_PROGRAM_ID
         : (await getResultPdaForMarket(bet.marketId))[0];
   const eventSeqPda =
      bet.result === BetResult.RolledBack || bet.marketId.isPregame
         ? SYSTEM_PROGRAM_ID
         : (await getEventSeqPda(bet.marketId.operator, bet.marketId.eventId))[0];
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
      );
      const nettingRole = filler.isPotentiallyNetted ? rw(row[4]!) : ro(row[4]!);
      fillerAccounts.push(ro(row[0]!), ro(row[1]!), rw(row[2]!), rw(row[3]!), nettingRole);
   }
   return {
      programAddress: getAggregatorProgramId(),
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
   const user = parlay.owner;
   const userAta = await getAta(user, mint);
   const [issuerPda] = await getFreebetIssuerPda(issuerAuth);
   const issuerAta = await getAta(issuerPda, mint);
   const boostPda = parlay.promoAccount;
   const [configPda] = await getConfigPda();
   const [mmConfigPda] = await getMmConfigPda(parlay.fillerAddress);
   const [mmEncumbrancePda] = await getMmEncumbrancePda(parlay.fillerAddress, mint);
   const mmLiabilityAta = await getAta(mmEncumbrancePda, mint);
   const sgpNetted = (parlay.nettingModeFlags & NETTING_MODE_FLAG_SGP_NETTED) !== 0;
   const mmNettingPdaMeta = sgpNetted
      ? rw((
         await getNettingPda(
            parlay.fillerAddress,
            firstLeg.eventId,
            firstLeg.period,
            firstLeg.operator,
            mint,
         ))[0],
      )
      : ro(SYSTEM_PROGRAM_ID);
   const resultPda =
      earlyLossLegIdx !== undefined
         ? (await getResultPdaForMarket(parlay.legs[earlyLossLegIdx]!.marketId))[0]
         : SYSTEM_PROGRAM_ID;
   const eventSeqPdas = await getParlayLiveEventSeqPdas(parlay.legs, earlyLossLegIdx);
   return {
      programAddress: getAggregatorProgramId(),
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
