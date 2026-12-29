# SPAMM Market Maker CPI Spec

Authoritative contract between the SPAMM aggregator router (`spamm_aggregator`) and any
custom market maker (MM) program. Wire layouts are verified against
`aggregator/program/src/state/mm_cpi/` and the reference implementation
`template_market_maker_pinocchio/program/src/`.

All structs are packed `#[repr(C)]` `ZeroPod` layouts with little-endian integers and no
implicit padding.

## Mandatory rules (`MUST`)

1. **Non-failing quotes:** Quote instructions (`120`, `122`, `140`, `142`) **MUST** return
   `Ok(())` with zeroed return data when refusing a quote (instead of returning an error),
   so multi-MM quote aggregation never aborts.
2. **PDA ownership and layout:** The MM program **MUST** own its `config`, `event_state`,
   and `market_data` PDAs using the exact seeds and discriminators in the PDA table below.
3. **MM collateral ATA:** The MM's token collateral ATA **MUST** be owned by its
   `["config"]` PDA (`mm_config_pda`). Only the MM program signs transfers out of it.
4. **Aggregator signer check on fills & shortfall pulls:** Fill CPIs (`121`, `123`, `130`, `131`, `141`,
   `143`, `144`, `145`) and `pull_liability_shortfall` (`132`) **MUST** verify that `mm_info_pda` is a signer matching the
   aggregator's `["mm_info", mm_program]` PDA so third parties cannot drain the MM's ATA
   by calling fill or shortfall instructions directly.
5. **Exact transfer amount:** On every fill CPI, transfer **exactly** `amount_to_send`
   base units from the MM's `config`-owned ATA to the destination account passed by the
   aggregator (`liability` ATA for bet fills, `payment_dest` for cashout fills).
6. **Frontend pass-through:** The `frontend` account serves two intentional purposes:
   - **Unsigned (`!is_signer`):** Vanity frontend bet tagging/tracking on `BetAccountHeader.frontend` / `ParlayBetAccountHeader.frontend` (even when it does not act as `feepayer`). The aggregator passes `SYSTEM_ID` as the placeholder to MM CPIs so unsigned frontends cannot spoof partner signals to MMs.
   - **Signed (`is_signer`):** Authenticated server-signer signal forwarded to MMs in quote/fill CPIs, allowing MMs to identify partner frontends and optionally offer more favourable pricing/flow under a commercial arrangement.
   In CPI, `frontend` is never forwarded with the signer bit.

## MM-owned PDAs

| PDA | Seeds (under MM program) | Disc | Header size | Key fields |
| --- | --- | ---: | ---: | --- |
| `MmAccountConfig` | `["config"]` | `101` | 67 B | `discriminator u8`, `bump u8`, `admin Address`, `rfq_signer Address`, `allow_rfq_without_pdas bool` |
| `EventState` | `["event_state", event_id_wire]` | `104` | 23 B | `discriminator u8`, `bump u8`, `event_id [u8; 11]`, `sequence u16`, `game_state EventGameState (8 B)` |
| `MmMarketData` | `["market_data", market_id_body, operator, mint]` | `100` | 88 B | `discriminator u8`, `bump u8`, `market_id MarketId (86 B)` |

`MmAccountConfig`, `EventState`, and `MmMarketData` may append arbitrary MM-owned bytes
after the fixed header.

> **Verification:** The aggregator verifies `EventState` and `MmMarketData` via
> `owned_by(mm_program)` + discriminator + stored `event_id` / `market_id` bytes
> (avoiding per-leg PDA derivations). Pregame vs live state is tracked exclusively by
> `EventState.sequence` (`1` = pregame, `>= 2` = live).

## Discriminator table

| Disc | Instruction | Called by | Returns |
| ---: | --- | --- | --- |
| `100` | `init_program` | MM admin | none |
| `101` | `set_rfq_signer` | MM admin | none |
| `102` | `create_token_account` | MM admin | none |
| `103` | `set_allow_rfq_without_pdas` | MM admin | none |
| `110` | `init_event` | MM admin | none |
| `111` | `init_market` | MM admin | none |
| `112` | `close_event` | MM admin | none |
| `113` | `close_market` | MM admin | none |
| `114` | `update_event_state` | MM admin | none |
| `115` | `update_market` | MM admin | none |
| `120` | `get_quote` | aggregator / proxy / sim | `QuoteData` (12 B) |
| `121` | `fill_bet_quote` | aggregator | none |
| `122` | `get_quote_parlay` | aggregator / proxy / sim | `GetParlayQuoteReturnHeader` (13 B) + `u32 × L` |
| `123` | `fill_parlay_quote` | aggregator | none |
| `130` | `fill_bet_rfq` | aggregator | none |
| `131` | `fill_parlay_rfq` | aggregator | none |
| `132` | `pull_liability_shortfall` | aggregator | none |
| `140` | `get_cashout_quote` | aggregator / proxy / sim | `CashoutQuoteReturn` (8 B) |
| `141` | `fill_cashout_quote` | aggregator | none |
| `142` | `get_cashout_quote_parlay` | aggregator / proxy / sim | `CashoutQuoteReturn` (8 B) |
| `143` | `fill_cashout_parlay_quote` | aggregator | none |
| `144` | `fill_cashout_rfq` | aggregator | none |
| `145` | `fill_cashout_parlay_rfq` | aggregator | none |
| `150` | `withdraw_from_token_account` | MM admin | none |

## Admin instructions

### `init_program` (`100`)
Accounts (4): `feepayer` (S), `config_pda` (W), `rent_sysvar` (R), `system_program` (R).
Data (`InitProgramIxPayload`, **64 B**): `admin Address` (32 B), `rfq_signer Address` (32 B).
Defaults `allow_rfq_without_pdas = false` on quoting MMs (`true` on `template_market_maker_rfq`); toggle via `set_allow_rfq_without_pdas` (`103`).

### `set_rfq_signer` (`101`)
Accounts (3):
0. `admin` (S) — matches `MmAccountConfig.admin`
1. `config` (W) — MM `["config"]` PDA
2. `rfq_signer` (R) — pubkey written to `MmAccountConfig.rfq_signer`

Data: none.

### `create_token_account` (`102`)
Accounts (7): creates the MM's `config`-owned collateral ATA for a mint.

### `set_allow_rfq_without_pdas` (`103`)
*(Optional MM admin helper; when `allow_rfq_without_pdas = true` on `MmAccountConfig`, the aggregator allows `SYSTEM_ID` placeholders in the `market` / `event_state` slots on `fill_bet_rfq` / `fill_cashout_rfq`.)*

Accounts:
- Reference `market_maker`: **(3)** `admin` (S), `config` (W), `system_program` (R) — the 3rd account avoids the 2-account Doppler oracle fast path in `market_maker/program/src/lib.rs`.
- Template MMs (no Doppler fast path): **(2)** `admin` (S), `config` (W).

Data: 1 byte (`0` = false, `1` = true).

## Bet quote & fill CPIs

### `get_quote` (`120`)
Accounts (6):
0. `user` (R)
1. `frontend` (R)
2. `clock` (R)
3. `market` (R) — `MmMarketData` PDA
4. `event_state` (R) — `EventState` PDA
5. `config` (R) — `MmAccountConfig` PDA

Data (`GetQuoteIxData`, 110 B): `disc 1`, `amount u64`, `odds_scaled u32`,
`market_id MarketId (86)`, `side u8`, `event_game_state EventGameState (8)`,
`event_state_sequence u16`.

Return data (`QuoteData`, 12 B): `max_amount u64`, `odds_scaled u32`. Return `(0, 0)` to
decline.

### `fill_bet_quote` (`121`)
Accounts (9):
0. `user` (R)
1. `mm_info_pda` (S) — aggregator `["mm_info", mm_program]` PDA signer
2. `market` (W)
3. `event_state` (W)
4. `config` (W)
5. `source` (W) — MM `config`-owned collateral ATA
6. `liability` (W) — aggregator `mm_encumbrance_pda`-owned liability ATA
7. `mint` (R)
8. `token_program` (R)

Data (`FillBetQuoteIxData`, 118 B): same fields as `GetQuoteIxData` plus
`amount_to_send u64`.

### `get_quote_parlay` (`122`)
Accounts (`4 + 2 × L`):
0. `user` (R)
1. `frontend` (R)
2. `clock` (R)
3. `config` (R)
4..: per leg `market` (R), `event_state` (R)

Data: `GetQuoteParlayIxHeader` (15 B: `disc 1`, `amount u64`, `odds_scaled u32`,
`is_negated bool`, `num_legs u8`) + `num_legs × ParlayLegSel` (97 B each).

Return data: `GetParlayQuoteReturnHeader` (13 B: `max_amount u64`, `odds_scaled u32`,
`num_legs u8`) + `num_legs × leg_odds u32`. Return `(0, 0, 0)` to decline.

### `fill_parlay_quote` (`123`)
Accounts (7):
0. `user` (R)
1. `mm_info_pda` (S)
2. `config` (W)
3. `source` (W)
4. `liability` (W)
5. `mint` (R)
6. `token_program` (R)

Data (`FillParlayQuoteIxData`, 21 B): `disc 1`, `amount_to_fill u64`, `odds_scaled u32`,
`amount_to_send u64`.

## RFQ fill CPIs

All four RFQ fill CPIs share the same 9-byte `FillRfqIxData` payload:
`disc u8` (`130` / `131` / `144` / `145`) + `amount_to_send u64`.

### `fill_bet_rfq` (`130`)
Accounts (10): `user` (R), `frontend` (R), `mm_info_pda` (S), `market` (W; may be `SYSTEM_ID` if `allow_rfq_without_pdas = true`),
`event_state` (W; may be `SYSTEM_ID` if `allow_rfq_without_pdas = true`), `config` (W), `source` (W), `liability` (W), `mint` (R),
`token_program` (R).

### `fill_parlay_rfq` (`131`)
Accounts (8): `user` (R), `frontend` (R), `mm_info_pda` (S), `config` (W), `source` (W),
`liability` (W), `mint` (R), `token_program` (R).

### `fill_cashout_rfq` (`144`)
Accounts (10): `user` (R), `frontend` (R), `mm_info_pda` (S), `market` (W; may be `SYSTEM_ID` if `allow_rfq_without_pdas = true`),
`event_state` (W; may be `SYSTEM_ID` if `allow_rfq_without_pdas = true`), `config` (W), `source` (W), `payment_dest` (W), `mint` (R),
`token_program` (R).

### `fill_cashout_parlay_rfq` (`145`)
Accounts (8): `user` (R), `frontend` (R), `mm_info_pda` (S), `config` (W), `source` (W),
`payment_dest` (W), `mint` (R), `token_program` (R).

### `pull_liability_shortfall` (`132`)
Accounts (6): `mm_info_pda` (S), `mm_config_pda` (W), `mm_token_account` (W),
`mm_liability_token_account` (W), `mint` (R), `token_program` (R).

## Cashout quote & fill CPIs

> `mm_config_pda` is passed **readonly (`R`)** on quote CPIs (`140`/`142`) and **writable (`W`)** on fill CPIs (`141`/`143`/`144`/`145`).

### `get_cashout_quote` (`140`)
Accounts (6): `user` (R), `frontend` (R), `clock` (R), `market` (R), `event_state` (R),
`config` (R).

Data (`GetCashoutQuoteIxData`, 122 B): `disc 1`, `amount u64`, `payout u64`,
`min_payout u64`, `market_id MarketId (86)`, `side u8`,
`event_game_state EventGameState (8)`, `event_state_sequence u16`.

Return data (`CashoutQuoteReturn`, 8 B): `max_payment u64` (`0` = decline).

### `fill_cashout_quote` (`141`)
Accounts (9): `user` (R), `mm_info_pda` (S), `market` (W), `event_state` (W),
`config` (W), `source` (W), `payment_dest` (W), `mint` (R), `token_program` (R).

Data (`FillCashoutQuoteIxData`, 114 B): `disc 1`, `amount u64`, `amount_to_send u64`,
`market_id MarketId (86)`, `side u8`, `event_game_state EventGameState (8)`,
`event_state_sequence u16`.

### `get_cashout_quote_parlay` (`142`)
Accounts (`4 + 2 × L`): `user` (R), `frontend` (R), `clock` (R), `config` (R), then per
leg `market` (R), `event_state` (R).

Data: `GetCashoutQuoteParlayIxHeader` (27 B: `disc 1`, `amount u64`, `payout u64`,
`min_payout u64`, `is_negated bool`, `num_legs u8`) + `num_legs × ParlayLegSel` (97 B each).

Return data (`CashoutQuoteReturn`, 8 B): `max_payment u64` (`0` = decline).

### `fill_cashout_parlay_quote` (`143`)
Accounts (7): `user` (R), `mm_info_pda` (S), `config` (W), `source` (W),
`payment_dest` (W), `mint` (R), `token_program` (R).

Data (`FillCashoutParlayQuoteIxData`, 17 B): `disc 1`, `amount u64`,
`amount_to_send u64`.

## Integration lifecycle

1. Deploy MM program implementing the discriminators above.
2. Initialize MM `["config"]` PDA and collateral ATA (owned by `mm_config_pda`).
3. Call `set_rfq_signer` (`101`) if participating in RFQ quotes.
4. Register on the aggregator with `register_mm` (`2`), then have the aggregator
   authority clear the blacklist with `set_mm_blacklist` (`6`).
5. Initialize per-mint vault via `init_mm_mint_vault` (`4`).
6. Publish `EventState` (`104`) and `MmMarketData` (`100`) PDAs for quoted markets.
7. Optionally select Mode 1 (`1`) or Mode 2 Hybrid (`2`) via
   `set_vault_portfolio_mode` (`135`).

## Related pages

- [Instructions](instructions.md)
- [Accounts](accounts.md)
- [RFQ signing spec](rfq-signing-spec.md)
- [Deploy your first market maker](../tutorials/mm-deploy-first-maker.md)
