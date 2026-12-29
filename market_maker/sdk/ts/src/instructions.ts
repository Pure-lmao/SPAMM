import { AccountRole, type Instruction } from '@solana/instructions';
import type { Address } from '@solana/kit';

import {
   CLOCK_ID,
   CREATE_TOKEN_ACCOUNT_IX_DISCRIMINATOR,
   SPL_ASSOCIATED_TOKEN_PROGRAM_ID,
   SPL_TOKEN_PROGRAM_ID,
   SYSVAR_RENT_ID,
   SYSTEM_PROGRAM_ID,
} from './constants';
import {
   encodeFillCashoutQuoteIxData,
   encodeFillCashoutParlayQuoteIxData,
   encodeFillParlayQuoteIxData,
   encodeFillBetQuoteIxData,
   encodeGetCashoutQuoteIxData,
   encodeGetCashoutQuoteParlayIxData,
   encodeGetQuoteIxData,
   encodeGetQuoteParlayIxData,
   encodeMarketMakerInstructionData,
   FILL_CASHOUT_QUOTE_IX_DISCRIMINATOR,
   FILL_CASHOUT_PARLAY_QUOTE_IX_DISCRIMINATOR,
   FILL_CASHOUT_RFQ_IX_DISCRIMINATOR,
   FILL_CASHOUT_PARLAY_RFQ_IX_DISCRIMINATOR,
   FILL_BET_QUOTE_IX_DISCRIMINATOR,
   FILL_QUOTE_PARLAY_IX_DISCRIMINATOR,
   GET_CASHOUT_QUOTE_IX_DISCRIMINATOR,
   GET_CASHOUT_QUOTE_PARLAY_IX_DISCRIMINATOR,
   GET_QUOTE_IX_DISCRIMINATOR,
   GET_QUOTE_PARLAY_IX_DISCRIMINATOR,
   MM_FILL_BET_RFQ_IX_DISCRIMINATOR,
   MM_FILL_PARLAY_RFQ_IX_DISCRIMINATOR,
   PULL_LIABILITY_SHORTFALL_IX_DISCRIMINATOR,
   SET_ALLOW_RFQ_WITHOUT_PDAS_IX_DISCRIMINATOR,
   WITHDRAW_FROM_TOKEN_ACCOUNT_IX_DISCRIMINATOR,
} from './codex';
import {
   getAta,
   getEventStatePda,
   getMmConfigPda,
   getMmEncumbrancePda,
   getMmInfoPda,
   getMmMarketDataPda,
} from 'spamm-aggregator-sdk';
import type {
   EventGameState,
   EventId,
   FillCashoutQuoteIxData,
   FillCashoutParlayQuoteIxData,
   FillParlayQuoteIxData,
   FillBetQuoteIxData,
   FillRfqIxData,
   GetCashoutQuoteIxData,
   GetCashoutQuoteParlayIxData,
   GetQuoteIxData,
   GetQuoteParlayIxData,
   MarketId,
   ParlayLegSel,
} from './types';
import {
   validateEventGameState,
   validateEventId,
   validateFillParlayQuoteIxData,
   validateFillBetQuoteIxData,
   validateGetQuoteIxData,
   validateGetQuoteParlayIxData,
   validateGetCashoutQuoteIxData,
   validateFillCashoutQuoteIxData,
   validateGetCashoutQuoteParlayIxData,
   validateFillCashoutParlayQuoteIxData,
   validateMarketId,
   validateOdds,
   validateU16,
   validateU32Bigint,
} from './validate';

export {
   CLOSE_EVENT_IX_DISCRIMINATOR,
   CLOSE_MARKET_IX_DISCRIMINATOR,
   FILL_QUOTE_PARLAY_IX_DISCRIMINATOR,
   GET_QUOTE_IX_DISCRIMINATOR,
   GET_QUOTE_PARLAY_IX_DISCRIMINATOR,
   INIT_EVENT_IX_DISCRIMINATOR,
   INIT_MARKET_IX_DISCRIMINATOR,
   INIT_PROGRAM_IX_DISCRIMINATOR,
   MM_FILL_BET_RFQ_IX_DISCRIMINATOR,
   MM_FILL_PARLAY_RFQ_IX_DISCRIMINATOR,
   PULL_LIABILITY_SHORTFALL_IX_DISCRIMINATOR,
   SET_ALLOW_RFQ_WITHOUT_PDAS_IX_DISCRIMINATOR,
   SET_RFQ_SIGNER_IX_DISCRIMINATOR,
   UPDATE_EVENT_STATE_IX_DISCRIMINATOR,
   WITHDRAW_FROM_TOKEN_ACCOUNT_IX_DISCRIMINATOR,
   WRITE_ARBITRARY_DATA_IX_DISCRIMINATOR,
} from './codex';

/**
 * Payload for MM **`get_quote`** (same wire as aggregator CPI `GetQuoteIxData`).
 *
 * **Rust:** `GetQuoteIxPayload` / `GetQuoteIxData` on the MM program (`GET_QUOTE_IX_DISCRIMINATOR` = 120).
 */
export type MmGetQuote = {
   amount: bigint;
   minOddsScaled: bigint;
   side: number;
   eventGameState: EventGameState;
   eventStateSequence: number;
   marketId: MarketId;
};

/** Leg table for MM **`get_quote_parlay`** (matches aggregator `GetQuoteParlayIxData.legs`). */
export type MmGetQuoteParlay = {
   amount: bigint;
   minOddsScaled: bigint;
   isNegated: boolean;
   legs: readonly ParlayLegSel[];
};

const ro = (address: Address) => ({ address, role: AccountRole.READONLY });
const rs = (address: Address) => ({ address, role: AccountRole.READONLY_SIGNER });
const rw = (address: Address) => ({ address, role: AccountRole.WRITABLE });
const ws = (address: Address) => ({ address, role: AccountRole.WRITABLE_SIGNER });

/**
 * **`init_program`** — MM config PDA. Open a collateral ATA per mint with `getCreateTokenAccountIx`.
 *
 * **Rust:** `market_maker::instructions::init_program` (`INIT_PROGRAM_IX_DISCRIMINATOR` = 100).
 */
export async function getInitProgramIx(
   feepayer: Address,
   mmProgram: Address,
   rfqSigner?: Address,
): Promise<Instruction> {
   const [configPda] = await getMmConfigPda(mmProgram);
   return {
      programAddress: mmProgram,
      accounts: [
         ws(feepayer),
         rw(configPda),
         ro(SYSVAR_RENT_ID),
         ro(SYSTEM_PROGRAM_ID),
      ],
      data: encodeMarketMakerInstructionData({
         kind: 'initProgram',
         data: {
            admin: feepayer,
            rfqSigner: rfqSigner ?? feepayer,
         },
      }),
   };
}

/** **`create_token_account`** — config PDA collateral ATA for one mint (`CREATE_TOKEN_ACCOUNT_IX_DISCRIMINATOR` = 102). */
export async function getCreateTokenAccountIx(
   admin: Address,
   mmProgram: Address,
   mint: Address,
): Promise<Instruction> {
   const [configPda] = await getMmConfigPda(mmProgram);
   const tokenAccount = await getAta(configPda, mint);
   return {
      programAddress: mmProgram,
      accounts: [
         ws(admin),
         ro(configPda),
         rw(tokenAccount),
         ro(mint),
         ro(SPL_TOKEN_PROGRAM_ID),
         ro(SPL_ASSOCIATED_TOKEN_PROGRAM_ID),
         ro(SYSTEM_PROGRAM_ID),
      ],
      data: new Uint8Array([CREATE_TOKEN_ACCOUNT_IX_DISCRIMINATOR]),
   };
}

export async function getSetRfqSignerIx(
   admin: Address,
   mmProgram: Address,
   rfqSigner: Address,
): Promise<Instruction> {
   const [configPda] = await getMmConfigPda(mmProgram);
   return {
      programAddress: mmProgram,
      accounts: [ws(admin), rw(configPda), ro(rfqSigner)],
      data: encodeMarketMakerInstructionData({ kind: 'setRfqSigner' }),
   };
}

export async function getSetAllowRfqWithoutPdasIx(
   admin: Address,
   mmProgram: Address,
   allowRfqWithoutPdas: boolean,
): Promise<Instruction> {
   const [configPda] = await getMmConfigPda(mmProgram);
   return {
      programAddress: mmProgram,
      accounts: [ws(admin), rw(configPda), ro(SYSTEM_PROGRAM_ID)],
      data: encodeMarketMakerInstructionData({
         kind: 'setAllowRfqWithoutPdas',
         allowRfqWithoutPdas,
      }),
   };
}

export async function getPullLiabilityShortfallIx(
   mmProgram: Address,
   mint: Address,
   amount: bigint,
): Promise<Instruction> {
   const [configPda] = await getMmConfigPda(mmProgram);
   const [mmInfoPda] = await getMmInfoPda(mmProgram);
   const mmTokenAta = await getAta(configPda, mint);
   const [encumbrancePda] = await getMmEncumbrancePda(mmProgram, mint);
   const liabilityAta = await getAta(encumbrancePda, mint);
   return {
      programAddress: mmProgram,
      accounts: [
         rs(mmInfoPda),
         rw(configPda),
         rw(mmTokenAta),
         rw(liabilityAta),
         ro(mint),
         ro(SPL_TOKEN_PROGRAM_ID),
      ],
      data: encodeMarketMakerInstructionData({
         kind: 'pullLiabilityShortfall',
         data: {
            instructionDiscriminator: PULL_LIABILITY_SHORTFALL_IX_DISCRIMINATOR,
            amount,
         },
      }),
   };
}

/** MM **`fill_bet_rfq`** CPI entry for single-bet RFQ (normally invoked by aggregator; exposed for tests). */
export async function getMmFillBetRfqIx(
   user: Address,
   mmProgram: Address,
   marketId: MarketId,
   amountToSend: bigint,
   frontend: Address = SYSTEM_PROGRAM_ID,
): Promise<Instruction> {
   const [configPda] = await getMmConfigPda(mmProgram);
   const [marketDataPda] = await getMmMarketDataPda(mmProgram, marketId);
   const [eventStatePda] = await getEventStatePda(mmProgram, marketId.eventId);
   const mint = marketId.mint;
   const mmTokenAta = await getAta(configPda, mint);
   const [encumbrancePda] = await getMmEncumbrancePda(mmProgram, mint);
   const liabilityAta = await getAta(encumbrancePda, mint);
   const data: FillRfqIxData = {
      instructionDiscriminator: MM_FILL_BET_RFQ_IX_DISCRIMINATOR,
      amountToSend,
   };
   return {
      programAddress: mmProgram,
      accounts: [
         ro(user),
         ro(frontend),
         rs((await getMmInfoPda(mmProgram))[0]),
         rw(marketDataPda),
         rw(eventStatePda),
         rw(configPda),
         rw(mmTokenAta),
         rw(liabilityAta),
         ro(mint),
         ro(SPL_TOKEN_PROGRAM_ID),
      ],
      data: encodeMarketMakerInstructionData({ kind: 'fillBetRfq', data }),
   };
}

/** MM **`fill_parlay_rfq`** CPI entry for parlay RFQ (no market_data account). */
export async function getMmFillParlayRfqIx(
   user: Address,
   mmProgram: Address,
   mint: Address,
   amountToSend: bigint,
   frontend: Address = SYSTEM_PROGRAM_ID,
): Promise<Instruction> {
   const [configPda] = await getMmConfigPda(mmProgram);
   const mmTokenAta = await getAta(configPda, mint);
   const [encumbrancePda] = await getMmEncumbrancePda(mmProgram, mint);
   const liabilityAta = await getAta(encumbrancePda, mint);
   const data: FillRfqIxData = {
      instructionDiscriminator: MM_FILL_PARLAY_RFQ_IX_DISCRIMINATOR,
      amountToSend,
   };
   return {
      programAddress: mmProgram,
      accounts: [
         ro(user),
         ro(frontend),
         rs((await getMmInfoPda(mmProgram))[0]),
         rw(configPda),
         rw(mmTokenAta),
         rw(liabilityAta),
         ro(mint),
         ro(SPL_TOKEN_PROGRAM_ID),
      ],
      data: encodeMarketMakerInstructionData({ kind: 'fillParlayRfq', data }),
   };
}

export async function getWithdrawFromTokenAccountIx(
   admin: Address,
   mmProgram: Address,
   destinationAta: Address,
   mint: Address,
): Promise<Instruction> {
   const [configPda] = await getMmConfigPda(mmProgram);
   const tokenAccount = await getAta(configPda, mint);
   return {
      programAddress: mmProgram,
      data: new Uint8Array([WITHDRAW_FROM_TOKEN_ACCOUNT_IX_DISCRIMINATOR]),
      accounts: [ws(admin), ro(configPda), rw(tokenAccount), ro(mint), ro(SPL_TOKEN_PROGRAM_ID), rw(destinationAta)],
   };
}

/**
 * Doppler oracle refresh — two-account entrypoint (`Oracle::<[u32; 3]>`).
 *
 * Accounts: admin (writable signer), market-data PDA (writable).
 * Data: disc `0` || `sequence` u32 || `odds0` u32 || `odds1` u32 || `odds2` u32 (third defaults to 0).
 */
export async function getUpdateOracleIx(auth: Address, mmProgram: Address, marketId: MarketId, sequence: bigint, odds0: bigint, odds1: bigint, odds2: bigint = 0n): Promise<Instruction> {
   validateMarketId(marketId, 'marketId');
   validateU32Bigint(sequence, 'sequence');
   validateOdds(odds0, 'odds0');
   validateOdds(odds1, 'odds1');
   validateOdds(odds2, 'odds2');
   const [marketDataPda] = await getMmMarketDataPda(mmProgram, marketId);
   return {
      programAddress: mmProgram,
      accounts: [ws(auth), rw(marketDataPda)],
      data: encodeMarketMakerInstructionData({ kind: 'updateOracle', sequence, odds0, odds1, odds2 }),
   };
}

/**
 * **`init_event`** — create `["event_state", event_id]` PDA.
 *
 * **Rust:** `init_event::process` (discriminator 110). Accounts: feepayer, config PDA, event-state PDA, rent sysvar, system program.
 */
export async function getInitEventIx(
   feepayer: Address,
   eventId: EventId,
   mmProgram: Address,
   eventBody: Uint8Array = new Uint8Array(),
): Promise<Instruction> {
   validateEventId(eventId, 'eventId');
   const [configPda] = await getMmConfigPda(mmProgram);
   const [eventStatePda] = await getEventStatePda(mmProgram, eventId);
   return {
      programAddress: mmProgram,
      accounts: [ws(feepayer), ro(configPda), rw(eventStatePda), ro(SYSVAR_RENT_ID), ro(SYSTEM_PROGRAM_ID)],
      data: encodeMarketMakerInstructionData({ kind: 'initEvent', eventId, eventBody }),
   };
}

/**
 * **`update_event_state`** — set `sequence` and `game_state` on the event-state PDA (admin).
 *
 * **Rust:** `update_event_state::process` (discriminator **114**).
 */
export async function getUpdateEventStateIx(
   feepayer: Address,
   mmProgram: Address,
   eventId: EventId,
   sequence: number,
   gameState: EventGameState,
): Promise<Instruction> {
   validateEventId(eventId, 'eventId');
   validateU16(sequence, 'sequence');
   validateEventGameState(gameState, 'gameState');
   const [configPda] = await getMmConfigPda(mmProgram);
   const [eventStatePda] = await getEventStatePda(mmProgram, eventId);
   return {
      programAddress: mmProgram,
      accounts: [ws(feepayer), ro(configPda), rw(eventStatePda)],
      data: encodeMarketMakerInstructionData({ kind: 'updateEventState', eventId, sequence, gameState }),
   };
}

/**
 * **`init_market`** — create market-data PDA `["market_data", market_id_body, operator, mint]`; instruction tail is
 * `market_id` + oracle odds body (8-byte two-outcome bodies are padded to 12 bytes to match the on-chain floor).
 *
 * **Rust:** `init_market::process` (discriminator 111). Accounts: feepayer, config PDA, market-data PDA, rent sysvar, system program.
 */
export async function getInitMarketIx(
   feepayer: Address,
   mmProgram: Address,
   marketId: MarketId,
   oracleBody: Uint8Array,
): Promise<Instruction> {
   validateMarketId(marketId, 'marketId');
   let paddedBody = oracleBody;
   if (oracleBody.length === 8) {
      paddedBody = new Uint8Array(12);
      paddedBody.set(oracleBody);
   } else if (oracleBody.length !== 12) {
      throw new RangeError('oracleBody must be 8 bytes (2×u32) or 12 bytes (3×u32)');
   }
   const [configPda] = await getMmConfigPda(mmProgram);
   const [marketDataPda] = await getMmMarketDataPda(mmProgram, marketId);
   return {
      programAddress: mmProgram,
      accounts: [ws(feepayer), ro(configPda), rw(marketDataPda), ro(SYSVAR_RENT_ID), ro(SYSTEM_PROGRAM_ID)],
      data: encodeMarketMakerInstructionData({ kind: 'initMarket', marketId, oracleBody: paddedBody }),
   };
}

/**
 * **`close_event`** — close event-state PDA.
 *
 * **Rust:** `close_event::process` (discriminator 112).
 */
export async function getCloseEventIx(auth: Address, mmProgram: Address, eventId: EventId): Promise<Instruction> {
   validateEventId(eventId, 'eventId');
   const [configPda] = await getMmConfigPda(mmProgram);
   const [eventStatePda] = await getEventStatePda(mmProgram, eventId);
   return {
      programAddress: mmProgram,
      accounts: [ws(auth), ro(configPda), rw(eventStatePda), ro(SYSTEM_PROGRAM_ID)],
      data: encodeMarketMakerInstructionData({ kind: 'closeEvent', eventId }),
   };
}

/**
 * **`close_market`** — close market-data PDA for `market_id` (trailing ix bytes ignored on-chain).
 *
 * **Rust:** `close_market::process` (discriminator 113).
 */
export async function getCloseMarketIx(auth: Address, mmProgram: Address, marketId: MarketId): Promise<Instruction> {
   validateMarketId(marketId, 'marketId');
   const [configPda] = await getMmConfigPda(mmProgram);
   const [marketDataPda] = await getMmMarketDataPda(mmProgram, marketId);
   return {
      programAddress: mmProgram,
      accounts: [ws(auth), ro(configPda), rw(marketDataPda), ro(SYSTEM_PROGRAM_ID)],
      data: encodeMarketMakerInstructionData({ kind: 'closeMarket', marketId }),
   };
}

/**
 * **`get_quote`** — MM program entry; accounts: user, clock sysvar, market_data, event_state, config.
 *
 * **Rust:** `get_quote::process` (`GET_QUOTE_IX_DISCRIMINATOR` = 120).
 */
export async function getMmGetQuoteIx(
   quote: MmGetQuote,
   mmProgram: Address,
   user: Address,
   frontend: Address = SYSTEM_PROGRAM_ID,
): Promise<Instruction> {
   const data: GetQuoteIxData = {
      instructionDiscriminator: GET_QUOTE_IX_DISCRIMINATOR,
      amount: quote.amount,
      oddsScaled: quote.minOddsScaled,
      marketId: quote.marketId,
      side: quote.side,
      eventGameState: quote.eventGameState,
      eventStateSequence: quote.eventStateSequence,
   };
   validateGetQuoteIxData(data, 'quote');
   const [mmConfigPda] = await getMmConfigPda(mmProgram);
   const [marketDataPda] = await getMmMarketDataPda(mmProgram, quote.marketId);
   const [eventStatePda] = await getEventStatePda(mmProgram, quote.marketId.eventId);
   const ixData = encodeGetQuoteIxData(data);
   return {
      programAddress: mmProgram,
      accounts: [ro(user), ro(frontend), ro(CLOCK_ID), ro(marketDataPda), ro(eventStatePda), ro(mmConfigPda)],
      data: ixData,
   };
}

/**
 * **`get_quote_parlay`** — MM program; combined parlay quote via return data.
 *
 * **Rust:** `get_quote_parlay::process` (`GET_QUOTE_PARLAY_IX_DISCRIMINATOR` = 122).
 */
export async function getMmGetQuoteParlayIx(
   quote: MmGetQuoteParlay,
   mmProgram: Address,
   user: Address,
   frontend: Address = SYSTEM_PROGRAM_ID,
): Promise<Instruction> {
   const numLegs = quote.legs.length;
   const data: GetQuoteParlayIxData = {
      instructionDiscriminator: GET_QUOTE_PARLAY_IX_DISCRIMINATOR,
      amount: quote.amount,
      oddsScaled: quote.minOddsScaled,
      isNegated: quote.isNegated,
      numLegs,
      legs: quote.legs,
   };
   validateGetQuoteParlayIxData(data, 'quote');
   const ixData = encodeGetQuoteParlayIxData(data);
   const [mmConfigPda] = await getMmConfigPda(mmProgram);
   const accounts: { address: Address; role: AccountRole }[] = [
      ro(user),
      ro(frontend),
      ro(CLOCK_ID),
      ro(mmConfigPda),
   ];
   for (const leg of quote.legs) {
      const [marketDataPda] = await getMmMarketDataPda(mmProgram, leg.marketId);
      const [eventStatePda] = await getEventStatePda(mmProgram, leg.marketId.eventId);
      accounts.push(ro(marketDataPda), ro(eventStatePda));
   }
   return {
      programAddress: mmProgram,
      accounts,
      data: ixData,
   };
}

/**
 * **`fill_parlay_quote`** — pay out the parlay fill (aggregator CPI order). **`liabilityAta`** is the MM liability vault ATA (typically derived with the aggregator encumbrance PDA as owner).
 *
 * **Rust:** `fill_parlay_quote::process` (`FILL_QUOTE_PARLAY_IX_DISCRIMINATOR` = 123).
 */
export async function getMmFillParlayQuoteIx(
   params: Omit<FillParlayQuoteIxData, 'instructionDiscriminator'>,
   mmProgram: Address,
   user: Address,
   liabilityAta: Address,
   mint: Address,
): Promise<Instruction> {
   const full: FillParlayQuoteIxData = {
      instructionDiscriminator: FILL_QUOTE_PARLAY_IX_DISCRIMINATOR,
      ...params,
   };
   validateFillParlayQuoteIxData(full, 'fill');
   const ixData = encodeFillParlayQuoteIxData(full);
   const [mmConfigPda] = await getMmConfigPda(mmProgram);
   const mmTokenAta = await getAta(mmConfigPda, mint);
   return {
      programAddress: mmProgram,
      accounts: [
         ro(user),
         rs((await getMmInfoPda(mmProgram))[0]),
         rw(mmConfigPda),
         rw(mmTokenAta),
         rw(liabilityAta),
         ro(mint),
         ro(SPL_TOKEN_PROGRAM_ID),
      ],
      data: ixData,
   };
}

/**
 * **`fill_bet_quote`** — pay out the fill (aggregator CPI order). **`liabilityAta`** is the MM liability vault ATA.
 *
 * **Rust:** `fill_bet_quote::process` (`FILL_BET_QUOTE_IX_DISCRIMINATOR` = 121).
 */
export async function getMmFillBetQuoteIx(
   params: Omit<FillBetQuoteIxData, 'instructionDiscriminator'>,
   mmProgram: Address,
   user: Address,
   liabilityAta: Address,
): Promise<Instruction> {
   const full: FillBetQuoteIxData = {
      instructionDiscriminator: FILL_BET_QUOTE_IX_DISCRIMINATOR,
      ...params,
   };
   validateFillBetQuoteIxData(full, 'fill');
   const ixData = encodeFillBetQuoteIxData(full);
   const [mmConfigPda] = await getMmConfigPda(mmProgram);
   const [marketDataPda] = await getMmMarketDataPda(mmProgram, params.marketId);
   const [eventStatePda] = await getEventStatePda(mmProgram, params.marketId.eventId);
   const mint = params.marketId.mint;
   const mmTokenAta = await getAta(mmConfigPda, mint);
   return {
      programAddress: mmProgram,
      accounts: [
         ro(user),
         rs((await getMmInfoPda(mmProgram))[0]),
         rw(marketDataPda),
         rw(eventStatePda),
         rw(mmConfigPda),
         rw(mmTokenAta),
         rw(liabilityAta),
         ro(mint),
         ro(SPL_TOKEN_PROGRAM_ID),
      ],
      data: ixData,
   };
}

/**
 * **`get_cashout_quote`** — MM cashout quote via return data.
 *
 * **Rust:** `get_cashout_quote::process` (`GET_CASHOUT_QUOTE_IX_DISCRIMINATOR` = 140).
 */
export async function getMmGetCashoutQuoteIx(
   params: Omit<GetCashoutQuoteIxData, 'instructionDiscriminator'>,
   mmProgram: Address,
   user: Address,
   frontend: Address = SYSTEM_PROGRAM_ID,
): Promise<Instruction> {
   const full: GetCashoutQuoteIxData = {
      instructionDiscriminator: GET_CASHOUT_QUOTE_IX_DISCRIMINATOR,
      ...params,
   };
   validateGetCashoutQuoteIxData(full);
   const ixData = encodeGetCashoutQuoteIxData(full);
   const [mmConfigPda] = await getMmConfigPda(mmProgram);
   const [marketDataPda] = await getMmMarketDataPda(mmProgram, params.marketId);
   const [eventStatePda] = await getEventStatePda(mmProgram, params.marketId.eventId);
   return {
      programAddress: mmProgram,
      accounts: [
         ro(user),
         ro(frontend),
         ro(CLOCK_ID),
         ro(marketDataPda),
         ro(eventStatePda),
         ro(mmConfigPda),
      ],
      data: ixData,
   };
}

/**
 * **`fill_cashout_quote`** — transfer `amountToSend` from MM ATA to payment dest.
 *
 * **Rust:** `fill_cashout_quote::process` (`FILL_CASHOUT_QUOTE_IX_DISCRIMINATOR` = 141).
 */
export async function getMmFillCashoutQuoteIx(
   params: Omit<FillCashoutQuoteIxData, 'instructionDiscriminator'>,
   mmProgram: Address,
   user: Address,
   paymentDest: Address,
): Promise<Instruction> {
   const full: FillCashoutQuoteIxData = {
      instructionDiscriminator: FILL_CASHOUT_QUOTE_IX_DISCRIMINATOR,
      ...params,
   };
   validateFillCashoutQuoteIxData(full);
   const ixData = encodeFillCashoutQuoteIxData(full);
   const [mmConfigPda] = await getMmConfigPda(mmProgram);
   const [marketDataPda] = await getMmMarketDataPda(mmProgram, params.marketId);
   const [eventStatePda] = await getEventStatePda(mmProgram, params.marketId.eventId);
   const mint = params.marketId.mint;
   const mmTokenAta = await getAta(mmConfigPda, mint);
   return {
      programAddress: mmProgram,
      accounts: [
         ro(user),
         rs((await getMmInfoPda(mmProgram))[0]),
         rw(marketDataPda),
         rw(eventStatePda),
         rw(mmConfigPda),
         rw(mmTokenAta),
         rw(paymentDest),
         ro(mint),
         ro(SPL_TOKEN_PROGRAM_ID),
      ],
      data: ixData,
   };
}

/**
 * **`get_cashout_quote_parlay`** — MM parlay cashout quote via return data.
 *
 * **Rust:** `get_cashout_quote_parlay::process` (`GET_CASHOUT_QUOTE_PARLAY_IX_DISCRIMINATOR` = 142).
 */
export async function getMmGetCashoutQuoteParlayIx(
   params: Omit<GetCashoutQuoteParlayIxData, 'instructionDiscriminator'>,
   mmProgram: Address,
   user: Address,
   frontend: Address = SYSTEM_PROGRAM_ID,
): Promise<Instruction> {
   const full: GetCashoutQuoteParlayIxData = {
      instructionDiscriminator: GET_CASHOUT_QUOTE_PARLAY_IX_DISCRIMINATOR,
      ...params,
   };
   validateGetCashoutQuoteParlayIxData(full);
   const ixData = encodeGetCashoutQuoteParlayIxData(full);
   const [mmConfigPda] = await getMmConfigPda(mmProgram);
   const accounts: { address: Address; role: AccountRole }[] = [
      ro(user),
      ro(frontend),
      ro(CLOCK_ID),
      ro(mmConfigPda),
   ];
   for (const leg of params.legs.slice(0, params.numLegs)) {
      const [marketDataPda] = await getMmMarketDataPda(mmProgram, leg.marketId);
      const [eventStatePda] = await getEventStatePda(mmProgram, leg.marketId.eventId);
      accounts.push(ro(marketDataPda), ro(eventStatePda));
   }
   return {
      programAddress: mmProgram,
      accounts,
      data: ixData,
   };
}

/**
 * **`fill_cashout_parlay_quote`** — transfer `amountToSend` from MM ATA to payment dest.
 *
 * **Rust:** `fill_cashout_parlay_quote::process` (`FILL_CASHOUT_PARLAY_QUOTE_IX_DISCRIMINATOR` = 143).
 */
export async function getMmFillCashoutParlayQuoteIx(
   params: Omit<FillCashoutParlayQuoteIxData, 'instructionDiscriminator'>,
   mmProgram: Address,
   user: Address,
   paymentDest: Address,
   mint: Address,
): Promise<Instruction> {
   const full: FillCashoutParlayQuoteIxData = {
      instructionDiscriminator: FILL_CASHOUT_PARLAY_QUOTE_IX_DISCRIMINATOR,
      ...params,
   };
   validateFillCashoutParlayQuoteIxData(full);
   const ixData = encodeFillCashoutParlayQuoteIxData(full);
   const [mmConfigPda] = await getMmConfigPda(mmProgram);
   const mmTokenAta = await getAta(mmConfigPda, mint);
   return {
      programAddress: mmProgram,
      accounts: [
         ro(user),
         rs((await getMmInfoPda(mmProgram))[0]),
         rw(mmConfigPda),
         rw(mmTokenAta),
         rw(paymentDest),
         ro(mint),
         ro(SPL_TOKEN_PROGRAM_ID),
      ],
      data: ixData,
   };
}

/**
 * **`fill_cashout_rfq`** — transfer `amountToSend` from MM ATA to payment dest (aggregator CPI order).
 *
 * **Rust:** `fill_cashout_rfq::process` (`FILL_CASHOUT_RFQ_IX_DISCRIMINATOR` = 144).
 */
export async function getMmFillCashoutRfqIx(
   user: Address,
   mmProgram: Address,
   marketId: MarketId,
   amountToSend: bigint,
   paymentDest: Address,
   frontend: Address = SYSTEM_PROGRAM_ID,
): Promise<Instruction> {
   const [configPda] = await getMmConfigPda(mmProgram);
   const [marketDataPda] = await getMmMarketDataPda(mmProgram, marketId);
   const [eventStatePda] = await getEventStatePda(mmProgram, marketId.eventId);
   const mint = marketId.mint;
   const mmTokenAta = await getAta(configPda, mint);
   const data: FillRfqIxData = {
      instructionDiscriminator: FILL_CASHOUT_RFQ_IX_DISCRIMINATOR,
      amountToSend,
   };
   return {
      programAddress: mmProgram,
      accounts: [
         ro(user),
         ro(frontend),
         rs((await getMmInfoPda(mmProgram))[0]),
         rw(marketDataPda),
         rw(eventStatePda),
         rw(configPda),
         rw(mmTokenAta),
         rw(paymentDest),
         ro(mint),
         ro(SPL_TOKEN_PROGRAM_ID),
      ],
      data: encodeMarketMakerInstructionData({ kind: 'fillCashoutRfq', data }),
   };
}

/**
 * **`fill_cashout_parlay_rfq`** — transfer `amountToSend` from MM ATA to payment dest (aggregator CPI order).
 *
 * **Rust:** `fill_cashout_parlay_rfq::process` (`FILL_CASHOUT_PARLAY_RFQ_IX_DISCRIMINATOR` = 145).
 */
export async function getMmFillCashoutParlayRfqIx(
   user: Address,
   mmProgram: Address,
   mint: Address,
   amountToSend: bigint,
   paymentDest: Address,
   frontend: Address = SYSTEM_PROGRAM_ID,
): Promise<Instruction> {
   const [configPda] = await getMmConfigPda(mmProgram);
   const mmTokenAta = await getAta(configPda, mint);
   const data: FillRfqIxData = {
      instructionDiscriminator: FILL_CASHOUT_PARLAY_RFQ_IX_DISCRIMINATOR,
      amountToSend,
   };
   return {
      programAddress: mmProgram,
      accounts: [
         ro(user),
         ro(frontend),
         rs((await getMmInfoPda(mmProgram))[0]),
         rw(configPda),
         rw(mmTokenAta),
         rw(paymentDest),
         ro(mint),
         ro(SPL_TOKEN_PROGRAM_ID),
      ],
      data: encodeMarketMakerInstructionData({ kind: 'fillCashoutParlayRfq', data }),
   };
}

export async function getWriteArbitraryDataIx(
   admin: Address,
   mmProgram: Address,
   account: Address,
   data: Uint8Array,
): Promise<Instruction> {
   const [mmConfigPda] = await getMmConfigPda(mmProgram);
   return {
      programAddress: mmProgram,
      accounts: [ws(admin), ro(mmConfigPda), rw(account), ro(SYSVAR_RENT_ID), ro(SYSTEM_PROGRAM_ID)],
      data: encodeMarketMakerInstructionData({ kind: 'writeArbitraryData', data }),
   };
}

export async function getForceClosePdaIx(auth: Address, mmProgram: Address, pda: Address): Promise<Instruction> {
   const [mmConfigPda] = await getMmConfigPda(mmProgram);
   return {
      programAddress: mmProgram,
      accounts: [ws(auth), ro(mmConfigPda), rw(pda), ro(SYSTEM_PROGRAM_ID)],
      data: encodeMarketMakerInstructionData({ kind: 'forceClosePda' }),
   };
}

export type MarketMakerInstructionInput =
   | {
        kind: 'updateOracleBody';
        auth: Address;
        mmProgram: Address;
        marketId: MarketId;
        sequence: bigint;
        odds0: bigint;
        odds1: bigint;
        odds2?: bigint;
     }
   | { kind: 'initProgram'; feepayer: Address; mmProgram: Address; rfqSigner?: Address }
   | { kind: 'setRfqSigner'; admin: Address; mmProgram: Address; rfqSigner: Address }
   | { kind: 'createTokenAccount'; admin: Address; mmProgram: Address; mint: Address }
   | {
        kind: 'setAllowRfqWithoutPdas';
        admin: Address;
        mmProgram: Address;
        allowRfqWithoutPdas: boolean;
     }
   | { kind: 'initEvent'; feepayer: Address; eventId: EventId; mmProgram: Address; eventBody?: Uint8Array }
   | {
        kind: 'updateEventState';
        feepayer: Address;
        mmProgram: Address;
        eventId: EventId;
        sequence: number;
        gameState: EventGameState;
     }
   | {
        kind: 'initMarket';
        feepayer: Address;
        mmProgram: Address;
        marketId: MarketId;
        oracleBody: Uint8Array;
     }
   | { kind: 'closeEvent'; auth: Address; eventId: EventId; mmProgram: Address }
   | { kind: 'closeMarket'; auth: Address; marketId: MarketId; mmProgram: Address }
   | { kind: 'getQuote'; quote: MmGetQuote; mmProgram: Address; user: Address; frontend?: Address }
   | { kind: 'getQuoteParlay'; quote: MmGetQuoteParlay; mmProgram: Address; user: Address; frontend?: Address }
   | {
        kind: 'fillBetRfq';
        user: Address;
        mmProgram: Address;
        marketId: MarketId;
        amountToSend: bigint;
        frontend?: Address;
     }
   | {
        kind: 'fillParlayRfq';
        user: Address;
        mmProgram: Address;
        mint: Address;
        amountToSend: bigint;
        frontend?: Address;
     }
   | {
        kind: 'pullLiabilityShortfall';
        mmProgram: Address;
        mint: Address;
        amount: bigint;
     }
   | {
        kind: 'fillBetQuote';
        params: Omit<FillBetQuoteIxData, 'instructionDiscriminator'>;
        mmProgram: Address;
        user: Address;
        liabilityAta: Address;
     }
   | {
        kind: 'fillParlayQuote';
        params: Omit<FillParlayQuoteIxData, 'instructionDiscriminator'>;
        mmProgram: Address;
        user: Address;
        liabilityAta: Address;
        mint: Address;
     }
   | {
        kind: 'getCashoutQuote';
        params: Omit<GetCashoutQuoteIxData, 'instructionDiscriminator'>;
        mmProgram: Address;
        user: Address;
        frontend?: Address;
     }
   | {
        kind: 'fillCashoutQuote';
        params: Omit<FillCashoutQuoteIxData, 'instructionDiscriminator'>;
        mmProgram: Address;
        user: Address;
        paymentDest: Address;
     }
   | {
        kind: 'getCashoutQuoteParlay';
        params: Omit<GetCashoutQuoteParlayIxData, 'instructionDiscriminator'>;
        mmProgram: Address;
        user: Address;
        frontend?: Address;
     }
   | {
        kind: 'fillCashoutParlayQuote';
        params: Omit<FillCashoutParlayQuoteIxData, 'instructionDiscriminator'>;
        mmProgram: Address;
        user: Address;
        paymentDest: Address;
        mint: Address;
     }
   | {
        kind: 'fillCashoutRfq';
        user: Address;
        mmProgram: Address;
        marketId: MarketId;
        amountToSend: bigint;
        paymentDest: Address;
        frontend?: Address;
     }
   | {
        kind: 'fillCashoutParlayRfq';
        user: Address;
        mmProgram: Address;
        mint: Address;
        amountToSend: bigint;
        paymentDest: Address;
        frontend?: Address;
     }
   | {
        kind: 'withdrawFromTokenAccount';
        admin: Address;
        mmProgram: Address;
        destinationAta: Address;
        mint: Address;
     }
   | { kind: 'writeArbitraryData'; admin: Address; mmProgram: Address; account: Address; data: Uint8Array }
   | { kind: 'forceClosePda'; auth: Address; pda: Address; mmProgram: Address };

export type MarketMakerInstructionKind = MarketMakerInstructionInput['kind'];

/**
 * Dispatch MM program instructions by `input.kind` (excludes Doppler oracle `0`).
 */
export async function getInstructionIx(input: MarketMakerInstructionInput): Promise<Instruction> {
   switch (input.kind) {
      case 'updateOracleBody':
         return getUpdateOracleIx(
            input.auth,
            input.mmProgram,
            input.marketId,
            input.sequence,
            input.odds0,
            input.odds1,
            input.odds2,
         );
      case 'initProgram':
         return getInitProgramIx(input.feepayer, input.mmProgram, input.rfqSigner);
      case 'setRfqSigner':
         return getSetRfqSignerIx(input.admin, input.mmProgram, input.rfqSigner);
      case 'createTokenAccount':
         return getCreateTokenAccountIx(input.admin, input.mmProgram, input.mint);
      case 'setAllowRfqWithoutPdas':
         return getSetAllowRfqWithoutPdasIx(
            input.admin,
            input.mmProgram,
            input.allowRfqWithoutPdas,
         );
      case 'initEvent':
         return getInitEventIx(input.feepayer, input.eventId, input.mmProgram, input.eventBody);
      case 'updateEventState':
         return getUpdateEventStateIx(
            input.feepayer,
            input.mmProgram,
            input.eventId,
            input.sequence,
            input.gameState,
         );
      case 'initMarket':
         return getInitMarketIx(input.feepayer, input.mmProgram, input.marketId, input.oracleBody);
      case 'closeEvent':
         return getCloseEventIx(input.auth, input.mmProgram, input.eventId);
      case 'closeMarket':
         return getCloseMarketIx(input.auth, input.mmProgram, input.marketId);
      case 'getQuote':
         return getMmGetQuoteIx(input.quote, input.mmProgram, input.user, input.frontend);
      case 'getQuoteParlay':
         return getMmGetQuoteParlayIx(input.quote, input.mmProgram, input.user, input.frontend);
      case 'fillBetRfq':
         return getMmFillBetRfqIx(
            input.user,
            input.mmProgram,
            input.marketId,
            input.amountToSend,
            input.frontend,
         );
      case 'fillParlayRfq':
         return getMmFillParlayRfqIx(
            input.user,
            input.mmProgram,
            input.mint,
            input.amountToSend,
            input.frontend,
         );
      case 'pullLiabilityShortfall':
         return getPullLiabilityShortfallIx(input.mmProgram, input.mint, input.amount);
      case 'fillBetQuote':
         return getMmFillBetQuoteIx(input.params, input.mmProgram, input.user, input.liabilityAta);
      case 'fillParlayQuote':
         return getMmFillParlayQuoteIx(input.params, input.mmProgram, input.user, input.liabilityAta, input.mint);
      case 'getCashoutQuote':
         return getMmGetCashoutQuoteIx(input.params, input.mmProgram, input.user, input.frontend);
      case 'fillCashoutQuote':
         return getMmFillCashoutQuoteIx(input.params, input.mmProgram, input.user, input.paymentDest);
      case 'getCashoutQuoteParlay':
         return getMmGetCashoutQuoteParlayIx(input.params, input.mmProgram, input.user, input.frontend);
      case 'fillCashoutParlayQuote':
         return getMmFillCashoutParlayQuoteIx(
            input.params,
            input.mmProgram,
            input.user,
            input.paymentDest,
            input.mint,
         );
      case 'fillCashoutRfq':
         return getMmFillCashoutRfqIx(
            input.user,
            input.mmProgram,
            input.marketId,
            input.amountToSend,
            input.paymentDest,
            input.frontend,
         );
      case 'fillCashoutParlayRfq':
         return getMmFillCashoutParlayRfqIx(
            input.user,
            input.mmProgram,
            input.mint,
            input.amountToSend,
            input.paymentDest,
            input.frontend,
         );
      case 'withdrawFromTokenAccount':
         return getWithdrawFromTokenAccountIx(
            input.admin,
            input.mmProgram,
            input.destinationAta,
            input.mint,
         );
      case 'writeArbitraryData':
         return getWriteArbitraryDataIx(input.admin, input.mmProgram, input.account, input.data);
      case 'forceClosePda':
         return getForceClosePdaIx(input.auth, input.mmProgram, input.pda);
      default: {
         const _exhaustive: never = input;
         throw new Error(`unknown instruction: ${String(_exhaustive)}`);
      }
   }
}
