import {
   getAddressEncoder,
   getProgramDerivedAddress,
   type ProgramDerivedAddressBump,
   type Address,
} from '@solana/kit';

import {
   ACTIVE_BOOK_LEGS_SEED,
   ACTIVE_BOOK_ROWS_SEED,
   BET_ACCOUNT_SEED,
   BOOST_ACCOUNT_SEED,
   CASHOUT_ACCOUNT_SEED,
   CASHOUT_ESCROW_SEED,
   CASHOUT_PARLAY_ACCOUNT_SEED,
   CONFIG_PDA_SEED,
   DELTA_STAGE_SEED,
   EVENT_RESULT_SEED,
   EVENT_SEQ_SEED,
   EVENT_STATE_SEED,
   FREEBET_ACCOUNT_SEED,
   MARKET_RESULT_SEED,
   MM_ACCOUNT_CONFIG_SEED,
   MM_ENCUMBRANCE_PDA_SEED,
   MM_INFO_SEED,
   MM_LIST_PDA_SEED,
   MM_MARKET_DATA_PDA_SEED,
   NETTING_PDA_SEED,
   PARLAY_BET_ACCOUNT_SEED,
   PROMO_ISSUER_SEED,
   PROOF_SESSION_SEED,
   SPL_ASSOCIATED_TOKEN_PROGRAM_ID,
   SPL_TOKEN_PROGRAM_ID,
} from '../constants';
import { resolveAggregatorProgramId, type NetworkOrProgramId } from '../network';
import { BetResult, type EventId, type MarketId } from '../types';
import {
   encodeBetIdLe,
   encodeEventIdWire,
   encodeFreebetIdLe,
   marketIdPdaSeeds,
} from './encoding';
import { marketUsesEventResult } from './sports';

const addressEncoder = getAddressEncoder();

/**
 * Derives the aggregator **config PDA** address (`["config"]` seed under {@link AGGREGATOR_PROGRAM_ID}).
 *
 * **Rust:** `verify_config_pda` / `CONFIG_PDA_SEED` with program id `aggregator::ID`.
 *
 * @returns **`Promise<readonly [Address, ProgramDerivedAddressBump]>`** — config PDA address and bump.
 */
export async function getConfigPda(
   networkOrProgramId?: NetworkOrProgramId,
): Promise<readonly [Address, ProgramDerivedAddressBump]> {
   return await getProgramDerivedAddress({
      programAddress: resolveAggregatorProgramId(networkOrProgramId),
      seeds: [CONFIG_PDA_SEED],
   });
}

/**
 * Derives the aggregator **MM list PDA** (`["mm_list"]` under {@link AGGREGATOR_PROGRAM_ID}).
 *
 * **Rust:** `MM_LIST_PDA_SEED` / `verify_mm_list_pda` against fixed layout header + MM pubkeys.
 *
 * @returns **`Promise<readonly [Address, ProgramDerivedAddressBump]>`** — MM list PDA address and bump.
 */
export async function getMmListPda(
   networkOrProgramId?: NetworkOrProgramId,
): Promise<readonly [Address, ProgramDerivedAddressBump]> {
   return await getProgramDerivedAddress({
      programAddress: resolveAggregatorProgramId(networkOrProgramId),
      seeds: [MM_LIST_PDA_SEED],
   });
}

/**
 * Derives a market-maker **`["config"]` PDA** on the **MM program** (MM admin authority lives in this account).
 *
 * **Rust:** `MM_ACCOUNT_CONFIG_SEED` with `program_id = mm_program_id` (`verify_mm_config_pda`).
 *
 * @param mmProgramId - **TS:** `Address` — MM program pubkey. **Rust:** `Pubkey` of the SPAMM MM program.
 * @returns **`Promise<readonly [Address, ProgramDerivedAddressBump]>`** — MM config PDA address and bump. **Note:** different program id from aggregator; seed string collides in name only (`"config"` on MM vs aggregator).
 */
export async function getMmConfigPda(mmProgramId: Address): Promise<readonly [Address, ProgramDerivedAddressBump]> {
   return await getProgramDerivedAddress({
      programAddress: mmProgramId,
      seeds: [MM_ACCOUNT_CONFIG_SEED],
   });
}

/**
 * Derives the **per-MM per-mint encumbrance PDA** (`["encumbrance", mm_program, mint]`).
 */
export async function getMmEncumbrancePda(
   mmProgramId: Address,
   mint: Address,
   networkOrProgramId?: NetworkOrProgramId,
): Promise<readonly [Address, ProgramDerivedAddressBump]> {
   return await getProgramDerivedAddress({
      programAddress: resolveAggregatorProgramId(networkOrProgramId),
      seeds: [
         MM_ENCUMBRANCE_PDA_SEED,
         addressEncoder.encode(mmProgramId),
         addressEncoder.encode(mint),
      ],
   });
}

/**
 * Derives the **netting PDA** (`["netting", mm_program, event_id, period, operator, mint]`).
 */
export async function getNettingPda(
   mmProgramId: Address,
   eventId: EventId,
   period: number,
   operator: Address,
   mint: Address,
   networkOrProgramId?: NetworkOrProgramId,
): Promise<readonly [Address, ProgramDerivedAddressBump]> {
   return await getProgramDerivedAddress({
      programAddress: resolveAggregatorProgramId(networkOrProgramId),
      seeds: [
         NETTING_PDA_SEED,
         addressEncoder.encode(mmProgramId),
         encodeEventIdWire(eventId),
         new Uint8Array([period]),
         addressEncoder.encode(operator),
         addressEncoder.encode(mint),
      ],
   });
}

/** Derives `EventResultPda` (`["event_result", operator, event_id_wire, period]`). */
export async function getEventResultPda(
   operator: Address,
   eventId: EventId,
   period: number,
   networkOrProgramId?: NetworkOrProgramId,
): Promise<readonly [Address, ProgramDerivedAddressBump]> {
   return await getProgramDerivedAddress({
      programAddress: resolveAggregatorProgramId(networkOrProgramId),
      seeds: [
         EVENT_RESULT_SEED,
         addressEncoder.encode(operator),
         encodeEventIdWire(eventId),
         new Uint8Array([period]),
      ],
   });
}

/** Derives `EventSeqPda` (`["event_seq", operator, event_id_wire]`). */
export async function getEventSeqPda(
   operator: Address,
   eventId: EventId,
   networkOrProgramId?: NetworkOrProgramId,
): Promise<readonly [Address, ProgramDerivedAddressBump]> {
   return await getProgramDerivedAddress({
      programAddress: resolveAggregatorProgramId(networkOrProgramId),
      seeds: [
         EVENT_SEQ_SEED,
         addressEncoder.encode(operator),
         encodeEventIdWire(eventId),
      ],
   });
}

/** Derives deduped `EventSeqPda`s in leg order for live non-`RolledBack` parlay legs. */
export async function getParlayLiveEventSeqPdas(
   legs: readonly {
      marketId: MarketId;
      result: BetResult;
      eventStateSequence?: number;
      origEventStateSequence?: number;
   }[],
   earlyLossLegIdx?: number,
   networkOrProgramId?: NetworkOrProgramId,
): Promise<Address[]> {
   const targetLegs = earlyLossLegIdx !== undefined ? [legs[earlyLossLegIdx]!] : legs;
   const seen = new Set<string>();
   const out: Address[] = [];
   for (const leg of targetLegs) {
      const seq = leg.eventStateSequence ?? leg.origEventStateSequence ?? 0;
      if (seq < 2 || leg.result === BetResult.RolledBack) continue;
      const key = `${leg.marketId.operator}:${leg.marketId.eventId.sport}:${leg.marketId.eventId.league}:${leg.marketId.eventId.event}`;
      if (seen.has(key)) continue;
      seen.add(key);
      const [pda] = await getEventSeqPda(
         leg.marketId.operator,
         leg.marketId.eventId,
         networkOrProgramId,
      );
      out.push(pda);
   }
   return out;
}

/** Derives `MarketResultPda` (`["market_result", operator, event_id_wire, player_le, mkt_le, period]`). */
export async function getMarketResultPda(
   operator: Address,
   eventId: EventId,
   player: bigint,
   mkt: number,
   period: number,
   networkOrProgramId?: NetworkOrProgramId,
): Promise<readonly [Address, ProgramDerivedAddressBump]> {
   const mktLe = new Uint8Array(2);
   new DataView(mktLe.buffer).setUint16(0, mkt, true);
   return await getProgramDerivedAddress({
      programAddress: resolveAggregatorProgramId(networkOrProgramId),
      seeds: [
         MARKET_RESULT_SEED,
         addressEncoder.encode(operator),
         encodeEventIdWire(eventId),
         encodeBetIdLe(player),
         mktLe,
         new Uint8Array([period]),
      ],
   });
}

/** Derives whichever Result PDA (`EventResultPda` or `MarketResultPda`) governs `marketId`. */
export async function getResultPdaForMarket(
   marketId: MarketId,
   networkOrProgramId?: NetworkOrProgramId,
): Promise<readonly [Address, ProgramDerivedAddressBump]> {
   if (marketUsesEventResult(marketId)) {
      return await getEventResultPda(
         marketId.operator,
         marketId.eventId,
         marketId.period,
         networkOrProgramId,
      );
   }
   return await getMarketResultPda(
      marketId.operator,
      marketId.eventId,
      marketId.player,
      marketId.mkt,
      marketId.period,
      networkOrProgramId,
   );
}

/** Derives Mode 1 `ActiveBookRowsPda` (`["active_book_rows", mm_program, mint]`). */
export async function getActiveBookRowsPda(
   mmProgramId: Address,
   mint: Address,
   networkOrProgramId?: NetworkOrProgramId,
): Promise<readonly [Address, ProgramDerivedAddressBump]> {
   return await getProgramDerivedAddress({
      programAddress: resolveAggregatorProgramId(networkOrProgramId),
      seeds: [
         ACTIVE_BOOK_ROWS_SEED,
         addressEncoder.encode(mmProgramId),
         addressEncoder.encode(mint),
      ],
   });
}

/** Derives Mode 1 `ActiveBookLegsPda` (`["active_book_legs", mm_program, mint]`). */
export async function getActiveBookLegsPda(
   mmProgramId: Address,
   mint: Address,
   networkOrProgramId?: NetworkOrProgramId,
): Promise<readonly [Address, ProgramDerivedAddressBump]> {
   return await getProgramDerivedAddress({
      programAddress: resolveAggregatorProgramId(networkOrProgramId),
      seeds: [
         ACTIVE_BOOK_LEGS_SEED,
         addressEncoder.encode(mmProgramId),
         addressEncoder.encode(mint),
      ],
   });
}

/** Derives Mode 1 `ProofSessionPda` (`["proof_session", mm_program, mint]`). */
export async function getProofSessionPda(
   mmProgramId: Address,
   mint: Address,
   networkOrProgramId?: NetworkOrProgramId,
): Promise<readonly [Address, ProgramDerivedAddressBump]> {
   return await getProgramDerivedAddress({
      programAddress: resolveAggregatorProgramId(networkOrProgramId),
      seeds: [
         PROOF_SESSION_SEED,
         addressEncoder.encode(mmProgramId),
         addressEncoder.encode(mint),
      ],
   });
}

/** Derives Mode 1 `DeltaStagePda` (`["delta_stage", mm_program, mint]`). */
export async function getDeltaStagePda(
   mmProgramId: Address,
   mint: Address,
   networkOrProgramId?: NetworkOrProgramId,
): Promise<readonly [Address, ProgramDerivedAddressBump]> {
   return await getProgramDerivedAddress({
      programAddress: resolveAggregatorProgramId(networkOrProgramId),
      seeds: [
         DELTA_STAGE_SEED,
         addressEncoder.encode(mmProgramId),
         addressEncoder.encode(mint),
      ],
   });
}

/**
 * Derives the per-MM **`mm_info` PDA** (`["mm_info", mm_program]`).
 */
export async function getMmInfoPda(
   mmProgramId: Address,
   networkOrProgramId?: NetworkOrProgramId,
): Promise<readonly [Address, ProgramDerivedAddressBump]> {
   return await getProgramDerivedAddress({
      programAddress: resolveAggregatorProgramId(networkOrProgramId),
      seeds: [MM_INFO_SEED, addressEncoder.encode(mmProgramId)],
   });
}

/**
 * Derives the **event state PDA** on the **MM program** (`["event_state", event_id_wire]`).
 *
 * **Rust:** `EVENT_STATE_SEED` + `event_id.as_wire_bytes()` owned by MM program (`verify_event_state`).
 *
 * @param mmProgramId - **TS:** `Address` — MM program id. **Rust:** PDA owner program.
 * @param eventId - **TS:** {@link EventId}. **Rust:** `EventId` in seeds.
 * @returns **`Promise<readonly [Address, ProgramDerivedAddressBump]>`** — event state PDA address and bump.
 */
export async function getEventStatePda(mmProgramId: Address, eventId: EventId): Promise<readonly [Address, ProgramDerivedAddressBump]> {
   return await getProgramDerivedAddress({
      programAddress: mmProgramId,
      seeds: [EVENT_STATE_SEED, encodeEventIdWire(eventId)],
   });
}

/**
 * Derives **MM market data PDA** (`["market_data", market_id_body, operator, mint]` on the **MM program**).
 *
 * **Rust:** `MM_MARKET_DATA_PDA_SEED` + `MarketId` wire bytes from `to_zc` (`verify_mm_market_data_pda`).
 *
 * @param mmProgramId - **TS:** `Address` — MM program id. **Rust:** owner program for PDA.
 * @param marketId - **TS:** {@link MarketId}. **Rust:** `MarketId` (same bytes as {@link marketIdPdaSeeds} in TS).
 * @returns **`Promise<readonly [Address, ProgramDerivedAddressBump]>`** — MM market-data PDA address and bump.
 */
export async function getMmMarketDataPda(mmProgramId: Address, marketId: MarketId): Promise<readonly [Address, ProgramDerivedAddressBump]> {
   const [body, operator, mint] = marketIdPdaSeeds(marketId);
   return await getProgramDerivedAddress({
      programAddress: mmProgramId,
      seeds: [MM_MARKET_DATA_PDA_SEED, body, operator, mint],
   });
}

/**
 * Derives the **user bet PDA** on the **aggregator** (`["bet", user, bet_id_le]`).
 *
 * **Rust:** `BET_ACCOUNT_SEED` + user pubkey + `bet_id.to_le_bytes()` under aggregator program id.
 *
 * @param user - **TS:** `Address` — bet owner. **Rust:** user `Pubkey` in seeds.
 * @param betId - **TS:** `bigint` — unique bet id per user. **Rust:** `u64` LE in seeds.
 * @returns **`Promise<readonly [Address, ProgramDerivedAddressBump]>`** — bet PDA address and bump.
 */
export async function getBetPda(
   user: Address,
   betId: bigint,
   networkOrProgramId?: NetworkOrProgramId,
): Promise<readonly [Address, ProgramDerivedAddressBump]> {
   return await getProgramDerivedAddress({
      programAddress: resolveAggregatorProgramId(networkOrProgramId),
      seeds: [BET_ACCOUNT_SEED, addressEncoder.encode(user), encodeBetIdLe(betId)],
   });
}

/**
 * Derives the **parlay bet PDA** on the **aggregator** (`["parlay", user, bet_id_le]`).
 *
 * **Rust:** `PARLAY_BET_ACCOUNT_SEED` + user pubkey + `bet_id.to_le_bytes()` under aggregator program id (`fill_parlay`).
 */
export async function getParlayBetPda(
   user: Address,
   betId: bigint,
   networkOrProgramId?: NetworkOrProgramId,
): Promise<readonly [Address, ProgramDerivedAddressBump]> {
   return await getProgramDerivedAddress({
      programAddress: resolveAggregatorProgramId(networkOrProgramId),
      seeds: [PARLAY_BET_ACCOUNT_SEED, addressEncoder.encode(user), encodeBetIdLe(betId)],
   });
}

/**
 * Derives the **cashout escrow PDA** (`["cashout_escrow", user, orig_bet_id_le, is_parlay_u8]`).
 */
export async function getCashoutEscrowPda(
   user: Address,
   origBetId: bigint,
   isParlay: boolean,
   networkOrProgramId?: NetworkOrProgramId,
): Promise<readonly [Address, ProgramDerivedAddressBump]> {
   return await getProgramDerivedAddress({
      programAddress: resolveAggregatorProgramId(networkOrProgramId),
      seeds: [
         CASHOUT_ESCROW_SEED,
         addressEncoder.encode(user),
         encodeBetIdLe(origBetId),
         new Uint8Array([isParlay ? 1 : 0]),
      ],
   });
}

/**
 * Derives the **single-bet cashout ticket PDA** (`["cashout", filling_mm, cashout_id_le]`).
 */
export async function getCashoutPda(
   fillingMm: Address,
   cashoutId: bigint,
   networkOrProgramId?: NetworkOrProgramId,
): Promise<readonly [Address, ProgramDerivedAddressBump]> {
   return await getProgramDerivedAddress({
      programAddress: resolveAggregatorProgramId(networkOrProgramId),
      seeds: [CASHOUT_ACCOUNT_SEED, addressEncoder.encode(fillingMm), encodeBetIdLe(cashoutId)],
   });
}

/**
 * Derives the **parlay cashout ticket PDA** (`["cashout_parlay", filling_mm, cashout_id_le]`).
 */
export async function getCashoutParlayPda(
   fillingMm: Address,
   cashoutId: bigint,
   networkOrProgramId?: NetworkOrProgramId,
): Promise<readonly [Address, ProgramDerivedAddressBump]> {
   return await getProgramDerivedAddress({
      programAddress: resolveAggregatorProgramId(networkOrProgramId),
      seeds: [
         CASHOUT_PARLAY_ACCOUNT_SEED,
         addressEncoder.encode(fillingMm),
         encodeBetIdLe(cashoutId),
      ],
   });
}

/**
 * Derives the **promo issuer PDA** (`["promo_issuer", auth]`).
 */
export async function getFreebetIssuerPda(
   auth: Address,
   networkOrProgramId?: NetworkOrProgramId,
): Promise<readonly [Address, ProgramDerivedAddressBump]> {
   return await getProgramDerivedAddress({
      programAddress: resolveAggregatorProgramId(networkOrProgramId),
      seeds: [PROMO_ISSUER_SEED, addressEncoder.encode(auth)],
   });
}

/**
 * Derives the **freebet PDA** (`["freebet", auth, mint, freebet_id_le]`).
 */
export async function getFreebetPda(
   auth: Address,
   mint: Address,
   freebetId: number,
   networkOrProgramId?: NetworkOrProgramId,
): Promise<readonly [Address, ProgramDerivedAddressBump]> {
   return await getProgramDerivedAddress({
      programAddress: resolveAggregatorProgramId(networkOrProgramId),
      seeds: [
         FREEBET_ACCOUNT_SEED,
         addressEncoder.encode(auth),
         addressEncoder.encode(mint),
         encodeFreebetIdLe(freebetId),
      ],
   });
}

/** Derives the **boost PDA** (`["boost", auth, mint, boost_id_le]`). */
export async function getBoostPda(
   auth: Address,
   mint: Address,
   boostId: number,
   networkOrProgramId?: NetworkOrProgramId,
): Promise<readonly [Address, ProgramDerivedAddressBump]> {
   return await getProgramDerivedAddress({
      programAddress: resolveAggregatorProgramId(networkOrProgramId),
      seeds: [
         BOOST_ACCOUNT_SEED,
         addressEncoder.encode(auth),
         addressEncoder.encode(mint),
         encodeFreebetIdLe(boostId),
      ],
   });
}

/**
 * Derives the **associated token account (ATA)** address for `owner` + `mint` (classic SPL layout).
 *
 * **Rust:** Same as `spl_associated_token_account::get_associated_token_address` / `pinocchio_associated_token_account` seeds: `[owner, token_program_id, mint]` under the ATA program id.
 *
 * @param owner - **TS:** `Address` — ATA owner (often a PDA or user wallet). **Rust:** `Pubkey` first seed.
 * @param mint - **TS:** `Address` — SPL mint. **Rust:** mint `Pubkey`.
 * @param tokenProgram - **TS:** `Address` — Token program (default {@link SPL_TOKEN_PROGRAM_ID}).
 * @param associatedTokenProgram - **TS:** `Address` — ATA program (default {@link SPL_ASSOCIATED_TOKEN_PROGRAM_ID}).
 * @returns **`Promise<Address>`** — ATA address (unchecked existence).
 */
export async function getAta(
   owner: Address,
   mint: Address,
   tokenProgram: Address = SPL_TOKEN_PROGRAM_ID,
   associatedTokenProgram: Address = SPL_ASSOCIATED_TOKEN_PROGRAM_ID,
): Promise<Address> {
   const [ata] = await getProgramDerivedAddress({
      programAddress: associatedTokenProgram,
      seeds: [
         addressEncoder.encode(owner),
         addressEncoder.encode(tokenProgram),
         addressEncoder.encode(mint),
      ],
   });
   return ata;
}
