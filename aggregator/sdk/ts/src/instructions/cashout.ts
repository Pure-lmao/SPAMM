import {
   type Address,
   AccountRole,
   type Instruction
} from '@solana/kit';
import {
   MAX_NUMBER_OF_MMS,
   MAX_NUMBER_OF_MMS_PROXY,
   NETTING_MODE_FLAG_SGP_NETTED,
   PROMO_BOOST,
   PROMO_FREEBET,
   SPL_ASSOCIATED_TOKEN_PROGRAM_ID,
   SPL_TOKEN_PROGRAM_ID,
   SYSVAR_RENT_ID,
   SYSTEM_PROGRAM_ID,
   CLOCK_ID,
} from '../constants.js';
import { getAggregatorProgramId } from '../network.js';
import {
   getAta,
   getBetPda,
   getCashoutEscrowPda,
   getCashoutPda,
   getCashoutParlayPda,
   getConfigPda,
   getEventSeqPda,
   getEventStatePda,
   getMmConfigPda,
   getMmEncumbrancePda,
   getMmMarketDataPda,
   getNettingPda,
   getMmInfoPda,
   getParlayBetPda,
   getParlayLiveEventSeqPdas,
   getResultPdaForMarket,
} from '../helpers/index.js';
import {
   BetResult,
   type BetAccountData,
   type CashoutAccountData,
   type CashoutEscrowAccountData,
   type CashoutParlayAccountData,
   type FillBetIxData,
   type FillCashoutIxData,
   type FillParlayCashoutIxData,
   type FillRfqCashoutIxData,
   type FillRfqParlayCashoutIxData,
   type MarketId,
   type ParlayBetAccountData,
} from '../types.js';
import {
   validateFillCashoutIxData,
   validateFillParlayCashoutIxData,
   validateFillRfqCashoutIxData,
   validateFillRfqParlayCashoutIxData,
   validateMarketId,
   validatePositiveU64,
   cashoutRequiresDelay,
   parlayCashoutRequiresDelay,
} from '../validate.js';

import {
   cashoutEscrowAccountMetas,
   encodeAggregatorInstructionData,
   frontendMeta,
   ro,
   rs,
   rw,
   settleFillerAccountRow,
   ws,
   type FrontendAccount,
} from './shared.js';


export async function getFillCashoutIx(
   fill: FillCashoutIxData,
   feepayer: Address,
   bet: BetAccountData,
   marketId: MarketId,
   fillingMm: Address,
   mmPrograms: readonly Address[],
   frontend: FrontendAccount = { address: SYSTEM_PROGRAM_ID },
): Promise<Instruction> {
   validateFillCashoutIxData(fill, 'fill', {
      isPregame: marketId.isPregame,
      origEventStateSequence: bet.eventStateSequence,
   });
   validateMarketId(marketId, 'marketId');
   if (bet.betId !== fill.origBetId) {
      throw new RangeError('bet.betId must equal fill.origBetId');
   }
   if (bet.promoType === PROMO_FREEBET || bet.promoType === PROMO_BOOST) {
      throw new RangeError('cannot cash out a promo ticket');
   }
   const mint = bet.marketId.mint;
   if (mmPrograms.length === 0 || mmPrograms.length > MAX_NUMBER_OF_MMS) {
      throw new RangeError(`mmPrograms.length must be in [1, ${MAX_NUMBER_OF_MMS}]`);
   }
   if (!mmPrograms.includes(fillingMm)) {
      throw new RangeError('fillingMm must be included in mmPrograms');
   }
   const user = bet.owner;
   const userAta = await getAta(user, mint);
   const [betPda] = await getBetPda(user, fill.origBetId);
   const [cashoutPda] = await getCashoutPda(fillingMm, fill.cashoutId);
   const delay = cashoutRequiresDelay(
      marketId.isPregame,
      bet.eventStateSequence,
      fill.eventStateSequence,
   );
   const [escrowPdaMeta, escrowAtaMeta] = await cashoutEscrowAccountMetas(
      user,
      fill.origBetId,
      delay,
      mint,
      false,
   );
   const [configPda] = await getConfigPda();
   const accounts = [
      ws(feepayer),
      frontendMeta(frontend),
      rw(bet.feepayer),
      rs(user),
      rw(userAta),
      rw(betPda),
      rw(cashoutPda),
      escrowPdaMeta,
      escrowAtaMeta,
      ro(configPda),
      ro(mint),
      ro(SPL_TOKEN_PROGRAM_ID),
      ro(SPL_ASSOCIATED_TOKEN_PROGRAM_ID),
      ro(SYSVAR_RENT_ID),
      ro(SYSTEM_PROGRAM_ID),
      ro(CLOCK_ID),
   ];
   for (const mmProgram of mmPrograms) {
      const [mmConfigPda] = await getMmConfigPda(mmProgram);
      const [eventStatePda] = await getEventStatePda(mmProgram, marketId.eventId);
      const [marketDataPda] = await getMmMarketDataPda(mmProgram, marketId);
      const [mmEncumbrancePda] = await getMmEncumbrancePda(mmProgram, mint);
      const mmLiabilityAta = await getAta(mmEncumbrancePda, mint);
      const mmTokenAta = await getAta(mmConfigPda, mint);
      const [mmInfoPda] = await getMmInfoPda(mmProgram);
      const selfFiller = !delay
         ? bet.fillers.find((f) => f.mmAddress === mmProgram && f.isPotentiallyNetted)
         : undefined;
      const mmNettingPdaMeta = selfFiller
         ? rw((
            await getNettingPda(
               mmProgram,
               marketId.eventId,
               marketId.period,
               marketId.operator,
               mint,
            ))[0],
         )
         : ro(SYSTEM_PROGRAM_ID);
      accounts.push(
         ro(mmProgram),
         rw(mmConfigPda),
         rw(eventStatePda),
         rw(marketDataPda),
         rw(mmEncumbrancePda),
         rw(mmLiabilityAta),
         rw(mmTokenAta),
         rw(mmInfoPda),
         mmNettingPdaMeta,
      );
   }
   return {
      programAddress: getAggregatorProgramId(),
      accounts,
      data: encodeAggregatorInstructionData({ kind: 'fillCashout', data: fill }),
   };
}

/**
 * **`fill_parlay_cashout`** — single-MM auction cashout of a parlay ticket.
 * Same first **16** accounts as {@link getFillCashoutIx}, then 7 MM accounts (`mm_netting_pda` at idx 6) + 2 per leg.
 * Free liability covers as much of the quoted payment as possible; the MM CPI sends the remainder.
 *
 * @param parlay - **TS:** {@link ParlayBetAccountData} — original ticket; `parlay.feepayer` is the rent dest on full pregame close.
 */
export async function getFillParlayCashoutIx(
   fill: FillParlayCashoutIxData,
   feepayer: Address,
   parlay: ParlayBetAccountData,
   marketIds: MarketId[],
   fillingMm: Address,
   frontend: FrontendAccount = { address: SYSTEM_PROGRAM_ID },
): Promise<Instruction> {
   if (parlay.legs.length !== fill.numLegs) {
      throw new RangeError('parlay.legs.length must equal fill.numLegs');
   }
   validateFillParlayCashoutIxData(fill, 'fill', {
      origLegSequences: parlay.legs.map((leg) => leg.eventStateSequence),
   });
   if (parlay.betId !== fill.origBetId) {
      throw new RangeError('parlay.betId must equal fill.origBetId');
   }
   if (parlay.promoType === PROMO_FREEBET || parlay.promoType === PROMO_BOOST) {
      throw new RangeError('cannot cash out a promo ticket');
   }
   const mint = parlay.legs[0]!.marketId.mint;
   if (marketIds.length !== fill.numLegs) {
      throw new RangeError('marketIds.length must equal fill.numLegs');
   }
   const user = parlay.owner;
   const userAta = await getAta(user, mint);
   const [betPda] = await getParlayBetPda(user, fill.origBetId);
   const [cashoutPda] = await getCashoutParlayPda(fillingMm, fill.cashoutId);
   const delay = parlayCashoutRequiresDelay(parlay.legs, fill.snapshots);
   const [escrowPdaMeta, escrowAtaMeta] = await cashoutEscrowAccountMetas(
      user,
      fill.origBetId,
      delay,
      mint,
      true,
   );
   const [configPda] = await getConfigPda();
   const [mmConfigPda] = await getMmConfigPda(fillingMm);
   const [mmEncumbrancePda] = await getMmEncumbrancePda(fillingMm, mint);
   const mmLiabilityAta = await getAta(mmEncumbrancePda, mint);
   const mmTokenAta = await getAta(mmConfigPda, mint);
   const [mmInfoPda] = await getMmInfoPda(fillingMm);
   const sgpNetted = (parlay.nettingModeFlags & NETTING_MODE_FLAG_SGP_NETTED) !== 0;
   const firstLeg = parlay.legs[0]!.marketId;
   const mmNettingPdaMeta = !delay && parlay.fillerAddress === fillingMm && sgpNetted
      ? rw((
         await getNettingPda(
            fillingMm,
            firstLeg.eventId,
            firstLeg.period,
            firstLeg.operator,
            mint,
         ))[0],
      )
      : ro(SYSTEM_PROGRAM_ID);
   const legAccounts: { address: Address; role: AccountRole }[] = [];
   for (const mid of marketIds) {
      const [marketDataPda] = await getMmMarketDataPda(fillingMm, mid);
      const [eventStatePda] = await getEventStatePda(fillingMm, mid.eventId);
      legAccounts.push(ro(marketDataPda), ro(eventStatePda));
   }
   return {
      programAddress: getAggregatorProgramId(),
      accounts: [
         ws(feepayer),
         frontendMeta(frontend),
         rw(parlay.feepayer),
         rs(user),
         rw(userAta),
         rw(betPda),
         rw(cashoutPda),
         escrowPdaMeta,
         escrowAtaMeta,
         ro(configPda),
         ro(mint),
         ro(SPL_TOKEN_PROGRAM_ID),
         ro(SPL_ASSOCIATED_TOKEN_PROGRAM_ID),
         ro(SYSVAR_RENT_ID),
         ro(SYSTEM_PROGRAM_ID),
         ro(CLOCK_ID),
         ro(fillingMm),
         rw(mmConfigPda),
         rw(mmEncumbrancePda),
         rw(mmLiabilityAta),
         rw(mmTokenAta),
         rw(mmInfoPda),
         mmNettingPdaMeta,
         ...legAccounts,
      ],
      data: encodeAggregatorInstructionData({ kind: 'fillParlayCashout', data: fill }),
   };
}

/**
 * **`fill_rfq_cashout`** — RFQ cashout of a single bet (one MM).
 * Signed `maxPayment` is the full cash; the MM CPI `amount_to_send` is the remainder after free liability.
 *
 * @param bet - **TS:** {@link BetAccountData} — original ticket; `bet.feepayer` is the rent dest on full pregame close.
 */
export async function getFillRfqCashoutIx(
   fill: FillRfqCashoutIxData,
   feepayer: Address,
   bet: BetAccountData,
   marketId: MarketId,
   mmProgram: Address,
   frontend: FrontendAccount = { address: SYSTEM_PROGRAM_ID },
): Promise<Instruction> {
   validateFillRfqCashoutIxData(fill, 'fill', undefined, {
      isPregame: marketId.isPregame,
      origEventStateSequence: bet.eventStateSequence,
   });
   validateMarketId(marketId, 'marketId');
   if (bet.betId !== fill.origBetId) {
      throw new RangeError('bet.betId must equal fill.origBetId');
   }
   if (bet.promoType === PROMO_FREEBET || bet.promoType === PROMO_BOOST) {
      throw new RangeError('cannot cash out a promo ticket');
   }
   const mint = bet.marketId.mint;
   const user = bet.owner;
   const userAta = await getAta(user, mint);
   const [betPda] = await getBetPda(user, fill.origBetId);
   const [cashoutPda] = await getCashoutPda(mmProgram, fill.cashoutId);
   const delay = cashoutRequiresDelay(
      marketId.isPregame,
      bet.eventStateSequence,
      fill.eventStateSequence,
   );
   const [escrowPdaMeta, escrowAtaMeta] = await cashoutEscrowAccountMetas(
      user,
      fill.origBetId,
      delay,
      mint,
      false,
   );
   const [configPda] = await getConfigPda();
   const [mmConfigPda] = await getMmConfigPda(mmProgram);
   const [eventStatePda] = await getEventStatePda(mmProgram, marketId.eventId);
   const [marketDataPda] = await getMmMarketDataPda(mmProgram, marketId);
   const [mmEncumbrancePda] = await getMmEncumbrancePda(mmProgram, mint);
   const mmLiabilityAta = await getAta(mmEncumbrancePda, mint);
   const mmTokenAta = await getAta(mmConfigPda, mint);
   const [mmInfoPda] = await getMmInfoPda(mmProgram);
   const selfFiller = !delay
      ? bet.fillers.find((f) => f.mmAddress === mmProgram && f.isPotentiallyNetted)
      : undefined;
   const mmNettingPdaMeta = selfFiller
      ? rw((
         await getNettingPda(
            mmProgram,
            marketId.eventId,
            marketId.period,
            marketId.operator,
            mint,
         ))[0],
      )
      : ro(SYSTEM_PROGRAM_ID);
   return {
      programAddress: getAggregatorProgramId(),
      accounts: [
         ws(feepayer),
         frontendMeta(frontend),
         rw(bet.feepayer),
         rs(user),
         rw(userAta),
         rw(betPda),
         rw(cashoutPda),
         escrowPdaMeta,
         escrowAtaMeta,
         ro(configPda),
         ro(mint),
         ro(SPL_TOKEN_PROGRAM_ID),
         ro(SPL_ASSOCIATED_TOKEN_PROGRAM_ID),
         ro(SYSVAR_RENT_ID),
         ro(SYSTEM_PROGRAM_ID),
         ro(CLOCK_ID),
         ro(mmProgram),
         rw(mmConfigPda),
         rw(eventStatePda),
         rw(marketDataPda),
         rw(mmEncumbrancePda),
         rw(mmLiabilityAta),
         rw(mmTokenAta),
         rw(mmInfoPda),
         mmNettingPdaMeta,
      ],
      data: encodeAggregatorInstructionData({ kind: 'fillRfqCashout', data: fill }),
   };
}

/**
 * **`fill_rfq_parlay_cashout`** — RFQ cashout of a parlay ticket (one MM).
 *
 * Same first **16** fixed accounts as other cashouts, then **exactly 7** MM
 * accounts (program, config, encumbrance, liability ATA, MM ATA, RFQ register, netting PDA). No per-leg
 * market-data / event-state accounts — legs are in the signed RFQ message.
 * Signed `maxPayment` is the full cash; the MM CPI `amount_to_send` is the remainder after free liability.
 *
 * @param parlay - **TS:** {@link ParlayBetAccountData} — original ticket; `parlay.feepayer` is the rent dest on full pregame close.
 */
export async function getFillRfqParlayCashoutIx(
   fill: FillRfqParlayCashoutIxData,
   feepayer: Address,
   parlay: ParlayBetAccountData,
   marketIds: MarketId[],
   fillingMm: Address,
   frontend: FrontendAccount = { address: SYSTEM_PROGRAM_ID },
): Promise<Instruction> {
   if (parlay.legs.length !== fill.numLegs) {
      throw new RangeError('parlay.legs.length must equal fill.numLegs');
   }
   validateFillRfqParlayCashoutIxData(fill, 'fill', undefined, {
      origLegSequences: parlay.legs.map((leg) => leg.eventStateSequence),
   });
   if (parlay.betId !== fill.origBetId) {
      throw new RangeError('parlay.betId must equal fill.origBetId');
   }
   if (parlay.promoType === PROMO_FREEBET || parlay.promoType === PROMO_BOOST) {
      throw new RangeError('cannot cash out a promo ticket');
   }
   const mint = parlay.legs[0]!.marketId.mint;
   if (marketIds.length !== fill.numLegs) {
      throw new RangeError('marketIds.length must equal fill.numLegs');
   }
   const user = parlay.owner;
   const userAta = await getAta(user, mint);
   const [betPda] = await getParlayBetPda(user, fill.origBetId);
   const [cashoutPda] = await getCashoutParlayPda(fillingMm, fill.cashoutId);
   const delay = parlayCashoutRequiresDelay(parlay.legs, fill.snapshots);
   const [escrowPdaMeta, escrowAtaMeta] = await cashoutEscrowAccountMetas(
      user,
      fill.origBetId,
      delay,
      mint,
      true,
   );
   const [configPda] = await getConfigPda();
   const [mmConfigPda] = await getMmConfigPda(fillingMm);
   const [mmEncumbrancePda] = await getMmEncumbrancePda(fillingMm, mint);
   const mmLiabilityAta = await getAta(mmEncumbrancePda, mint);
   const mmTokenAta = await getAta(mmConfigPda, mint);
   const [mmInfoPda] = await getMmInfoPda(fillingMm);
   const sgpNetted = (parlay.nettingModeFlags & NETTING_MODE_FLAG_SGP_NETTED) !== 0;
   const firstLeg = parlay.legs[0]!.marketId;
   const mmNettingPdaMeta = !delay && parlay.fillerAddress === fillingMm && sgpNetted
      ? rw((
         await getNettingPda(
            fillingMm,
            firstLeg.eventId,
            firstLeg.period,
            firstLeg.operator,
            mint,
         ))[0],
      )
      : ro(SYSTEM_PROGRAM_ID);
   return {
      programAddress: getAggregatorProgramId(),
      accounts: [
         ws(feepayer),
         frontendMeta(frontend),
         rw(parlay.feepayer),
         rs(user),
         rw(userAta),
         rw(betPda),
         rw(cashoutPda),
         escrowPdaMeta,
         escrowAtaMeta,
         ro(configPda),
         ro(mint),
         ro(SPL_TOKEN_PROGRAM_ID),
         ro(SPL_ASSOCIATED_TOKEN_PROGRAM_ID),
         ro(SYSVAR_RENT_ID),
         ro(SYSTEM_PROGRAM_ID),
         ro(CLOCK_ID),
         ro(fillingMm),
         rw(mmConfigPda),
         rw(mmEncumbrancePda),
         rw(mmLiabilityAta),
         rw(mmTokenAta),
         rw(mmInfoPda),
         mmNettingPdaMeta,
      ],
      data: encodeAggregatorInstructionData({ kind: 'fillRfqParlayCashout', data: fill }),
   };
}

/**
 * **`claim_cashout_escrow`** — permissionless claim after `LIVE_CASHOUT_DELAY`.
 * Also unwinds deferred live self-fill slices (closing or zeroing `cashout_pda` in place).
 *
 * @param feepayer - **TS:** `Address` — writable signer paying tx fees. **Rust:** `feepayer` (writable signer); not the rent destination.
 * @param escrow - **TS:** {@link CashoutEscrow} — decoded escrow; `escrow.feepayer` is passed as writable `rent_recipient`.
 * @param ticket - **TS:** original {@link BetAccountData} or {@link ParlayBetAccountData}; `ticket.feepayer` receives orig PDA/ATA rent on full cashout.
 * @param mmNettingPda - Optional Mode 0 netting PDA for netted self-fills (defaults to `SYSTEM_PROGRAM_ID`).
 */
export async function getClaimCashoutEscrowIx(
   feepayer: Address,
   escrow: CashoutEscrowAccountData,
   ticket: Pick<BetAccountData, 'feepayer'> | Pick<ParlayBetAccountData, 'feepayer'>,
   mint: Address,
   mmNettingPda: Address = SYSTEM_PROGRAM_ID,
): Promise<Instruction> {
   const user = escrow.owner;
   const userAta = await getAta(user, mint);
   const [escrowPda] = await getCashoutEscrowPda(user, escrow.origBetId, escrow.isParlay);
   const escrowAta = await getAta(escrowPda, mint);
   const [originalBetPda] = escrow.isParlay
      ? await getParlayBetPda(user, escrow.origBetId)
      : await getBetPda(user, escrow.origBetId);
   const [cashoutPda] = escrow.isParlay
      ? await getCashoutParlayPda(escrow.marketMaker, escrow.cashoutId)
      : await getCashoutPda(escrow.marketMaker, escrow.cashoutId);
   const [configPda] = await getConfigPda();
   const [mmEncumbrancePda] = await getMmEncumbrancePda(escrow.marketMaker, mint);
   const mmNettingPdaMeta = mmNettingPda !== SYSTEM_PROGRAM_ID
      ? rw(mmNettingPda)
      : ro(SYSTEM_PROGRAM_ID);
   return {
      programAddress: getAggregatorProgramId(),
      accounts: [
         ws(feepayer),
         rw(escrow.feepayer),
         rw(ticket.feepayer),
         ro(user),
         rw(userAta),
         rw(escrowPda),
         rw(escrowAta),
         rw(originalBetPda),
         rw(cashoutPda),
         ro(configPda),
         ro(mint),
         ro(SPL_TOKEN_PROGRAM_ID),
         ro(SYSTEM_PROGRAM_ID),
         ro(CLOCK_ID),
         rw(mmEncumbrancePda),
         mmNettingPdaMeta,
      ],
      data: encodeAggregatorInstructionData({ kind: 'claimCashoutEscrow' }),
   };
}

/**
 * **`revert_cashout`** — permissionless revert when original or cashout is RolledBack.
 * Returns escrowed payment to the filling MM **liability ATA** (authority = encumbrance PDA).
 *
 * @param feepayer - **TS:** `Address` — writable signer paying tx fees. **Rust:** `feepayer` (writable signer); not the rent destination.
 * @param escrow - **TS:** {@link CashoutEscrow} — decoded escrow; `escrow.feepayer` is passed as writable `rent_recipient`.
 */
export async function getRevertCashoutIx(
   feepayer: Address,
   escrow: CashoutEscrowAccountData,
   mint: Address,
): Promise<Instruction> {
   const user = escrow.owner;
   const userAta = await getAta(user, mint);
   const [originalBetPda] = escrow.isParlay
      ? await getParlayBetPda(user, escrow.origBetId)
      : await getBetPda(user, escrow.origBetId);
   const [cashoutPda] = escrow.isParlay
      ? await getCashoutParlayPda(escrow.marketMaker, escrow.cashoutId)
      : await getCashoutPda(escrow.marketMaker, escrow.cashoutId);
   const [escrowPda] = await getCashoutEscrowPda(user, escrow.origBetId, escrow.isParlay);
   const escrowAta = await getAta(escrowPda, mint);
   const [mmConfigPda] = await getMmConfigPda(escrow.marketMaker);
   const [mmEncumbrancePda] = await getMmEncumbrancePda(escrow.marketMaker, mint);
   const mmLiabilityAta = await getAta(mmEncumbrancePda, mint);
   const [configPda] = await getConfigPda();
   return {
      programAddress: getAggregatorProgramId(),
      accounts: [
         ws(feepayer),
         rw(escrow.feepayer),
         ro(user),
         rw(userAta),
         rw(originalBetPda),
         rw(cashoutPda),
         rw(escrowPda),
         rw(escrowAta),
         ro(escrow.marketMaker),
         ro(mmConfigPda),
         rw(mmEncumbrancePda),
         rw(mmLiabilityAta),
         ro(configPda),
         ro(mint),
         ro(SPL_TOKEN_PROGRAM_ID),
         ro(SYSTEM_PROGRAM_ID),
      ],
      data: encodeAggregatorInstructionData({ kind: 'revertCashout' }),
   };
}

/**
 * **`get_cashout_quote_proxy`** — soft-fail cashout quote auction; return `ProxyCashoutQuoteData[]`.
 */

export async function getSettleCashoutIx(
   signer: Address,
   cashoutPda: Address,
   cashout: CashoutAccountData,
): Promise<Instruction> {
   validatePositiveU64(cashout.cashoutId, 'cashout.cashoutId');
   if (cashout.result === BetResult.CashedOut) {
      throw new Error('cashout.result CashedOut is not settleable');
   }
   const mint = cashout.marketId.mint;
   const [encumbrancePda] = await getMmEncumbrancePda(cashout.mm, mint);
   const liabilityAta = await getAta(encumbrancePda, mint);
   const [configPda] = await getConfigPda();
   const [cashoutEscrowPda] = await getCashoutEscrowPda(cashout.origOwner, cashout.origBetId, false);
   const resultPda =
      cashout.result === BetResult.RolledBack
         ? SYSTEM_PROGRAM_ID
         : (await getResultPdaForMarket(cashout.marketId))[0];
   const eventSeqPda =
      cashout.result === BetResult.RolledBack || cashout.marketId.isPregame
         ? SYSTEM_PROGRAM_ID
         : (await getEventSeqPda(cashout.marketId.operator, cashout.marketId.eventId))[0];
   const baseAccounts = [
      rs(signer),
      rw(cashoutPda),
      rw(cashout.feepayer),
      ro(cashout.mm),
      rw(liabilityAta),
      ro(configPda),
      ro(mint),
      ro(SPL_TOKEN_PROGRAM_ID),
      ro(cashoutEscrowPda),
      rw(encumbrancePda),
      ro(resultPda),
      ro(eventSeqPda),
   ];
   const fillerAccounts: { address: Address; role: AccountRole }[] = [];
   if (cashout.fillers.length === 0 || cashout.fillers.length !== cashout.numFillers) {
      throw new RangeError(`cashout.fillers.length must equal cashout.numFillers (${cashout.numFillers})`);
   }
   for (const filler of cashout.fillers) {
      const row = await settleFillerAccountRow(
         filler,
         cashout.marketId.eventId,
         cashout.marketId.period,
         cashout.marketId.operator,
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
 * **`settle_parlay`** for a cashout-parlay ticket — same discriminator as {@link getSettleParlayIx}.
 * Payout lands in the filling MM **liability ATA**; escrow is `origOwner` + `origBetId`;
 * `dest_encumbrance` is the filling MM encumbrance PDA. Filler accounts are the **original** parlay MM.
 */
export async function getSettleCashoutParlayIx(
   signer: Address,
   cashoutPda: Address,
   cashout: CashoutParlayAccountData,
   earlyLossLegIdx?: number,
): Promise<Instruction> {
   validatePositiveU64(cashout.cashoutId, 'cashout.cashoutId');
   if (earlyLossLegIdx === undefined && cashout.result === BetResult.Pending) {
      throw new Error('cashout.result must be not Pending unless earlyLossLegIdx is provided');
   }
   if (cashout.result === BetResult.CashedOut) {
      throw new Error('cashout.result CashedOut is not settleable');
   }
   const firstLeg = cashout.legs[0]!.marketId;
   const mint = firstLeg.mint;
   const [destEncumbrancePda] = await getMmEncumbrancePda(cashout.mm, mint);
   const destLiabilityAta = await getAta(destEncumbrancePda, mint);
   const [configPda] = await getConfigPda();
   const [mmConfigPda] = await getMmConfigPda(cashout.originalFillerAddress);
   const [mmEncumbrancePda] = await getMmEncumbrancePda(cashout.originalFillerAddress, mint);
   const mmLiabilityAta = await getAta(mmEncumbrancePda, mint);
   const [cashoutEscrowPda] = await getCashoutEscrowPda(cashout.origOwner, cashout.origBetId, true);
   const sgpNetted = (cashout.nettingModeFlags & NETTING_MODE_FLAG_SGP_NETTED) !== 0;
   const mmNettingPdaMeta = sgpNetted
      ? rw((
         await getNettingPda(
            cashout.originalFillerAddress,
            firstLeg.eventId,
            firstLeg.period,
            firstLeg.operator,
            mint,
         ))[0],
      )
      : ro(SYSTEM_PROGRAM_ID);
   const resultPda =
      earlyLossLegIdx !== undefined
         ? (await getResultPdaForMarket(cashout.legs[earlyLossLegIdx]!.marketId))[0]
         : SYSTEM_PROGRAM_ID;
   const eventSeqPdas = await getParlayLiveEventSeqPdas(cashout.legs, earlyLossLegIdx);
   return {
      programAddress: getAggregatorProgramId(),
      accounts: [
         rs(signer),
         rw(cashoutPda),
         rw(cashout.feepayer),
         ro(cashout.mm),
         rw(destLiabilityAta),
         ro(configPda),
         ro(mint),
         ro(SPL_TOKEN_PROGRAM_ID),
         ro(cashout.originalFillerAddress),
         ro(mmConfigPda),
         rw(mmEncumbrancePda),
         rw(mmLiabilityAta),
         ro(cashoutEscrowPda),
         rw(destEncumbrancePda),
         mmNettingPdaMeta,
         ro(resultPda),
         ...eventSeqPdas.map((pda) => ro(pda)),
      ],
      data: encodeAggregatorInstructionData({ kind: 'settleParlay', earlyLossLegIdx }),
   };
}

/**
 * **`get_quote_proxy`** — CPI each MM `get_quote`, return `ProxyQuoteData[]` via transaction return data (no bet accounts).
 *
 * **Rust:** `get_quote_proxy::get_quote_proxy` (`GET_QUOTE_PROXY_IX_DISCRIMINATOR` = 200). Instruction body matches `fill_bet` (`FillBetIxData`; `bet_id` unused). Per MM: 4 accounts (program, config, event state, market data).
 *
 * @param quote - Same fields as {@link getFillBetIx} / {@link FillBetIxData}.
 * @param user - User pubkey passed to MM `get_quote` CPI (readonly; not required to sign).
 * @param mmPrograms - One MM program id per quote source (1..={@link MAX_NUMBER_OF_MMS_PROXY}).
 */
