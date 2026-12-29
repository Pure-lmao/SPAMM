# RFQ signing spec

Off-chain quotes are Ed25519 signatures over a deterministic binary preimage. On-chain
verification uses the same bytes, so a signer in any language can interoperate by
following this page. The Rust source of truth is
`aggregator/program/src/state/mm_cpi/rfq_message.rs`; the TypeScript encoders live in
`aggregator/sdk/ts/src/codex/fill.ts`.

The signature covers the **entire preimage**, including the network domain byte. It is
not a Solana transaction signature and it is not wrapped in a `SignableMessage`.

## Envelope

Every preimage starts with two bytes:

| Offset | Field | Value |
| ---: | --- | --- |
| 0 | `network_domain` | `1` mainnet, `2` devnet |
| 1 | `kind` | `1` bet, `2` parlay, `3` cashout, `4` cashout parlay |

A quote signed for one cluster or one kind cannot verify for another. The aggregator's
devnet build emits domain `2` (`RFQ_NETWORK_DOMAIN`); a mainnet build emits `1`.

All integers are little-endian. `Address` is 32 bytes in wire order (no base58 in the
preimage). `MarketId` is the 86-byte wire form:
`event u64 || league u16 || sport u8 || player u64 || mkt u16 || period u8 ||
operator[32] || mint[32]`.

## Kind `1` — single bet

`RfqBetMessage`, **199 bytes**:

| Offset | Field | Size |
| ---: | --- | ---: |
| 0 | `network_domain` | 1 |
| 1 | `kind = 1` | 1 |
| 2 | `user` | 32 |
| 34 | `bet_id` | 8 |
| 42 | `market_id` | 86 |
| 128 | `event_game_state` | 8 |
| 136 | `event_state_sequence` | 2 |
| 138 | `side` | 1 |
| 139 | `max_stake` | 8 |
| 147 | `odds_scaled` | 4 |
| 151 | `offer_expiry` | 8 |
| 159 | `maker_salt` | 8 |
| 167 | `mm_program_id` | 32 |

`side` uses the same encoding as the fill instruction: two-outcome markets
`0` home / `1` away; three-sided markets `0` home / `1` away / `2` draw.

## Kind `2` — parlay

`RfqParlayMessageHeader`, **104 bytes**, followed by `num_legs × 101` bytes of
`ParlayLegQuoted`. Total = `104 + 101 × num_legs`.

| Offset | Field | Size |
| ---: | --- | ---: |
| 0 | `network_domain` | 1 |
| 1 | `kind = 2` | 1 |
| 2 | `user` | 32 |
| 34 | `bet_id` | 8 |
| 42 | `max_stake` | 8 |
| 50 | `odds_scaled` | 4 |
| 54 | `offer_expiry` | 8 |
| 62 | `maker_salt` | 8 |
| 70 | `mm_program_id` | 32 |
| 102 | `is_negated` | 1 |
| 103 | `num_legs` | 1 |
| 104 | legs | `101 × n` |

Each leg is `ParlayLegQuoted`:

| Relative offset | Field | Size |
| ---: | --- | ---: |
| 0 | `market_id` | 86 |
| 86 | `side` | 1 |
| 87 | `event_state_sequence` | 2 |
| 89 | `event_game_state` | 8 |
| 97 | `odds_scaled` | 4 |

`num_legs` is 2–40 (`MAX_RFQ_PARLAY_LEGS`). For non-negated parlays (`is_negated == false`),
`odds_scaled` in the header must equal the product of the leg odds after the program's integer rounding.

## Kind `3` — single cashout

`RfqCashoutMessage`, **235 bytes**:

| Offset | Field | Size |
| ---: | --- | ---: |
| 0 | `network_domain` | 1 |
| 1 | `kind = 3` | 1 |
| 2 | `user` | 32 |
| 34 | `orig_bet_id` | 8 |
| 42 | `cashout_id` | 8 |
| 50 | `amount` | 8 |
| 58 | `max_payment` | 8 |
| 66 | `offer_expiry` | 8 |
| 74 | `maker_salt` | 8 |
| 82 | `event_state_sequence` | 2 |
| 84 | `event_game_state` | 8 |
| 92 | `market_id` | 86 |
| 178 | `side` | 1 |
| 179 | `orig_amount` | 8 |
| 187 | `orig_payout` | 8 |
| 195 | `orig_timestamp` | 8 |
| 203 | `mm_program_id` | 32 |

## Kind `4` — parlay cashout

`RfqCashoutParlayMessageHeader`, **172 bytes**, followed by `num_legs × 101` bytes of
`ParlayLegQuoted` (ticket identity merged with live cashout snapshot event state).
Total = `172 + 101 × num_legs`.

| Offset | Field | Size |
| ---: | --- | ---: |
| 0 | `network_domain` | 1 |
| 1 | `kind = 4` | 1 |
| 2 | `user` | 32 |
| 34 | `orig_bet_id` | 8 |
| 42 | `cashout_id` | 8 |
| 50 | `amount` | 8 |
| 58 | `max_payment` | 8 |
| 66 | `offer_expiry` | 8 |
| 74 | `maker_salt` | 8 |
| 82 | `filler_address` | 32 |
| 114 | `orig_amount` | 8 |
| 122 | `orig_payout` | 8 |
| 130 | `orig_timestamp` | 8 |
| 138 | `mm_program_id` | 32 |
| 170 | `is_negated` | 1 |
| 171 | `num_legs` | 1 |
| 172 | legs | `101 × n` |

## Signing and verifying

The MM signs the preimage with the key registered as
`MmAccountConfig.rfq_signer`. The signature is 64 raw bytes, base64-encoded for JSON
transport. The `FillRfq*` instructions append those 64 bytes to the instruction data.

```ts
import {
   signRfqBetQuote,
   verifyEd25519SignatureForAddress,
} from 'spamm-aggregator-sdk';

const quote = await signRfqBetQuote(rfqSigner, {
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
const ok = await verifyEd25519SignatureForAddress(
   rfqSigner.address,
   quote.signature,
   quote.message,
);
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
