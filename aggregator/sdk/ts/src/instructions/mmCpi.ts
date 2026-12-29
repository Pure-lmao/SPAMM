import {
   MM_FILL_CASHOUT_PARLAY_QUOTE_IX_DISCRIMINATOR,
   MM_FILL_CASHOUT_QUOTE_IX_DISCRIMINATOR,
   MM_GET_CASHOUT_QUOTE_IX_DISCRIMINATOR,
   MM_GET_CASHOUT_QUOTE_PARLAY_IX_DISCRIMINATOR,
   MM_GET_QUOTE_IX_DISCRIMINATOR,
   MM_GET_QUOTE_PARLAY_IX_DISCRIMINATOR,
} from '../constants';
import {
   type Address,
   AccountRole,
   type Instruction
} from '@solana/kit';
import {
   SPL_TOKEN_PROGRAM_ID,
   SYSTEM_PROGRAM_ID,
   CLOCK_ID,
} from '../constants';
import {
   encodeGetCashoutQuoteIxData,
   encodeFillCashoutQuoteIxData,
   encodeGetCashoutQuoteParlayIxData,
   encodeFillCashoutParlayQuoteIxData,
   encodeGetQuoteIxData,
   encodeGetQuoteParlayIxData,
} from '../codex/index';
import type { NetworkOrProgramId } from '../network';
import {
   getAta,
   getEventStatePda,
   getMmConfigPda,
   getMmMarketDataPda,
   getMmInfoPda,
} from '../helpers/index';
import {
   type FillCashoutQuoteIxData,
   type FillCashoutParlayQuoteIxData,
   type MmGetQuote,
   type MmGetQuoteParlay,
   type MmGetCashoutQuote,
   type MmGetCashoutQuoteParlay,
} from '../types';
import {
   validateFillCashoutQuoteIxData,
   validateFillCashoutParlayQuoteIxData,
   validateGetQuoteParlayIxData,
   validateGetCashoutQuoteParlayIxData,
   validateMmGetCashoutQuote,
   validateMmGetQuote,
} from '../validate';

import {
   frontendMeta,
   ro,
   rs,
   rw,
   type FrontendAccount,
} from './shared';


export async function getMmGetQuoteParlayIx(
   quote: MmGetQuoteParlay,
   mmProgram: Address,
   user: Address,
   frontend: FrontendAccount = { address: SYSTEM_PROGRAM_ID },
): Promise<Instruction> {
   const numLegs = quote.legs.length;
   validateGetQuoteParlayIxData(
      {
         amount: quote.amount,
         oddsScaled: quote.minOddsScaled,
         isNegated: quote.isNegated,
         numLegs,
         legs: quote.legs,
      },
      'quote',
   );
   const ixData = encodeGetQuoteParlayIxData({
      instructionDiscriminator: MM_GET_QUOTE_PARLAY_IX_DISCRIMINATOR,
      amount: quote.amount,
      oddsScaled: quote.minOddsScaled,
      isNegated: quote.isNegated,
      numLegs,
      legs: quote.legs,
   });
   const [mmConfigPda] = await getMmConfigPda(mmProgram);
   const accounts: { address: Address; role: AccountRole }[] = [
      ro(user),
      frontendMeta(frontend),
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
 * Build a **market-maker `get_quote`** instruction (invoked **on the MM program**, not the aggregator router).
 * Used to preview a quote off-chain or from a client; aggregator `fill_bet` performs the same CPI internally.
 *
 * **Rust:** MM program `get_quote` handler (`MM_GET_QUOTE_IX_DISCRIMINATOR` = 120).
 * Accounts (6), matching MM `get_quote.rs` and aggregator CPI in `fill_bet.rs`:
 * 0. `user`, 1. `frontend`, 2. `clock`, 3. `mm_market_data_pda`, 4. `event_state_pda`, 5. `mm_config_pda`.
 *
 * @param quote - **TS:** {@link MmGetQuote} — amount, min odds (scaled), side, `eventGameState` / sequence, `marketId`. **Rust:** `GetQuoteIxData` (includes MM ix discriminator byte + fields).
 * @param mmProgram - **TS:** `Address` — MM program id (`programAddress` of returned instruction). **Rust:** MM `program_id` for the ix.
 * @param user - **TS:** `Address` — user pubkey passed as first account. **Rust:** first CPI account (readonly).
 * @returns **`Promise<Instruction>`** — `programAddress` = `mmProgram`; six accounts in Rust order above; `data` = encoded MM get-quote payload. **Note:** validates odds, side, market, sequence, and game state before encoding.
 */
export async function getMmGetQuoteIx(
   quote: MmGetQuote,
   mmProgram: Address,
   user: Address,
   frontend: FrontendAccount = { address: SYSTEM_PROGRAM_ID },
): Promise<Instruction> {
   validateMmGetQuote(quote);
   const [mmConfigPda] = await getMmConfigPda(mmProgram);
   const [marketDataPda] = await getMmMarketDataPda(mmProgram, quote.marketId);
   const [eventStatePda] = await getEventStatePda(mmProgram, quote.marketId.eventId);
   const ixData = encodeGetQuoteIxData({
      instructionDiscriminator: MM_GET_QUOTE_IX_DISCRIMINATOR,
      amount: quote.amount,
      oddsScaled: quote.minOddsScaled,
      marketId: quote.marketId,
      side: quote.side,
      eventGameState: quote.eventGameState,
      eventStateSequence: quote.eventStateSequence,
   });
   return {
      programAddress: mmProgram,
      accounts: [
         ro(user),
         frontendMeta(frontend),
         ro(CLOCK_ID),
         ro(marketDataPda),
         ro(eventStatePda),
         ro(mmConfigPda),
      ],
      data: ixData,
   };
}

/**
 * Build a **market-maker `get_cashout_quote`** instruction (`programAddress` = MM program).
 *
 * **Rust:** MM `get_cashout_quote::process` (`MM_GET_CASHOUT_QUOTE_IX_DISCRIMINATOR` = 140).
 * Accounts (6): `user`, `frontend`, clock sysvar, `mm_market_data_pda`, `event_state_pda`, `mm_config_pda`.
 * Return data: 8-byte LE `max_payment` (0 = no quote).
 *
 * @param quote - {@link MmGetCashoutQuote} — stake slice, remaining payout, min payment, market context.
 * @param mmProgram - MM program id (`programAddress` of returned instruction).
 * @param user - User pubkey (readonly first account).
 */
export async function getMmGetCashoutQuoteIx(
   quote: MmGetCashoutQuote,
   mmProgram: Address,
   user: Address,
   frontend: FrontendAccount = { address: SYSTEM_PROGRAM_ID },
): Promise<Instruction> {
   validateMmGetCashoutQuote(quote);
   const [mmConfigPda] = await getMmConfigPda(mmProgram);
   const [marketDataPda] = await getMmMarketDataPda(mmProgram, quote.marketId);
   const [eventStatePda] = await getEventStatePda(mmProgram, quote.marketId.eventId);
   const ixData = encodeGetCashoutQuoteIxData({
      instructionDiscriminator: MM_GET_CASHOUT_QUOTE_IX_DISCRIMINATOR,
      amount: quote.amount,
      payout: quote.payout,
      minPayout: quote.minPayout,
      marketId: quote.marketId,
      side: quote.side,
      eventGameState: quote.eventGameState,
      eventStateSequence: quote.eventStateSequence,
   });
   return {
      programAddress: mmProgram,
      accounts: [
         ro(user),
         frontendMeta(frontend),
         ro(CLOCK_ID),
         ro(marketDataPda),
         ro(eventStatePda),
         ro(mmConfigPda),
      ],
      data: ixData,
   };
}

/**
 * Build a **market-maker `fill_cashout_quote`** instruction (`programAddress` = MM program).
 *
 * **Rust:** MM `fill_cashout_quote::process` (`MM_FILL_CASHOUT_QUOTE_IX_DISCRIMINATOR` = 141).
 * Transfers `amountToSend` from MM ATA to `paymentDest`.
 *
 * @param params - {@link FillCashoutQuoteIxData} fields except `instructionDiscriminator`.
 * @param mmProgram - MM program id.
 * @param user - User pubkey (readonly first account).
 * @param paymentDest - Writable token account receiving MM payment.
 */
export async function getMmFillCashoutQuoteIx(
   params: Omit<FillCashoutQuoteIxData, 'instructionDiscriminator'>,
   mmProgram: Address,
   user: Address,
   paymentDest: Address,
   networkOrProgramId?: NetworkOrProgramId,
): Promise<Instruction> {
   const full: FillCashoutQuoteIxData = {
      instructionDiscriminator: MM_FILL_CASHOUT_QUOTE_IX_DISCRIMINATOR,
      ...params,
   };
   validateFillCashoutQuoteIxData(full);
   const mint = params.marketId.mint;
   const ixData = encodeFillCashoutQuoteIxData(full);
   const [mmConfigPda] = await getMmConfigPda(mmProgram);
   const [marketDataPda] = await getMmMarketDataPda(mmProgram, params.marketId);
   const [eventStatePda] = await getEventStatePda(mmProgram, params.marketId.eventId);
   const mmTokenAta = await getAta(mmConfigPda, mint);
   const [mmInfoPda] = await getMmInfoPda(mmProgram, networkOrProgramId);
   return {
      programAddress: mmProgram,
      accounts: [
         ro(user),
         rs(mmInfoPda),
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
 * Build a **market-maker `get_cashout_quote_parlay`** instruction (`programAddress` = MM program).
 *
 * **Rust:** MM `get_cashout_quote_parlay::process` (`MM_GET_CASHOUT_QUOTE_PARLAY_IX_DISCRIMINATOR` = 142).
 * Accounts: `user`, clock, MM config, then `(market_data, event_state)` × L.
 */
export async function getMmGetCashoutQuoteParlayIx(
   quote: MmGetCashoutQuoteParlay,
   mmProgram: Address,
   user: Address,
   frontend: FrontendAccount = { address: SYSTEM_PROGRAM_ID },
): Promise<Instruction> {
   const numLegs = quote.legs.length;
   validateGetCashoutQuoteParlayIxData(
      {
         amount: quote.amount,
         payout: quote.payout,
         minPayout: quote.minPayout,
         isNegated: quote.isNegated,
         numLegs,
         legs: quote.legs,
      },
      'quote',
   );
   const ixData = encodeGetCashoutQuoteParlayIxData({
      instructionDiscriminator: MM_GET_CASHOUT_QUOTE_PARLAY_IX_DISCRIMINATOR,
      amount: quote.amount,
      payout: quote.payout,
      minPayout: quote.minPayout,
      isNegated: quote.isNegated,
      numLegs,
      legs: quote.legs,
   });
   const [mmConfigPda] = await getMmConfigPda(mmProgram);
   const accounts: { address: Address; role: AccountRole }[] = [
      ro(user),
      frontendMeta(frontend),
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
 * Build a **market-maker `fill_cashout_parlay_quote`** instruction (`programAddress` = MM program).
 *
 * **Rust:** MM `fill_cashout_parlay_quote::process` (`MM_FILL_CASHOUT_PARLAY_QUOTE_IX_DISCRIMINATOR` = 143).
 * Transfers `amountToSend` from MM ATA to `paymentDest`.
 */
export async function getMmFillCashoutParlayQuoteIx(
   params: Omit<FillCashoutParlayQuoteIxData, 'instructionDiscriminator'>,
   mmProgram: Address,
   user: Address,
   paymentDest: Address,
   mint: Address,
   networkOrProgramId?: NetworkOrProgramId,
): Promise<Instruction> {
   const full: FillCashoutParlayQuoteIxData = {
      instructionDiscriminator: MM_FILL_CASHOUT_PARLAY_QUOTE_IX_DISCRIMINATOR,
      ...params,
   };
   validateFillCashoutParlayQuoteIxData(full);
   const ixData = encodeFillCashoutParlayQuoteIxData(full);
   const [mmConfigPda] = await getMmConfigPda(mmProgram);
   const mmTokenAta = await getAta(mmConfigPda, mint);
   const [mmInfoPda] = await getMmInfoPda(mmProgram, networkOrProgramId);
   return {
      programAddress: mmProgram,
      accounts: [
         ro(user),
         rs(mmInfoPda),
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
 * **`post_event_result`** — post a write-once `EventResultPda` for `(operator, eventId, period)`.
 */
