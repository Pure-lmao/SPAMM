# Program IDs and PDAs

## Aggregator addresses

Mainnet and devnet share the same program ID and fixed singleton PDAs:

| Account | Seeds | Address |
| --- | --- | --- |
| Aggregator program | — | `yanoV1SiWVpRFErBBGZiYp6LeRPM1X4CrfFKQZ1DU7k` |
| `config_pda` | `["config"]` | `DSTzgVRod95quSPxa7PL89GSdBFT9K8FcXxbT2eUbL1A` |
| `mm_list_pda` | `["mm_list"]` | `4AtCJG3qPku2ZH74c7qwm1sH5ryUHJV2bW8jbUeEiv1V` |

## Aggregator-owned PDAs

Derived from the aggregator program ID using canonical bumps (stored at byte `1` of each account). All integers are little-endian.

| Account | Disc | Seeds | Purpose |
| --- | ---: | --- | --- |
| `mm_info_pda` | `13` | `["mm_info", mm_program]` | Registration status, blacklist flag, open vaults, RFQ register |
| `mm_encumbrance_pda` | `5` | `["encumbrance", mm_program, mint]` | Per-vault Mode 0/1 encumbrance, portfolio mode (0/1/2), Mode 1 log/snapshot state + optional trailing `NRB1` ring buffer |
| `bet_pda` | `1` | `["bet", user, bet_id]` | Single bet ticket (`bet_id: u64`) |
| `parlay_pda` | `2` | `["parlay", user, bet_id]` | Parlay ticket (`bet_id: u64`) |
| `cashout_pda` | `8` | `["cashout", mm_program, cashout_id]` | Novated single cashout (`cashout_id: u64`) |
| `cashout_parlay_pda` | `9` | `["cashout_parlay", mm_program, cashout_id]` | Novated parlay cashout (`cashout_id: u64`) |
| `cashout_escrow_pda` | `7` | `["cashout_escrow", owner, orig_bet_id, is_parlay]` | Live cashout delay escrow (`is_parlay: u8`) |
| `event_result_pda` | `14` | `["event_result", operator, event_id, period]` | Write-once score/fight result (`event_id`: 11 B, `period: u8`) |
| `market_result_pda` | `15` | `["market_result", operator, event_id, player, mkt, period]` | Write-once player prop / non-score result |
| `event_seq_pda` | `16` | `["event_seq", operator, event_id]` | Append-only `(seq: u16, max_valid_ts: u64)` cutoffs for live bets |
| `netting_pda` | `6` | `["netting", mm_program, event_id, period, operator, mint]` | Mode 0 per-event payoff table |
| `active_book_rows_pda` | `17` | `["active_book_rows", mm_program, mint]` | Mode 1 synced book rows |
| `active_book_legs_pda` | `18` | `["active_book_legs", mm_program, mint]` | Mode 1 leg pool |
| `proof_session_pda` | `19` | `["proof_session", mm_program, mint]` | Persistent Mode 1 proof session (grown via `151`, closed via `152`) |
| `delta_stage_pda` | `20` | `["delta_stage", mm_program, mint]` | Ephemeral Mode 1 multi-tx delta stage |
| `promo_issuer_pda` | `10` | `["promo_issuer", authority]` | Promo issuer registration |
| `freebet_pda` | `11` | `["freebet", authority, mint, freebet_id]` | Freebet voucher (`freebet_id: u32`) |
| `boost_pda` | `12` | `["boost", authority, mint, boost_id]` | Odds-boost voucher (`boost_id: u32`) |

## Market-maker-owned PDAs

Each MM program derives and owns these three accounts under **its own** program ID:

| Account | Seeds | Purpose |
| --- | --- | --- |
| `mm_config_pda` | `["config"]` | MM admin pubkey and RFQ signer pubkey |
| `event_state_pda` | `["event_state", event_id]` | MM's view of live event state |
| `mm_market_data_pda` | `["market_data", market_id_body, operator, mint]` | MM's per-market odds and limits |

`market_id_body` is the first 22 bytes of `MarketId` (`event 8 || league 2 || sport 1 || player 8 || mkt 2 || period 1`).

## Deriving PDAs with the TypeScript SDK

```ts
import { getConfigPda, getMmEncumbrancePda } from 'spamm-aggregator-sdk';

const [configPda] = await getConfigPda();
const [encumbrancePda] = await getMmEncumbrancePda(mmProgram, mint);
```

See [Account layouts](accounts.md) for field-by-field byte offsets and [TypeScript SDK](ts-sdk-reference.md) for all PDA helpers.
