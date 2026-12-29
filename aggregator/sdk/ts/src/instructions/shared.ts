import {
   getAddressDecoder,
   getAddressEncoder,
   getU32Decoder,
   getU32Encoder,
   getU64Decoder,
   getU64Encoder,
   type Address,
   type ReadonlyUint8Array,
   AccountRole,
} from '@solana/kit';
import {
   ADDRESS_LEN,
   NETTING_ROUTE_MODE0_NETTED,
   SPL_ASSOCIATED_TOKEN_PROGRAM_ID,
   SPL_TOKEN_PROGRAM_ID,
   SYSTEM_PROGRAM_ID,
   MM_FILL_BET_RFQ_IX_DISCRIMINATOR,
   MM_FILL_PARLAY_RFQ_IX_DISCRIMINATOR,
} from '../constants';
import {
   concatDiscriminator,
   concatDiscriminatorU32Prefix,
   decodeApplyLogDeltaIxData,
   decodeCarryCleanIslandsIxData,
   decodeFillCashoutIxData,
   decodeFillParlayCashoutIxData,
   decodeFillParlayIxData,
   decodeFillRfqCashoutIxData,
   decodeFillRfqParlayCashoutIxData,
   decodeFillRfqParlayIxData,
   decodeIssueBoostIxData,
   decodeIssueFreebetIxData,
   decodeMessageIxData,
   decodeStartIslandIxData,
   decodeStepVerifyTreeIxData,
   encodeApplyLogDeltaIxData,
   encodeCarryCleanIslandsIxData,
   encodeFillCashoutIxData,
   encodeFillParlayCashoutIxData,
   encodeFillParlayIxData,
   encodeFillRfqBetIxData,
   decodePostEventSeqIxData,
   encodeFillRfqCashoutIxData,
   encodeFillRfqParlayCashoutIxData,
   encodeFillRfqParlayIxData,
   encodeGrowActiveBookIxData,
   encodeIssueBoostIxData,
   encodeIssueFreebetIxData,
   encodeMessageIxData,
   encodePostEventSeqIxData,
   encodeStartIslandIxData,
   encodeStepVerifyTreeIxData,
   getCreateNettingIxPayloadDecoder,
   getCreateNettingIxPayloadEncoder,
   getEventIdDecoder,
   getEventIdEncoder,
   getFillBetIxDataDecoder,
   getFillBetIxDataEncoder,
   getFillRfqBetIxDataDecoder,
   getGrowActiveBookIxDataDecoder,
   getNettingScopeIxPayloadDecoder,
   getNettingScopeIxPayloadEncoder,
   getPostEventResultIxDataDecoder,
   getPostEventResultIxDataEncoder,
   getPostMarketResultIxDataDecoder,
   getPostMarketResultIxDataEncoder,
   parseU32Prefix,
} from '../codex/index';
import type { NetworkOrProgramId } from '../network';
import {
   getAta,
   getCashoutEscrowPda,
   getMmConfigPda,
   getMmEncumbrancePda,
   getNettingPda,
} from '../helpers/index';
import {
   type BetFiller,
   type EventId,
   type DecodedAggregatorInstruction,
   CREATE_NETTING_IX_LEN,
   FILL_BET_IX_DATA_LEN,
   FILL_RFQ_BET_IX_DATA_LEN,
   FILL_PARLAY_IX_HEADER_LEN,
   FILL_CASHOUT_IX_DATA_LEN,
   FILL_PARLAY_CASHOUT_IX_HEADER_LEN,
   FILL_RFQ_CASHOUT_IX_DATA_LEN,
   FILL_RFQ_PARLAY_CASHOUT_IX_HEADER_LEN,
   FILL_RFQ_PARLAY_IX_HEADER_LEN,
   GROW_ACTIVE_BOOK_IX_LEN,
   POST_EVENT_RESULT_IX_LEN,
   POST_MARKET_RESULT_IX_LEN,
   RFQ_SIGNATURE_LEN,
   NETTING_SCOPE_IX_LEN,
   fillParlayIxDataLen,
   fillRfqParlayIxDataLen,
   fillRfqParlayIxBodyLen,
   fillParlayCashoutIxDataLen,
} from '../types';
import {
   validateLiveCashoutDelay,
   validateLiveRollbackBucketSecs,
   validateU32Number,
} from '../validate';


export const ro = (address: Address) => ({ address, role: AccountRole.READONLY });
export const rw = (address: Address) => ({ address, role: AccountRole.WRITABLE });
export const rs = (address: Address) => ({ address, role: AccountRole.READONLY_SIGNER });
export const ws = (address: Address) => ({ address, role: AccountRole.WRITABLE_SIGNER });
/**
 * Frontend account parameter for fill, cashout, and quote-proxy instructions.
 * Assumes non-signer (`ro`) unless `isSigner: true` (and not `SYSTEM_PROGRAM_ID`).
 */
export type FrontendAccount = { address: Address; isSigner?: boolean };

export const frontendMeta = (frontend: FrontendAccount) =>
   frontend.isSigner && frontend.address !== SYSTEM_PROGRAM_ID ? 
      rs(frontend.address) : ro(frontend.address);

export async function settleFillerAccountRow(
   filler: BetFiller,
   eventId: EventId,
   period: number,
   operator: Address,
   mint: Address,
   networkOrProgramId?: NetworkOrProgramId,
): Promise<readonly [Address, Address, Address, Address, Address]> {
   const mmProgram = filler.mmAddress;
   const [mmConfigPda] = await getMmConfigPda(mmProgram);
   const [mmEncumbrancePda] = await getMmEncumbrancePda(mmProgram, mint, networkOrProgramId);
   const liabilityAta = await getAta(mmEncumbrancePda, mint, SPL_TOKEN_PROGRAM_ID, SPL_ASSOCIATED_TOKEN_PROGRAM_ID);
   const nettingPda = filler.nettingRoute === NETTING_ROUTE_MODE0_NETTED
      ? (await getNettingPda(mmProgram, eventId, period, operator, mint, networkOrProgramId))[0]
      : SYSTEM_PROGRAM_ID;
   return [mmProgram, mmConfigPda, mmEncumbrancePda, liabilityAta, nettingPda] as const;
}

export async function cashoutEscrowAccountMetas(
   user: Address,
   origBetId: bigint,
   delay: boolean,
   mint: Address,
   isParlay: boolean,
   networkOrProgramId?: NetworkOrProgramId,
): Promise<[{ address: Address; role: AccountRole }, { address: Address; role: AccountRole }]> {
   const [escrowPda] = await getCashoutEscrowPda(user, origBetId, isParlay, networkOrProgramId);
   if (!delay) {
      return [ro(escrowPda), ro(SYSTEM_PROGRAM_ID)];
   }
   return [rw(escrowPda), rw(await getAta(escrowPda, mint))];
}

export function requireFreebetId(freebetId: number): void {
   validateU32Number(freebetId, 'freebetId');
   if (freebetId === 0) {
      throw new RangeError('freebetId 0 is reserved for non-freebet tickets');
   }
}

/**
 * **`freebet_fill_bet`** — auction fill funded from the issuer ATA (`freebet_id` prefix + `FillBetIxData`).
 *
 * **Rust:** `aggregator::instructions::freebet_fill_bet::process` (`FREEBET_FILL_BET_IX_DISCRIMINATOR` = 20).
 * Accounts: 14 fixed + 9 × N MM accounts. Same as {@link getFillBetIx} except `user_ata` is replaced
 * by `issuer_pda` (readonly), `issuer_ata` (writable) and `freebet_pda` (writable) at indices 3–5.
 */

/** Router discriminators (first byte of aggregator instruction data). */
// setup — 0–7
export const INIT_PROGRAM_IX_DISCRIMINATOR = 0;
export const CHANGE_CONFIG_STATUS_IX_DISCRIMINATOR = 1;
export const REGISTER_MM_IX_DISCRIMINATOR = 2;
export const DEREGISTER_MM_IX_DISCRIMINATOR = 3;
export const INIT_MM_MINT_VAULT_IX_DISCRIMINATOR = 4;
export const CLOSE_MM_MINT_VAULT_IX_DISCRIMINATOR = 5;
export const SET_MM_BLACKLIST_IX_DISCRIMINATOR = 6;
export const SET_LIVE_CASHOUT_DELAY_IX_DISCRIMINATOR = 7;
export const SET_LIVE_ROLLBACK_BUCKET_SECS_IX_DISCRIMINATOR = 8;
export const TRANSFER_AUTHORITY_IX_DISCRIMINATOR = 9;
// bets — 10–13
export const FILL_BET_IX_DISCRIMINATOR = 10;
export const FILL_PARLAY_IX_DISCRIMINATOR = 11;
export const FILL_RFQ_BET_IX_DISCRIMINATOR = 12;
export const FILL_RFQ_PARLAY_IX_DISCRIMINATOR = 13;
// freebet fills — 20–23
export const FREEBET_FILL_BET_IX_DISCRIMINATOR = 20;
export const FREEBET_FILL_PARLAY_IX_DISCRIMINATOR = 21;
export const FREEBET_FILL_RFQ_BET_IX_DISCRIMINATOR = 22;
export const FREEBET_FILL_RFQ_PARLAY_IX_DISCRIMINATOR = 23;
/** MM RFQ fill CPI discs — canonical values live in `constants.ts`. */
export { MM_FILL_BET_RFQ_IX_DISCRIMINATOR, MM_FILL_PARLAY_RFQ_IX_DISCRIMINATOR };
// boosted fills — 30–33
export const BOOSTED_FILL_BET_IX_DISCRIMINATOR = 30;
export const BOOSTED_FILL_PARLAY_IX_DISCRIMINATOR = 31;
export const BOOSTED_FILL_RFQ_BET_IX_DISCRIMINATOR = 32;
export const BOOSTED_FILL_RFQ_PARLAY_IX_DISCRIMINATOR = 33;
// cashout — 90–95
export const FILL_CASHOUT_IX_DISCRIMINATOR = 90;
export const FILL_PARLAY_CASHOUT_IX_DISCRIMINATOR = 91;
export const FILL_RFQ_CASHOUT_IX_DISCRIMINATOR = 92;
export const FILL_RFQ_PARLAY_CASHOUT_IX_DISCRIMINATOR = 93;
export const CLAIM_CASHOUT_ESCROW_IX_DISCRIMINATOR = 94;
export const REVERT_CASHOUT_IX_DISCRIMINATOR = 95;
// result PDAs, event seq, & live rollbacks — 102–107
export const POST_EVENT_RESULT_IX_DISCRIMINATOR = 102;
export const POST_MARKET_RESULT_IX_DISCRIMINATOR = 103;
export const ROLLBACK_BET_IX_DISCRIMINATOR = 104;
export const APPLY_RESULTS_TO_PARLAY_IX_DISCRIMINATOR = 105;
export const CLOSE_OLD_RESULT_IX_DISCRIMINATOR = 106;
export const POST_EVENT_SEQ_IX_DISCRIMINATOR = 107;
// settle — 110–115
export const SETTLE_BET_IX_DISCRIMINATOR = 110;
export const SETTLE_PARLAY_IX_DISCRIMINATOR = 111;
export const SETTLE_FREEBET_IX_DISCRIMINATOR = 112;
export const SETTLE_FREEBET_PARLAY_IX_DISCRIMINATOR = 113;
export const SETTLE_BOOSTED_BET_IX_DISCRIMINATOR = 114;
export const SETTLE_BOOSTED_PARLAY_IX_DISCRIMINATOR = 115;
// Mode 0 netting PDA & vault admin — 130–131, 133–138
export const CREATE_NETTING_ACCOUNT_IX_DISCRIMINATOR = 130;
export const CRANK_LIVE_NETTING_IX_DISCRIMINATOR = 131;
export const SET_NETTING_ROUTE_FREEZE_IX_DISCRIMINATOR = 132;
export const CLOSE_NETTING_ACCOUNT_IX_DISCRIMINATOR = 133;
export const MIGRATE_BET_MODE0_TO_MODE1_IX_DISCRIMINATOR = 156;
export const MIGRATE_BET_MODE1_TO_MODE0_IX_DISCRIMINATOR = 157;
export const MIGRATE_PARLAY_MODE0_TO_MODE1_IX_DISCRIMINATOR = 158;
export const MIGRATE_PARLAY_MODE1_TO_MODE0_IX_DISCRIMINATOR = 159;
export const SET_NETTING_OPERATOR_APPROVED_IX_DISCRIMINATOR = 134;
export const SET_VAULT_PORTFOLIO_MODE_IX_DISCRIMINATOR = 135;
export const GROW_ACTIVE_BOOK_IX_DISCRIMINATOR = 136;
export const GROW_MODE1_LOG_BUF_IX_DISCRIMINATOR = 139;
export const COMPACT_ACTIVE_BOOK_IX_DISCRIMINATOR = 137;
export const CLOSE_ACTIVE_BOOK_IX_DISCRIMINATOR = 138;
// Mode 1 portfolio streaming proofs — 140–146, 151–152
export const SNAPSHOT_PORTFOLIO_IX_DISCRIMINATOR = 140;
export const APPLY_LOG_DELTA_IX_DISCRIMINATOR = 141;
export const START_PROOF_SESSION_IX_DISCRIMINATOR = 142;
export const START_ISLAND_IX_DISCRIMINATOR = 143;
export const STEP_VERIFY_TREE_IX_DISCRIMINATOR = 144;
export const FINALIZE_PROOF_SESSION_IX_DISCRIMINATOR = 145;
export const ABORT_PROOF_SESSION_IX_DISCRIMINATOR = 146;
export const STAGE_LOG_DELTA_IX_DISCRIMINATOR = 147;
export const COMMIT_STAGED_DELTAS_IX_DISCRIMINATOR = 148;
export const ABORT_DELTA_STAGE_IX_DISCRIMINATOR = 149;
// liability account — 150
export const WITHDRAW_FROM_LIABILITY_ACCOUNT_IX_DISCRIMINATOR = 150;
// persistent ProofSessionPda lifecycle & Mode 1 events/cache — 151–155
export const GROW_PROOF_SESSION_IX_DISCRIMINATOR = 151;
export const CLOSE_PROOF_SESSION_IX_DISCRIMINATOR = 152;
export const EMIT_MODE1_LOG_IX_DISCRIMINATOR = 153;
export const CARRY_CLEAN_ISLANDS_IX_DISCRIMINATOR = 154;
export const CACHE_LAST_ISLAND_IX_DISCRIMINATOR = 155;
// promo issuer admin — 160–168
export const INIT_FREEBET_ISSUER_IX_DISCRIMINATOR = 160;
export const REMOVE_FREEBET_ISSUER_IX_DISCRIMINATOR = 161;
export const WITHDRAW_FREEBET_FUNDS_IX_DISCRIMINATOR = 162;
export const CREATE_PROMO_ISSUER_ATA_IX_DISCRIMINATOR = 163;
export const CLOSE_PROMO_ISSUER_ATA_IX_DISCRIMINATOR = 164;
export const ISSUE_FREEBET_IX_DISCRIMINATOR = 165;
export const REVOKE_FREEBET_IX_DISCRIMINATOR = 166;
export const ISSUE_BOOST_IX_DISCRIMINATOR = 167;
export const REVOKE_BOOST_IX_DISCRIMINATOR = 168;
// proxies — 200–204
export const GET_QUOTE_PROXY_IX_DISCRIMINATOR = 200;
export const GET_PARLAY_QUOTE_PROXY_IX_DISCRIMINATOR = 201;
export const GET_MARKET_QUOTES_PROXY_IX_DISCRIMINATOR = 202;
export const GET_CASHOUT_QUOTE_PROXY_IX_DISCRIMINATOR = 203;
export const GET_PARLAY_CASHOUT_QUOTE_PROXY_IX_DISCRIMINATOR = 204;
// message — 220
export const MESSAGE_IX_DISCRIMINATOR = 220;
// devnet
export const WRITE_ARBITRARY_DATA_IX_DISCRIMINATOR = 254;
export const FORCE_CLOSE_PDA_IX_DISCRIMINATOR = 255;


/** Empty-payload mint-vault and promo-issuer ATA instructions. */
export type MintScopedInstruction =
   | { kind: 'initMmMintVault' }
   | { kind: 'closeMmMintVault' }
   | { kind: 'createPromoIssuerAta' }
   | { kind: 'closePromoIssuerAta' };

export type AggregatorInstructionData = DecodedAggregatorInstruction | MintScopedInstruction;

export function encodeAggregatorInstructionData(ix: AggregatorInstructionData): Uint8Array {
   switch (ix.kind) {
      case 'initProgram':
         return new Uint8Array([INIT_PROGRAM_IX_DISCRIMINATOR]);
      case 'changeConfigStatus': {
         if (ix.status !== 0 && ix.status !== 1) {
            throw new RangeError('changeConfigStatus.status must be 0 or 1');
         }
         return new Uint8Array([CHANGE_CONFIG_STATUS_IX_DISCRIMINATOR, ix.status]);
      }
      case 'setLiveCashoutDelay': {
         validateLiveCashoutDelay(ix.liveCashoutDelay);
         return concatDiscriminator(
            SET_LIVE_CASHOUT_DELAY_IX_DISCRIMINATOR,
            getU32Encoder().encode(ix.liveCashoutDelay),
         );
      }
      case 'setLiveRollbackBucketSecs': {
         validateLiveRollbackBucketSecs(ix.liveRollbackBucketSecs);
         return concatDiscriminator(
            SET_LIVE_ROLLBACK_BUCKET_SECS_IX_DISCRIMINATOR,
            getU32Encoder().encode(ix.liveRollbackBucketSecs),
         );
      }
      case 'transferAuthority':
         return new Uint8Array([TRANSFER_AUTHORITY_IX_DISCRIMINATOR]);
      case 'registerMm':
         return new Uint8Array([REGISTER_MM_IX_DISCRIMINATOR]);
      case 'deregisterMm':
         return new Uint8Array([DEREGISTER_MM_IX_DISCRIMINATOR]);
      case 'initFreebetIssuer':
         return new Uint8Array([INIT_FREEBET_ISSUER_IX_DISCRIMINATOR]);
      case 'removeFreebetIssuer':
         return new Uint8Array([REMOVE_FREEBET_ISSUER_IX_DISCRIMINATOR]);
      case 'withdrawFreebetFunds': {
         const p = getU64Encoder().encode(ix.amount);
         return concatDiscriminator(WITHDRAW_FREEBET_FUNDS_IX_DISCRIMINATOR, p);
      }
      case 'issueFreebet':
         return concatDiscriminator(ISSUE_FREEBET_IX_DISCRIMINATOR, encodeIssueFreebetIxData(ix.data));
      case 'revokeFreebet':
         return concatDiscriminator(REVOKE_FREEBET_IX_DISCRIMINATOR, getU32Encoder().encode(ix.freebetId));
      case 'issueBoost':
         return concatDiscriminator(ISSUE_BOOST_IX_DISCRIMINATOR, encodeIssueBoostIxData(ix.data));
      case 'revokeBoost':
         return concatDiscriminator(REVOKE_BOOST_IX_DISCRIMINATOR, getU32Encoder().encode(ix.boostId));
      case 'fillBet': {
         const p = getFillBetIxDataEncoder().encode(ix.data);
         if (p.length !== FILL_BET_IX_DATA_LEN) {
            throw new RangeError(`fill bet payload length ${p.length}`);
         }
         return concatDiscriminator(FILL_BET_IX_DISCRIMINATOR, p);
      }
      case 'fillRfqBet': {
         const p = encodeFillRfqBetIxData(ix.data);
         if (p.length !== FILL_RFQ_BET_IX_DATA_LEN) {
            throw new RangeError(`fill rfq bet payload length ${p.length}`);
         }
         return concatDiscriminator(FILL_RFQ_BET_IX_DISCRIMINATOR, p);
      }
      case 'fillParlay': {
         const p = encodeFillParlayIxData(ix.data);
         const expected = fillParlayIxDataLen(ix.data.numLegs);
         if (p.length !== expected) {
            throw new RangeError(`fill parlay payload length ${p.length}`);
         }
         return concatDiscriminator(FILL_PARLAY_IX_DISCRIMINATOR, p);
      }
      case 'fillRfqParlay': {
         const p = encodeFillRfqParlayIxData(ix.data);
         const expected = fillRfqParlayIxDataLen(ix.data.numLegs);
         if (p.length !== expected) {
            throw new RangeError(`fill rfq parlay payload length ${p.length}`);
         }
         return concatDiscriminator(FILL_RFQ_PARLAY_IX_DISCRIMINATOR, p);
      }
      case 'freebetFillBet': {
         const p = getFillBetIxDataEncoder().encode(ix.data);
         if (p.length !== FILL_BET_IX_DATA_LEN) {
            throw new RangeError(`freebet fill bet payload length ${p.length}`);
         }
         return concatDiscriminatorU32Prefix(FREEBET_FILL_BET_IX_DISCRIMINATOR, ix.freebetId, p);
      }
      case 'freebetFillParlay': {
         const p = encodeFillParlayIxData(ix.data);
         return concatDiscriminatorU32Prefix(FREEBET_FILL_PARLAY_IX_DISCRIMINATOR, ix.freebetId, p);
      }
      case 'freebetFillRfqBet': {
         const p = encodeFillRfqBetIxData(ix.data);
         return concatDiscriminatorU32Prefix(FREEBET_FILL_RFQ_BET_IX_DISCRIMINATOR, ix.freebetId, p);
      }
      case 'freebetFillRfqParlay': {
         const p = encodeFillRfqParlayIxData(ix.data);
         return concatDiscriminatorU32Prefix(FREEBET_FILL_RFQ_PARLAY_IX_DISCRIMINATOR, ix.freebetId, p);
      }
      case 'boostedFillBet': {
         const p = getFillBetIxDataEncoder().encode(ix.data);
         if (p.length !== FILL_BET_IX_DATA_LEN) {
            throw new RangeError(`boosted fill bet payload length ${p.length}`);
         }
         return concatDiscriminatorU32Prefix(BOOSTED_FILL_BET_IX_DISCRIMINATOR, ix.boostId, p);
      }
      case 'boostedFillParlay': {
         const p = encodeFillParlayIxData(ix.data);
         return concatDiscriminatorU32Prefix(BOOSTED_FILL_PARLAY_IX_DISCRIMINATOR, ix.boostId, p);
      }
      case 'boostedFillRfqBet': {
         const p = encodeFillRfqBetIxData(ix.data);
         return concatDiscriminatorU32Prefix(BOOSTED_FILL_RFQ_BET_IX_DISCRIMINATOR, ix.boostId, p);
      }
      case 'boostedFillRfqParlay': {
         const p = encodeFillRfqParlayIxData(ix.data);
         return concatDiscriminatorU32Prefix(BOOSTED_FILL_RFQ_PARLAY_IX_DISCRIMINATOR, ix.boostId, p);
      }
      case 'fillCashout': {
         const p = encodeFillCashoutIxData(ix.data);
         return concatDiscriminator(FILL_CASHOUT_IX_DISCRIMINATOR, p);
      }
      case 'fillParlayCashout': {
         const p = encodeFillParlayCashoutIxData(ix.data);
         return concatDiscriminator(FILL_PARLAY_CASHOUT_IX_DISCRIMINATOR, p);
      }
      case 'fillRfqCashout': {
         const p = encodeFillRfqCashoutIxData(ix.data);
         return concatDiscriminator(FILL_RFQ_CASHOUT_IX_DISCRIMINATOR, p);
      }
      case 'fillRfqParlayCashout': {
         const p = encodeFillRfqParlayCashoutIxData(ix.data);
         return concatDiscriminator(FILL_RFQ_PARLAY_CASHOUT_IX_DISCRIMINATOR, p);
      }
      case 'claimCashoutEscrow':
         return new Uint8Array([CLAIM_CASHOUT_ESCROW_IX_DISCRIMINATOR]);
      case 'revertCashout':
         return new Uint8Array([REVERT_CASHOUT_IX_DISCRIMINATOR]);
      case 'getQuoteProxy': {
         const p = getFillBetIxDataEncoder().encode(ix.data);
         if (p.length !== FILL_BET_IX_DATA_LEN) {
            throw new RangeError(`get quote proxy payload length ${p.length}`);
         }
         return concatDiscriminator(GET_QUOTE_PROXY_IX_DISCRIMINATOR, p);
      }
      case 'getParlayQuoteProxy': {
         const p = encodeFillParlayIxData(ix.data);
         const expected = fillParlayIxDataLen(ix.data.numLegs);
         if (p.length !== expected) {
            throw new RangeError(`get parlay quote proxy payload length ${p.length}`);
         }
         return concatDiscriminator(GET_PARLAY_QUOTE_PROXY_IX_DISCRIMINATOR, p);
      }
      case 'getMarketQuotesProxy': {
         const p = getFillBetIxDataEncoder().encode(ix.data);
         if (p.length !== FILL_BET_IX_DATA_LEN) {
            throw new RangeError(`get market quotes proxy payload length ${p.length}`);
         }
         return concatDiscriminator(GET_MARKET_QUOTES_PROXY_IX_DISCRIMINATOR, p);
      }
      case 'getCashoutQuoteProxy': {
         const p = encodeFillCashoutIxData(ix.data);
         return concatDiscriminator(GET_CASHOUT_QUOTE_PROXY_IX_DISCRIMINATOR, p);
      }
      case 'getParlayCashoutQuoteProxy': {
         const p = encodeFillParlayCashoutIxData(ix.data);
         return concatDiscriminator(GET_PARLAY_CASHOUT_QUOTE_PROXY_IX_DISCRIMINATOR, p);
      }
      case 'postEventResult': {
         const p = getPostEventResultIxDataEncoder().encode(ix.data);
         if (p.length !== POST_EVENT_RESULT_IX_LEN) {
            throw new RangeError(`postEventResult payload length ${p.length}`);
         }
         return concatDiscriminator(POST_EVENT_RESULT_IX_DISCRIMINATOR, p);
      }
      case 'postMarketResult': {
         const p = getPostMarketResultIxDataEncoder().encode(ix.data);
         if (p.length !== POST_MARKET_RESULT_IX_LEN) {
            throw new RangeError(`postMarketResult payload length ${p.length}`);
         }
         return concatDiscriminator(POST_MARKET_RESULT_IX_DISCRIMINATOR, p);
      }
      case 'postEventSeq':
         return concatDiscriminator(POST_EVENT_SEQ_IX_DISCRIMINATOR, encodePostEventSeqIxData(ix.data));
      case 'rollbackBet':
         return concatDiscriminator(ROLLBACK_BET_IX_DISCRIMINATOR, ix.legIndices);
      case 'applyResultsToParlay': {
         if (ix.legIndices.length === 0) {
            throw new RangeError('applyResultsToParlay requires at least one leg index');
         }
         return concatDiscriminator(APPLY_RESULTS_TO_PARLAY_IX_DISCRIMINATOR, ix.legIndices);
      }
      case 'closeOldResult': {
         const eventIdBytes = getEventIdEncoder().encode(ix.target.eventId);
         if (ix.target.kind === 'eventSeq') {
            return concatDiscriminator(CLOSE_OLD_RESULT_IX_DISCRIMINATOR, eventIdBytes);
         }
         if (ix.target.kind === 'eventResult') {
            const payload = new Uint8Array(eventIdBytes.length + 1);
            payload.set(eventIdBytes, 0);
            payload[eventIdBytes.length] = ix.target.period & 0xff;
            return concatDiscriminator(CLOSE_OLD_RESULT_IX_DISCRIMINATOR, payload);
         }
         const payload = new Uint8Array(eventIdBytes.length + 11);
         const dv = new DataView(payload.buffer);
         payload.set(eventIdBytes, 0);
         dv.setBigUint64(eventIdBytes.length, ix.target.player, true);
         dv.setUint16(eventIdBytes.length + 8, ix.target.mkt, true);
         payload[eventIdBytes.length + 10] = ix.target.period & 0xff;
         return concatDiscriminator(CLOSE_OLD_RESULT_IX_DISCRIMINATOR, payload);
      }
      case 'settleBet':
         return new Uint8Array([SETTLE_BET_IX_DISCRIMINATOR]);
      case 'settleParlay':
         return ix.earlyLossLegIdx !== undefined
            ? new Uint8Array([SETTLE_PARLAY_IX_DISCRIMINATOR, ix.earlyLossLegIdx & 0xff])
            : new Uint8Array([SETTLE_PARLAY_IX_DISCRIMINATOR]);
      case 'settleFreebet':
         return new Uint8Array([SETTLE_FREEBET_IX_DISCRIMINATOR]);
      case 'settleFreebetParlay':
         return ix.earlyLossLegIdx !== undefined
            ? new Uint8Array([SETTLE_FREEBET_PARLAY_IX_DISCRIMINATOR, ix.earlyLossLegIdx & 0xff])
            : new Uint8Array([SETTLE_FREEBET_PARLAY_IX_DISCRIMINATOR]);
      case 'settleBoostedBet':
         return new Uint8Array([SETTLE_BOOSTED_BET_IX_DISCRIMINATOR]);
      case 'settleBoostedParlay':
         return ix.earlyLossLegIdx !== undefined
            ? new Uint8Array([SETTLE_BOOSTED_PARLAY_IX_DISCRIMINATOR, ix.earlyLossLegIdx & 0xff])
            : new Uint8Array([SETTLE_BOOSTED_PARLAY_IX_DISCRIMINATOR]);
      case 'createNettingAccount': {
         const p = getCreateNettingIxPayloadEncoder().encode(ix.data);
         if (p.length !== CREATE_NETTING_IX_LEN) {
            throw new RangeError(`createNettingAccount payload length ${p.length}`);
         }
         return concatDiscriminator(CREATE_NETTING_ACCOUNT_IX_DISCRIMINATOR, p);
      }
      case 'crankLiveNetting':
         return new Uint8Array([CRANK_LIVE_NETTING_IX_DISCRIMINATOR]);
      case 'setNettingRouteFreeze': {
         const p = getNettingScopeIxPayloadEncoder().encode(ix.data);
         if (p.length !== NETTING_SCOPE_IX_LEN) {
            throw new RangeError(`setNettingRouteFreeze payload length ${p.length}`);
         }
         const out = new Uint8Array(1 + NETTING_SCOPE_IX_LEN + 1);
         out[0] = SET_NETTING_ROUTE_FREEZE_IX_DISCRIMINATOR;
         out.set(p, 1);
         out[1 + NETTING_SCOPE_IX_LEN] = ix.frozen ? 1 : 0;
         return out;
      }
      case 'migrateBetMode0ToMode1':
         return new Uint8Array([MIGRATE_BET_MODE0_TO_MODE1_IX_DISCRIMINATOR, ix.fillerIndex & 0xff]);
      case 'migrateBetMode1ToMode0':
         return new Uint8Array([MIGRATE_BET_MODE1_TO_MODE0_IX_DISCRIMINATOR, ix.fillerIndex & 0xff]);
      case 'migrateParlayMode0ToMode1':
         return new Uint8Array([MIGRATE_PARLAY_MODE0_TO_MODE1_IX_DISCRIMINATOR]);
      case 'migrateParlayMode1ToMode0':
         return new Uint8Array([MIGRATE_PARLAY_MODE1_TO_MODE0_IX_DISCRIMINATOR]);
      case 'closeNettingAccount': {
         const p = getNettingScopeIxPayloadEncoder().encode(ix.data);
         if (p.length !== NETTING_SCOPE_IX_LEN) {
            throw new RangeError(`closeNettingAccount payload length ${p.length}`);
         }
         return concatDiscriminator(CLOSE_NETTING_ACCOUNT_IX_DISCRIMINATOR, p);
      }
      case 'setNettingOperatorApproved': {
         const out = new Uint8Array(1 + ADDRESS_LEN + 1);
         out[0] = SET_NETTING_OPERATOR_APPROVED_IX_DISCRIMINATOR;
         out.set(getAddressEncoder().encode(ix.operator), 1);
         out[1 + ADDRESS_LEN] = ix.approved ? 1 : 0;
         return out;
      }
      case 'setVaultPortfolioMode': {
         if (ix.portfolioMode !== 0 && ix.portfolioMode !== 1 && ix.portfolioMode !== 2) {
            throw new RangeError('setVaultPortfolioMode.portfolioMode must be 0, 1, or 2');
         }
         return new Uint8Array([SET_VAULT_PORTFOLIO_MODE_IX_DISCRIMINATOR, ix.portfolioMode]);
      }
      case 'growMode1LogBuf': {
         const out = new Uint8Array(1 + 4);
         out[0] = GROW_MODE1_LOG_BUF_IX_DISCRIMINATOR;
         new DataView(out.buffer).setUint32(1, ix.addBytes, true);
         return out;
      }
      case 'growActiveBook':
         return concatDiscriminator(
            GROW_ACTIVE_BOOK_IX_DISCRIMINATOR,
            encodeGrowActiveBookIxData(ix.data),
         );
      case 'compactActiveBook': {
         if (ix.maxRows === undefined && ix.maxLegs === undefined) {
            return new Uint8Array([COMPACT_ACTIVE_BOOK_IX_DISCRIMINATOR]);
         }
         const out = new Uint8Array(7);
         const dv = new DataView(out.buffer);
         out[0] = COMPACT_ACTIVE_BOOK_IX_DISCRIMINATOR;
         dv.setUint16(1, ix.maxRows ?? 0, true);
         dv.setUint32(3, ix.maxLegs ?? 0, true);
         return out;
      }
      case 'closeActiveBook':
         return new Uint8Array([CLOSE_ACTIVE_BOOK_IX_DISCRIMINATOR]);
      case 'snapshotPortfolio':
         return new Uint8Array([SNAPSHOT_PORTFOLIO_IX_DISCRIMINATOR]);
      case 'applyLogDelta':
         return concatDiscriminator(
            APPLY_LOG_DELTA_IX_DISCRIMINATOR,
            encodeApplyLogDeltaIxData(ix.ops),
         );
      case 'startProofSession':
         return new Uint8Array([START_PROOF_SESSION_IX_DISCRIMINATOR]);
      case 'startIsland':
         return concatDiscriminator(
            START_ISLAND_IX_DISCRIMINATOR,
            encodeStartIslandIxData(ix.data),
         );
      case 'stepVerifyTree':
         return concatDiscriminator(
            STEP_VERIFY_TREE_IX_DISCRIMINATOR,
            encodeStepVerifyTreeIxData(ix.ops),
         );
      case 'finalizeProofSession': {
         if (ix.maxRows === undefined) {
            return new Uint8Array([FINALIZE_PROOF_SESSION_IX_DISCRIMINATOR]);
         }
         const out = new Uint8Array(3);
         const dv = new DataView(out.buffer);
         out[0] = FINALIZE_PROOF_SESSION_IX_DISCRIMINATOR;
         dv.setUint16(1, ix.maxRows, true);
         return out;
      }
      case 'abortProofSession':
         return new Uint8Array([ABORT_PROOF_SESSION_IX_DISCRIMINATOR]);
      case 'stageLogDelta':
         return concatDiscriminator(
            STAGE_LOG_DELTA_IX_DISCRIMINATOR,
            encodeApplyLogDeltaIxData(ix.ops),
         );
      case 'commitStagedDeltas': {
         if (ix.maxOps === undefined) {
            return new Uint8Array([COMMIT_STAGED_DELTAS_IX_DISCRIMINATOR]);
         }
         const out = new Uint8Array(3);
         const dv = new DataView(out.buffer);
         out[0] = COMMIT_STAGED_DELTAS_IX_DISCRIMINATOR;
         dv.setUint16(1, ix.maxOps, true);
         return out;
      }
      case 'abortDeltaStage':
         return new Uint8Array([ABORT_DELTA_STAGE_IX_DISCRIMINATOR]);
      case 'growProofSession': {
         validateU32Number(ix.addBytes, 'growProofSession.addBytes');
         return concatDiscriminator(
            GROW_PROOF_SESSION_IX_DISCRIMINATOR,
            getU32Encoder().encode(ix.addBytes),
         );
      }
      case 'closeProofSession':
         return new Uint8Array([CLOSE_PROOF_SESSION_IX_DISCRIMINATOR]);
      case 'emitMode1Log':
         return concatDiscriminator(EMIT_MODE1_LOG_IX_DISCRIMINATOR, ix.payload);
      case 'carryCleanIslands':
         return concatDiscriminator(
            CARRY_CLEAN_ISLANDS_IX_DISCRIMINATOR,
            encodeCarryCleanIslandsIxData(ix.data),
         );
      case 'cacheLastIsland': {
         if (ix.slot === undefined) {
            return new Uint8Array([CACHE_LAST_ISLAND_IX_DISCRIMINATOR]);
         }
         const out = new Uint8Array(3);
         const dv = new DataView(out.buffer);
         out[0] = CACHE_LAST_ISLAND_IX_DISCRIMINATOR;
         dv.setUint16(1, ix.slot, true);
         return out;
      }
      case 'setMmBlacklist':
         return new Uint8Array([SET_MM_BLACKLIST_IX_DISCRIMINATOR, ix.blacklisted ? 1 : 0]);
      case 'withdrawFromLiabilityAccount': {
         const p = getU64Encoder().encode(ix.amount);
         return concatDiscriminator(WITHDRAW_FROM_LIABILITY_ACCOUNT_IX_DISCRIMINATOR, p);
      }
      case 'message':
         return concatDiscriminator(MESSAGE_IX_DISCRIMINATOR, encodeMessageIxData(ix.message));
      case 'writeArbitraryData': {
         return concatDiscriminator(WRITE_ARBITRARY_DATA_IX_DISCRIMINATOR, ix.data);
      }
      case 'forceClosePda':
         return new Uint8Array([FORCE_CLOSE_PDA_IX_DISCRIMINATOR]);
      case 'initMmMintVault':
         return new Uint8Array([INIT_MM_MINT_VAULT_IX_DISCRIMINATOR]);
      case 'closeMmMintVault':
         return new Uint8Array([CLOSE_MM_MINT_VAULT_IX_DISCRIMINATOR]);
      case 'createPromoIssuerAta':
         return new Uint8Array([CREATE_PROMO_ISSUER_ATA_IX_DISCRIMINATOR]);
      case 'closePromoIssuerAta':
         return new Uint8Array([CLOSE_PROMO_ISSUER_ATA_IX_DISCRIMINATOR]);
      default: {
         const _exhaustive: never = ix;
         throw new Error(`unreachable: ${String(_exhaustive)}`);
      }
   }
}

export function decodeAggregatorInstructionData(data: ReadonlyUint8Array): AggregatorInstructionData {
   if (data.length === 0) {
      throw new RangeError('instruction data empty');
   }
   const disc = data[0]!;
   const rest = data.subarray(1);
   const restBytes = new Uint8Array(rest);
   switch (disc) {
      case INIT_PROGRAM_IX_DISCRIMINATOR:
         if (rest.length !== 0) {
            throw new RangeError('initProgram: expected empty payload');
         }
         return { kind: 'initProgram' };
      case CHANGE_CONFIG_STATUS_IX_DISCRIMINATOR:
         if (rest.length !== 1) {
            throw new RangeError('changeConfigStatus: expected 1 byte');
         }
         if (rest[0] !== 0 && rest[0] !== 1) {
            throw new RangeError('changeConfigStatus: status must be 0 or 1');
         }
         return { kind: 'changeConfigStatus', status: rest[0] as 0 | 1 };
      case SET_LIVE_CASHOUT_DELAY_IX_DISCRIMINATOR: {
         if (rest.length !== 4) {
            throw new RangeError('setLiveCashoutDelay: expected 4 bytes');
         }
         const liveCashoutDelay = getU32Decoder().decode(restBytes);
         validateLiveCashoutDelay(liveCashoutDelay);
         return { kind: 'setLiveCashoutDelay', liveCashoutDelay };
      }
      case SET_LIVE_ROLLBACK_BUCKET_SECS_IX_DISCRIMINATOR: {
         if (rest.length !== 4) {
            throw new RangeError('setLiveRollbackBucketSecs: expected 4 bytes');
         }
         const liveRollbackBucketSecs = getU32Decoder().decode(restBytes);
         validateLiveRollbackBucketSecs(liveRollbackBucketSecs);
         return { kind: 'setLiveRollbackBucketSecs', liveRollbackBucketSecs };
      }
      case TRANSFER_AUTHORITY_IX_DISCRIMINATOR:
         if (rest.length !== 0) {
            throw new RangeError('transferAuthority: expected no payload');
         }
         return { kind: 'transferAuthority' };
      case REGISTER_MM_IX_DISCRIMINATOR:
         if (rest.length !== 0) {
            throw new RangeError('registerMm: expected no payload');
         }
         return { kind: 'registerMm' };
      case DEREGISTER_MM_IX_DISCRIMINATOR:
         if (rest.length !== 0) {
            throw new RangeError('deregisterMm: expected no payload');
         }
         return { kind: 'deregisterMm' };
      case INIT_FREEBET_ISSUER_IX_DISCRIMINATOR:
         if (rest.length !== 0) {
            throw new RangeError('initFreebetIssuer: expected no payload');
         }
         return { kind: 'initFreebetIssuer' };
      case REMOVE_FREEBET_ISSUER_IX_DISCRIMINATOR:
         if (rest.length !== 0) {
            throw new RangeError('removeFreebetIssuer: expected no payload');
         }
         return { kind: 'removeFreebetIssuer' };
      case WITHDRAW_FREEBET_FUNDS_IX_DISCRIMINATOR:
         if (rest.length !== 8) {
            throw new RangeError('withdrawFreebetFunds: expected 8 bytes');
         }
         return { kind: 'withdrawFreebetFunds', amount: getU64Decoder().decode(restBytes) };
      case ISSUE_FREEBET_IX_DISCRIMINATOR:
         return { kind: 'issueFreebet', data: decodeIssueFreebetIxData(restBytes) };
      case REVOKE_FREEBET_IX_DISCRIMINATOR:
         if (rest.length !== 4) {
            throw new RangeError('revokeFreebet: expected 4 bytes');
         }
         return {
            kind: 'revokeFreebet',
            freebetId: getU32Decoder().decode(restBytes),
         };
      case ISSUE_BOOST_IX_DISCRIMINATOR:
         return { kind: 'issueBoost', data: decodeIssueBoostIxData(restBytes) };
      case REVOKE_BOOST_IX_DISCRIMINATOR:
         if (rest.length !== 4) {
            throw new RangeError('revokeBoost: expected 4 bytes');
         }
         return { kind: 'revokeBoost', boostId: getU32Decoder().decode(restBytes) };
      case FILL_BET_IX_DISCRIMINATOR:
         if (rest.length !== FILL_BET_IX_DATA_LEN) {
            throw new RangeError(`fillBet: expected ${FILL_BET_IX_DATA_LEN} bytes`);
         }
         return { kind: 'fillBet', data: getFillBetIxDataDecoder().decode(restBytes) };
      case FILL_RFQ_BET_IX_DISCRIMINATOR:
         if (rest.length !== FILL_RFQ_BET_IX_DATA_LEN) {
            throw new RangeError(`fillRfqBet: expected ${FILL_RFQ_BET_IX_DATA_LEN} bytes`);
         }
         return { kind: 'fillRfqBet', data: getFillRfqBetIxDataDecoder().decode(restBytes) };
      case FILL_PARLAY_IX_DISCRIMINATOR:
      case GET_PARLAY_QUOTE_PROXY_IX_DISCRIMINATOR: {
         if (rest.length < FILL_PARLAY_IX_HEADER_LEN) {
            throw new RangeError(`fillParlay: expected at least ${FILL_PARLAY_IX_HEADER_LEN} bytes`);
         }
         const numLegs = rest[FILL_PARLAY_IX_HEADER_LEN - 1]!;
         const expected = fillParlayIxDataLen(numLegs);
         if (rest.length !== expected) {
            throw new RangeError(`fillParlay: expected ${expected} bytes for ${numLegs} legs`);
         }
         const data = decodeFillParlayIxData(restBytes);
         return disc === FILL_PARLAY_IX_DISCRIMINATOR
            ? { kind: 'fillParlay', data }
            : { kind: 'getParlayQuoteProxy', data };
      }
      case FILL_RFQ_PARLAY_IX_DISCRIMINATOR: {
         if (rest.length < FILL_RFQ_PARLAY_IX_HEADER_LEN + RFQ_SIGNATURE_LEN) {
            throw new RangeError(`fillRfqParlay: data too short (${rest.length} bytes)`);
         }
         const bodyLen = rest.length - RFQ_SIGNATURE_LEN;
         const numLegs = rest[FILL_RFQ_PARLAY_IX_HEADER_LEN - 1]!;
         const expectedBody = fillRfqParlayIxBodyLen(numLegs);
         if (bodyLen !== expectedBody) {
            throw new RangeError(`fillRfqParlay: expected body ${expectedBody} bytes for ${numLegs} legs`);
         }
         return { kind: 'fillRfqParlay', data: decodeFillRfqParlayIxData(restBytes) };
      }
      case FREEBET_FILL_BET_IX_DISCRIMINATOR: {
         const { freebetId, body } = parseU32Prefix(rest);
         if (body.length !== FILL_BET_IX_DATA_LEN) {
            throw new RangeError(`freebetFillBet: expected ${FILL_BET_IX_DATA_LEN} bytes after id`);
         }
         return { kind: 'freebetFillBet', freebetId, data: getFillBetIxDataDecoder().decode(body) };
      }
      case FREEBET_FILL_PARLAY_IX_DISCRIMINATOR: {
         const { freebetId, body } = parseU32Prefix(rest);
         return { kind: 'freebetFillParlay', freebetId, data: decodeFillParlayIxData(body) };
      }
      case FREEBET_FILL_RFQ_BET_IX_DISCRIMINATOR: {
         const { freebetId, body } = parseU32Prefix(rest);
         return { kind: 'freebetFillRfqBet', freebetId, data: getFillRfqBetIxDataDecoder().decode(body) };
      }
      case FREEBET_FILL_RFQ_PARLAY_IX_DISCRIMINATOR: {
         const { freebetId, body } = parseU32Prefix(rest);
         return { kind: 'freebetFillRfqParlay', freebetId, data: decodeFillRfqParlayIxData(body) };
      }
      case BOOSTED_FILL_BET_IX_DISCRIMINATOR: {
         const { freebetId: boostId, body } = parseU32Prefix(rest);
         if (body.length !== FILL_BET_IX_DATA_LEN) {
            throw new RangeError(`boostedFillBet: expected ${FILL_BET_IX_DATA_LEN} bytes after id`);
         }
         return { kind: 'boostedFillBet', boostId, data: getFillBetIxDataDecoder().decode(body) };
      }
      case BOOSTED_FILL_PARLAY_IX_DISCRIMINATOR: {
         const { freebetId: boostId, body } = parseU32Prefix(rest);
         return { kind: 'boostedFillParlay', boostId, data: decodeFillParlayIxData(body) };
      }
      case BOOSTED_FILL_RFQ_BET_IX_DISCRIMINATOR: {
         const { freebetId: boostId, body } = parseU32Prefix(rest);
         return { kind: 'boostedFillRfqBet', boostId, data: getFillRfqBetIxDataDecoder().decode(body) };
      }
      case BOOSTED_FILL_RFQ_PARLAY_IX_DISCRIMINATOR: {
         const { freebetId: boostId, body } = parseU32Prefix(rest);
         return { kind: 'boostedFillRfqParlay', boostId, data: decodeFillRfqParlayIxData(body) };
      }
      case FILL_CASHOUT_IX_DISCRIMINATOR:
      case GET_CASHOUT_QUOTE_PROXY_IX_DISCRIMINATOR: {
         if (rest.length !== FILL_CASHOUT_IX_DATA_LEN) {
            throw new RangeError(`fillCashout: expected ${FILL_CASHOUT_IX_DATA_LEN} bytes`);
         }
         const data = decodeFillCashoutIxData(restBytes);
         return disc === FILL_CASHOUT_IX_DISCRIMINATOR
            ? { kind: 'fillCashout', data }
            : { kind: 'getCashoutQuoteProxy', data };
      }
      case FILL_PARLAY_CASHOUT_IX_DISCRIMINATOR:
      case GET_PARLAY_CASHOUT_QUOTE_PROXY_IX_DISCRIMINATOR: {
         if (rest.length < FILL_PARLAY_CASHOUT_IX_HEADER_LEN) {
            throw new RangeError(
               `fillParlayCashout: expected at least ${FILL_PARLAY_CASHOUT_IX_HEADER_LEN} bytes`,
            );
         }
         const numLegs = rest[FILL_PARLAY_CASHOUT_IX_HEADER_LEN - 1]!;
         const expected = fillParlayCashoutIxDataLen(numLegs);
         if (rest.length !== expected) {
            throw new RangeError(`fillParlayCashout: expected ${expected} bytes for ${numLegs} legs`);
         }
         const data = decodeFillParlayCashoutIxData(restBytes);
         return disc === FILL_PARLAY_CASHOUT_IX_DISCRIMINATOR
            ? { kind: 'fillParlayCashout', data }
            : { kind: 'getParlayCashoutQuoteProxy', data };
      }
      case FILL_RFQ_CASHOUT_IX_DISCRIMINATOR:
         if (rest.length !== FILL_RFQ_CASHOUT_IX_DATA_LEN) {
            throw new RangeError(`fillRfqCashout: expected ${FILL_RFQ_CASHOUT_IX_DATA_LEN} bytes`);
         }
         return { kind: 'fillRfqCashout', data: decodeFillRfqCashoutIxData(restBytes) };
      case FILL_RFQ_PARLAY_CASHOUT_IX_DISCRIMINATOR: {
         if (rest.length < FILL_RFQ_PARLAY_CASHOUT_IX_HEADER_LEN + RFQ_SIGNATURE_LEN) {
            throw new RangeError(`fillRfqParlayCashout: data too short (${rest.length} bytes)`);
         }
         return {
            kind: 'fillRfqParlayCashout',
            data: decodeFillRfqParlayCashoutIxData(restBytes),
         };
      }
      case CLAIM_CASHOUT_ESCROW_IX_DISCRIMINATOR:
         if (rest.length !== 0) {
            throw new RangeError('claimCashoutEscrow: expected no payload');
         }
         return { kind: 'claimCashoutEscrow' };
      case REVERT_CASHOUT_IX_DISCRIMINATOR:
         if (rest.length !== 0) {
            throw new RangeError('revertCashout: expected no payload');
         }
         return { kind: 'revertCashout' };
      case GET_QUOTE_PROXY_IX_DISCRIMINATOR:
         if (rest.length !== FILL_BET_IX_DATA_LEN) {
            throw new RangeError(`getQuoteProxy: expected ${FILL_BET_IX_DATA_LEN} bytes`);
         }
         return { kind: 'getQuoteProxy', data: getFillBetIxDataDecoder().decode(restBytes) };
      case GET_MARKET_QUOTES_PROXY_IX_DISCRIMINATOR:
         if (rest.length !== FILL_BET_IX_DATA_LEN) {
            throw new RangeError(`getMarketQuotesProxy: expected ${FILL_BET_IX_DATA_LEN} bytes`);
         }
         return { kind: 'getMarketQuotesProxy', data: getFillBetIxDataDecoder().decode(restBytes) };
      case POST_EVENT_RESULT_IX_DISCRIMINATOR:
         if (rest.length !== POST_EVENT_RESULT_IX_LEN) {
            throw new RangeError(`postEventResult: expected ${POST_EVENT_RESULT_IX_LEN} bytes`);
         }
         return {
            kind: 'postEventResult',
            data: getPostEventResultIxDataDecoder().decode(restBytes),
         };
      case POST_MARKET_RESULT_IX_DISCRIMINATOR:
         if (rest.length !== POST_MARKET_RESULT_IX_LEN) {
            throw new RangeError(`postMarketResult: expected ${POST_MARKET_RESULT_IX_LEN} bytes`);
         }
         return {
            kind: 'postMarketResult',
            data: getPostMarketResultIxDataDecoder().decode(restBytes),
         };
      case ROLLBACK_BET_IX_DISCRIMINATOR:
         return { kind: 'rollbackBet', legIndices: new Uint8Array(rest) };
      case APPLY_RESULTS_TO_PARLAY_IX_DISCRIMINATOR:
         if (rest.length === 0) {
            throw new RangeError('applyResultsToParlay: expected at least one leg index');
         }
         return { kind: 'applyResultsToParlay', legIndices: new Uint8Array(rest) };
      case CLOSE_OLD_RESULT_IX_DISCRIMINATOR: {
         const eventIdSize = 11;
         if (restBytes.length === eventIdSize) {
            return {
               kind: 'closeOldResult',
               target: {
                  kind: 'eventSeq',
                  eventId: getEventIdDecoder().decode(restBytes),
               },
            };
         }
         if (restBytes.length === eventIdSize + 1) {
            return {
               kind: 'closeOldResult',
               target: {
                  kind: 'eventResult',
                  eventId: getEventIdDecoder().decode(restBytes.subarray(0, eventIdSize)),
                  period: restBytes[eventIdSize]!,
               },
            };
         }
         if (restBytes.length === eventIdSize + 11) {
            const dv = new DataView(restBytes.buffer, restBytes.byteOffset, restBytes.byteLength);
            return {
               kind: 'closeOldResult',
               target: {
                  kind: 'marketResult',
                  eventId: getEventIdDecoder().decode(restBytes.subarray(0, eventIdSize)),
                  player: dv.getBigUint64(eventIdSize, true),
                  mkt: dv.getUint16(eventIdSize + 8, true),
                  period: restBytes[eventIdSize + 10]!,
               },
            };
         }
         throw new RangeError('closeOldResult: expected 11, 12, or 22 bytes');
      }
      case POST_EVENT_SEQ_IX_DISCRIMINATOR:
         return { kind: 'postEventSeq', data: decodePostEventSeqIxData(restBytes) };
      case SETTLE_BET_IX_DISCRIMINATOR:
         if (rest.length !== 0) {
            throw new RangeError('settleBet: expected no payload');
         }
         return { kind: 'settleBet' };
      case SETTLE_PARLAY_IX_DISCRIMINATOR:
         if (rest.length === 0) return { kind: 'settleParlay' };
         if (rest.length === 1) return { kind: 'settleParlay', earlyLossLegIdx: rest[0]! };
         throw new RangeError('settleParlay: expected 0 or 1 byte payload');
      case SETTLE_FREEBET_IX_DISCRIMINATOR:
         if (rest.length !== 0) {
            throw new RangeError('settleFreebet: expected no payload');
         }
         return { kind: 'settleFreebet' };
      case SETTLE_FREEBET_PARLAY_IX_DISCRIMINATOR:
         if (rest.length === 0) return { kind: 'settleFreebetParlay' };
         if (rest.length === 1) return { kind: 'settleFreebetParlay', earlyLossLegIdx: rest[0]! };
         throw new RangeError('settleFreebetParlay: expected 0 or 1 byte payload');
      case SETTLE_BOOSTED_BET_IX_DISCRIMINATOR:
         if (rest.length !== 0) {
            throw new RangeError('settleBoostedBet: expected no payload');
         }
         return { kind: 'settleBoostedBet' };
      case SETTLE_BOOSTED_PARLAY_IX_DISCRIMINATOR:
         if (rest.length === 0) return { kind: 'settleBoostedParlay' };
         if (rest.length === 1) return { kind: 'settleBoostedParlay', earlyLossLegIdx: rest[0]! };
         throw new RangeError('settleBoostedParlay: expected 0 or 1 byte payload');
      case CREATE_NETTING_ACCOUNT_IX_DISCRIMINATOR:
         if (rest.length !== CREATE_NETTING_IX_LEN) {
            throw new RangeError(`createNettingAccount: expected ${CREATE_NETTING_IX_LEN} bytes`);
         }
         return {
            kind: 'createNettingAccount',
            data: getCreateNettingIxPayloadDecoder().decode(restBytes),
         };
      case CRANK_LIVE_NETTING_IX_DISCRIMINATOR:
         if (rest.length !== 0) {
            throw new RangeError('crankLiveNetting: expected empty payload');
         }
         return { kind: 'crankLiveNetting' };
      case SET_NETTING_ROUTE_FREEZE_IX_DISCRIMINATOR:
         if (rest.length !== NETTING_SCOPE_IX_LEN + 1 || rest[NETTING_SCOPE_IX_LEN]! > 1) {
            throw new RangeError(
               `setNettingRouteFreeze: expected ${NETTING_SCOPE_IX_LEN} bytes + 0|1`,
            );
         }
         return {
            kind: 'setNettingRouteFreeze',
            data: getNettingScopeIxPayloadDecoder().decode(restBytes.subarray(0, NETTING_SCOPE_IX_LEN)),
            frozen: rest[NETTING_SCOPE_IX_LEN] === 1,
         };
      case MIGRATE_BET_MODE0_TO_MODE1_IX_DISCRIMINATOR:
         if (rest.length !== 1) {
            throw new RangeError('migrateBetMode0ToMode1: expected 1 byte fillerIndex');
         }
         return { kind: 'migrateBetMode0ToMode1', fillerIndex: rest[0]! };
      case MIGRATE_BET_MODE1_TO_MODE0_IX_DISCRIMINATOR:
         if (rest.length !== 1) {
            throw new RangeError('migrateBetMode1ToMode0: expected 1 byte fillerIndex');
         }
         return { kind: 'migrateBetMode1ToMode0', fillerIndex: rest[0]! };
      case MIGRATE_PARLAY_MODE0_TO_MODE1_IX_DISCRIMINATOR:
         if (rest.length !== 0) {
            throw new RangeError('migrateParlayMode0ToMode1: expected empty payload');
         }
         return { kind: 'migrateParlayMode0ToMode1' };
      case MIGRATE_PARLAY_MODE1_TO_MODE0_IX_DISCRIMINATOR:
         if (rest.length !== 0) {
            throw new RangeError('migrateParlayMode1ToMode0: expected empty payload');
         }
         return { kind: 'migrateParlayMode1ToMode0' };
      case CLOSE_NETTING_ACCOUNT_IX_DISCRIMINATOR:
         if (rest.length !== NETTING_SCOPE_IX_LEN) {
            throw new RangeError(`closeNettingAccount: expected ${NETTING_SCOPE_IX_LEN} bytes`);
         }
         return {
            kind: 'closeNettingAccount',
            data: getNettingScopeIxPayloadDecoder().decode(restBytes),
         };
      case SET_NETTING_OPERATOR_APPROVED_IX_DISCRIMINATOR:
         if (rest.length !== ADDRESS_LEN + 1 || rest[ADDRESS_LEN]! > 1) {
            throw new RangeError('setNettingOperatorApproved: expected 32-byte address + 0|1');
         }
         return {
            kind: 'setNettingOperatorApproved',
            operator: getAddressDecoder().decode(restBytes.subarray(0, ADDRESS_LEN)),
            approved: rest[ADDRESS_LEN] === 1,
         };
      case SET_VAULT_PORTFOLIO_MODE_IX_DISCRIMINATOR:
         if (rest.length !== 1 || (rest[0] !== 0 && rest[0] !== 1 && rest[0] !== 2)) {
            throw new RangeError('setVaultPortfolioMode: expected 1 byte (0, 1, or 2)');
         }
         return { kind: 'setVaultPortfolioMode', portfolioMode: rest[0] as 0 | 1 | 2 };
      case GROW_MODE1_LOG_BUF_IX_DISCRIMINATOR:
         if (rest.length !== 4) {
            throw new RangeError('growMode1LogBuf: expected 4 bytes');
         }
         return {
            kind: 'growMode1LogBuf',
            addBytes: new DataView(rest.buffer, rest.byteOffset, rest.byteLength).getUint32(0, true),
         };
      case GROW_ACTIVE_BOOK_IX_DISCRIMINATOR:
         if (rest.length !== GROW_ACTIVE_BOOK_IX_LEN) {
            throw new RangeError(`growActiveBook: expected ${GROW_ACTIVE_BOOK_IX_LEN} bytes`);
         }
         return {
            kind: 'growActiveBook',
            data: getGrowActiveBookIxDataDecoder().decode(restBytes),
         };
      case COMPACT_ACTIVE_BOOK_IX_DISCRIMINATOR: {
         if (rest.length === 0) return { kind: 'compactActiveBook' };
         if (rest.length === 6) {
            const dv = new DataView(restBytes.buffer, restBytes.byteOffset, restBytes.byteLength);
            return {
               kind: 'compactActiveBook',
               maxRows: dv.getUint16(0, true),
               maxLegs: dv.getUint32(2, true),
            };
         }
         throw new RangeError('compactActiveBook: expected 0 or 6 bytes');
      }
      case CLOSE_ACTIVE_BOOK_IX_DISCRIMINATOR:
         if (rest.length !== 0) throw new RangeError('closeActiveBook: expected no payload');
         return { kind: 'closeActiveBook' };
      case SNAPSHOT_PORTFOLIO_IX_DISCRIMINATOR:
         if (rest.length !== 0) throw new RangeError('snapshotPortfolio: expected no payload');
         return { kind: 'snapshotPortfolio' };
      case APPLY_LOG_DELTA_IX_DISCRIMINATOR:
         return { kind: 'applyLogDelta', ops: decodeApplyLogDeltaIxData(restBytes) };
      case START_PROOF_SESSION_IX_DISCRIMINATOR:
         if (rest.length !== 0) throw new RangeError('startProofSession: expected no payload');
         return { kind: 'startProofSession' };
      case START_ISLAND_IX_DISCRIMINATOR:
         return { kind: 'startIsland', data: decodeStartIslandIxData(restBytes) };
      case STEP_VERIFY_TREE_IX_DISCRIMINATOR:
         return { kind: 'stepVerifyTree', ops: decodeStepVerifyTreeIxData(restBytes) };
      case FINALIZE_PROOF_SESSION_IX_DISCRIMINATOR: {
         if (rest.length === 0) return { kind: 'finalizeProofSession' };
         if (rest.length === 2) {
            const dv = new DataView(restBytes.buffer, restBytes.byteOffset, restBytes.byteLength);
            return { kind: 'finalizeProofSession', maxRows: dv.getUint16(0, true) };
         }
         throw new RangeError('finalizeProofSession: expected 0 or 2 bytes');
      }
      case ABORT_PROOF_SESSION_IX_DISCRIMINATOR:
         if (rest.length !== 0) throw new RangeError('abortProofSession: expected no payload');
         return { kind: 'abortProofSession' };
      case STAGE_LOG_DELTA_IX_DISCRIMINATOR:
         return { kind: 'stageLogDelta', ops: decodeApplyLogDeltaIxData(restBytes) };
      case COMMIT_STAGED_DELTAS_IX_DISCRIMINATOR: {
         if (rest.length === 0) return { kind: 'commitStagedDeltas' };
         if (rest.length === 2) {
            const dv = new DataView(restBytes.buffer, restBytes.byteOffset, restBytes.byteLength);
            return { kind: 'commitStagedDeltas', maxOps: dv.getUint16(0, true) };
         }
         throw new RangeError('commitStagedDeltas: expected 0 or 2 bytes');
      }
      case ABORT_DELTA_STAGE_IX_DISCRIMINATOR:
         if (rest.length !== 0) throw new RangeError('abortDeltaStage: expected no payload');
         return { kind: 'abortDeltaStage' };
      case GROW_PROOF_SESSION_IX_DISCRIMINATOR:
         if (rest.length !== 4) {
            throw new RangeError('growProofSession: expected 4 bytes');
         }
         return { kind: 'growProofSession', addBytes: getU32Decoder().decode(restBytes) };
      case CLOSE_PROOF_SESSION_IX_DISCRIMINATOR:
         if (rest.length !== 0) throw new RangeError('closeProofSession: expected no payload');
         return { kind: 'closeProofSession' };
      case EMIT_MODE1_LOG_IX_DISCRIMINATOR:
         return { kind: 'emitMode1Log', payload: new Uint8Array(rest) };
      case CARRY_CLEAN_ISLANDS_IX_DISCRIMINATOR:
         return { kind: 'carryCleanIslands', data: decodeCarryCleanIslandsIxData(restBytes) };
      case CACHE_LAST_ISLAND_IX_DISCRIMINATOR: {
         if (rest.length === 0) return { kind: 'cacheLastIsland' };
         if (rest.length === 2) {
            const dv = new DataView(restBytes.buffer, restBytes.byteOffset, restBytes.byteLength);
            return { kind: 'cacheLastIsland', slot: dv.getUint16(0, true) };
         }
         throw new RangeError('cacheLastIsland: expected 0 or 2 bytes');
      }
      case SET_MM_BLACKLIST_IX_DISCRIMINATOR:
         if (rest.length !== 1 || rest[0]! > 1) {
            throw new RangeError('setMmBlacklist: expected 1 byte (0 or 1)');
         }
         return { kind: 'setMmBlacklist', blacklisted: rest[0] === 1 };
      case WITHDRAW_FROM_LIABILITY_ACCOUNT_IX_DISCRIMINATOR:
         if (rest.length !== 8) {
            throw new RangeError('withdrawFromLiabilityAccount: expected 8 bytes');
         }
         return { kind: 'withdrawFromLiabilityAccount', amount: getU64Decoder().decode(restBytes) };
      case MESSAGE_IX_DISCRIMINATOR:
         return { kind: 'message', message: decodeMessageIxData(restBytes) };
      case WRITE_ARBITRARY_DATA_IX_DISCRIMINATOR:
         if (rest.length === 0) {
            throw new RangeError('writeArbitraryData: expected at least one payload byte');
         }
         return { kind: 'writeArbitraryData', data: new Uint8Array(rest) };
      case FORCE_CLOSE_PDA_IX_DISCRIMINATOR:
         if (rest.length !== 0) {
            throw new RangeError('forceClosePda: expected no payload');
         }
         return { kind: 'forceClosePda' };
      case INIT_MM_MINT_VAULT_IX_DISCRIMINATOR:
         if (rest.length !== 0) {
            throw new RangeError('initMmMintVault: expected no payload');
         }
         return { kind: 'initMmMintVault' };
      case CLOSE_MM_MINT_VAULT_IX_DISCRIMINATOR:
         if (rest.length !== 0) {
            throw new RangeError('closeMmMintVault: expected no payload');
         }
         return { kind: 'closeMmMintVault' };
      case CREATE_PROMO_ISSUER_ATA_IX_DISCRIMINATOR:
         if (rest.length !== 0) {
            throw new RangeError('createPromoIssuerAta: expected no payload');
         }
         return { kind: 'createPromoIssuerAta' };
      case CLOSE_PROMO_ISSUER_ATA_IX_DISCRIMINATOR:
         if (rest.length !== 0) {
            throw new RangeError('closePromoIssuerAta: expected no payload');
         }
         return { kind: 'closePromoIssuerAta' };
      default:
         throw new RangeError(`unknown instruction discriminator: ${disc}`);
   }
}

/**
 * **`init_program`** — one-time setup of aggregator config PDA and MM list PDA (rent paid by admin).
 *
 * **Rust:** `aggregator::instructions::init_program::process` (`INIT_PROGRAM_IX_DISCRIMINATOR` = 0). No payload after router discriminator.
 *
 * @param admin - **TS:** `Address` — writable signer, becomes config admin. **Rust:** `authority` (`AccountView`, writable signer).
 * @returns **`Promise<Instruction>`** — `programAddress` = {@link AGGREGATOR_PROGRAM_ID}; accounts: admin, config PDA, MM list PDA, rent sysvar, system program.
 */
