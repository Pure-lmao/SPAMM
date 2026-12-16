import {
   type Address,
   type Instruction
} from '@solana/kit';
import {
   SPL_ASSOCIATED_TOKEN_PROGRAM_ID,
   SPL_TOKEN_PROGRAM_ID,
   SYSVAR_RENT_ID,
   SYSTEM_PROGRAM_ID,
   CLOCK_ID,
} from '../constants.js';
import { getAggregatorProgramId } from '../network.js';
import {
   encodeMessageIxData,
} from '../codex/index.js';
import {
   getActiveBookRowsPda,
   getAta,
   getConfigPda,
   getMmConfigPda,
   getMmEncumbrancePda,
   getMmListPda,
   getMmInfoPda,
} from '../helpers/index.js';
import {
   validateChangeConfigStatus,
   validateLiveCashoutDelay,
   validateLiveRollbackBucketSecs,
   validatePositiveU64,
} from '../validate.js';

import {
   encodeAggregatorInstructionData,
   ro,
   rs,
   rw,
   ws,
} from './shared.js';


export async function getInitProgramIx(
   admin: Address,
): Promise<Instruction> {
   const [configPda] = await getConfigPda();
   const [mmListPda] = await getMmListPda();
   return {
      programAddress: getAggregatorProgramId(),
      accounts: [ws(admin), rw(configPda), rw(mmListPda), ro(SYSVAR_RENT_ID), ro(SYSTEM_PROGRAM_ID)],
      data: encodeAggregatorInstructionData({ kind: 'initProgram' }),
   };
}

/**
 * **`change_config_status`** — set aggregator pause flag (`0` paused, `1` live).
 *
 * @param admin - config authority signer
 * @param status - `0 | 1`
 */
export async function getChangeConfigStatusIx(
   admin: Address,
   status: 0 | 1,
): Promise<Instruction> {
   validateChangeConfigStatus(status);
   const [configPda] = await getConfigPda();
   return {
      programAddress: getAggregatorProgramId(),
      accounts: [rs(admin), rw(configPda), ro(SYSTEM_PROGRAM_ID)],
      data: encodeAggregatorInstructionData({ kind: 'changeConfigStatus', status }),
   };
}

/**
 * **`set_live_cashout_delay`** — update `live_cashout_delay` (seconds) on the aggregator config PDA.
 *
 * @param admin - config authority signer
 * @param liveCashoutDelay - delay in unix seconds (`0 <= delay <= MAX_LIVE_CASHOUT_DELAY`)
 */
export async function getSetLiveCashoutDelayIx(
   admin: Address,
   liveCashoutDelay: number,
): Promise<Instruction> {
   validateLiveCashoutDelay(liveCashoutDelay);
   const [configPda] = await getConfigPda();
   return {
      programAddress: getAggregatorProgramId(),
      accounts: [rs(admin), rw(configPda), ro(SYSTEM_PROGRAM_ID)],
      data: encodeAggregatorInstructionData({ kind: 'setLiveCashoutDelay', liveCashoutDelay }),
   };
}

/**
 * **`set_live_rollback_bucket_secs`** — update `live_rollback_bucket_secs` (seconds) on the aggregator config PDA.
 */
export async function getSetLiveRollbackBucketSecsIx(
   admin: Address,
   liveRollbackBucketSecs: number,
): Promise<Instruction> {
   validateLiveRollbackBucketSecs(liveRollbackBucketSecs);
   const [configPda] = await getConfigPda();
   return {
      programAddress: getAggregatorProgramId(),
      accounts: [rs(admin), rw(configPda), ro(SYSTEM_PROGRAM_ID)],
      data: encodeAggregatorInstructionData({
         kind: 'setLiveRollbackBucketSecs',
         liveRollbackBucketSecs,
      }),
   };
}

/**
 * **`register_mm`** — append `mmProgram` to the aggregator MM list.
 *
 * @param mmAdmin - MM config admin (writable signer)
 * @param mmProgram - MM program id
 */
export async function getRegisterMmIx(
   mmAdmin: Address,
   mmProgram: Address,
): Promise<Instruction> {
   const [mmConfigPda] = await getMmConfigPda(mmProgram);
   const [configPda] = await getConfigPda();
   const [mmListPda] = await getMmListPda();
   const [mmInfoPda] = await getMmInfoPda(mmProgram);
   return {
      programAddress: getAggregatorProgramId(),
      accounts: [
         ws(mmAdmin),
         ro(mmProgram),
         ro(mmConfigPda),
         ro(configPda),
         rw(mmListPda),
         ro(SYSVAR_RENT_ID),
         ro(SYSTEM_PROGRAM_ID),
         rw(mmInfoPda),
      ],
      data: encodeAggregatorInstructionData({ kind: 'registerMm' }),
   };
}


/**
 * **`init_mm_mint_vault`** — open one encumbrance PDA and its liability ATA for `mint`.
 */
export async function getInitMmMintVaultIx(
   mmAdmin: Address,
   mmProgram: Address,
   mint: Address,
): Promise<Instruction> {
   const [mmConfigPda] = await getMmConfigPda(mmProgram);
   const [mmListPda] = await getMmListPda();
   const [mmEncumbrancePda] = await getMmEncumbrancePda(mmProgram, mint);
   const [mmInfoPda] = await getMmInfoPda(mmProgram);
   const mmLiabilityAta = await getAta(mmEncumbrancePda, mint, SPL_TOKEN_PROGRAM_ID, SPL_ASSOCIATED_TOKEN_PROGRAM_ID);
   const mmTokenAta = await getAta(mmConfigPda, mint, SPL_TOKEN_PROGRAM_ID, SPL_ASSOCIATED_TOKEN_PROGRAM_ID);
   return {
      programAddress: getAggregatorProgramId(),
      accounts: [
         ws(mmAdmin),
         ro(mmProgram),
         ro(mmConfigPda),
         ro(mmListPda),
         rw(mmEncumbrancePda),
         rw(mmLiabilityAta),
         ro(mmTokenAta),
         ro(mint),
         ro(SPL_TOKEN_PROGRAM_ID),
         ro(SPL_ASSOCIATED_TOKEN_PROGRAM_ID),
         ro(SYSVAR_RENT_ID),
         ro(SYSTEM_PROGRAM_ID),
         rw(mmInfoPda),
      ],
      data: encodeAggregatorInstructionData({ kind: 'initMmMintVault' }),
   };
}

/**
 * **`close_mm_mint_vault`** — close one mint vault (encumbrance + liability ATA).
 *
 * Leftover tokens go to the MM config ATA; rent/dust to `mmAdmin`.
 * `authority` is the MM admin or aggregator config authority.
 */
export async function getCloseMmMintVaultIx(
   authority: Address,
   mmAdmin: Address,
   mmProgram: Address,
   mint: Address,
): Promise<Instruction> {
   const [mmConfigPda] = await getMmConfigPda(mmProgram);
   const [configPda] = await getConfigPda();
   const [mmEncumbrancePda] = await getMmEncumbrancePda(mmProgram, mint);
   const [mmInfoPda] = await getMmInfoPda(mmProgram);
   const mmLiabilityAta = await getAta(mmEncumbrancePda, mint, SPL_TOKEN_PROGRAM_ID, SPL_ASSOCIATED_TOKEN_PROGRAM_ID);
   const mmTokenAta = await getAta(mmConfigPda, mint, SPL_TOKEN_PROGRAM_ID, SPL_ASSOCIATED_TOKEN_PROGRAM_ID);
   return {
      programAddress: getAggregatorProgramId(),
      accounts: [
         ws(authority),
         rw(mmAdmin),
         ro(mmProgram),
         ro(mmConfigPda),
         ro(configPda),
         rw(mmEncumbrancePda),
         rw(mmLiabilityAta),
         rw(mmTokenAta),
         ro(mint),
         ro(SPL_TOKEN_PROGRAM_ID),
         ro(SPL_ASSOCIATED_TOKEN_PROGRAM_ID),
         ro(SYSTEM_PROGRAM_ID),
         rw(mmInfoPda),
      ],
      data: encodeAggregatorInstructionData({ kind: 'closeMmMintVault' }),
   };
}

/**
 * **`deregister_mm`** — remove the MM from `mm_list_pda` and close its `mm_info_pda`
 * (mint vaults must be closed first via {@link getCloseMmMintVaultIx}).
 */
export async function getDeregisterMmIx(
   aggregatorAdmin: Address,
   mmAdmin: Address,
   mmProgram: Address,
   signer: 'aggregator' | 'mm' = 'aggregator',
): Promise<Instruction> {
   const [mmConfigPda] = await getMmConfigPda(mmProgram);
   const [configPda] = await getConfigPda();
   const [mmListPda] = await getMmListPda();
   const [mmInfoPda] = await getMmInfoPda(mmProgram);
   return {
      programAddress: getAggregatorProgramId(),
      accounts: [
         signer === 'aggregator' ? ws(aggregatorAdmin) : rw(aggregatorAdmin),
         signer === 'mm' ? ws(mmAdmin) : rw(mmAdmin),
         ro(mmProgram),
         ro(mmConfigPda),
         ro(configPda),
         rw(mmListPda),
         ro(SYSVAR_RENT_ID),
         ro(SYSTEM_PROGRAM_ID),
         rw(mmInfoPda),
         ro(CLOCK_ID),
      ],
      data: encodeAggregatorInstructionData({ kind: 'deregisterMm' }),
   };
}

/**
 * **`init_freebet_issuer`** — create the promo issuer PDA only (auth pays rent).
 *
 * **Rust:** `promo_issuer::process_init` (`INIT_FREEBET_ISSUER_IX_DISCRIMINATOR` = 160). No payload.
 * Open a per-mint ATA with {@link getCreatePromoIssuerAtaIx}.
 */

export async function getSetNettingOperatorApprovedIx(
   authority: Address,
   operator: Address,
   approved: boolean,
): Promise<Instruction> {
   const [configPda] = await getConfigPda();
   return {
      programAddress: getAggregatorProgramId(),
      accounts: [rs(authority), rw(configPda)],
      data: encodeAggregatorInstructionData({
         kind: 'setNettingOperatorApproved',
         operator,
         approved,
      }),
   };
}

/**
 * **`set_vault_portfolio_mode`** — switch an empty `(mm, mint)` vault between Mode 0 (`0`) and Mode 1 (`1`).
 */
export async function getSetVaultPortfolioModeIx(
   mmAdmin: Address,
   mmProgram: Address,
   mint: Address,
   portfolioMode: 0 | 1,
): Promise<Instruction> {
   const [mmConfigPda] = await getMmConfigPda(mmProgram);
   const [configPda] = await getConfigPda();
   const [mmEncumbrancePda] = await getMmEncumbrancePda(mmProgram, mint);
   const [activeBookRowsPda] = await getActiveBookRowsPda(mmProgram, mint);
   return {
      programAddress: getAggregatorProgramId(),
      accounts: [
         rs(mmAdmin),
         ro(mmProgram),
         ro(mmConfigPda),
         ro(configPda),
         rw(mmEncumbrancePda),
         ro(mint),
         ro(activeBookRowsPda),
      ],
      data: encodeAggregatorInstructionData({ kind: 'setVaultPortfolioMode', portfolioMode }),
   };
}

/**
 * **`grow_active_book`** — lazily create and/or realloc `ActiveBookRowsPda` and `ActiveBookLegsPda`.
 */

export async function getMigrateMmEncumbranceIx(
   authority: Address,
   mmProgram: Address,
   mint: Address,
): Promise<Instruction> {
   const [mmConfigPda] = await getMmConfigPda(mmProgram);
   const [configPda] = await getConfigPda();
   const [mmEncumbrancePda] = await getMmEncumbrancePda(mmProgram, mint);
   return {
      programAddress: getAggregatorProgramId(),
      accounts: [
         ws(authority),
         ro(mmProgram),
         ro(mmConfigPda),
         ro(configPda),
         rw(mmEncumbrancePda),
         ro(mint),
         ro(SYSVAR_RENT_ID),
         ro(SYSTEM_PROGRAM_ID),
      ],
      data: encodeAggregatorInstructionData({ kind: 'migrateMmEncumbrance' }),
   };
}

/**
 * **`migrate_config_pda`** — temporary migration from 38B legacy `ConfigPda` to 1,063B layout.
 */
export async function getMigrateConfigPdaIx(
   authority: Address,
): Promise<Instruction> {
   const [configPda] = await getConfigPda();
   return {
      programAddress: getAggregatorProgramId(),
      accounts: [ws(authority), rw(configPda), ro(SYSVAR_RENT_ID), ro(SYSTEM_PROGRAM_ID)],
      data: encodeAggregatorInstructionData({ kind: 'migrateConfigPda' }),
   };
}

/**
 * **`set_mm_blacklist`** — aggregator admin sets `blacklisted` (`0` = active, `1` = blacklisted) on `mm_info_pda`.
 */
export async function getSetMmBlacklistIx(
   authority: Address,
   mmProgram: Address,
   blacklisted: boolean,
): Promise<Instruction> {
   const [configPda] = await getConfigPda();
   const [mmInfoPda] = await getMmInfoPda(mmProgram);
   return {
      programAddress: getAggregatorProgramId(),
      accounts: [
         rs(authority),
         ro(configPda),
         ro(mmProgram),
         rw(mmInfoPda),
      ],
      data: encodeAggregatorInstructionData({ kind: 'setMmBlacklist', blacklisted }),
   };
}

/**
 * **`withdraw_from_liability_account`** — MM admin pulls free liability vault balance to the MM collateral token account (subject to encumbrance accounting on-chain).
 *
 * **Rust:** `aggregator::instructions::withdraw_from_liability_account::process` (`WITHDRAW_FROM_LIABILITY_ACCOUNT_IX_DISCRIMINATOR` = 150). Data: `amount: u64` (LE) after discriminator.
 *
 * @param mmAdmin - **TS:** `Address` — MM admin signer. **Rust:** `mm_admin` (writable signer).
 * @param mmProgram - **TS:** `Address`. **Rust:** `mm_program_account`.
 * @param mint - **TS:** `Address` — SPL token mint for the liability vault. **Rust:** `mint`.
 * @param amount - **TS:** `bigint` — must fit `u64` and be > 0 where enforced. **Rust:** `u64` read from ix data.
 * @returns **`Promise<Instruction>`** — nine accounts: mm admin, mm program, mm config (readonly), encumbrance, liability ATA, MM token ATA, aggregator config, mint, token program.
 */
export async function getWithdrawFromLiabilityAccountIx(
   mmAdmin: Address,
   mmProgram: Address,
   mint: Address,
   amount: bigint,
): Promise<Instruction> {
   validatePositiveU64(amount, 'amount');
   const [mmConfigPda] = await getMmConfigPda(mmProgram);
   const [mmEncumbrancePda] = await getMmEncumbrancePda(mmProgram, mint);
   const mmLiabilityAta = await getAta(
      mmEncumbrancePda,
      mint,
      SPL_TOKEN_PROGRAM_ID,
      SPL_ASSOCIATED_TOKEN_PROGRAM_ID,
   );
   const mmTokenAta = await getAta(mmConfigPda, mint, SPL_TOKEN_PROGRAM_ID, SPL_ASSOCIATED_TOKEN_PROGRAM_ID);
   const [configPda] = await getConfigPda();
   return {
      programAddress: getAggregatorProgramId(),
      accounts: [
         ws(mmAdmin),
         ro(mmProgram),
         ro(mmConfigPda),
         rw(mmEncumbrancePda),
         rw(mmLiabilityAta),
         rw(mmTokenAta),
         ro(configPda),
         ro(mint),
         ro(SPL_TOKEN_PROGRAM_ID),
      ],
      data: encodeAggregatorInstructionData({
         kind: 'withdrawFromLiabilityAccount',
         amount,
      }),
   };
}

/**
 * **`message`** — no-op that carries an opaque byte payload so third-party indexers can read it from the transaction (no state change, no token movement).
 *
 * **Rust:** `aggregator::instructions::message::process` (`MESSAGE_IX_DISCRIMINATOR` = 220). Data: raw message bytes after discriminator (no length prefix; the program does not interpret them).
 *
 * @param marketOperator - **TS:** `Address` — signer. **Rust:** `market_operator` (signer, checked by `verify_signer`).
 * @param message - **TS:** `Uint8Array` — copied via {@link encodeMessageIxData}. **Rust:** `&[u8]` instruction data (encoding is chosen by the caller).
 * @returns **`Promise<Instruction>`** — one account: market operator (readonly signer). **Note:** message length is bounded only by the transaction size limit.
 */
export async function getMessageIx(
   marketOperator: Address,
   message: Uint8Array,
): Promise<Instruction> {
   return {
      programAddress: getAggregatorProgramId(),
      accounts: [rs(marketOperator)],
      data: encodeAggregatorInstructionData({ kind: 'message', message }),
   };
}

/**
 * **`force_close_pda`** — dev-only: admin closes an arbitrary PDA owned by the aggregator program and recovers rent.
 *
 * **Rust:** `aggregator::instructions::force_close_pda::process` (`FORCE_CLOSE_PDA_IX_DISCRIMINATOR` = 255). No instruction data after discriminator.
 *
 * @param admin - **TS:** `Address` — config admin (writable signer). **Rust:** `admin` (writable signer).
 * @param pda - **TS:** `Address` — PDA to close. **Rust:** `pda` (writable).
 * @returns four accounts: admin, config PDA, target PDA, system program
 */
export async function getForceClosePdaIx(
   admin: Address,
   pda: Address,
): Promise<Instruction> {
   const [configPda] = await getConfigPda();
   return {
      programAddress: getAggregatorProgramId(),
      accounts: [ws(admin), ro(configPda), rw(pda), ro(SYSTEM_PROGRAM_ID)],
      data: encodeAggregatorInstructionData({ kind: 'forceClosePda' }),
   };
}

export async function getWriteArbitraryDataIx(
   admin: Address,
   account: Address,
   data: Uint8Array,
): Promise<Instruction> {
   const [configPda] = await getConfigPda();
   return {
      programAddress: getAggregatorProgramId(),
      accounts: [ws(admin), ro(configPda), rw(account)],
      data: encodeAggregatorInstructionData({ kind: 'writeArbitraryData', data }),
   };
}

/** Tagged router input: wire-ish fields and addresses in one object per `kind`. */
