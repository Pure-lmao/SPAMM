import {
   type Address,
   AccountRole,
   type Instruction
} from '@solana/kit';
import {
   MAX_NUMBER_OF_MMS,
   MAX_NUMBER_OF_MMS_PROXY,
   NETTING_ROUTE_MODE0_NETTED,
   PROMO_BOOST,
   PROMO_FREEBET,
   SPL_ASSOCIATED_TOKEN_PROGRAM_ID,
   SPL_TOKEN_PROGRAM_ID,
   SYSVAR_RENT_ID,
   SYSTEM_PROGRAM_ID,
   CLOCK_ID,
} from '../constants';
import { resolveAggregatorProgramId, type NetworkOrProgramId } from '../network';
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
} from '../helpers/index';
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
} from '../types';
import {
   validateFillCashoutIxData,
   validateFillParlayCashoutIxData,
   validateFillRfqCashoutIxData,
   validateFillRfqParlayCashoutIxData,
   validateMarketId,
   validatePositiveU64,
   cashoutRequiresDelay,
   parlayCashoutRequiresDelay,
} from '../validate';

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
} from './shared';


export async function getFillCashoutIx(
   fill: FillCashoutIxData,
   feepayer: Address,
   bet: BetAccountData,
   marketId: MarketId,
   fillingMm: Address,
   mmPrograms: readonly Address[],
   frontend: FrontendAccount = { address: SYSTEM_PROGRAM_ID },
   networkOrProgramId?: NetworkOrProgramId,
): Promise<Instruction> {
   validateFillCashoutIxData(fill, 'fill', {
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
   const programAddress = resolveAggregatorProgramId(networkOrProgramId);
   const user = bet.owner;
   const userAta = await getAta(user, mint);
   const [betPda] = await getBetPda(user, fill.origBetId, programAddress);
   const [cashoutPda] = await getCashoutPda(fillingMm, fill.cashoutId, programAddress);
   const delay = cashoutRequiresDelay(
      bet.eventStateSequence,
      fill.eventStateSequence,
   );
   const [escrowPdaMeta, escrowAtaMeta] = await cashoutEscrowAccountMetas(
      user,
      fill.origBetId,
      delay,
      mint,
      false,
      programAddress,
   );
   const [configPda] = await getConfigPda(programAddress);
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
      ro(programAddress),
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
      const [mmEncumbrancePda] = await getMmEncumbrancePda(mmProgram, mint, programAddress);
      const mmLiabilityAta = await getAta(mmEncumbrancePda, mint);
      const mmTokenAta = await getAta(mmConfigPda, mint);
      const [mmInfoPda] = await getMmInfoPda(mmProgram, programAddress);
      const selfFiller = !delay
         ? bet.fillers.find(
         (f) => f.mmAddress === mmProgram && f.nettingRoute === NETTING_ROUTE_MODE0_NETTED,
      )
         : undefined;
      const mmNettingPdaMeta = selfFiller
         ? rw((
            await getNettingPda(
               mmProgram,
               marketId.eventId,
               marketId.period,
               marketId.operator,
               mint,
               programAddress,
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
         ro(mmInfoPda),
         mmNettingPdaMeta,
      );
   }
   return {
      programAddress,
      accounts,
      data: encodeAggregatorInstructionData({ kind: 'fillCashout', data: fill }),
   };
}

/**
 * **`fill_parlay_cashout`** — single-MM auction cashout of a parlay ticket.
 * Same first **17** accounts as {@link getFillCashoutIx}, then 7 MM accounts (`mm_netting_pda` at idx 6) + 2 per leg.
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
   networkOrProgramId?: NetworkOrProgramId,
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
   const programAddress = resolveAggregatorProgramId(networkOrProgramId);
   const user = parlay.owner;
   const userAta = await getAta(user, mint);
   const [betPda] = await getParlayBetPda(user, fill.origBetId, programAddress);
   const [cashoutPda] = await getCashoutParlayPda(fillingMm, fill.cashoutId, programAddress);
   const delay = parlayCashoutRequiresDelay(parlay.legs, fill.snapshots);
   const [escrowPdaMeta, escrowAtaMeta] = await cashoutEscrowAccountMetas(
      user,
      fill.origBetId,
      delay,
      mint,
      true,
      programAddress,
   );
   const [configPda] = await getConfigPda(programAddress);
   const [mmConfigPda] = await getMmConfigPda(fillingMm);
   const [mmEncumbrancePda] = await getMmEncumbrancePda(fillingMm, mint, programAddress);
   const mmLiabilityAta = await getAta(mmEncumbrancePda, mint);
   const mmTokenAta = await getAta(mmConfigPda, mint);
   const [mmInfoPda] = await getMmInfoPda(fillingMm, programAddress);
   const sgpNetted = parlay.nettingModeFlags === NETTING_ROUTE_MODE0_NETTED;
   const firstLeg = parlay.legs[0]!.marketId;
   const mmNettingPdaMeta = !delay && parlay.fillerAddress === fillingMm && sgpNetted
      ? rw((
         await getNettingPda(
            fillingMm,
            firstLeg.eventId,
            firstLeg.period,
            firstLeg.operator,
            mint,
            programAddress,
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
      programAddress,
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
         ro(programAddress),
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
         ro(mmInfoPda),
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
   allowRfqWithoutPdas = false,
   networkOrProgramId?: NetworkOrProgramId,
): Promise<Instruction> {
   validateFillRfqCashoutIxData(fill, 'fill', undefined, {
      origEventStateSequence: bet.eventStateSequence,
   });
   validateMarketId(marketId, 'marketId');
   if (bet.betId !== fill.origBetId) {
      throw new RangeError('bet.betId must equal fill.origBetId');
   }
   if (bet.promoType === PROMO_FREEBET || bet.promoType === PROMO_BOOST) {
      throw new RangeError('cannot cash out a promo ticket');
   }
   const programAddress = resolveAggregatorProgramId(networkOrProgramId);
   const mint = bet.marketId.mint;
   const user = bet.owner;
   const userAta = await getAta(user, mint);
   const [betPda] = await getBetPda(user, fill.origBetId, programAddress);
   const [cashoutPda] = await getCashoutPda(mmProgram, fill.cashoutId, programAddress);
   const delay = cashoutRequiresDelay(
      bet.eventStateSequence,
      fill.eventStateSequence,
   );
   const [escrowPdaMeta, escrowAtaMeta] = await cashoutEscrowAccountMetas(
      user,
      fill.origBetId,
      delay,
      mint,
      false,
      programAddress,
   );
   const [configPda] = await getConfigPda(programAddress);
   const [mmConfigPda] = await getMmConfigPda(mmProgram);
   const eventStatePdaMeta = allowRfqWithoutPdas
      ? ro(SYSTEM_PROGRAM_ID)
      : rw((await getEventStatePda(mmProgram, marketId.eventId))[0]);
   const marketDataPdaMeta = allowRfqWithoutPdas
      ? ro(SYSTEM_PROGRAM_ID)
      : rw((await getMmMarketDataPda(mmProgram, marketId))[0]);
   const [mmEncumbrancePda] = await getMmEncumbrancePda(mmProgram, mint, programAddress);
   const mmLiabilityAta = await getAta(mmEncumbrancePda, mint);
   const mmTokenAta = await getAta(mmConfigPda, mint);
   const [mmInfoPda] = await getMmInfoPda(mmProgram, programAddress);
   const selfFiller = !delay
      ? bet.fillers.find(
         (f) => f.mmAddress === mmProgram && f.nettingRoute === NETTING_ROUTE_MODE0_NETTED,
      )
      : undefined;
   const mmNettingPdaMeta = selfFiller
      ? rw((
         await getNettingPda(
            mmProgram,
            marketId.eventId,
            marketId.period,
            marketId.operator,
            mint,
            programAddress,
         ))[0],
      )
      : ro(SYSTEM_PROGRAM_ID);
   return {
      programAddress,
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
         ro(programAddress),
         ro(mint),
         ro(SPL_TOKEN_PROGRAM_ID),
         ro(SPL_ASSOCIATED_TOKEN_PROGRAM_ID),
         ro(SYSVAR_RENT_ID),
         ro(SYSTEM_PROGRAM_ID),
         ro(CLOCK_ID),
         ro(mmProgram),
         rw(mmConfigPda),
         eventStatePdaMeta,
         marketDataPdaMeta,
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
 * Same first **17** fixed accounts as other cashouts, then **exactly 7** MM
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
   networkOrProgramId?: NetworkOrProgramId,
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
   const programAddress = resolveAggregatorProgramId(networkOrProgramId);
   const user = parlay.owner;
   const userAta = await getAta(user, mint);
   const [betPda] = await getParlayBetPda(user, fill.origBetId, programAddress);
   const [cashoutPda] = await getCashoutParlayPda(fillingMm, fill.cashoutId, programAddress);
   const delay = parlayCashoutRequiresDelay(parlay.legs, fill.snapshots);
   const [escrowPdaMeta, escrowAtaMeta] = await cashoutEscrowAccountMetas(
      user,
      fill.origBetId,
      delay,
      mint,
      true,
      programAddress,
   );
   const [configPda] = await getConfigPda(programAddress);
   const [mmConfigPda] = await getMmConfigPda(fillingMm);
   const [mmEncumbrancePda] = await getMmEncumbrancePda(fillingMm, mint, programAddress);
   const mmLiabilityAta = await getAta(mmEncumbrancePda, mint);
   const mmTokenAta = await getAta(mmConfigPda, mint);
   const [mmInfoPda] = await getMmInfoPda(fillingMm, programAddress);
   const sgpNetted = parlay.nettingModeFlags === NETTING_ROUTE_MODE0_NETTED;
   const firstLeg = parlay.legs[0]!.marketId;
   const mmNettingPdaMeta = !delay && parlay.fillerAddress === fillingMm && sgpNetted
      ? rw((
         await getNettingPda(
            fillingMm,
            firstLeg.eventId,
            firstLeg.period,
            firstLeg.operator,
            mint,
            programAddress,
         ))[0],
      )
      : ro(SYSTEM_PROGRAM_ID);
   return {
      programAddress,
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
         ro(programAddress),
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
 * **`claim_cashout_escrow`** — permissionless claim after `config.liveCashoutDelay`.
 * Also unwinds deferred live self-fill slices (closing or zeroing `cashout_pda` in place).
 *
 * @param feepayer - **TS:** `Address` — readonly signer paying tx fees. **Rust:** `feepayer` (signer); not the rent destination.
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
   eventSeqPdas: readonly Address[] = [],
   networkOrProgramId?: NetworkOrProgramId,
): Promise<Instruction> {
   const programAddress = resolveAggregatorProgramId(networkOrProgramId);
   const user = escrow.owner;
   const userAta = await getAta(user, mint);
   const [escrowPda] = await getCashoutEscrowPda(user, escrow.origBetId, escrow.isParlay, programAddress);
   const escrowAta = await getAta(escrowPda, mint);
   const [originalBetPda] = escrow.isParlay
      ? await getParlayBetPda(user, escrow.origBetId, programAddress)
      : await getBetPda(user, escrow.origBetId, programAddress);
   const [cashoutPda] = escrow.isParlay
      ? await getCashoutParlayPda(escrow.marketMaker, escrow.cashoutId, programAddress)
      : await getCashoutPda(escrow.marketMaker, escrow.cashoutId, programAddress);
   const [configPda] = await getConfigPda(programAddress);
   const [mmEncumbrancePda] = await getMmEncumbrancePda(escrow.marketMaker, mint, programAddress);
   const mmNettingPdaMeta = mmNettingPda !== SYSTEM_PROGRAM_ID
      ? rw(mmNettingPda)
      : ro(SYSTEM_PROGRAM_ID);
   return {
      programAddress,
      accounts: [
         rs(feepayer),
         rw(escrow.feepayer),
         rw(ticket.feepayer),
         ro(user),
         rw(userAta),
         rw(escrowPda),
         rw(escrowAta),
         rw(originalBetPda),
         rw(cashoutPda),
         ro(configPda),
         ro(programAddress),
         ro(mint),
         ro(SPL_TOKEN_PROGRAM_ID),
         ro(SYSTEM_PROGRAM_ID),
         ro(CLOCK_ID),
         rw(mmEncumbrancePda),
         mmNettingPdaMeta,
         ...eventSeqPdas.map(ro),
      ],
      data: encodeAggregatorInstructionData({ kind: 'claimCashoutEscrow' }),
   };
}

/**
 * **`revert_cashout`** — permissionless revert when original or cashout is RolledBack,
 * or when `EventSeqPDA` invalidates a live event on the ticket or cashout.
 * Returns escrowed payment to the filling MM **liability ATA** (authority = encumbrance PDA).
 *
 * @param feepayer - **TS:** `Address` — readonly signer paying tx fees. **Rust:** `feepayer` (signer); not the rent destination.
 * @param escrow - **TS:** {@link CashoutEscrow} — decoded escrow; `escrow.feepayer` is passed as writable `rent_recipient`.
 * @param options - Optional trailing `eventSeqPda` (when reverting via `EventSeqPDA`) or `fillers` (when reconciling a partial live cashout whose slices have mismatched rollback state).
 */
export async function getRevertCashoutIx(
   feepayer: Address,
   escrow: CashoutEscrowAccountData,
   mint: Address,
   options?: {
      eventSeqPda?: Address;
      fillers?: readonly { mmProgram: Address; mint: Address; nettingPda?: Address }[];
   },
   networkOrProgramId?: NetworkOrProgramId,
): Promise<Instruction> {
   const programAddress = resolveAggregatorProgramId(networkOrProgramId);
   const user = escrow.owner;
   const userAta = await getAta(user, mint);
   const [originalBetPda] = escrow.isParlay
      ? await getParlayBetPda(user, escrow.origBetId, programAddress)
      : await getBetPda(user, escrow.origBetId, programAddress);
   const [cashoutPda] = escrow.isParlay
      ? await getCashoutParlayPda(escrow.marketMaker, escrow.cashoutId, programAddress)
      : await getCashoutPda(escrow.marketMaker, escrow.cashoutId, programAddress);
   const [escrowPda] = await getCashoutEscrowPda(user, escrow.origBetId, escrow.isParlay, programAddress);
   const escrowAta = await getAta(escrowPda, mint);
   const [mmConfigPda] = await getMmConfigPda(escrow.marketMaker);
   const [mmEncumbrancePda] = await getMmEncumbrancePda(escrow.marketMaker, mint, programAddress);
   const mmLiabilityAta = await getAta(mmEncumbrancePda, mint);
   const [configPda] = await getConfigPda(programAddress);
   const accounts = [
      rs(feepayer),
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
      ro(programAddress),
      ro(mint),
      ro(SPL_TOKEN_PROGRAM_ID),
      ro(SYSTEM_PROGRAM_ID),
      ro(CLOCK_ID),
      ro(options?.eventSeqPda ?? SYSTEM_PROGRAM_ID),
   ];
   if (options?.fillers !== undefined && options.fillers.length > 0) {
      for (const f of options.fillers) {
         const [enc] = await getMmEncumbrancePda(f.mmProgram, f.mint, programAddress);
         const liab = await getAta(enc, f.mint);
         accounts.push(
            ro(f.mmProgram),
            rw(enc),
            ro(liab),
            f.nettingPda !== undefined ? rw(f.nettingPda) : ro(SYSTEM_PROGRAM_ID),
         );
      }
   }
   return {
      programAddress,
      accounts,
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
   networkOrProgramId?: NetworkOrProgramId,
): Promise<Instruction> {
   validatePositiveU64(cashout.cashoutId, 'cashout.cashoutId');
   if (cashout.result === BetResult.CashedOut) {
      throw new Error('cashout.result CashedOut is not settleable');
   }
   const programAddress = resolveAggregatorProgramId(networkOrProgramId);
   const mint = cashout.marketId.mint;
   const [encumbrancePda] = await getMmEncumbrancePda(cashout.mm, mint, programAddress);
   const liabilityAta = await getAta(encumbrancePda, mint);
   const [configPda] = await getConfigPda(programAddress);
   const [cashoutEscrowPda] = await getCashoutEscrowPda(
      cashout.origOwner,
      cashout.origBetId,
      false,
      programAddress,
   );
   const resultPda =
      cashout.result === BetResult.RolledBack
         ? SYSTEM_PROGRAM_ID
         : (await getResultPdaForMarket(cashout.marketId, programAddress))[0];
   const eventSeqPda =
      cashout.result === BetResult.RolledBack || cashout.origEventStateSequence < 2
         ? SYSTEM_PROGRAM_ID
         : (await getEventSeqPda(cashout.marketId.operator, cashout.marketId.eventId, programAddress))[0];
   const baseAccounts = [
      rs(signer),
      rw(cashoutPda),
      rw(cashout.feepayer),
      ro(cashout.mm),
      rw(liabilityAta),
      ro(configPda),
      ro(programAddress),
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
 * **`settle_parlay`** for a cashout-parlay ticket — same discriminator as {@link getSettleParlayIx}.
 * Payout lands in the filling MM **liability ATA**; escrow is `origOwner` + `origBetId`;
 * `dest_encumbrance` is the filling MM encumbrance PDA. Filler accounts are the **original** parlay MM.
 */
export async function getSettleCashoutParlayIx(
   signer: Address,
   cashoutPda: Address,
   cashout: CashoutParlayAccountData,
   earlyLossLegIdx?: number,
   networkOrProgramId?: NetworkOrProgramId,
): Promise<Instruction> {
   validatePositiveU64(cashout.cashoutId, 'cashout.cashoutId');
   if (earlyLossLegIdx === undefined && cashout.result === BetResult.Pending) {
      throw new Error('cashout.result must be not Pending unless earlyLossLegIdx is provided');
   }
   if (cashout.result === BetResult.CashedOut) {
      throw new Error('cashout.result CashedOut is not settleable');
   }
   const programAddress = resolveAggregatorProgramId(networkOrProgramId);
   const firstLeg = cashout.legs[0]!.marketId;
   const mint = firstLeg.mint;
   const [destEncumbrancePda] = await getMmEncumbrancePda(cashout.mm, mint, programAddress);
   const destLiabilityAta = await getAta(destEncumbrancePda, mint);
   const [configPda] = await getConfigPda(programAddress);
   const [mmConfigPda] = await getMmConfigPda(cashout.originalFillerAddress);
   const [mmEncumbrancePda] = await getMmEncumbrancePda(cashout.originalFillerAddress, mint, programAddress);
   const mmLiabilityAta = await getAta(mmEncumbrancePda, mint);
   const [cashoutEscrowPda] = await getCashoutEscrowPda(
      cashout.origOwner,
      cashout.origBetId,
      true,
      programAddress,
   );
   const sgpNetted = cashout.nettingModeFlags === NETTING_ROUTE_MODE0_NETTED;
   const mmNettingPdaMeta = sgpNetted
      ? rw((
         await getNettingPda(
            cashout.originalFillerAddress,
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
         ? (await getResultPdaForMarket(cashout.legs[earlyLossLegIdx]!.marketId, programAddress))[0]
         : SYSTEM_PROGRAM_ID;
   const eventSeqPdas = await getParlayLiveEventSeqPdas(cashout.legs, earlyLossLegIdx, programAddress);
   return {
      programAddress,
      accounts: [
         rs(signer),
         rw(cashoutPda),
         rw(cashout.feepayer),
         ro(cashout.mm),
         rw(destLiabilityAta),
         ro(configPda),
         ro(programAddress),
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
