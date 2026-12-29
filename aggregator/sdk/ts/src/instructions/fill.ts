import {
   type Address,
   AccountRole,
   type Instruction
} from '@solana/kit';
import {
   MAX_NUMBER_OF_MMS,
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
   getConfigPda,
   getEventStatePda,
   getBoostPda,
   getFreebetIssuerPda,
   getFreebetPda,
   getMmConfigPda,
   getMmEncumbrancePda,
   getMmMarketDataPda,
   getNettingPda,
   getMmInfoPda,
   getParlayBetPda,
} from '../helpers/index';
import {
   type BetAccountData,
   type FillBetIxData,
   type FillRfqBetIxData,
   type FillRfqParlayIxData,
   type FillParlayIxData,
} from '../types';
import {
   validateFillBetIxData,
   validateFillRfqBetIxData,
   validateFillRfqParlayIxData,
   validateFillParlayIxData,
} from '../validate';

import {
   encodeAggregatorInstructionData,
   frontendMeta,
   requireFreebetId,
   ro,
   rs,
   rw,
   ws,
   type FrontendAccount,
} from './shared';


/**
 * **`fill_bet`** — CPI MM `get_quote` / `fill_bet_quote`, open bet PDA + bet ATA, move collateral per best quotes (up to {@link MAX_NUMBER_OF_MMS} MMs).
 *
 * **Rust:** `aggregator::instructions::fill_bet::fill_bet` (`FILL_BET_IX_DISCRIMINATOR` = 10). Parsed body: `bet_id: u64`, `MarketId`, `side: u8`, `amount: u64`, `min_odds_scaled: u32`, `event_state_sequence: u16`, `event_game_state: EventGameState`.
 *
 * @param fill - **TS:** {@link FillBetIxData} — wire-aligned bet request. **Rust:** same fields as `FillBetIxData::decode`.
 * @param feepayer - **TS:** `Address` — writable signer paying rent and fees, including extra netting-line rent if a fill inserts a new line. **Rust:** `feepayer` (writable signer).
 * @param user - **TS:** `Address` — bet owner (readonly signer). **Rust:** `user` (readonly signer).
 * @param mmPrograms - **TS:** `readonly Address[]` — one MM program id per quote leg (1..=MAX_NUMBER_OF_MMS). **Rust:** repeated 9-account MM slice per program (`mm_program` … `mm_netting_pda`).
 * @param hasActiveNetting - **TS:** `boolean` — `true` derives each MM’s netting PDA; `false` passes the system program as the netting slot.
 * @returns **`Promise<Instruction>`** — base 12 accounts + 9×N MM accounts; `data` = router discriminator + encoded `fill`. Mint is `fill.marketId.mint`.
 */
export async function getFillBetIx(
   fill: FillBetIxData,
   feepayer: Address,
   user: Address,
   mmPrograms: readonly Address[],
   hasActiveNetting: boolean,
   frontend: FrontendAccount = { address: SYSTEM_PROGRAM_ID },
   networkOrProgramId?: NetworkOrProgramId,
): Promise<Instruction> {
   validateFillBetIxData(fill, 'fill');
   if (mmPrograms.length === 0 || mmPrograms.length > MAX_NUMBER_OF_MMS) {
      throw new RangeError(`mmPrograms.length must be in [1, ${MAX_NUMBER_OF_MMS}]`);
   }
   const programAddress = resolveAggregatorProgramId(networkOrProgramId);
   const mint = fill.marketId.mint;
   const userAta = await getAta(user, mint, SPL_TOKEN_PROGRAM_ID, SPL_ASSOCIATED_TOKEN_PROGRAM_ID);
   const [betPda] = await getBetPda(user, fill.betId, programAddress);
   const [configPda] = await getConfigPda(programAddress);
   const accounts: { address: Address; role: AccountRole }[] = [];
   const baseAccounts = [
      ws(feepayer),
      frontendMeta(frontend),
      rs(user),
      rw(userAta),
      rw(betPda),
      ro(configPda),
      ro(programAddress),
      ro(mint),
      ro(SPL_TOKEN_PROGRAM_ID),
      ro(SYSVAR_RENT_ID),
      ro(SYSTEM_PROGRAM_ID),
      ro(CLOCK_ID)
   ];
   accounts.push(...baseAccounts);
   for (const mmProgram of mmPrograms) {
      const [mmConfigPda] = await getMmConfigPda(mmProgram);
      const [eventStatePda] = await getEventStatePda(mmProgram, fill.marketId.eventId);
      const [marketDataPda] = await getMmMarketDataPda(mmProgram, fill.marketId);
      const [mmEncumbrancePda] = await getMmEncumbrancePda(mmProgram, mint, programAddress);
      const liabilityAta = await getAta(
         mmEncumbrancePda,
         mint,
         SPL_TOKEN_PROGRAM_ID,
         SPL_ASSOCIATED_TOKEN_PROGRAM_ID,
      );
      const mmTokenAta = await getAta(mmConfigPda, mint, SPL_TOKEN_PROGRAM_ID, SPL_ASSOCIATED_TOKEN_PROGRAM_ID);
      const [mmInfoPda] = await getMmInfoPda(mmProgram, programAddress);
      const nettingPdaMeta = hasActiveNetting
         ? rw((
            await getNettingPda(
               mmProgram,
               fill.marketId.eventId,
               fill.marketId.period,
               fill.marketId.operator,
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
         rw(liabilityAta),
         rw(mmTokenAta),
         nettingPdaMeta,
         ro(mmInfoPda),
      );
   }
   return {
      programAddress,
      accounts,
      data: encodeAggregatorInstructionData({
         kind: 'fillBet',
         data: fill,
      }),
   };
}

/**
 * **`fill_rfq_bet`** — verify MM ed25519 RFQ quote, CPI MM `fill_bet_rfq`, open bet PDA (single MM).
 *
 * @param user - **TS:** `Address` — bet owner (readonly signer). **Rust:** `user` (readonly signer).
 */
export async function getFillRfqBetIx(
   fill: FillRfqBetIxData,
   feepayer: Address,
   user: Address,
   mmProgram: Address,
   hasActiveNetting: boolean,
   frontend: FrontendAccount = { address: SYSTEM_PROGRAM_ID },
   allowRfqWithoutPdas = false,
   networkOrProgramId?: NetworkOrProgramId,
): Promise<Instruction> {
   validateFillRfqBetIxData(fill, 'fill');
   const programAddress = resolveAggregatorProgramId(networkOrProgramId);
   const mint = fill.marketId.mint;
   const userAta = await getAta(user, mint, SPL_TOKEN_PROGRAM_ID, SPL_ASSOCIATED_TOKEN_PROGRAM_ID);
   const [betPda] = await getBetPda(user, fill.betId, programAddress);
   const [configPda] = await getConfigPda(programAddress);
   const [mmConfigPda] = await getMmConfigPda(mmProgram);
   const eventStatePdaMeta = allowRfqWithoutPdas
      ? ro(SYSTEM_PROGRAM_ID)
      : rw((await getEventStatePda(mmProgram, fill.marketId.eventId))[0]);
   const marketDataPdaMeta = allowRfqWithoutPdas
      ? ro(SYSTEM_PROGRAM_ID)
      : rw((await getMmMarketDataPda(mmProgram, fill.marketId))[0]);
   const [mmEncumbrancePda] = await getMmEncumbrancePda(mmProgram, mint, programAddress);
   const liabilityAta = await getAta(
      mmEncumbrancePda,
      mint,
      SPL_TOKEN_PROGRAM_ID,
      SPL_ASSOCIATED_TOKEN_PROGRAM_ID,
   );
   const mmTokenAta = await getAta(mmConfigPda, mint, SPL_TOKEN_PROGRAM_ID, SPL_ASSOCIATED_TOKEN_PROGRAM_ID);
   const nettingPdaMeta = hasActiveNetting
      ? rw((
         await getNettingPda(
            mmProgram,
            fill.marketId.eventId,
            fill.marketId.period,
            fill.marketId.operator,
            mint,
            programAddress,
         ))[0],
      )
      : ro(SYSTEM_PROGRAM_ID);
   const [mmInfoPda] = await getMmInfoPda(mmProgram, programAddress);
   return {
      programAddress,
      accounts: [
         ws(feepayer),
         frontendMeta(frontend),
         rs(user),
         rw(userAta),
         rw(betPda),
         ro(configPda),
         ro(programAddress),
         ro(mint),
         ro(SPL_TOKEN_PROGRAM_ID),
         ro(SYSVAR_RENT_ID),
         ro(SYSTEM_PROGRAM_ID),
         ro(CLOCK_ID),
         ro(mmProgram),
         rw(mmConfigPda),
         eventStatePdaMeta,
         marketDataPdaMeta,
         rw(mmEncumbrancePda),
         rw(liabilityAta),
         rw(mmTokenAta),
         nettingPdaMeta,
         rw(mmInfoPda),
      ],
      data: encodeAggregatorInstructionData({
         kind: 'fillRfqBet',
         data: fill,
      }),
   };
}

/**
 * **`fill_rfq_parlay`** — verify MM ed25519 RFQ parlay quote, CPI MM `fill_parlay_rfq`, open parlay bet PDA (single MM).
 * No per-leg market-data / event-state accounts — legs are covered by the signed RFQ message.
 */
export async function getFillRfqParlayIx(
   fill: FillRfqParlayIxData,
   feepayer: Address,
   user: Address,
   mmProgram: Address,
   frontend: FrontendAccount = { address: SYSTEM_PROGRAM_ID },
   hasActiveNetting: boolean = false,
   networkOrProgramId?: NetworkOrProgramId,
): Promise<Instruction> {
   validateFillRfqParlayIxData(fill, 'fill');
   const programAddress = resolveAggregatorProgramId(networkOrProgramId);
   const firstLeg = fill.legs[0]!.marketId;
   const mint = firstLeg.mint;
   const userAta = await getAta(user, mint, SPL_TOKEN_PROGRAM_ID, SPL_ASSOCIATED_TOKEN_PROGRAM_ID);
   const [betPda] = await getParlayBetPda(user, fill.betId, programAddress);
   const [configPda] = await getConfigPda(programAddress);
   const [mmConfigPda] = await getMmConfigPda(mmProgram);
   const [mmEncumbrancePda] = await getMmEncumbrancePda(mmProgram, mint, programAddress);
   const liabilityAta = await getAta(
      mmEncumbrancePda,
      mint,
      SPL_TOKEN_PROGRAM_ID,
      SPL_ASSOCIATED_TOKEN_PROGRAM_ID,
   );
   const mmTokenAta = await getAta(mmConfigPda, mint, SPL_TOKEN_PROGRAM_ID, SPL_ASSOCIATED_TOKEN_PROGRAM_ID);
   const [mmInfoPda] = await getMmInfoPda(mmProgram, programAddress);
   const nettingPdaMeta = hasActiveNetting
      ? rw((
         await getNettingPda(
            mmProgram,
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
         rs(user),
         rw(userAta),
         rw(betPda),
         ro(configPda),
         ro(programAddress),
         ro(mint),
         ro(SPL_TOKEN_PROGRAM_ID),
         ro(SYSVAR_RENT_ID),
         ro(SYSTEM_PROGRAM_ID),
         ro(CLOCK_ID),
         ro(mmProgram),
         rw(mmConfigPda),
         rw(mmEncumbrancePda),
         rw(liabilityAta),
         rw(mmTokenAta),
         rw(mmInfoPda),
         nettingPdaMeta,
      ],
      data: encodeAggregatorInstructionData({
         kind: 'fillRfqParlay',
         data: fill,
      }),
   };
}


export async function getFreebetFillBetIx(
   fill: FillBetIxData,
   feepayer: Address,
   user: Address,
   issuerAuth: Address,
   freebetId: number,
   mmPrograms: readonly Address[],
   hasActiveNetting: boolean,
   frontend: FrontendAccount = { address: SYSTEM_PROGRAM_ID },
   networkOrProgramId?: NetworkOrProgramId,
): Promise<Instruction> {
   requireFreebetId(freebetId);
   validateFillBetIxData(fill, 'fill');
   if (mmPrograms.length === 0 || mmPrograms.length > MAX_NUMBER_OF_MMS) {
      throw new RangeError(`mmPrograms.length must be in [1, ${MAX_NUMBER_OF_MMS}]`);
   }
   const programAddress = resolveAggregatorProgramId(networkOrProgramId);
   const mint = fill.marketId.mint;
   const [issuerPda] = await getFreebetIssuerPda(issuerAuth, programAddress);
   const issuerAta = await getAta(issuerPda, mint, SPL_TOKEN_PROGRAM_ID, SPL_ASSOCIATED_TOKEN_PROGRAM_ID);
   const [freebetPda] = await getFreebetPda(issuerAuth, mint, freebetId, programAddress);
   const [betPda] = await getBetPda(user, fill.betId, programAddress);
   const [configPda] = await getConfigPda(programAddress);
   const accounts: { address: Address; role: AccountRole }[] = [
      ws(feepayer),
      frontendMeta(frontend),
      rs(user),
      ro(issuerPda),
      rw(issuerAta),
      rw(freebetPda),
      rw(betPda),
      ro(configPda),
      ro(programAddress),
      ro(mint),
      ro(SPL_TOKEN_PROGRAM_ID),
      ro(SYSVAR_RENT_ID),
      ro(SYSTEM_PROGRAM_ID),
      ro(CLOCK_ID),
   ];
   for (const mmProgram of mmPrograms) {
      const [mmConfigPda] = await getMmConfigPda(mmProgram);
      const [eventStatePda] = await getEventStatePda(mmProgram, fill.marketId.eventId);
      const [marketDataPda] = await getMmMarketDataPda(mmProgram, fill.marketId);
      const [mmEncumbrancePda] = await getMmEncumbrancePda(mmProgram, mint, programAddress);
      const liabilityAta = await getAta(
         mmEncumbrancePda,
         mint,
         SPL_TOKEN_PROGRAM_ID,
         SPL_ASSOCIATED_TOKEN_PROGRAM_ID,
      );
      const mmTokenAta = await getAta(mmConfigPda, mint, SPL_TOKEN_PROGRAM_ID, SPL_ASSOCIATED_TOKEN_PROGRAM_ID);
      const [mmInfoPda] = await getMmInfoPda(mmProgram, programAddress);
      const nettingPdaMeta = hasActiveNetting
         ? rw((
            await getNettingPda(
               mmProgram,
               fill.marketId.eventId,
               fill.marketId.period,
               fill.marketId.operator,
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
         rw(liabilityAta),
         rw(mmTokenAta),
         nettingPdaMeta,
         ro(mmInfoPda),
      );
   }
   return {
      programAddress,
      accounts,
      data: encodeAggregatorInstructionData({ kind: 'freebetFillBet', freebetId, data: fill }),
   };
}

/**
 * **`freebet_fill_parlay`** — parlay auction fill funded from the issuer ATA.
 *
 * **Rust:** `aggregator::instructions::freebet_fill_parlay::process` (`FREEBET_FILL_PARLAY_IX_DISCRIMINATOR` = 21).
 * Accounts: 14 fixed + 6 + 2 × L MM accounts. Same as {@link getFillParlayIx} except `user_ata` is replaced
 * by `issuer_pda` (readonly), `issuer_ata` (writable) and `freebet_pda` (writable) at indices 3–5.
 */
export async function getFreebetFillParlayIx(
   fill: FillParlayIxData,
   feepayer: Address,
   user: Address,
   issuerAuth: Address,
   freebetId: number,
   mmProgram: Address,
   frontend: FrontendAccount = { address: SYSTEM_PROGRAM_ID },
   hasActiveNetting: boolean = false,
   networkOrProgramId?: NetworkOrProgramId,
): Promise<Instruction> {
   requireFreebetId(freebetId);
   validateFillParlayIxData(fill, 'fill');
   const programAddress = resolveAggregatorProgramId(networkOrProgramId);
   const firstLeg = fill.legs[0]!.marketId;
   const mint = firstLeg.mint;
   const [issuerPda] = await getFreebetIssuerPda(issuerAuth, programAddress);
   const issuerAta = await getAta(issuerPda, mint, SPL_TOKEN_PROGRAM_ID, SPL_ASSOCIATED_TOKEN_PROGRAM_ID);
   const [freebetPda] = await getFreebetPda(issuerAuth, mint, freebetId, programAddress);
   const [betPda] = await getParlayBetPda(user, fill.betId, programAddress);
   const [configPda] = await getConfigPda(programAddress);
   const [mmConfigPda] = await getMmConfigPda(mmProgram);
   const [mmEncumbrancePda] = await getMmEncumbrancePda(mmProgram, mint, programAddress);
   const liabilityAta = await getAta(
      mmEncumbrancePda,
      mint,
      SPL_TOKEN_PROGRAM_ID,
      SPL_ASSOCIATED_TOKEN_PROGRAM_ID,
   );
   const mmTokenAta = await getAta(mmConfigPda, mint, SPL_TOKEN_PROGRAM_ID, SPL_ASSOCIATED_TOKEN_PROGRAM_ID);
   const [mmInfoPda] = await getMmInfoPda(mmProgram, programAddress);
   const nettingPdaMeta = hasActiveNetting
      ? rw((
         await getNettingPda(
            mmProgram,
            firstLeg.eventId,
            firstLeg.period,
            firstLeg.operator,
            mint,
            programAddress,
         ))[0],
      )
      : ro(SYSTEM_PROGRAM_ID);
   const accounts = [
      ws(feepayer),
      frontendMeta(frontend),
      rs(user),
      ro(issuerPda),
      rw(issuerAta),
      rw(freebetPda),
      rw(betPda),
      ro(configPda),
      ro(programAddress),
      ro(mint),
      ro(SPL_TOKEN_PROGRAM_ID),
      ro(SYSVAR_RENT_ID),
      ro(SYSTEM_PROGRAM_ID),
      ro(CLOCK_ID),
      ro(mmProgram),
      rw(mmConfigPda),
      rw(mmEncumbrancePda),
      rw(liabilityAta),
      rw(mmTokenAta),
      ro(mmInfoPda),
      nettingPdaMeta,
   ];
   for (let legIdx = 0; legIdx < fill.numLegs; legIdx++) {
      const leg = fill.legs[legIdx]!;
      const [marketDataPda] = await getMmMarketDataPda(mmProgram, leg.marketId);
      const [eventStatePda] = await getEventStatePda(mmProgram, leg.marketId.eventId);
      accounts.push(ro(marketDataPda), ro(eventStatePda));
   }
   return {
      programAddress,
      accounts,
      data: encodeAggregatorInstructionData({ kind: 'freebetFillParlay', freebetId, data: fill }),
   };
}

/**
 * **`freebet_fill_rfq_bet`** — RFQ single fill funded from the issuer ATA. Signed RFQ payload is unprefixed.
 *
 * **Rust:** `aggregator::instructions::freebet_fill_rfq_bet::process` (`FREEBET_FILL_RFQ_BET_IX_DISCRIMINATOR` = 22).
 * Accounts: 14 fixed + 9 MM accounts. Same as {@link getFillRfqBetIx} except `user_ata` is replaced
 * by `issuer_pda` (readonly), `issuer_ata` (writable) and `freebet_pda` (writable) at indices 3–5.
 */
export async function getFreebetFillRfqBetIx(
   fill: FillRfqBetIxData,
   feepayer: Address,
   user: Address,
   issuerAuth: Address,
   freebetId: number,
   mmProgram: Address,
   hasActiveNetting: boolean,
   frontend: FrontendAccount = { address: SYSTEM_PROGRAM_ID },
   allowRfqWithoutPdas = false,
   networkOrProgramId?: NetworkOrProgramId,
): Promise<Instruction> {
   requireFreebetId(freebetId);
   validateFillRfqBetIxData(fill, 'fill');
   const programAddress = resolveAggregatorProgramId(networkOrProgramId);
   const mint = fill.marketId.mint;
   const [issuerPda] = await getFreebetIssuerPda(issuerAuth, programAddress);
   const issuerAta = await getAta(issuerPda, mint, SPL_TOKEN_PROGRAM_ID, SPL_ASSOCIATED_TOKEN_PROGRAM_ID);
   const [freebetPda] = await getFreebetPda(issuerAuth, mint, freebetId, programAddress);
   const [betPda] = await getBetPda(user, fill.betId, programAddress);
   const [configPda] = await getConfigPda(programAddress);
   const [mmConfigPda] = await getMmConfigPda(mmProgram);
   const eventStatePdaMeta = allowRfqWithoutPdas
      ? ro(SYSTEM_PROGRAM_ID)
      : rw((await getEventStatePda(mmProgram, fill.marketId.eventId))[0]);
   const marketDataPdaMeta = allowRfqWithoutPdas
      ? ro(SYSTEM_PROGRAM_ID)
      : rw((await getMmMarketDataPda(mmProgram, fill.marketId))[0]);
   const [mmEncumbrancePda] = await getMmEncumbrancePda(mmProgram, mint, programAddress);
   const liabilityAta = await getAta(
      mmEncumbrancePda,
      mint,
      SPL_TOKEN_PROGRAM_ID,
      SPL_ASSOCIATED_TOKEN_PROGRAM_ID,
   );
   const mmTokenAta = await getAta(mmConfigPda, mint, SPL_TOKEN_PROGRAM_ID, SPL_ASSOCIATED_TOKEN_PROGRAM_ID);
   const nettingPdaMeta = hasActiveNetting
      ? rw((
         await getNettingPda(
            mmProgram,
            fill.marketId.eventId,
            fill.marketId.period,
            fill.marketId.operator,
            mint,
            programAddress,
         ))[0],
      )
      : ro(SYSTEM_PROGRAM_ID);
   const [mmInfoPda] = await getMmInfoPda(mmProgram, programAddress);
   return {
      programAddress,
      accounts: [
         ws(feepayer),
         frontendMeta(frontend),
         rs(user),
         ro(issuerPda),
         rw(issuerAta),
         rw(freebetPda),
         rw(betPda),
         ro(configPda),
         ro(programAddress),
         ro(mint),
         ro(SPL_TOKEN_PROGRAM_ID),
         ro(SYSVAR_RENT_ID),
         ro(SYSTEM_PROGRAM_ID),
         ro(CLOCK_ID),
         ro(mmProgram),
         rw(mmConfigPda),
         eventStatePdaMeta,
         marketDataPdaMeta,
         rw(mmEncumbrancePda),
         rw(liabilityAta),
         rw(mmTokenAta),
         nettingPdaMeta,
         rw(mmInfoPda),
      ],
      data: encodeAggregatorInstructionData({ kind: 'freebetFillRfqBet', freebetId, data: fill }),
   };
}

/**
 * **`freebet_fill_rfq_parlay`** — RFQ parlay fill funded from the issuer ATA. Signed RFQ payload is unprefixed.
 *
 * **Rust:** `aggregator::instructions::freebet_fill_rfq_parlay::process` (`FREEBET_FILL_RFQ_PARLAY_IX_DISCRIMINATOR` = 23).
 * Accounts: 14 fixed + 6 MM accounts. Same as {@link getFillRfqParlayIx} except `user_ata` is replaced
 * by `issuer_pda` (readonly), `issuer_ata` (writable) and `freebet_pda` (writable) at indices 3–5.
 */
export async function getFreebetFillRfqParlayIx(
   fill: FillRfqParlayIxData,
   feepayer: Address,
   user: Address,
   issuerAuth: Address,
   freebetId: number,
   mmProgram: Address,
   frontend: FrontendAccount = { address: SYSTEM_PROGRAM_ID },
   hasActiveNetting: boolean = false,
   networkOrProgramId?: NetworkOrProgramId,
): Promise<Instruction> {
   requireFreebetId(freebetId);
   validateFillRfqParlayIxData(fill, 'fill');
   const programAddress = resolveAggregatorProgramId(networkOrProgramId);
   const firstLeg = fill.legs[0]!.marketId;
   const mint = firstLeg.mint;
   const [issuerPda] = await getFreebetIssuerPda(issuerAuth, programAddress);
   const issuerAta = await getAta(issuerPda, mint, SPL_TOKEN_PROGRAM_ID, SPL_ASSOCIATED_TOKEN_PROGRAM_ID);
   const [freebetPda] = await getFreebetPda(issuerAuth, mint, freebetId, programAddress);
   const [betPda] = await getParlayBetPda(user, fill.betId, programAddress);
   const [configPda] = await getConfigPda(programAddress);
   const [mmConfigPda] = await getMmConfigPda(mmProgram);
   const [mmEncumbrancePda] = await getMmEncumbrancePda(mmProgram, mint, programAddress);
   const liabilityAta = await getAta(
      mmEncumbrancePda,
      mint,
      SPL_TOKEN_PROGRAM_ID,
      SPL_ASSOCIATED_TOKEN_PROGRAM_ID,
   );
   const mmTokenAta = await getAta(mmConfigPda, mint, SPL_TOKEN_PROGRAM_ID, SPL_ASSOCIATED_TOKEN_PROGRAM_ID);
   const [mmInfoPda] = await getMmInfoPda(mmProgram, programAddress);
   const nettingPdaMeta = hasActiveNetting
      ? rw((
         await getNettingPda(
            mmProgram,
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
         rs(user),
         ro(issuerPda),
         rw(issuerAta),
         rw(freebetPda),
         rw(betPda),
         ro(configPda),
         ro(programAddress),
         ro(mint),
         ro(SPL_TOKEN_PROGRAM_ID),
         ro(SYSVAR_RENT_ID),
         ro(SYSTEM_PROGRAM_ID),
         ro(CLOCK_ID),
         ro(mmProgram),
         rw(mmConfigPda),
         rw(mmEncumbrancePda),
         rw(liabilityAta),
         rw(mmTokenAta),
         rw(mmInfoPda),
         nettingPdaMeta,
      ],
      data: encodeAggregatorInstructionData({ kind: 'freebetFillRfqParlay', freebetId, data: fill }),
   };
}

/**
 * **`boosted_fill_bet`** — user pays the stake. Issuer ATA is checked and not debited.
 * Accounts: `fill_bet`'s 12, with issuer PDA, issuer ATA, and boost PDA inserted after `user_ata`.
 */
export async function getBoostedFillBetIx(
   fill: FillBetIxData,
   feepayer: Address,
   user: Address,
   issuerAuth: Address,
   boostId: number,
   mmPrograms: readonly Address[],
   hasActiveNetting: boolean,
   frontend: FrontendAccount = { address: SYSTEM_PROGRAM_ID },
   networkOrProgramId?: NetworkOrProgramId,
): Promise<Instruction> {
   requireFreebetId(boostId);
   validateFillBetIxData(fill, 'fill');
   if (mmPrograms.length === 0 || mmPrograms.length > MAX_NUMBER_OF_MMS) {
      throw new RangeError(`mmPrograms.length must be in [1, ${MAX_NUMBER_OF_MMS}]`);
   }
   const programAddress = resolveAggregatorProgramId(networkOrProgramId);
   const mint = fill.marketId.mint;
   const userAta = await getAta(user, mint, SPL_TOKEN_PROGRAM_ID, SPL_ASSOCIATED_TOKEN_PROGRAM_ID);
   const [issuerPda] = await getFreebetIssuerPda(issuerAuth, programAddress);
   const issuerAta = await getAta(issuerPda, mint, SPL_TOKEN_PROGRAM_ID, SPL_ASSOCIATED_TOKEN_PROGRAM_ID);
   const [boostPda] = await getBoostPda(issuerAuth, mint, boostId, programAddress);
   const [betPda] = await getBetPda(user, fill.betId, programAddress);
   const [configPda] = await getConfigPda(programAddress);
   const accounts: { address: Address; role: AccountRole }[] = [
      ws(feepayer),
      frontendMeta(frontend),
      rs(user),
      rw(userAta),
      ro(issuerPda),
      ro(issuerAta),
      rw(boostPda),
      rw(betPda),
      ro(configPda),
      ro(programAddress),
      ro(mint),
      ro(SPL_TOKEN_PROGRAM_ID),
      ro(SYSVAR_RENT_ID),
      ro(SYSTEM_PROGRAM_ID),
      ro(CLOCK_ID),
   ];
   for (const mmProgram of mmPrograms) {
      const [mmConfigPda] = await getMmConfigPda(mmProgram);
      const [eventStatePda] = await getEventStatePda(mmProgram, fill.marketId.eventId);
      const [marketDataPda] = await getMmMarketDataPda(mmProgram, fill.marketId);
      const [mmEncumbrancePda] = await getMmEncumbrancePda(mmProgram, mint, programAddress);
      const liabilityAta = await getAta(mmEncumbrancePda, mint, SPL_TOKEN_PROGRAM_ID, SPL_ASSOCIATED_TOKEN_PROGRAM_ID);
      const mmTokenAta = await getAta(mmConfigPda, mint, SPL_TOKEN_PROGRAM_ID, SPL_ASSOCIATED_TOKEN_PROGRAM_ID);
      const [mmInfoPda] = await getMmInfoPda(mmProgram, programAddress);
      const nettingPdaMeta = hasActiveNetting
         ? rw((
            await getNettingPda(
               mmProgram,
               fill.marketId.eventId,
               fill.marketId.period,
               fill.marketId.operator,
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
         rw(liabilityAta),
         rw(mmTokenAta),
         nettingPdaMeta,
         ro(mmInfoPda),
      );
   }
   return {
      programAddress,
      accounts,
      data: encodeAggregatorInstructionData({ kind: 'boostedFillBet', boostId, data: fill }),
   };
}

/**
 * **`boosted_fill_parlay`** — user pays the stake. Same fixed prefix as {@link getBoostedFillBetIx}.
 */
export async function getBoostedFillParlayIx(
   fill: FillParlayIxData,
   feepayer: Address,
   user: Address,
   issuerAuth: Address,
   boostId: number,
   mmProgram: Address,
   frontend: FrontendAccount = { address: SYSTEM_PROGRAM_ID },
   hasActiveNetting: boolean = false,
   networkOrProgramId?: NetworkOrProgramId,
): Promise<Instruction> {
   requireFreebetId(boostId);
   validateFillParlayIxData(fill, 'fill');
   const programAddress = resolveAggregatorProgramId(networkOrProgramId);
   const firstLeg = fill.legs[0]!.marketId;
   const mint = firstLeg.mint;
   const userAta = await getAta(user, mint, SPL_TOKEN_PROGRAM_ID, SPL_ASSOCIATED_TOKEN_PROGRAM_ID);
   const [issuerPda] = await getFreebetIssuerPda(issuerAuth, programAddress);
   const issuerAta = await getAta(issuerPda, mint, SPL_TOKEN_PROGRAM_ID, SPL_ASSOCIATED_TOKEN_PROGRAM_ID);
   const [boostPda] = await getBoostPda(issuerAuth, mint, boostId, programAddress);
   const [betPda] = await getParlayBetPda(user, fill.betId, programAddress);
   const [configPda] = await getConfigPda(programAddress);
   const [mmConfigPda] = await getMmConfigPda(mmProgram);
   const [mmEncumbrancePda] = await getMmEncumbrancePda(mmProgram, mint, programAddress);
   const liabilityAta = await getAta(mmEncumbrancePda, mint, SPL_TOKEN_PROGRAM_ID, SPL_ASSOCIATED_TOKEN_PROGRAM_ID);
   const mmTokenAta = await getAta(mmConfigPda, mint, SPL_TOKEN_PROGRAM_ID, SPL_ASSOCIATED_TOKEN_PROGRAM_ID);
   const [mmInfoPda] = await getMmInfoPda(mmProgram, programAddress);
   const nettingPdaMeta = hasActiveNetting
      ? rw((
         await getNettingPda(
            mmProgram,
            firstLeg.eventId,
            firstLeg.period,
            firstLeg.operator,
            mint,
            programAddress,
         ))[0],
      )
      : ro(SYSTEM_PROGRAM_ID);
   const accounts = [
      ws(feepayer),
      frontendMeta(frontend),
      rs(user),
      rw(userAta),
      ro(issuerPda),
      ro(issuerAta),
      rw(boostPda),
      rw(betPda),
      ro(configPda),
      ro(programAddress),
      ro(mint),
      ro(SPL_TOKEN_PROGRAM_ID),
      ro(SYSVAR_RENT_ID),
      ro(SYSTEM_PROGRAM_ID),
      ro(CLOCK_ID),
      ro(mmProgram),
      rw(mmConfigPda),
      rw(mmEncumbrancePda),
      rw(liabilityAta),
      rw(mmTokenAta),
      ro(mmInfoPda),
      nettingPdaMeta,
   ];
   for (let legIdx = 0; legIdx < fill.numLegs; legIdx++) {
      const leg = fill.legs[legIdx]!;
      const [marketDataPda] = await getMmMarketDataPda(mmProgram, leg.marketId);
      const [eventStatePda] = await getEventStatePda(mmProgram, leg.marketId.eventId);
      accounts.push(ro(marketDataPda), ro(eventStatePda));
   }
   return {
      programAddress,
      accounts,
      data: encodeAggregatorInstructionData({ kind: 'boostedFillParlay', boostId, data: fill }),
   };
}

/**
 * **`boosted_fill_rfq_bet`** — user pays the stake. Signed RFQ payload is unprefixed.
 */
export async function getBoostedFillRfqBetIx(
   fill: FillRfqBetIxData,
   feepayer: Address,
   user: Address,
   issuerAuth: Address,
   boostId: number,
   mmProgram: Address,
   hasActiveNetting: boolean,
   frontend: FrontendAccount = { address: SYSTEM_PROGRAM_ID },
   allowRfqWithoutPdas = false,
   networkOrProgramId?: NetworkOrProgramId,
): Promise<Instruction> {
   requireFreebetId(boostId);
   validateFillRfqBetIxData(fill, 'fill');
   const programAddress = resolveAggregatorProgramId(networkOrProgramId);
   const mint = fill.marketId.mint;
   const userAta = await getAta(user, mint, SPL_TOKEN_PROGRAM_ID, SPL_ASSOCIATED_TOKEN_PROGRAM_ID);
   const [issuerPda] = await getFreebetIssuerPda(issuerAuth, programAddress);
   const issuerAta = await getAta(issuerPda, mint, SPL_TOKEN_PROGRAM_ID, SPL_ASSOCIATED_TOKEN_PROGRAM_ID);
   const [boostPda] = await getBoostPda(issuerAuth, mint, boostId, programAddress);
   const [betPda] = await getBetPda(user, fill.betId, programAddress);
   const [configPda] = await getConfigPda(programAddress);
   const [mmConfigPda] = await getMmConfigPda(mmProgram);
   const eventStatePdaMeta = allowRfqWithoutPdas
      ? ro(SYSTEM_PROGRAM_ID)
      : rw((await getEventStatePda(mmProgram, fill.marketId.eventId))[0]);
   const marketDataPdaMeta = allowRfqWithoutPdas
      ? ro(SYSTEM_PROGRAM_ID)
      : rw((await getMmMarketDataPda(mmProgram, fill.marketId))[0]);
   const [mmEncumbrancePda] = await getMmEncumbrancePda(mmProgram, mint, programAddress);
   const liabilityAta = await getAta(mmEncumbrancePda, mint, SPL_TOKEN_PROGRAM_ID, SPL_ASSOCIATED_TOKEN_PROGRAM_ID);
   const mmTokenAta = await getAta(mmConfigPda, mint, SPL_TOKEN_PROGRAM_ID, SPL_ASSOCIATED_TOKEN_PROGRAM_ID);
   const nettingPdaMeta = hasActiveNetting
      ? rw((
         await getNettingPda(
            mmProgram,
            fill.marketId.eventId,
            fill.marketId.period,
            fill.marketId.operator,
            mint,
            programAddress,
         ))[0],
      )
      : ro(SYSTEM_PROGRAM_ID);
   const [mmInfoPda] = await getMmInfoPda(mmProgram, programAddress);
   return {
      programAddress,
      accounts: [
         ws(feepayer),
         frontendMeta(frontend),
         rs(user),
         rw(userAta),
         ro(issuerPda),
         ro(issuerAta),
         rw(boostPda),
         rw(betPda),
         ro(configPda),
         ro(programAddress),
         ro(mint),
         ro(SPL_TOKEN_PROGRAM_ID),
         ro(SYSVAR_RENT_ID),
         ro(SYSTEM_PROGRAM_ID),
         ro(CLOCK_ID),
         ro(mmProgram),
         rw(mmConfigPda),
         eventStatePdaMeta,
         marketDataPdaMeta,
         rw(mmEncumbrancePda),
         rw(liabilityAta),
         rw(mmTokenAta),
         nettingPdaMeta,
         rw(mmInfoPda),
      ],
      data: encodeAggregatorInstructionData({ kind: 'boostedFillRfqBet', boostId, data: fill }),
   };
}

/**
 * **`boosted_fill_rfq_parlay`** — user pays the stake. Signed RFQ payload is unprefixed.
 */
export async function getBoostedFillRfqParlayIx(
   fill: FillRfqParlayIxData,
   feepayer: Address,
   user: Address,
   issuerAuth: Address,
   boostId: number,
   mmProgram: Address,
   frontend: FrontendAccount = { address: SYSTEM_PROGRAM_ID },
   hasActiveNetting: boolean = false,
   networkOrProgramId?: NetworkOrProgramId,
): Promise<Instruction> {
   requireFreebetId(boostId);
   validateFillRfqParlayIxData(fill, 'fill');
   const programAddress = resolveAggregatorProgramId(networkOrProgramId);
   const firstLeg = fill.legs[0]!.marketId;
   const mint = firstLeg.mint;
   const userAta = await getAta(user, mint, SPL_TOKEN_PROGRAM_ID, SPL_ASSOCIATED_TOKEN_PROGRAM_ID);
   const [issuerPda] = await getFreebetIssuerPda(issuerAuth, programAddress);
   const issuerAta = await getAta(issuerPda, mint, SPL_TOKEN_PROGRAM_ID, SPL_ASSOCIATED_TOKEN_PROGRAM_ID);
   const [boostPda] = await getBoostPda(issuerAuth, mint, boostId, programAddress);
   const [betPda] = await getParlayBetPda(user, fill.betId, programAddress);
   const [configPda] = await getConfigPda(programAddress);
   const [mmConfigPda] = await getMmConfigPda(mmProgram);
   const [mmEncumbrancePda] = await getMmEncumbrancePda(mmProgram, mint, programAddress);
   const liabilityAta = await getAta(mmEncumbrancePda, mint, SPL_TOKEN_PROGRAM_ID, SPL_ASSOCIATED_TOKEN_PROGRAM_ID);
   const mmTokenAta = await getAta(mmConfigPda, mint, SPL_TOKEN_PROGRAM_ID, SPL_ASSOCIATED_TOKEN_PROGRAM_ID);
   const [mmInfoPda] = await getMmInfoPda(mmProgram, programAddress);
   const nettingPdaMeta = hasActiveNetting
      ? rw((
         await getNettingPda(
            mmProgram,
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
         rs(user),
         rw(userAta),
         ro(issuerPda),
         ro(issuerAta),
         rw(boostPda),
         rw(betPda),
         ro(configPda),
         ro(programAddress),
         ro(mint),
         ro(SPL_TOKEN_PROGRAM_ID),
         ro(SYSVAR_RENT_ID),
         ro(SYSTEM_PROGRAM_ID),
         ro(CLOCK_ID),
         ro(mmProgram),
         rw(mmConfigPda),
         rw(mmEncumbrancePda),
         rw(liabilityAta),
         rw(mmTokenAta),
         rw(mmInfoPda),
         nettingPdaMeta,
      ],
      data: encodeAggregatorInstructionData({ kind: 'boostedFillRfqParlay', boostId, data: fill }),
   };
}

/**
 * **`fill_cashout`** — auction cashout of a single bet; creates cashout ticket (+ optional live escrow).
 * `fillingMm` seeds the cashout PDA.
 * Fixed accounts: **17** (`ticket_feepayer` at index 1). Delay is derived from the ticket + quoted
 * sequence (`cashoutRequiresDelay`). Quoted `eventStateSequence` must be ≥ the ticket sequence.
 * The aggregator spends free liability toward the quoted payment, then CPIs the MM with
 * `amount_to_send` remainder (still CPIs when remainder is 0).
 *
 * @param bet - **TS:** {@link BetAccountData} — original ticket; `bet.feepayer` is the rent dest on full pregame close.
 */

export async function getFillParlayIx(
   fill: FillParlayIxData,
   feepayer: Address,
   user: Address,
   mmProgram: Address,
   frontend: FrontendAccount = { address: SYSTEM_PROGRAM_ID },
   hasActiveNetting: boolean = false,
   networkOrProgramId?: NetworkOrProgramId,
): Promise<Instruction> {
   validateFillParlayIxData(fill, 'fill');
   const programAddress = resolveAggregatorProgramId(networkOrProgramId);
   const firstLeg = fill.legs[0]!.marketId;
   const mint = firstLeg.mint;
   const userAta = await getAta(user, mint, SPL_TOKEN_PROGRAM_ID, SPL_ASSOCIATED_TOKEN_PROGRAM_ID);
   const [betPda] = await getParlayBetPda(user, fill.betId, programAddress);
   const [configPda] = await getConfigPda(programAddress);
   const [mmConfigPda] = await getMmConfigPda(mmProgram);
   const [mmEncumbrancePda] = await getMmEncumbrancePda(mmProgram, mint, programAddress);
   const liabilityAta = await getAta(
      mmEncumbrancePda,
      mint,
      SPL_TOKEN_PROGRAM_ID,
      SPL_ASSOCIATED_TOKEN_PROGRAM_ID,
   );
   const mmTokenAta = await getAta(mmConfigPda, mint, SPL_TOKEN_PROGRAM_ID, SPL_ASSOCIATED_TOKEN_PROGRAM_ID);
   const [mmInfoPda] = await getMmInfoPda(mmProgram, programAddress);
   const nettingPdaMeta = hasActiveNetting
      ? rw((
         await getNettingPda(
            mmProgram,
            firstLeg.eventId,
            firstLeg.period,
            firstLeg.operator,
            mint,
            programAddress,
         ))[0],
      )
      : ro(SYSTEM_PROGRAM_ID);
   const accounts = [
      ws(feepayer),
      frontendMeta(frontend),
      rs(user),
      rw(userAta),
      rw(betPda),
      ro(configPda),
      ro(programAddress),
      ro(mint),
      ro(SPL_TOKEN_PROGRAM_ID),
      ro(SYSVAR_RENT_ID),
      ro(SYSTEM_PROGRAM_ID),
      ro(CLOCK_ID),
      ro(mmProgram),
      rw(mmConfigPda),
      rw(mmEncumbrancePda),
      rw(liabilityAta),
      rw(mmTokenAta),
      ro(mmInfoPda),
      nettingPdaMeta,
   ];

   for (let legIdx = 0; legIdx < fill.numLegs; legIdx++) {
      const leg = fill.legs[legIdx]!;
      const [marketDataPda] = await getMmMarketDataPda(mmProgram, leg.marketId);
      const [eventStatePda] = await getEventStatePda(mmProgram, leg.marketId.eventId);
      accounts.push(ro(marketDataPda), ro(eventStatePda));
   }
   return {
      programAddress,
      accounts,
      data: encodeAggregatorInstructionData({
         kind: 'fillParlay',
         data: fill,
      }),
   };
}

/**
 * Build a **market-maker `get_quote_parlay`** instruction (`programAddress` = MM program).
 *
 * **Rust:** MM `get_quote_parlay::process` (`GET_QUOTE_PARLAY_IX_DISCRIMINATOR` = 122); accounts: `user`, clock sysvar, MM config, then `(market_data, event_state)` × L.
 */
