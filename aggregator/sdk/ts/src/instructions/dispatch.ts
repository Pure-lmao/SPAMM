import {
   type Address,
   type Instruction
} from '@solana/kit';
import {
} from '../constants.js';
import {
   NettingKind,
   type BetAccountData,
   type CashoutAccountData,
   type CashoutEscrowAccountData,
   type CashoutParlayAccountData,
   type DeltaOp,
   type EventId,
   type FillBetIxData,
   type FillCashoutIxData,
   type FillParlayCashoutIxData,
   type FillRfqBetIxData,
   type FillRfqCashoutIxData,
   type FillRfqParlayCashoutIxData,
   type FillRfqParlayIxData,
   type FillParlayIxData,
   type GrowActiveBookIxData,
   type IssueBoostIxData,
   type IssueFreebetIxData,
   type MarketId,
   type ParlayBetAccountData,
   type PostEventResultIxData,
   type PostEventSeqIxData,
   type PostMarketResultIxData,
   type StartIslandIxData,
   type TreeOp,
} from '../types.js';

import { type FrontendAccount } from './shared.js';
import {
   getChangeConfigStatusIx,
   getCloseMmMintVaultIx,
   getDeregisterMmIx,
   getForceClosePdaIx,
   getInitMmMintVaultIx,
   getInitProgramIx,
   getMessageIx,
   getRegisterMmIx,
   getSetLiveCashoutDelayIx,
   getSetLiveRollbackBucketSecsIx,
   getSetMmBlacklistIx,
   getSetNettingOperatorApprovedIx,
   getSetVaultPortfolioModeIx,
   getWithdrawFromLiabilityAccountIx,
   getWriteArbitraryDataIx,
} from './admin.js';
import {
   getClosePromoIssuerAtaIx,
   getCreatePromoIssuerAtaIx,
   getInitFreebetIssuerIx,
   getIssueBoostIx,
   getIssueFreebetIx,
   getRemoveFreebetIssuerIx,
   getRevokeBoostIx,
   getRevokeFreebetIx,
   getWithdrawFreebetFundsIx,
} from './promo.js';
import {
   getBoostedFillBetIx,
   getBoostedFillParlayIx,
   getBoostedFillRfqBetIx,
   getBoostedFillRfqParlayIx,
   getFillBetIx,
   getFillParlayIx,
   getFillRfqBetIx,
   getFillRfqParlayIx,
   getFreebetFillBetIx,
   getFreebetFillParlayIx,
   getFreebetFillRfqBetIx,
   getFreebetFillRfqParlayIx,
} from './fill.js';
import {
   getClaimCashoutEscrowIx,
   getFillCashoutIx,
   getFillParlayCashoutIx,
   getFillRfqCashoutIx,
   getFillRfqParlayCashoutIx,
   getRevertCashoutIx,
   getSettleCashoutIx,
   getSettleCashoutParlayIx,
} from './cashout.js';
import {
   getGetCashoutQuoteProxyIx,
   getGetMarketQuotesProxyIx,
   getGetParlayCashoutQuoteProxyIx,
   getGetParlayQuoteProxyIx,
   getGetQuoteProxyIx,
} from './proxy.js';
import {
   getApplyResultsToParlayIx,
   getCloseOldResultIx,
   getPostEventResultIx,
   getPostEventSeqIx,
   getPostMarketResultIx,
   getRollbackBetIx,
} from './grading.js';
import {
   getSettleBetIx,
   getSettleBoostedBetIx,
   getSettleBoostedParlayIx,
   getSettleFreebetIx,
   getSettleFreebetParlayIx,
   getSettleParlayIx,
} from './settle.js';
import {
   getCloseNettingAccountIx,
   getCrankLiveNettingIx,
   getCreateNettingAccountIx,
} from './netting.js';
import {
   getAbortProofSessionIx,
   getApplyLogDeltaIx,
   getCloseActiveBookIx,
   getCloseProofSessionIx,
   getCompactActiveBookIx,
   getFinalizeProofSessionIx,
   getGrowActiveBookIx,
   getGrowProofSessionIx,
   getSnapshotPortfolioIx,
   getStartIslandIx,
   getStartProofSessionIx,
   getStepVerifyTreeIx,
} from './portfolio.js';

export type AggregatorInstructionInput =
   | { kind: 'initProgram'; admin: Address }
   | { kind: 'changeConfigStatus'; status: 0 | 1; admin: Address }
   | { kind: 'setLiveCashoutDelay'; liveCashoutDelay: number; admin: Address }
   | { kind: 'setLiveRollbackBucketSecs'; liveRollbackBucketSecs: number; admin: Address }
   | { kind: 'registerMm'; mmAdmin: Address; mmProgram: Address }
   | {
        kind: 'deregisterMm';
        aggregatorAdmin: Address;
        mmAdmin: Address;
        mmProgram: Address;
        signer?: 'aggregator' | 'mm';
     }
   | { kind: 'initMmMintVault'; mmAdmin: Address; mmProgram: Address; mint: Address }
   | {
        kind: 'closeMmMintVault';
        authority: Address;
        mmAdmin: Address;
        mmProgram: Address;
        mint: Address;
     }
   | { kind: 'initFreebetIssuer'; auth: Address }
   | { kind: 'removeFreebetIssuer'; auth: Address }
   | { kind: 'createPromoIssuerAta'; auth: Address; mint: Address }
   | { kind: 'closePromoIssuerAta'; auth: Address; mint: Address }
   | { kind: 'withdrawFreebetFunds'; auth: Address; mint: Address; amount: bigint }
   | { kind: 'issueFreebet'; auth: Address; user: Address; data: IssueFreebetIxData; mint: Address }
   | { kind: 'revokeFreebet'; auth: Address; mint: Address; freebetId: number }
   | { kind: 'issueBoost'; auth: Address; user: Address; data: IssueBoostIxData; mint: Address }
   | { kind: 'revokeBoost'; auth: Address; mint: Address; boostId: number }
   | {
        kind: 'fillBet';
        fill: FillBetIxData;
        feepayer: Address;
        user: Address;
        mmPrograms: readonly Address[];
        hasActiveNetting: boolean;
        frontend?: FrontendAccount;
     }
   | {
        kind: 'fillParlay';
        fill: FillParlayIxData;
        feepayer: Address;
        user: Address;
        mmProgram: Address;
        frontend?: FrontendAccount;
        hasActiveNetting?: boolean;
     }
   | {
        kind: 'fillRfqBet';
        fill: FillRfqBetIxData;
        feepayer: Address;
        user: Address;
        mmProgram: Address;
        hasActiveNetting: boolean;
        frontend?: FrontendAccount;
     }
   | {
        kind: 'fillRfqParlay';
        fill: FillRfqParlayIxData;
        feepayer: Address;
        user: Address;
        mmProgram: Address;
        frontend?: FrontendAccount;
        hasActiveNetting?: boolean;
     }
   | {
        kind: 'freebetFillBet';
        fill: FillBetIxData;
        feepayer: Address;
        user: Address;
        issuerAuth: Address;
        freebetId: number;
        mmPrograms: readonly Address[];
        hasActiveNetting: boolean;
        frontend?: FrontendAccount;
     }
   | {
        kind: 'freebetFillParlay';
        fill: FillParlayIxData;
        feepayer: Address;
        user: Address;
        issuerAuth: Address;
        freebetId: number;
        mmProgram: Address;
        frontend?: FrontendAccount;
        hasActiveNetting?: boolean;
     }
   | {
        kind: 'freebetFillRfqBet';
        fill: FillRfqBetIxData;
        feepayer: Address;
        user: Address;
        issuerAuth: Address;
        freebetId: number;
        mmProgram: Address;
        hasActiveNetting: boolean;
        frontend?: FrontendAccount;
     }
   | {
        kind: 'freebetFillRfqParlay';
        fill: FillRfqParlayIxData;
        feepayer: Address;
        user: Address;
        issuerAuth: Address;
        freebetId: number;
        mmProgram: Address;
        frontend?: FrontendAccount;
        hasActiveNetting?: boolean;
     }
   | {
        kind: 'boostedFillBet';
        fill: FillBetIxData;
        feepayer: Address;
        user: Address;
        issuerAuth: Address;
        boostId: number;
        mmPrograms: readonly Address[];
        hasActiveNetting: boolean;
        frontend?: FrontendAccount;
     }
   | {
        kind: 'boostedFillParlay';
        fill: FillParlayIxData;
        feepayer: Address;
        user: Address;
        issuerAuth: Address;
        boostId: number;
        mmProgram: Address;
        frontend?: FrontendAccount;
        hasActiveNetting?: boolean;
     }
   | {
        kind: 'boostedFillRfqBet';
        fill: FillRfqBetIxData;
        feepayer: Address;
        user: Address;
        issuerAuth: Address;
        boostId: number;
        mmProgram: Address;
        hasActiveNetting: boolean;
        frontend?: FrontendAccount;
     }
   | {
        kind: 'boostedFillRfqParlay';
        fill: FillRfqParlayIxData;
        feepayer: Address;
        user: Address;
        issuerAuth: Address;
        boostId: number;
        mmProgram: Address;
        frontend?: FrontendAccount;
        hasActiveNetting?: boolean;
     }
   | {
        kind: 'fillCashout';
        fill: FillCashoutIxData;
        feepayer: Address;
        bet: BetAccountData;
        marketId: MarketId;
        fillingMm: Address;
        mmPrograms: readonly Address[];
        frontend?: FrontendAccount;
     }
   | {
        kind: 'fillParlayCashout';
        fill: FillParlayCashoutIxData;
        feepayer: Address;
        parlay: ParlayBetAccountData;
        marketIds: MarketId[];
        fillingMm: Address;
        frontend?: FrontendAccount;
     }
   | {
        kind: 'fillRfqCashout';
        fill: FillRfqCashoutIxData;
        feepayer: Address;
        bet: BetAccountData;
        marketId: MarketId;
        mmProgram: Address;
        frontend?: FrontendAccount;
     }
   | {
        kind: 'fillRfqParlayCashout';
        fill: FillRfqParlayCashoutIxData;
        feepayer: Address;
        parlay: ParlayBetAccountData;
        marketIds: MarketId[];
        fillingMm: Address;
        frontend?: FrontendAccount;
     }
   | {
        kind: 'claimCashoutEscrow';
        feepayer: Address;
        escrow: CashoutEscrowAccountData;
        ticket: Pick<BetAccountData, 'feepayer'> | Pick<ParlayBetAccountData, 'feepayer'>;
        mint: Address;
     }
   | { kind: 'revertCashout'; feepayer: Address; escrow: CashoutEscrowAccountData; mint: Address }
   | {
        kind: 'getMarketQuotesProxy';
        quote: FillBetIxData;
        user: Address;
        mmPrograms: readonly Address[];
        frontend?: FrontendAccount;
     }
   | {
        kind: 'getQuoteProxy';
        quote: FillBetIxData;
        user: Address;
        mmPrograms: readonly Address[];
        frontend?: FrontendAccount;
     }
   | {
        kind: 'getParlayQuoteProxy';
        quote: FillParlayIxData;
        user: Address;
        mmPrograms: readonly Address[];
        frontend?: FrontendAccount;
     }
   | {
        kind: 'getCashoutQuoteProxy';
        quote: FillCashoutIxData;
        user: Address;
        marketId: MarketId;
        mmPrograms: readonly Address[];
        frontend?: FrontendAccount;
     }
   | {
        kind: 'getParlayCashoutQuoteProxy';
        quote: FillParlayCashoutIxData;
        user: Address;
        origLegs: { marketId: MarketId }[];
        mmPrograms: readonly Address[];
        frontend?: FrontendAccount;
     }
   | { kind: 'postEventResult'; authority: Address; data: PostEventResultIxData }
   | { kind: 'postMarketResult'; authority: Address; data: PostMarketResultIxData }
   | { kind: 'postEventSeq'; authority: Address; data: PostEventSeqIxData }
   | {
        kind: 'rollbackBet';
        authority: Address;
        ticketAccount: Address;
        legIndices?: Uint8Array;
        fillers?: readonly { mmProgram: Address; mint: Address; nettingPda?: Address }[];
     }
   | {
        kind: 'applyResultsToParlay';
        parlayAccount: Address;
        legIndices: Uint8Array;
        resultPdas: readonly Address[];
     }
   | { kind: 'closeOldResult'; authority: Address; resultPda: Address }
   | { kind: 'settleBet'; bet: BetAccountData; signer: Address; betPda: Address }
   | {
        kind: 'settleParlay';
        parlay: ParlayBetAccountData;
        signer: Address;
        betPda: Address;
        earlyLossLegIdx?: number;
     }
   | {
        kind: 'settleCashout';
        cashout: CashoutAccountData;
        signer: Address;
        cashoutPda: Address;
     }
   | {
        kind: 'settleCashoutParlay';
        cashout: CashoutParlayAccountData;
        signer: Address;
        cashoutPda: Address;
        earlyLossLegIdx?: number;
     }
   | {
        kind: 'settleFreebet';
        bet: BetAccountData;
        signer: Address;
        betPda: Address;
        issuerAuth: Address;
     }
   | {
        kind: 'settleFreebetParlay';
        parlay: ParlayBetAccountData;
        signer: Address;
        betPda: Address;
        issuerAuth: Address;
        earlyLossLegIdx?: number;
     }
   | {
        kind: 'settleBoostedBet';
        bet: BetAccountData;
        signer: Address;
        betPda: Address;
        issuerAuth: Address;
     }
   | {
        kind: 'settleBoostedParlay';
        parlay: ParlayBetAccountData;
        signer: Address;
        betPda: Address;
        issuerAuth: Address;
        earlyLossLegIdx?: number;
     }
   | {
        kind: 'createNettingAccount';
        eventId: EventId;
        period: number;
        operator: Address;
        mint: Address;
        nettingKind: NettingKind;
        mmAdmin: Address;
        mmProgram: Address;
     }
   | {
        kind: 'crankLiveNetting';
        ticketAccount: Address;
        fillers: readonly { mmProgram: Address; mint: Address; nettingPda: Address }[];
     }
   | {
        kind: 'closeNettingAccount';
        eventId: EventId;
        period: number;
        operator: Address;
        mint: Address;
        admin: Address;
        mmProgram: Address;
     }
   | {
        kind: 'setNettingOperatorApproved';
        authority: Address;
        operator: Address;
        approved: boolean;
     }
   | {
        kind: 'setVaultPortfolioMode';
        mmAdmin: Address;
        mmProgram: Address;
        mint: Address;
        portfolioMode: 0 | 1;
     }
   | {
        kind: 'growActiveBook';
        payer: Address;
        mmProgram: Address;
        mint: Address;
        data: GrowActiveBookIxData;
     }
   | { kind: 'compactActiveBook'; authority: Address; mmProgram: Address; mint: Address }
   | {
        kind: 'closeActiveBook';
        authority: Address;
        rentRecipient: Address;
        mmProgram: Address;
        mint: Address;
     }
   | { kind: 'snapshotPortfolio'; authority: Address; mmProgram: Address; mint: Address }
   | {
        kind: 'applyLogDelta';
        authority: Address;
        mmProgram: Address;
        mint: Address;
        ops: readonly DeltaOp[];
     }
   | { kind: 'startProofSession'; payer: Address; mmProgram: Address; mint: Address }
   | {
        kind: 'startIsland';
        authority: Address;
        mmProgram: Address;
        mint: Address;
        data: StartIslandIxData;
     }
   | {
        kind: 'stepVerifyTree';
        authority: Address;
        mmProgram: Address;
        mint: Address;
        ops: readonly TreeOp[];
     }
   | {
        kind: 'finalizeProofSession';
        authority: Address;
        payer: Address;
        mmProgram: Address;
        mint: Address;
     }
   | {
        kind: 'abortProofSession';
        authority: Address;
        payer: Address;
        mmProgram: Address;
        mint: Address;
     }
   | {
        kind: 'growProofSession';
        payer: Address;
        mmProgram: Address;
        mint: Address;
        addBytes: number;
     }
   | {
        kind: 'closeProofSession';
        authority: Address;
        rentRecipient: Address;
        mmProgram: Address;
        mint: Address;
     }
   | {
        kind: 'setMmBlacklist';
        authority: Address;
        mmProgram: Address;
        blacklisted: boolean;
     }
   | { kind: 'withdrawFromLiabilityAccount'; amount: bigint; mmAdmin: Address; mmProgram: Address; mint: Address }
   | { kind: 'message'; marketOperator: Address; message: Uint8Array }
   | { kind: 'writeArbitraryData'; admin: Address; account: Address; data: Uint8Array }
   | { kind: 'forceClosePda'; admin: Address; pda: Address };

export type AggregatorInstructionKind = AggregatorInstructionInput['kind'];

/**
 * Dispatch **aggregator router** instructions by **`input.kind`**, delegating to the typed `get*Ix` builders.
 *
 * **Rust:** Each variant maps to the corresponding `aggregator` router arm in `instructions/mod.rs` (same discriminators as module constants).
 *
 * @param input - **TS:** {@link AggregatorInstructionInput} — discriminated union: `kind` plus the same fields as the matching `get*Ix` function. **Rust:** N/A (client-only helper).
 * @returns **`Promise<Instruction>`** — always `programAddress` = {@link AGGREGATOR_PROGRAM_ID} for router variants. **Note:** does **not** handle MM CPI helpers ({@link getMmGetQuoteIx}, {@link getMmGetCashoutQuoteIx}, etc.).
 */
export async function getInstructionIx(
   input: AggregatorInstructionInput,
): Promise<Instruction> {
   switch (input.kind) {
      case 'initProgram':
         return getInitProgramIx(input.admin);
      case 'changeConfigStatus':
         return getChangeConfigStatusIx(input.admin, input.status);
      case 'setLiveCashoutDelay':
         return getSetLiveCashoutDelayIx(input.admin, input.liveCashoutDelay);
      case 'setLiveRollbackBucketSecs':
         return getSetLiveRollbackBucketSecsIx(input.admin, input.liveRollbackBucketSecs);
      case 'registerMm':
         return getRegisterMmIx(input.mmAdmin, input.mmProgram);
      case 'deregisterMm':
         return getDeregisterMmIx(
            input.aggregatorAdmin,
            input.mmAdmin,
            input.mmProgram,
            input.signer,
         );
      case 'initMmMintVault':
         return getInitMmMintVaultIx(input.mmAdmin, input.mmProgram, input.mint);
      case 'closeMmMintVault':
         return getCloseMmMintVaultIx(input.authority, input.mmAdmin, input.mmProgram, input.mint);
      case 'initFreebetIssuer':
         return getInitFreebetIssuerIx(input.auth);
      case 'removeFreebetIssuer':
         return getRemoveFreebetIssuerIx(input.auth);
      case 'createPromoIssuerAta':
         return getCreatePromoIssuerAtaIx(input.auth, input.mint);
      case 'closePromoIssuerAta':
         return getClosePromoIssuerAtaIx(input.auth, input.mint);
      case 'withdrawFreebetFunds':
         return getWithdrawFreebetFundsIx(input.auth, input.mint, input.amount);
      case 'issueFreebet':
         return getIssueFreebetIx(input.auth, input.user, input.data, input.mint);
      case 'revokeFreebet':
         return getRevokeFreebetIx(input.auth, input.mint, input.freebetId);
      case 'issueBoost':
         return getIssueBoostIx(input.auth, input.user, input.data, input.mint);
      case 'revokeBoost':
         return getRevokeBoostIx(input.auth, input.mint, input.boostId);
      case 'fillBet':
         return getFillBetIx(
            input.fill,
            input.feepayer,
            input.user,
            input.mmPrograms,
            input.hasActiveNetting,
            input.frontend,
         );
      case 'fillParlay':
         return getFillParlayIx(
            input.fill,
            input.feepayer,
            input.user,
            input.mmProgram,
            input.frontend,
            input.hasActiveNetting,
         );
      case 'fillRfqBet':
         return getFillRfqBetIx(
            input.fill,
            input.feepayer,
            input.user,
            input.mmProgram,
            input.hasActiveNetting,
            input.frontend,
         );
      case 'fillRfqParlay':
         return getFillRfqParlayIx(
            input.fill,
            input.feepayer,
            input.user,
            input.mmProgram,
            input.frontend,
            input.hasActiveNetting,
         );
      case 'freebetFillBet':
         return getFreebetFillBetIx(
            input.fill,
            input.feepayer,
            input.user,
            input.issuerAuth,
            input.freebetId,
            input.mmPrograms,
            input.hasActiveNetting,
            input.frontend,
         );
      case 'freebetFillParlay':
         return getFreebetFillParlayIx(
            input.fill,
            input.feepayer,
            input.user,
            input.issuerAuth,
            input.freebetId,
            input.mmProgram,
            input.frontend,
            input.hasActiveNetting,
         );
      case 'freebetFillRfqBet':
         return getFreebetFillRfqBetIx(
            input.fill,
            input.feepayer,
            input.user,
            input.issuerAuth,
            input.freebetId,
            input.mmProgram,
            input.hasActiveNetting,
            input.frontend,
         );
      case 'freebetFillRfqParlay':
         return getFreebetFillRfqParlayIx(
            input.fill,
            input.feepayer,
            input.user,
            input.issuerAuth,
            input.freebetId,
            input.mmProgram,
            input.frontend,
            input.hasActiveNetting,
         );
      case 'boostedFillBet':
         return getBoostedFillBetIx(
            input.fill,
            input.feepayer,
            input.user,
            input.issuerAuth,
            input.boostId,
            input.mmPrograms,
            input.hasActiveNetting,
            input.frontend,
         );
      case 'boostedFillParlay':
         return getBoostedFillParlayIx(
            input.fill,
            input.feepayer,
            input.user,
            input.issuerAuth,
            input.boostId,
            input.mmProgram,
            input.frontend,
            input.hasActiveNetting,
         );
      case 'boostedFillRfqBet':
         return getBoostedFillRfqBetIx(
            input.fill,
            input.feepayer,
            input.user,
            input.issuerAuth,
            input.boostId,
            input.mmProgram,
            input.hasActiveNetting,
            input.frontend,
         );
      case 'boostedFillRfqParlay':
         return getBoostedFillRfqParlayIx(
            input.fill,
            input.feepayer,
            input.user,
            input.issuerAuth,
            input.boostId,
            input.mmProgram,
            input.frontend,
            input.hasActiveNetting,
         );
      case 'fillCashout':
         return getFillCashoutIx(
            input.fill,
            input.feepayer,
            input.bet,
            input.marketId,
            input.fillingMm,
            input.mmPrograms,
            input.frontend,
         );
      case 'fillParlayCashout':
         return getFillParlayCashoutIx(
            input.fill,
            input.feepayer,
            input.parlay,
            input.marketIds,
            input.fillingMm,
            input.frontend,
         );
      case 'fillRfqCashout':
         return getFillRfqCashoutIx(
            input.fill,
            input.feepayer,
            input.bet,
            input.marketId,
            input.mmProgram,
            input.frontend,
         );
      case 'fillRfqParlayCashout':
         return getFillRfqParlayCashoutIx(
            input.fill,
            input.feepayer,
            input.parlay,
            input.marketIds,
            input.fillingMm,
            input.frontend,
         );
      case 'claimCashoutEscrow':
         return getClaimCashoutEscrowIx(input.feepayer, input.escrow, input.ticket, input.mint);
      case 'revertCashout':
         return getRevertCashoutIx(input.feepayer, input.escrow, input.mint);
      case 'getQuoteProxy':
         return getGetQuoteProxyIx(input.quote, input.user, input.mmPrograms, input.frontend);
      case 'getParlayQuoteProxy':
         return getGetParlayQuoteProxyIx(input.quote, input.user, input.mmPrograms, input.frontend);
      case 'getMarketQuotesProxy':
         return getGetMarketQuotesProxyIx(input.quote, input.user, input.mmPrograms, input.frontend);
      case 'getCashoutQuoteProxy':
         return getGetCashoutQuoteProxyIx(input.quote, input.user, input.marketId, input.mmPrograms, input.frontend);
      case 'getParlayCashoutQuoteProxy':
         return getGetParlayCashoutQuoteProxyIx(
            input.quote,
            input.user,
            input.origLegs,
            input.mmPrograms,
            input.frontend,
         );
      case 'postEventResult':
         return getPostEventResultIx(input.authority, input.data);
      case 'postMarketResult':
         return getPostMarketResultIx(input.authority, input.data);
      case 'postEventSeq':
         return getPostEventSeqIx(input.authority, input.data);
      case 'rollbackBet':
         return getRollbackBetIx(
            input.authority,
            input.ticketAccount,
            input.legIndices,
            input.fillers,
         );
      case 'applyResultsToParlay':
         return getApplyResultsToParlayIx(input.parlayAccount, input.legIndices, input.resultPdas);
      case 'closeOldResult':
         return getCloseOldResultIx(input.authority, input.resultPda);
      case 'settleBet':
         return getSettleBetIx(input.signer, input.betPda, input.bet);
      case 'settleParlay':
         return getSettleParlayIx(input.signer, input.betPda, input.parlay, input.earlyLossLegIdx);
      case 'settleCashout':
         return getSettleCashoutIx(input.signer, input.cashoutPda, input.cashout);
      case 'settleCashoutParlay':
         return getSettleCashoutParlayIx(
            input.signer,
            input.cashoutPda,
            input.cashout,
            input.earlyLossLegIdx,
         );
      case 'settleFreebet':
         return getSettleFreebetIx(input.signer, input.betPda, input.bet, input.issuerAuth);
      case 'settleFreebetParlay':
         return getSettleFreebetParlayIx(
            input.signer,
            input.betPda,
            input.parlay,
            input.issuerAuth,
            input.earlyLossLegIdx,
         );
      case 'settleBoostedBet':
         return getSettleBoostedBetIx(input.signer, input.betPda, input.bet, input.issuerAuth);
      case 'settleBoostedParlay':
         return getSettleBoostedParlayIx(
            input.signer,
            input.betPda,
            input.parlay,
            input.issuerAuth,
            input.earlyLossLegIdx,
         );
      case 'createNettingAccount':
         return getCreateNettingAccountIx(
            input.eventId,
            input.period,
            input.operator,
            input.mint,
            input.nettingKind,
            input.mmAdmin,
            input.mmProgram,
         );
      case 'crankLiveNetting':
         return getCrankLiveNettingIx(input.ticketAccount, input.fillers);
      case 'closeNettingAccount':
         return getCloseNettingAccountIx(
            input.eventId,
            input.period,
            input.operator,
            input.mint,
            input.admin,
            input.mmProgram,
         );
      case 'setNettingOperatorApproved':
         return getSetNettingOperatorApprovedIx(input.authority, input.operator, input.approved);
      case 'setVaultPortfolioMode':
         return getSetVaultPortfolioModeIx(
            input.mmAdmin,
            input.mmProgram,
            input.mint,
            input.portfolioMode,
         );
      case 'growActiveBook':
         return getGrowActiveBookIx(input.payer, input.mmProgram, input.mint, input.data);
      case 'compactActiveBook':
         return getCompactActiveBookIx(input.authority, input.mmProgram, input.mint);
      case 'closeActiveBook':
         return getCloseActiveBookIx(
            input.authority,
            input.rentRecipient,
            input.mmProgram,
            input.mint,
         );
      case 'snapshotPortfolio':
         return getSnapshotPortfolioIx(input.authority, input.mmProgram, input.mint);
      case 'applyLogDelta':
         return getApplyLogDeltaIx(input.authority, input.mmProgram, input.mint, input.ops);
      case 'startProofSession':
         return getStartProofSessionIx(input.payer, input.mmProgram, input.mint);
      case 'startIsland':
         return getStartIslandIx(input.authority, input.mmProgram, input.mint, input.data);
      case 'stepVerifyTree':
         return getStepVerifyTreeIx(input.authority, input.mmProgram, input.mint, input.ops);
      case 'finalizeProofSession':
         return getFinalizeProofSessionIx(input.authority, input.payer, input.mmProgram, input.mint);
      case 'abortProofSession':
         return getAbortProofSessionIx(input.authority, input.payer, input.mmProgram, input.mint);
      case 'growProofSession':
         return getGrowProofSessionIx(input.payer, input.mmProgram, input.mint, input.addBytes);
      case 'closeProofSession':
         return getCloseProofSessionIx(
            input.authority,
            input.rentRecipient,
            input.mmProgram,
            input.mint,
         );
      case 'setMmBlacklist':
         return getSetMmBlacklistIx(input.authority, input.mmProgram, input.blacklisted);
      case 'withdrawFromLiabilityAccount':
         return getWithdrawFromLiabilityAccountIx(input.mmAdmin, input.mmProgram, input.mint, input.amount);
      case 'message':
         return getMessageIx(input.marketOperator, input.message);
      case 'writeArbitraryData':
         return getWriteArbitraryDataIx(input.admin, input.account, input.data);
      case 'forceClosePda':
         return getForceClosePdaIx(input.admin, input.pda);
      default: {
         const _exhaustive: never = input;
         throw new Error(`unknown instruction: ${String(_exhaustive)}`);
      }
   }
}
