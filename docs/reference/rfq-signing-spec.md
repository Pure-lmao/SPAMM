# RFQ signing spec

Off-chain quotes are Ed25519 signatures over a deterministic binary preimage. On-chain
verification uses the same bytes, so a signer in any language can interoperate by
following this page. The Rust source of truth is
`aggregator/program/src/state/mm_cpi/rfq_message.rs`; the TypeScript encoders live in
`aggregator/sdk/ts/src/codex.ts`.

The signature covers the **entire preimage**, including the network domain byte. It is
not a Solana transaction signature and it is not wrapped in a `SignableMessage`.

## Envelope

Every preimage starts with two bytes:

| Offset | Field | Value |
| ---: | --- | --- |
| 0 | `network_domain` | `1` mainnet, `2` devnet, `3` local |
| 1 | `kind` | `1` bet, `2` parlay, `3` cashout, `4` cashout parlay |

A quote signed for one cluster or one kind cannot verify for another. The aggregator's
devnet build emits domain `2` (`RFQ_NETWORK_DOMAIN`); a mainnet build emits `1`.

All integers are little-endian. `Address` is 32 bytes in wire order (no base58 in the
preimage). `MarketId` is the 87-byte wire form:
`event u64 || league u16 || sport u8 || player u64 || mkt u16 || period u8 ||
is_pregame u8 || operator[32] || mint[32]`.

## Kind `1` — single bet

`RfqBetMessage`, **196 bytes**:

| Offset | Field | Size |
| ---: | --- | ---: |
| 0 | `network_domain` | 1 |
| 1 | `kind = 1` | 1 |
| 2 | `user` | 32 |
| 34 | `bet_id` | 8 |
| 42 | `market_id` | 87 |
| 129 | `event_game_state` | 8 |
| 137 | `event_state_sequence` | 2 |
| 139 | `side` | 1 |
| 140 | `max_stake` | 8 |
| 148 | `odds_scaled` | 4 |
| 152 | `offer_expiry` | 4 |
| 156 | `maker_salt` | 8 |
| 164 | `mm_program_id` | 32 |

`side` uses the same encoding as the fill instruction: two-outcome markets
`0` home / `1` away; three-sided markets `0` home / `1` away / `2` draw.

## Kind `2` — parlay

`RfqParlayMessageHeader`, **99 bytes**, followed by `num_legs × 102` bytes of
`ParlayLegQuoted`. Total = `99 + 102 × num_legs`.

| Offset | Field | Size |
| ---: | --- | ---: |
| 0 | `network_domain` | 1 |
| 1 | `kind = 2` | 1 |
| 2 | `user` | 32 |
| 34 | `bet_id` | 8 |
| 42 | `max_stake` | 8 |
| 50 | `odds_scaled` | 4 |
| 54 | `offer_expiry` | 4 |
| 58 | `maker_salt` | 8 |
| 66 | `mm_program_id` | 32 |
| 98 | `num_legs` | 1 |
| 99 | legs | `102 × n` |

Each leg is `ParlayLegQuoted`:

| Relative offset | Field | Size |
| ---: | --- | ---: |
| 0 | `market_id` | 87 |
| 87 | `side` | 1 |
| 88 | `event_state_sequence` | 2 |
| 90 | `event_game_state` | 8 |
| 98 | `odds_scaled` | 4 |

`num_legs` is 2–40 (`MAX_RFQ_PARLAY_LEGS`). `odds_scaled` in the header must equal the
product of the leg odds after the program's integer rounding.

## Kind `3` — single cashout

`RfqCashoutMessage`, **228 bytes**:

| Offset | Field | Size |
| ---: | --- | ---: |
| 0 | `network_domain` | 1 |
| 1 | `kind = 3` | 1 |
| 2 | `user` | 32 |
| 34 | `orig_bet_id` | 8 |
| 42 | `cashout_id` | 8 |
| 50 | `amount` | 8 |
| 58 | `max_payment` | 8 |
| 66 | `offer_expiry` | 4 |
| 70 | `maker_salt` | 8 |
| 78 | `event_state_sequence` | 2 |
| 80 | `event_game_state` | 8 |
| 88 | `market_id` | 87 |
| 175 | `side` | 1 |
| 176 | `orig_amount` | 8 |
| 184 | `orig_payout` | 8 |
| 192 | `orig_timestamp` | 4 |
| 196 | `mm_program_id` | 32 |

## Kind `4` — parlay cashout

`RfqCashoutParlayMessageHeader`, **163 bytes**, followed by `num_legs × 102` bytes of
`CashoutSnapshot`-equivalent leg data (the signed leg uses the same 102-byte
`ParlayLegQuoted` layout).

| Offset | Field | Size |
| ---: | --- | ---: |
| 0 | `network_domain` | 1 |
| 1 | `kind = 4` | 1 |
| 2 | `user` | 32 |
| 34 | `orig_bet_id` | 8 |
| 42 | `cashout_id` | 8 |
| 50 | `amount` | 8 |
| 58 | `max_payment` | 8 |
| 66 | `offer_expiry` | 4 |
| 70 | `maker_salt` | 8 |
| 78 | `filler_address` | 32 |
| 110 | `orig_amount` | 8 |
| 118 | `orig_payout` | 8 |
| 126 | `orig_timestamp` | 4 |
| 130 | `mm_program_id` | 32 |
| 162 | `num_legs` | 1 |
| 163 | legs | `102 × n` |

## Signing and verifying

The MM signs the preimage with the key registered as
`MmAccountConfig.rfq_signer`. The signature is 64 raw bytes, base64-encoded for JSON
transport. The `FillRfq*` instructions append those 64 bytes to the instruction data.

```ts
import {
   encodeRfqBetMessageBytes,
   signRfqBetQuote,
   verifyRfqBetQuote,
} from 'spamm-aggregator-sdk';

const message = encodeRfqBetMessageBytes({
   networkDomain: 2, // devnet
   user,
   betId,
   marketId,
   eventGameState,
   eventStateSequence,
   side,
   maxStake,
   oddsScaled,
   offerExpiry,
   makerSalt,
   mmProgramId,
});

const signature = await signRfqBetQuote(message, mmSigner);
const ok = await verifyRfqBetQuote(message, signature, rfqSigner);
```

The browser-side helper never exposes the MM key. The MM backend signs and returns
`{ maxStake, oddsScaled, offerExpiry, makerSalt, signature }`; the frontend verifies
against the MM's on-chain `rfq_signer` before building the fill.

## WS hello authentication

MMs authenticate their RFQ WebSocket connection with a separate Ed25519 signature over
a UTF-8 string:

```text
spamm.rfq.mm.hello.v1
<mmProgramId>
<rfqSigner>
<timestamp>
```

`timestamp` is Unix seconds and must be within
`MM_HELLO_AUTH_MAX_AGE_SECS = 60`. The hello signature is not the quote signature and
does not use the binary envelope.

## Hygiene

- Generate `maker_salt` randomly per quote; reusing it returns `RfqMakerIdAlreadyUsed`.
- Keep `offer_expiry` short (the reference server uses 30 s). An expired quote returns
  `QuoteExpired`.
- Sign the exact `MarketId`, game state, and sequence the client will submit. A stale
  `event_state_sequence` fails the MM's own live-state check.
- Never sign `max_stake` below the amount the client will fill; the fill returns
  `StakeExceedsMaxStake`.

## Related pages

- [TypeScript SDK reference](ts-sdk-reference.md)
- [Instructions](instructions.md)
- [ID system](id-system.md)
