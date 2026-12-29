import {
   type Address,
   type Instruction,
} from '@solana/kit';
import {
} from '../constants';
import {
   NettingKind,
   type BetAccountData,
   type CarryCleanIslandsIxData,
   type CashoutAccountData,
   type CashoutEscrowAccountData,
   type CashoutParlayAccountData,
   type CloseOldResultTarget,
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
} from '../types';

import type { NetworkOrProgramId } from '../network';
import { type FrontendAccount } from './shared';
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
   getTransferAuthorityIx,
   getWithdrawFromLiabilityAccountIx,
   getWriteArbitraryDataIx,
} from './admin';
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
} from './promo';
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
} from './fill';
import {
   getClaimCashoutEscrowIx,
   getFillCashoutIx,
   getFillParlayCashoutIx,
   getFillRfqCashoutIx,
   getFillRfqParlayCashoutIx,
   getRevertCashoutIx,
   getSettleCashoutIx,
   getSettleCashoutParlayIx,
} from './cashout';
import {
   getGetCashoutQuoteProxyIx,
   getGetMarketQuotesProxyIx,
   getGetParlayCashoutQuoteProxyIx,
   getGetParlayQuoteProxyIx,
   getGetQuoteProxyIx,
} from './proxy';
import {
   getApplyResultsToParlayIx,
   getCloseOldResultIx,
   getPostEventResultIx,
   getPostEventSeqIx,
   getPostMarketResultIx,
   getRollbackBetIx,
} from './grading';
import {
   getSettleBetIx,
   getSettleBoostedBetIx,
   getSettleBoostedParlayIx,
   getSettleFreebetIx,
   getSettleFreebetParlayIx,
   getSettleParlayIx,
} from './settle';
import {
   getCloseNettingAccountIx,
   getCrankLiveNettingIx,
   getCreateNettingAccountIx,
   getMigrateBetMode0ToMode1Ix,
   getMigrateBetMode1ToMode0Ix,
   getMigrateParlayMode0ToMode1Ix,
   getMigrateParlayMode1ToMode0Ix,
   getSetNettingRouteFreezeIx,
} from './netting';
import {
   getAbortDeltaStageIx,
   getAbortProofSessionIx,
   getApplyLogDeltaIx,
   getCacheLastIslandIx,
   getCarryCleanIslandsIx,
   getCloseActiveBookIx,
   getCloseProofSessionIx,
   getCommitStagedDeltasIx,
   getCompactActiveBookIx,
   getFinalizeProofSessionIx,
   getGrowActiveBookIx,
   getGrowMode1LogBufIx,
   getGrowProofSessionIx,
   getSnapshotPortfolioIx,
   getStageLogDeltaIx,
   getStartIslandIx,
   getStartProofSessionIx,
   getStepVerifyTreeIx,
} from './portfolio';

export type AggregatorInstructionInput =
   | { kind: 'initProgram'; admin: Address }
   | { kind: 'changeConfigStatus'; status: 0 | 1; admin: Address }
   | { kind: 'setLiveCashoutDelay'; liveCashoutDelay: number; admin: Address }
   | { kind: 'setLiveRollbackBucketSecs'; liveRollbackBucketSecs: number; admin: Address }
   | { kind: 'transferAuthority'; authority: Address; newAuthority: Address }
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
        allowRfqWithoutPdas?: boolean;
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
        allowRfqWithoutPdas?: boolean;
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
        allowRfqWithoutPdas?: boolean;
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
        allowRfqWithoutPdas?: boolean;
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
        mmNettingPda?: Address;
        eventSeqPdas?: readonly Address[];
     }
   | {
        kind: 'revertCashout';
        feepayer: Address;
        escrow: CashoutEscrowAccountData;
        mint: Address;
        eventSeqPda?: Address;
        fillers?: readonly { mmProgram: Address; mint: Address; nettingPda?: Address }[];
     }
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
        escrowPda?: Address;
     }
   | {
        kind: 'applyResultsToParlay';
        parlayAccount: Address;
        legIndices: Uint8Array;
        resultPdas: readonly Address[];
     }
   | {
        kind: 'closeOldResult';
        operator: Address;
        resultPda: Address;
        target: CloseOldResultTarget;
     }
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
        kind: 'setNettingRouteFreeze';
        eventId: EventId;
        period: number;
        operator: Address;
        mint: Address;
        frozen: boolean;
        authority: Address;
        mmProgram: Address;
     }
   | {
        kind: 'migrateBetMode0ToMode1';
        authority: Address;
        mmProgram: Address;
        ticketAccount: Address;
        cashoutEscrowPda: Address;
        nettingPda: Address;
        mint: Address;
        fillerIndex: number;
     }
   | {
        kind: 'migrateBetMode1ToMode0';
        authority: Address;
        mmProgram: Address;
        ticketAccount: Address;
        cashoutEscrowPda: Address;
        nettingPda: Address;
        mint: Address;
        fillerIndex: number;
     }
   | {
        kind: 'migrateParlayMode0ToMode1';
        authority: Address;
        mmProgram: Address;
        ticketAccount: Address;
        cashoutEscrowPda: Address;
        nettingPda: Address;
        mint: Address;
     }
   | {
        kind: 'migrateParlayMode1ToMode0';
        authority: Address;
        mmProgram: Address;
        ticketAccount: Address;
        cashoutEscrowPda: Address;
        nettingPda: Address;
        mint: Address;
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
        portfolioMode: 0 | 1 | 2;
     }
   | {
        kind: 'growMode1LogBuf';
        payer: Address;
        mmProgram: Address;
        mint: Address;
        addBytes: number;
     }
   | {
        kind: 'growActiveBook';
        payer: Address;
        mmProgram: Address;
        mint: Address;
        data: GrowActiveBookIxData;
     }
   | {
        kind: 'compactActiveBook';
        authority: Address;
        rentRecipient: Address;
        mmProgram: Address;
        mint: Address;
        maxRows?: number;
        maxLegs?: number;
     }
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
        maxRows?: number;
     }
   | {
        kind: 'abortProofSession';
        authority: Address;
        payer: Address;
        mmProgram: Address;
        mint: Address;
     }
   | {
        kind: 'stageLogDelta';
        payer: Address;
        mmProgram: Address;
        mint: Address;
        ops: readonly DeltaOp[];
     }
   | {
        kind: 'commitStagedDeltas';
        authority: Address;
        payer: Address;
        mmProgram: Address;
        mint: Address;
        maxOps?: number;
     }
   | {
        kind: 'abortDeltaStage';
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
        kind: 'carryCleanIslands';
        authority: Address;
        mmProgram: Address;
        mint: Address;
        data: CarryCleanIslandsIxData;
     }
   | {
        kind: 'cacheLastIsland';
        authority: Address;
        mmProgram: Address;
        mint: Address;
        slot?: number;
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
   networkOrProgramId?: NetworkOrProgramId,
): Promise<Instruction> {
   switch (input.kind) {
      case 'initProgram':
         return getInitProgramIx(input.admin, networkOrProgramId);
      case 'changeConfigStatus':
         return getChangeConfigStatusIx(input.admin, input.status, networkOrProgramId);
      case 'setLiveCashoutDelay':
         return getSetLiveCashoutDelayIx(
            input.admin,
            input.liveCashoutDelay,
            networkOrProgramId,
         );
      case 'setLiveRollbackBucketSecs':
         return getSetLiveRollbackBucketSecsIx(
            input.admin,
            input.liveRollbackBucketSecs,
            networkOrProgramId,
         );
      case 'transferAuthority':
         return getTransferAuthorityIx(
            input.authority,
            input.newAuthority,
            networkOrProgramId,
         );
      case 'registerMm':
         return getRegisterMmIx(input.mmAdmin, input.mmProgram, networkOrProgramId);
      case 'deregisterMm':
         return getDeregisterMmIx(
            input.aggregatorAdmin,
            input.mmAdmin,
            input.mmProgram,
            input.signer,
            networkOrProgramId,
         );
      case 'initMmMintVault':
         return getInitMmMintVaultIx(
            input.mmAdmin,
            input.mmProgram,
            input.mint,
            networkOrProgramId,
         );
      case 'closeMmMintVault':
         return getCloseMmMintVaultIx(
            input.authority,
            input.mmAdmin,
            input.mmProgram,
            input.mint,
            networkOrProgramId,
         );
      case 'initFreebetIssuer':
         return getInitFreebetIssuerIx(input.auth, networkOrProgramId);
      case 'removeFreebetIssuer':
         return getRemoveFreebetIssuerIx(input.auth, networkOrProgramId);
      case 'createPromoIssuerAta':
         return getCreatePromoIssuerAtaIx(input.auth, input.mint, networkOrProgramId);
      case 'closePromoIssuerAta':
         return getClosePromoIssuerAtaIx(input.auth, input.mint, networkOrProgramId);
      case 'withdrawFreebetFunds':
         return getWithdrawFreebetFundsIx(
            input.auth,
            input.mint,
            input.amount,
            networkOrProgramId,
         );
      case 'issueFreebet':
         return getIssueFreebetIx(
            input.auth,
            input.user,
            input.data,
            input.mint,
            networkOrProgramId,
         );
      case 'revokeFreebet':
         return getRevokeFreebetIx(input.auth, input.mint, input.freebetId, networkOrProgramId);
      case 'issueBoost':
         return getIssueBoostIx(
            input.auth,
            input.user,
            input.data,
            input.mint,
            networkOrProgramId,
         );
      case 'revokeBoost':
         return getRevokeBoostIx(input.auth, input.mint, input.boostId, networkOrProgramId);
      case 'fillBet':
         return getFillBetIx(
            input.fill,
            input.feepayer,
            input.user,
            input.mmPrograms,
            input.hasActiveNetting,
            input.frontend,
            networkOrProgramId,
         );
      case 'fillParlay':
         return getFillParlayIx(
            input.fill,
            input.feepayer,
            input.user,
            input.mmProgram,
            input.frontend,
            input.hasActiveNetting,
            networkOrProgramId,
         );
      case 'fillRfqBet':
         return getFillRfqBetIx(
            input.fill,
            input.feepayer,
            input.user,
            input.mmProgram,
            input.hasActiveNetting,
            input.frontend,
            input.allowRfqWithoutPdas ?? false,
            networkOrProgramId,
         );
      case 'fillRfqParlay':
         return getFillRfqParlayIx(
            input.fill,
            input.feepayer,
            input.user,
            input.mmProgram,
            input.frontend,
            input.hasActiveNetting,
            networkOrProgramId,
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
            networkOrProgramId,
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
            networkOrProgramId,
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
            input.allowRfqWithoutPdas ?? false,
            networkOrProgramId,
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
            networkOrProgramId,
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
            networkOrProgramId,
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
            networkOrProgramId,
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
            input.allowRfqWithoutPdas ?? false,
            networkOrProgramId,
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
            networkOrProgramId,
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
            networkOrProgramId,
         );
      case 'fillParlayCashout':
         return getFillParlayCashoutIx(
            input.fill,
            input.feepayer,
            input.parlay,
            input.marketIds,
            input.fillingMm,
            input.frontend,
            networkOrProgramId,
         );
      case 'fillRfqCashout':
         return getFillRfqCashoutIx(
            input.fill,
            input.feepayer,
            input.bet,
            input.marketId,
            input.mmProgram,
            input.frontend,
            input.allowRfqWithoutPdas ?? false,
            networkOrProgramId,
         );
      case 'fillRfqParlayCashout':
         return getFillRfqParlayCashoutIx(
            input.fill,
            input.feepayer,
            input.parlay,
            input.marketIds,
            input.fillingMm,
            input.frontend,
            networkOrProgramId,
         );
      case 'claimCashoutEscrow':
         return getClaimCashoutEscrowIx(
            input.feepayer,
            input.escrow,
            input.ticket,
            input.mint,
            input.mmNettingPda,
            input.eventSeqPdas,
            networkOrProgramId,
         );
      case 'revertCashout':
         return getRevertCashoutIx(
            input.feepayer,
            input.escrow,
            input.mint,
            {
               eventSeqPda: input.eventSeqPda,
               fillers: input.fillers,
            },
            networkOrProgramId,
         );
      case 'getQuoteProxy':
         return getGetQuoteProxyIx(
            input.quote,
            input.user,
            input.mmPrograms,
            input.frontend,
            networkOrProgramId,
         );
      case 'getParlayQuoteProxy':
         return getGetParlayQuoteProxyIx(
            input.quote,
            input.user,
            input.mmPrograms,
            input.frontend,
            networkOrProgramId,
         );
      case 'getMarketQuotesProxy':
         return getGetMarketQuotesProxyIx(
            input.quote,
            input.user,
            input.mmPrograms,
            input.frontend,
            networkOrProgramId,
         );
      case 'getCashoutQuoteProxy':
         return getGetCashoutQuoteProxyIx(
            input.quote,
            input.user,
            input.marketId,
            input.mmPrograms,
            input.frontend,
            networkOrProgramId,
         );
      case 'getParlayCashoutQuoteProxy':
         return getGetParlayCashoutQuoteProxyIx(
            input.quote,
            input.user,
            input.origLegs,
            input.mmPrograms,
            input.frontend,
            networkOrProgramId,
         );
      case 'postEventResult':
         return getPostEventResultIx(input.authority, input.data, networkOrProgramId);
      case 'postMarketResult':
         return getPostMarketResultIx(input.authority, input.data, networkOrProgramId);
      case 'postEventSeq':
         return getPostEventSeqIx(input.authority, input.data, networkOrProgramId);
      case 'rollbackBet':
         return getRollbackBetIx(
            input.authority,
            input.ticketAccount,
            input.legIndices,
            input.fillers,
            input.escrowPda,
            networkOrProgramId,
         );
      case 'applyResultsToParlay':
         return getApplyResultsToParlayIx(
            input.parlayAccount,
            input.legIndices,
            input.resultPdas,
            networkOrProgramId,
         );
      case 'closeOldResult':
         return getCloseOldResultIx(
            input.operator,
            input.resultPda,
            input.target,
            networkOrProgramId,
         );
      case 'settleBet':
         return getSettleBetIx(input.signer, input.betPda, input.bet, networkOrProgramId);
      case 'settleParlay':
         return getSettleParlayIx(
            input.signer,
            input.betPda,
            input.parlay,
            input.earlyLossLegIdx,
            networkOrProgramId,
         );
      case 'settleCashout':
         return getSettleCashoutIx(
            input.signer,
            input.cashoutPda,
            input.cashout,
            networkOrProgramId,
         );
      case 'settleCashoutParlay':
         return getSettleCashoutParlayIx(
            input.signer,
            input.cashoutPda,
            input.cashout,
            input.earlyLossLegIdx,
            networkOrProgramId,
         );
      case 'settleFreebet':
         return getSettleFreebetIx(
            input.signer,
            input.betPda,
            input.bet,
            input.issuerAuth,
            networkOrProgramId,
         );
      case 'settleFreebetParlay':
         return getSettleFreebetParlayIx(
            input.signer,
            input.betPda,
            input.parlay,
            input.issuerAuth,
            input.earlyLossLegIdx,
            networkOrProgramId,
         );
      case 'settleBoostedBet':
         return getSettleBoostedBetIx(
            input.signer,
            input.betPda,
            input.bet,
            input.issuerAuth,
            networkOrProgramId,
         );
      case 'settleBoostedParlay':
         return getSettleBoostedParlayIx(
            input.signer,
            input.betPda,
            input.parlay,
            input.issuerAuth,
            input.earlyLossLegIdx,
            networkOrProgramId,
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
            networkOrProgramId,
         );
      case 'crankLiveNetting':
         return getCrankLiveNettingIx(input.ticketAccount, input.fillers, networkOrProgramId);
      case 'setNettingRouteFreeze':
         return getSetNettingRouteFreezeIx(
            input.eventId,
            input.period,
            input.operator,
            input.mint,
            input.frozen,
            input.authority,
            input.mmProgram,
            networkOrProgramId,
         );
      case 'migrateBetMode0ToMode1':
         return getMigrateBetMode0ToMode1Ix(input, networkOrProgramId);
      case 'migrateBetMode1ToMode0':
         return getMigrateBetMode1ToMode0Ix(input, networkOrProgramId);
      case 'migrateParlayMode0ToMode1':
         return getMigrateParlayMode0ToMode1Ix(input, networkOrProgramId);
      case 'migrateParlayMode1ToMode0':
         return getMigrateParlayMode1ToMode0Ix(input, networkOrProgramId);
      case 'closeNettingAccount':
         return getCloseNettingAccountIx(
            input.eventId,
            input.period,
            input.operator,
            input.mint,
            input.admin,
            input.mmProgram,
            networkOrProgramId,
         );
      case 'setNettingOperatorApproved':
         return getSetNettingOperatorApprovedIx(
            input.authority,
            input.operator,
            input.approved,
            networkOrProgramId,
         );
      case 'setVaultPortfolioMode':
         return getSetVaultPortfolioModeIx(
            input.mmAdmin,
            input.mmProgram,
            input.mint,
            input.portfolioMode,
            networkOrProgramId,
         );
      case 'growMode1LogBuf':
         return getGrowMode1LogBufIx(
            input.payer,
            input.mmProgram,
            input.mint,
            input.addBytes,
            networkOrProgramId,
         );
      case 'growActiveBook':
         return getGrowActiveBookIx(
            input.payer,
            input.mmProgram,
            input.mint,
            input.data,
            networkOrProgramId,
         );
      case 'compactActiveBook':
         return getCompactActiveBookIx(
            input.authority,
            input.rentRecipient,
            input.mmProgram,
            input.mint,
            input.maxRows,
            input.maxLegs,
            networkOrProgramId,
         );
      case 'closeActiveBook':
         return getCloseActiveBookIx(
            input.authority,
            input.rentRecipient,
            input.mmProgram,
            input.mint,
            networkOrProgramId,
         );
      case 'snapshotPortfolio':
         return getSnapshotPortfolioIx(
            input.authority,
            input.mmProgram,
            input.mint,
            networkOrProgramId,
         );
      case 'applyLogDelta':
         return getApplyLogDeltaIx(
            input.authority,
            input.mmProgram,
            input.mint,
            input.ops,
            networkOrProgramId,
         );
      case 'startProofSession':
         return getStartProofSessionIx(
            input.payer,
            input.mmProgram,
            input.mint,
            networkOrProgramId,
         );
      case 'startIsland':
         return getStartIslandIx(
            input.authority,
            input.mmProgram,
            input.mint,
            input.data,
            networkOrProgramId,
         );
      case 'stepVerifyTree':
         return getStepVerifyTreeIx(
            input.authority,
            input.mmProgram,
            input.mint,
            input.ops,
            networkOrProgramId,
         );
      case 'finalizeProofSession':
         return getFinalizeProofSessionIx(
            input.authority,
            input.payer,
            input.mmProgram,
            input.mint,
            input.maxRows,
            networkOrProgramId,
         );
      case 'abortProofSession':
         return getAbortProofSessionIx(
            input.authority,
            input.payer,
            input.mmProgram,
            input.mint,
            networkOrProgramId,
         );
      case 'stageLogDelta':
         return getStageLogDeltaIx(
            input.payer,
            input.mmProgram,
            input.mint,
            input.ops,
            networkOrProgramId,
         );
      case 'commitStagedDeltas':
         return getCommitStagedDeltasIx(
            input.authority,
            input.payer,
            input.mmProgram,
            input.mint,
            input.maxOps,
            networkOrProgramId,
         );
      case 'abortDeltaStage':
         return getAbortDeltaStageIx(
            input.authority,
            input.payer,
            input.mmProgram,
            input.mint,
            networkOrProgramId,
         );
      case 'growProofSession':
         return getGrowProofSessionIx(
            input.payer,
            input.mmProgram,
            input.mint,
            input.addBytes,
            networkOrProgramId,
         );
      case 'closeProofSession':
         return getCloseProofSessionIx(
            input.authority,
            input.rentRecipient,
            input.mmProgram,
            input.mint,
            networkOrProgramId,
         );
      case 'carryCleanIslands':
         return getCarryCleanIslandsIx(
            input.authority,
            input.mmProgram,
            input.mint,
            input.data,
            networkOrProgramId,
         );
      case 'cacheLastIsland':
         return getCacheLastIslandIx(
            input.authority,
            input.mmProgram,
            input.mint,
            input.slot,
            networkOrProgramId,
         );
      case 'setMmBlacklist':
         return getSetMmBlacklistIx(
            input.authority,
            input.mmProgram,
            input.blacklisted,
            networkOrProgramId,
         );
      case 'withdrawFromLiabilityAccount':
         return getWithdrawFromLiabilityAccountIx(
            input.mmAdmin,
            input.mmProgram,
            input.mint,
            input.amount,
            networkOrProgramId,
         );
      case 'message':
         return getMessageIx(input.marketOperator, input.message, networkOrProgramId);
      case 'writeArbitraryData':
         return getWriteArbitraryDataIx(
            input.admin,
            input.account,
            input.data,
            networkOrProgramId,
         );
      case 'forceClosePda':
         return getForceClosePdaIx(input.admin, input.pda, networkOrProgramId);
      default: {
         const _exhaustive: never = input;
         throw new Error(`unknown instruction: ${String(_exhaustive)}`);
      }
   }
}
