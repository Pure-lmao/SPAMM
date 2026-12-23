# Instruction reference

Every aggregator instruction begins with a one-byte discriminator. The program
dispatches on that byte in `aggregator/program/src/instructions/mod.rs`. Accounts are
listed in the exact order the program reads them. Flags:

- **S** = signer required
- **W** = writable
- **R** = read-only

Amounts are SPL token base units. Odds are integers scaled by `10_000` (`ODDS_SCALE`).
Unless noted, multi-byte fields are little-endian. Per-MM account groups repeat in the
order given; the fills that accept several MMs cap `N` at `MAX_NUMBER_OF_MMS = 5`.

> The historical README described a smaller instruction set and older grading flow.
> This page reflects the current dispatch table: **72 instruction discriminators**.

## Discriminator table

| Disc | Instruction | Group | Accounts | Data |
| ---: | --- | --- | --- | --- |
| `0` | `init_program` | admin | 5 fixed | none |
| `1` | `change_config_status` | admin | 3 fixed | `status: u8` |
| `2` | `register_mm` | admin | 8 fixed | none |
| `3` | `deregister_mm` | admin | 10 fixed | none |
| `4` | `init_mm_mint_vault` | admin | 13 fixed | none |
| `5` | `close_mm_mint_vault` | admin | 13 fixed | none |
| `6` | `set_mm_blacklist` | admin | 4 fixed | `blacklisted: u8` |
| `7` | `set_live_cashout_delay` | admin | 3 fixed | `delay: u32` |
| `8` | `set_live_rollback_bucket_secs` | admin | 3 fixed | `secs: u32` |
| `10` | `fill_bet` | fill | 11 + 9×N | `FillBetIxData` (118 B) |
| `11` | `fill_parlay` | fill | 11 + 7+2L | header + legs |
| `12` | `fill_rfq_bet` | fill | 11 + 9 | body + 64-B signature (202 B) |
| `13` | `fill_rfq_parlay` | fill | 11 + 7 | header + legs + signature |
| `20` | `freebet_fill_bet` | fill | 13 + 9×N | `id u32` + `FillBetIxData` |
| `21` | `freebet_fill_parlay` | fill | 13 + 7+2L | `id u32` + parlay body |
| `22` | `freebet_fill_rfq_bet` | fill | 13 + 9 | `id u32` + RFQ body + sig |
| `23` | `freebet_fill_rfq_parlay` | fill | 13 + 6 | `id u32` + RFQ body + sig |
| `30` | `boosted_fill_bet` | fill | 14 + 9×N | `id u32` + `FillBetIxData` |
| `31` | `boosted_fill_parlay` | fill | 14 + 7+2L | `id u32` + parlay body |
| `32` | `boosted_fill_rfq_bet` | fill | 14 + 9 | `id u32` + RFQ body + sig |
| `33` | `boosted_fill_rfq_parlay` | fill | 14 + 6 | `id u32` + RFQ body + sig |
| `90` | `fill_cashout` (auction) | cashout | 16 + 8×N | `FillCashoutIxData` (42 B) |
| `91` | `fill_parlay_cashout` (auction) | cashout | 16 + 6+2L | header + snapshots |
| `92` | `fill_rfq_cashout` | cashout | 16 + 8 | body + 64-B signature (126 B) |
| `93` | `fill_rfq_parlay_cashout` | cashout | 16 + 6 | header + snapshots + sig |
| `94` | `claim_cashout_escrow` | cashout | 14 fixed | none |
| `95` | `revert_cashout` | cashout | 16 fixed | none |
| `102` | `post_event_result` | grading | 6 fixed | `PostEventResultIxData` (49 B) |
| `103` | `post_market_result` | grading | 6 fixed | `PostMarketResultIxData` (56 B) |
| `104` | `rollback_bet` | grading | 4 + 3×F | see below |
| `105` | `apply_results_to_parlay` | grading | 2 + K | `leg_idx` per result |
| `106` | `close_old_result` | grading | 5 fixed | none |
| `110` | `settle_bet` | settle | 11 + 5×N | none |
| `111` | `settle_parlay` | settle | 16 fixed | none / early-loss byte |
| `112` | `settle_freebet` | settle | 14 + 5×N | none |
| `113` | `settle_freebet_parlay` | settle | 19 fixed | none / early-loss byte |
| `114` | `settle_boosted_bet` | settle | 14 + 5×N | none |
| `115` | `settle_boosted_parlay` | settle | 19 fixed | none / early-loss byte |
| `130` | `create_netting_account` | netting | 8 fixed | 77 B |
| `133` | `close_netting_account` | netting | 5 fixed | 76 B |
| `134` | `set_netting_operator_approved` | admin | 2 fixed | 33 B |
| `135` | `set_vault_portfolio_mode` | admin | 7 fixed | `mode: u8` |
| `136` | `grow_active_book` | portfolio | 11 fixed | 8 B |
| `137` | `compact_active_book` | portfolio | 9 fixed | none |
| `138` | `close_active_book` | portfolio | 10 fixed | none |
| `140` | `snapshot_portfolio` | portfolio | 8 fixed | none |
| `141` | `apply_log_delta` | portfolio | 9 fixed | packed delta ops (atomic 1-tx) |
| `142` | `start_proof_session` | portfolio | 11 fixed | none |
| `143` | `start_island` | portfolio | 9 fixed | 10 B + `u16[]` (+ opt `u16[]` weights) |
| `144` | `step_verify_tree` | portfolio | 10 fixed | packed TreeOps |
| `145` | `finalize_proof_session` | portfolio | 11 fixed | none |
| `146` | `abort_proof_session` | portfolio | 11 fixed | none |
| `147` | `stage_log_delta` | portfolio | 11 fixed | packed delta ops (multi-tx stage) |
| `148` | `commit_staged_deltas` | portfolio | 11 fixed | none or `max_ops u16` |
| `149` | `abort_delta_stage` | portfolio | 9 fixed | none |
| `150` | `withdraw_from_liability_account` | admin | 9 fixed | `amount: u64` |
| `151` | `grow_proof_session` | portfolio | 11 fixed | `add_bytes: u32` |
| `152` | `close_proof_session` | portfolio | 9 fixed | none |
| `160` | `init_promo_issuer` | promo | 4 fixed | none |
| `161` | `remove_promo_issuer` | promo | 3 fixed | none |
| `162` | `withdraw_freebet_funds` | promo | 6 fixed | `amount: u64` |
| `163` | `create_promo_issuer_ata` | promo | 7 fixed | none |
| `164` | `close_promo_issuer_ata` | promo | 6 fixed | none |
| `165` | `issue_freebet` | promo | 8 fixed | header + allow-lists |
| `166` | `revoke_freebet` | promo | 3 fixed | `freebet_id: u32` |
| `167` | `issue_boost` | promo | 8 fixed | header + allow-lists |
| `168` | `revoke_boost` | promo | 4 fixed | `boost_id: u32` |
| `200` | `get_quote_proxy` | proxy | 4 + 4×N | `FillBetIxData` |
| `201` | `get_parlay_quote_proxy` | proxy | 4 + (2+2L)×N | parlay header + legs |
| `202` | `get_market_quotes_proxy` | proxy | 4 + 4×N | `FillBetIxData` |
| `203` | `get_cashout_quote_proxy` | proxy | 5 + 4×N | `FillCashoutIxData` |
| `204` | `get_parlay_cashout_quote_proxy` | proxy | 5 + (2+2L)×N | parlay cashout body |
| `220` | `message` | admin | 1 fixed | arbitrary bytes |
| `254` | `write_arbitrary_data` | admin | 3 fixed | arbitrary bytes |
| `255` | `force_close_pda` | admin | 4 fixed | none |

`N` is the number of MM groups, `L` the number of legs, `F` the number of active
fillers on a ticket, `K` the number of result PDAs supplied to
`apply_results_to_parlay`.

## Admin and lifecycle

### `init_program` (`0`)
Accounts: `authority` (SW), `config_pda` (W), `mm_list_pda` (W), `rent_sysvar` (R),
`system_program` (R). Creates `ConfigPda` and `MmListPda`. No data.

### `change_config_status` (`1`)
Accounts: `authority` (S), `config_pda` (W), `system_program` (R placeholder). Data:
`status: u8` (`0` paused, `1` unpaused).

### `register_mm` (`2`)
Accounts: `mm_admin` (SW), `mm_program` (R), `mm_config_pda` (R), `our_config_pda` (R),
`mm_list_pda` (W), `rent_sysvar` (R), `system_program` (R), `mm_info_pda` (W).
Registration creates `MmInfo` with `blacklisted = 1`; an aggregator admin must clear the
blacklist with `set_mm_blacklist` before the MM can fill.

### `deregister_mm` (`3`)
Accounts: `aggregator_admin` (W; signer on the aggregator-authority path), `mm_admin`
(W; signer on self-deregister), `mm_program` (R), `mm_config_pda` (R),
`our_config_pda` (R), `mm_list_pda` (W), `rent_sysvar` (R), `system_program` (R),
`mm_info_pda` (W), `clock_sysvar` (R). All mint vaults must be closed first.

### `init_mm_mint_vault` (`4`)
Accounts: `mm_admin` (SW), `mm_program` (R), `mm_config_pda` (R), `mm_list_pda` (R),
`mm_encumbrance_pda` (W), `mm_liability_token_account` (W), `mm_token_account` (R),
`mint` (R), `token_program` (R), `associated_token_program` (R), `rent_sysvar` (R),
`system_program` (R), `mm_info_pda` (W).

### `close_mm_mint_vault` (`5`)
Accounts: `authority` (S), `mm_admin` (W), `mm_program` (R), `mm_config_pda` (R),
`our_config_pda` (R), `mm_encumbrance_pda` (W), `mm_liability_token_account` (W),
`mm_token_account` (W), `mint` (R), `token_program` (R),
`associated_token_program` (R), `system_program` (R), `mm_info_pda` (W).

### `set_mm_blacklist` (`6`)
Accounts: `authority` (S), `our_config_pda` (R), `mm_program` (R), `mm_info_pda` (W).
Data: `blacklisted: u8` (`0` active, `1` blacklisted).

### `set_live_cashout_delay` (`7`)
Accounts: `authority` (S), `config_pda` (W), `system_program` (R placeholder). Data:
`u32` seconds, `<= MAX_LIVE_CASHOUT_DELAY` (`3600`).

### `set_live_rollback_bucket_secs` (`8`)
Accounts: same shape as `set_live_cashout_delay`. Data: `u32` seconds,
`<= MAX_LIVE_ROLLBACK_BUCKET_SECS` (`3600`); `0` disables automatic expiry.

### `withdraw_from_liability_account` (`150`)
Accounts: `mm_authority` (SW), `mm_program_account` (R), `mm_config_pda` (R),
`mm_encumbrance_pda` (W; signs the transfer), `mm_liability_token_account` (W),
`mm_token_account` (W), `config_pda` (R; pause-checked), `mint` (R), `token_program` (R).
Data: `amount: u64`. Withdrawal must leave
`liability_ata.balance >= encumbrance`.

### Dev-only and message instructions
`write_arbitrary_data` (`254`) has 3 accounts and writes raw bytes; `force_close_pda` (`255`)
has 4 and returns rent to the authority. `message` (`220`) takes one read-only signer
and arbitrary bytes for off-chain indexing.

## Fills

### `fill_bet` (`10`)
Fixed accounts: `feepayer` (SW), `frontend` (R), `user` (S), `user_ata` (W),
`bet_pda` (W), `config_pda` (R), `mint` (R), `token_program` (R), `rent_sysvar` (R),
`system_program` (R), `clock_sysvar` (R). Then per MM: `mm_program` (R),
`mm_config_pda` (W), `mm_event_state_pda` (W), `mm_market_data_pda` (W),
`mm_encumbrance_pda` (W), `mm_liability_token_account` (W), `mm_token_account` (W),
`mm_netting_pda` (W; system program if the MM has no Mode 0 netting account for the
event), `mm_info_pda` (R).

Data (`FillBetIxData`, 118 B): `bet_id: u64`, `market_id: MarketId` (87 B),
`side: u8`, `amount: u64`, `min_odds_scaled: u32`, `event_state_sequence: u16`,
`event_game_state: EventGameState` (8 B). Side encoding: two-outcome markets use
`0` home / `1` away; three-sided markets (`mkt` 1 or 5) use `0` home / `1` away /
`2` draw.

### `fill_parlay` (`11`)
Fixed accounts are the same 11 as `fill_bet`. One MM group: `mm_program` (R),
`mm_config_pda` (W), `mm_encumbrance_pda` (W), `mm_liability_token_account` (W),
`mm_token_account` (W), `mm_info_pda` (R), `mm_netting_pda` (W), then per leg
`mm_market_data_pda` (R), `mm_event_state_pda` (R).

Data: `FillParlayIxHeader` (21 B: `bet_id u64`, `amount u64`, `min_odds_scaled u32`,
`num_legs u8`) followed by `num_legs × ParlayLegSel` (98 B each). Maximum
`MAX_PARLAY_LEGS = 20`.

### `fill_rfq_bet` (`12`)
Fixed accounts are the same 11 as `fill_bet`; the MM group is the same 9 as
`fill_bet`. Data: `FillRfqBetIxData` body (138 B) followed by a 64-byte Ed25519
signature, total **202 B**. Body fields: `bet_id u64`, `market_id`, `side u8`,
`amount u64`, `odds_scaled u32`, `event_state_sequence u16`, `event_game_state`,
`max_stake u64`, `offer_expiry u32`, `maker_salt u64`.

### `fill_rfq_parlay` (`13`)
Fixed accounts are the same 11. MM group: `mm_program` (R), `mm_config_pda` (W),
`mm_encumbrance_pda` (W), `mm_liability_token_account` (W), `mm_token_account` (W),
`mm_info_pda` (W), `mm_netting_pda` (W). Data: `FillRfqParlayIxHeader` (41 B) followed
by `num_legs × ParlayLegQuoted` (102 B) and a 64-byte signature.

### Freebet and boosted fills
Freebet fills replace `user_ata` with `issuer_pda` (R) + `issuer_ata` (W) and add
`freebet_pda` (W) after them. Boosted fills use the same shape with `boost_pda` (W)
and read the stake from `user_ata`; the boost bonus is paid by the issuer at settle.

| Instruction | Fixed | MM group |
| --- | ---: | --- |
| `freebet_fill_bet` (`20`) | 13 | 9, same as `fill_bet` |
| `freebet_fill_parlay` (`21`) | 13 | `7 + 2L`, same as `fill_parlay` |
| `freebet_fill_rfq_bet` (`22`) | 13 | 9, ending in `mm_rfq_register_pda` instead of `mm_info_pda` |
| `freebet_fill_rfq_parlay` (`23`) | 13 | 6: program, config, encumbrance, liability ATA, token ATA, RFQ register |
| `boosted_fill_bet` (`30`) | 14 | 9, same as `fill_bet` |
| `boosted_fill_parlay` (`31`) | 14 | `7 + 2L` |
| `boosted_fill_rfq_bet` (`32`) | 14 | 9, ending in `mm_rfq_register_pda` |
| `boosted_fill_rfq_parlay` (`33`) | 14 | 6 |

Freebet and boost IDs are `u32` prefixes in the instruction data. `IssueFreebetIxData`
and `IssueBoostIxData` append `allowed_mms` and `allowed_operators` arrays.

## Cashout

### `fill_cashout` (`90`)
Fixed 16: `feepayer` (SW), `frontend` (R), `ticket_feepayer` (W), `user` (S),
`user_ata` (W), `bet_pda` (W), `cashout_pda` (W), `escrow_pda` (W; may be system
program pregame), `escrow_ata` (W; may be system program pregame), `config_pda` (R),
`mint` (R), `token_program` (R), `associated_token_program` (R), `rent_sysvar` (R),
`system_program` (R), `clock_sysvar` (R). Then per MM: `mm_program` (R),
`mm_config_pda` (W), `mm_event_state` (W), `mm_market_data` (W),
`mm_encumbrance_pda` (W), `mm_liability_token_account` (W), `mm_token_account` (W),
`mm_info_pda` (W).

Data (`FillCashoutIxData`, 42 B): `orig_bet_id u64`, `cashout_id u64`, `amount u64`,
`min_payout u64`, `event_state_sequence u16`, `event_game_state`.

### `fill_parlay_cashout` (`91`)
Fixed 16 as above. MM group for the single filling MM: `mm_program` (R),
`mm_config_pda` (W), `mm_encumbrance_pda` (W), `mm_liability_token_account` (W),
`mm_token_account` (W), `mm_info_pda` (W), then per leg `mm_market_data` (R),
`mm_event_state` (R). Data: `FillParlayCashoutIxHeader` (33 B) followed by
`num_legs × CashoutSnapshot` (10 B each).

### `fill_rfq_cashout` (`92`)
Fixed 16 plus 8 MM accounts (same order as `fill_cashout`). Data: body (62 B) plus a
64-byte signature, total **126 B**. Body adds `max_payment u64`, `offer_expiry u32`,
`maker_salt u64` to the auction cashout fields.

### `fill_rfq_parlay_cashout` (`93`)
Fixed 16 plus 6 MM accounts: program, config, encumbrance, liability ATA, token ATA,
`mm_info_pda`. Data: header (53 B) + `num_legs × CashoutSnapshot` + 64-byte signature.

### `claim_cashout_escrow` (`94`)
Accounts: `feepayer` (SW), `rent_recipient` (W; the escrow feepayer), `ticket_feepayer`
(W), `user` (R), `user_ata` (W), `escrow_pda` (W), `escrow_ata` (W),
`original_bet_pda` (W), `cashout_pda` (R), `config_pda` (R), `mint` (R),
`token_program` (R), `system_program` (R), `clock_sysvar` (R). Permissionless after
`live_cashout_delay`; blocked if the cashout header or any parlay leg is `RolledBack`.

### `revert_cashout` (`95`)
Accounts: `feepayer` (SW), `rent_recipient` (W), `user` (R), `user_ata` (W),
`original_bet_pda` (W), `cashout_pda` (W), `escrow_pda` (W), `escrow_ata` (W),
`mm_program` (R), `mm_config_pda` (R), `mm_encumbrance_pda` (W),
`mm_liability_token_account` (W), `config_pda` (R), `mint` (R), `token_program` (R),
`system_program` (R). Restores the original ticket and returns `C` to the filling MM.

## Grading

### `post_event_result` (`102`)
Accounts: `authority` (SW; the `operator` or `config.authority`), `config_pda` (R),
`event_result_pda` (W), `rent_sysvar` (R), `system_program` (R), `clock_sysvar` (R).
Data (49 B): `event_id` (11 B), `operator` (32 B), `period u8`, `status u8`,
`home_score u16`, `away_score u16`.

`EventResultStatus`: `Pending = 0`, `Final = 1`, `Cancelled = 2`. Results are
write-once; `ResultAlreadyPosted` is returned on a second post.

### `post_market_result` (`103`)
Accounts: same six, with `market_result_pda`. Data (56 B): `event_id`, `operator`,
`player u64`, `mkt u16`, `period u8`, `status u8`, `winning_side u8`.

`MarketResultStatus`: `Resolved = 1`, `Cancelled = 2`, `Push = 3`, `HalfWin = 4`.

### `rollback_bet` (`104`)
Accounts: `authority` (S; `market_id.operator` or `config.authority`), `config_pda`
(R), `ticket_account` (W; `Bet`, `Cashout`, `Parlay`, or `CashoutParlay`), `clock_sysvar`
(R), then optional `3 × F` filler triples (`mm_program` R, `mm_encumbrance_pda` W,
`mm_liability_token_account` R). Filler triples are required whenever the ticket's
`rollback_deadline` is finite.

Data: empty for a single `Bet`/`Cashout`; for a parlay, one or more leg indices.

### `apply_results_to_parlay` (`105`)
Accounts: `config_pda` (R), `parlay_account` (W), then `K` read-only result PDAs.
Data: `K` leg indices, one byte each.

### `close_old_result` (`106`)
Accounts: `authority` (SW), `config_pda` (R), `result_pda` (W), `clock_sysvar` (R),
`system_program` (R). Gated to `config.authority` after
`RESULT_PDA_HOLD_OPEN_SECS` (72 hours).

## Settlement

### `settle_bet` (`110`)
Accounts: `signer` (S), `bet_account` (W), `bet_feepayer` (W), `user` (R),
`user_ata` (W), `config_pda` (R), `mint` (R), `token_program` (R),
`cashout_escrow_pda` (R), `dest_encumbrance` (W), `result_pda` (R), then per filler:
`mm_address` (R), `mm_config_pda` (R), `mm_encumbrance_pda` (W),
`mm_liability_token_account` (W), `mm_netting_pda` (W).

On a cashout ticket, `user` is the filling MM program and `user_ata` is its liability
ATA. No data.

### `settle_parlay` (`111`)
16 fixed accounts: `signer` (S), `bet_account` (W), `bet_feepayer` (W), `user` (R),
`user_ata` (W), `config_pda` (R), `mint` (R), `token_program` (R), `mm_address` (R),
`mm_config_pda` (R), `mm_encumbrance_pda` (W), `mm_liability_token_account` (W),
`cashout_escrow_pda` (R), `dest_encumbrance` (W), `mm_netting_pda` (W),
`result_pda` (R). Data: empty for an already-folded ticket, or one byte
`[losing_leg_idx]` for the early-loss fast path.

### Freebet and boosted settlement
`settle_freebet` (`112`) has 14 fixed plus `5 × N` filler accounts; `settle_freebet_parlay`
(`113`) has 19 fixed. `settle_boosted_bet` (`114`) has the freebet shape with
`boost_pda` in the promo slot; `settle_boosted_parlay` (`115`) has 19 fixed.
Boost settlement pays `actual_profit * boost_bps / 10000` from the issuer ATA.
The legacy per-filler `settle_fillers` grading loop is not the current model: tickets
are graded first through result PDAs and then settled.

## Netting (Mode 0)

### `create_netting_account` (`130`)
Accounts: `mm_admin` (SW), `mm_program` (R), `mm_config_pda` (R), `config_pda` (R),
`mm_encumbrance_pda` (R), `netting_pda` (W), `rent_sysvar` (R), `system_program` (R).
Data (77 B): `event_id` (11 B), `period u8`, `operator` (32 B), `mint` (32 B),
`netting_kind u8`.

The current enum has **four** variants: `1` `FixedScorelineGrid`,
`2` `Dynamic2DStaircase`, `3` `Separate1DStaircases`, `4` `FightGrid`.
The source comment in `create_netting_account.rs` still says `netting_kind (1|2|3)` and
is stale.

### `close_netting_account` (`133`)
Accounts: `mm_admin` (SW), `mm_program` (R), `mm_config_pda` (R), `netting_pda` (W),
`system_program` (R). Data (76 B): the same scope without `netting_kind`.

### `set_netting_operator_approved` (`134`)
Accounts: `authority` (S), `config_pda` (W). Data (33 B): `operator: Address`,
`approved: u8`.

### `set_vault_portfolio_mode` (`135`)
Accounts: `mm_admin` (S), `mm_program` (R), `mm_config_pda` (R), `config_pda` (R),
`mm_encumbrance_pda` (W), `mint` (R), `active_book_rows_pda` (R). Data: `mode: u8`
(`0` grids, `1` streaming). Allowed only with zero encumbrance, zero reserved profit,
zero open cashout tickets, and no active book.

## Portfolio (Mode 1)

| Instruction | Disc | Accounts | Data |
| --- | ---: | --- | --- |
| `grow_active_book` | `136` | 11 | `add_rows_bytes u32`, `add_legs_bytes u32` |
| `compact_active_book` | `137` | 9 | none |
| `close_active_book` | `138` | 10 | none |
| `snapshot_portfolio` | `140` | 8 | none |
| `apply_log_delta` | `141` | 9 | packed `DeltaOp`s (atomic 1-tx sync) |
| `start_proof_session` | `142` | 11 | none |
| `start_island` | `143` | 9 | 10 B + `u16[]` (+ opt `u16[]` weights) |
| `step_verify_tree` | `144` | 10 | packed `TreeOp`s |
| `finalize_proof_session` | `145` | 11 | none |
| `abort_proof_session` | `146` | 11 | none |
| `stage_log_delta` | `147` | 11 | packed `DeltaOp`s (multi-tx stage) |
| `commit_staged_deltas` | `148` | 11 | none or `max_ops u16` |
| `abort_delta_stage` | `149` | 9 | none |
| `grow_proof_session` | `151` | 11 | `add_bytes u32` |
| `close_proof_session` | `152` | 9 | none |

The exact account order and wire format are in
[Mode 1 wire spec](mode1-wire-spec.md). `MAX_SINGLE_REALLOC_BYTES` caps one
`grow_active_book` call at 10,240 bytes of growth.

## Promo issuer

| Instruction | Disc | Accounts | Data |
| --- | ---: | --- | --- |
| `init_promo_issuer` | `160` | `auth` SW, `issuer_pda` W, rent, system | none |
| `remove_promo_issuer` | `161` | `auth` SW, `issuer_pda` W, system | none |
| `withdraw_freebet_funds` | `162` | auth S, issuer R, issuer ATA W, dest ATA W, mint R, token R | `amount u64` |
| `create_promo_issuer_ata` | `163` | auth SW, issuer R, issuer ATA W, mint R, token R, ATA program R, system R | none |
| `close_promo_issuer_ata` | `164` | auth SW, issuer R, issuer ATA W, dest ATA W, mint R, token R | none |
| `issue_freebet` | `165` | auth SW, issuer W, user R, freebet W, mint R, rent R, system R, clock R | header + allow-lists |
| `revoke_freebet` | `166` | auth SW, issuer W, freebet W | `freebet_id u32` |
| `issue_boost` | `167` | auth SW, issuer W, user R, boost W, mint R, rent R, system R, clock R | header + allow-lists |
| `revoke_boost` | `168` | auth SW, issuer W, boost W, mint R | `boost_id u32` |

`IssueFreebetIxHeader` is 27 B; `IssueBoostIxHeader` is 31 B. Both are followed by
`num_mms × Address` and `num_operators × Address`. `MAX_PROMO_ALLOWED_MMS = 10`,
`MAX_PROMO_ALLOWED_OPERATORS = 5`; `num_mms == 0` or `num_operators == 0` means "any".

## Quote proxies

Quote proxies are simulate-only helpers that CPI each MM quote instruction and pack
the return data for a UI.

| Instruction | Disc | Accounts | Data |
| --- | ---: | --- | --- |
| `get_quote_proxy` | `200` | 4 + 4×N | `FillBetIxData` |
| `get_parlay_quote_proxy` | `201` | 4 + (2+2L)×N | parlay header + legs |
| `get_market_quotes_proxy` | `202` | 4 + 4×N | `FillBetIxData` |
| `get_cashout_quote_proxy` | `203` | 5 + 4×N | `FillCashoutIxData` |
| `get_parlay_cashout_quote_proxy` | `204` | 5 + (2+2L)×N | parlay cashout body |

Fixed prefix for the first two and `202`: `user` (R), `frontend` (R), `clock_sysvar`
(R), `system_program` (R). The cashout proxies add `original_bet_pda` /
`original_parlay_pda` as the fifth fixed account. `N` is capped at
`MAX_NUMBER_OF_MMS_PROXY = 20` for quote-only calls.

`get_quote_proxy` returns packed `ProxyQuoteData` entries (`mm_address`, `max_amount`,
`odds_scaled`). `get_market_quotes_proxy` returns `mm_address` followed by
`num_sides × odds_scaled`. `get_parlay_quote_proxy` returns
`ProxyParlayQuoteData` including per-leg odds. Return data is capped at 1024 bytes.

## MM CPI discriminators

The aggregator calls the MM program with these instruction discriminators:

| Disc | MM instruction |
| ---: | --- |
| `120` | `get_quote` |
| `121` | `fill_bet_quote` |
| `122` | `get_quote_parlay` |
| `123` | `fill_parlay_quote` |
| `130` | `fill_bet_rfq` |
| `131` | `fill_parlay_rfq` |
| `140` | `get_cashout_quote` |
| `141` | `fill_cashout_quote` |
| `142` | `get_cashout_quote_parlay` |
| `143` | `fill_cashout_parlay_quote` |
| `144` | `fill_cashout_rfq` |
| `145` | `fill_cashout_parlay_rfq` |

See [Deploy your first market maker](../tutorials/mm-deploy-first-maker.md) and the
reference `template_market_maker_pinocchio` program for the account lists the MM program
must accept.

## Related pages

- [Accounts](accounts.md)
- [Errors](errors.md)
- [Mode 1 wire spec](mode1-wire-spec.md)
- [Program IDs and PDAs](program-ids-and-pdas.md)
