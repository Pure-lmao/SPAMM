# Yano APIs Reference

Reference for the two hosted off-chain APIs used alongside the SPAMM aggregator:

| API | Mainnet | Devnet | Purpose |
| --- | --- | --- | --- |
| **Yano Markets API** (`yano-mo`) | `https://api.yano.markets` | `https://devapi.yano.markets` | Market operator catalog: sports, leagues, events, markets/odds, bet cards, and scores. |
| **Yano Labs API** (`labs-api`) | `https://api.yanolabs.com` | `https://devapi.yanolabs.com` | Aggregator services: RFQ hub (`HTTP` + `WS /ws/mm`), indexed bet & escrow history, archived events, SOL-free fee sponsorship, and airdrops. |

Both APIs echo the request `Origin` header for CORS (`*` when absent) and serialize `bigint` fields as decimal strings.

---

## Yano Markets API (`api.yano.markets` / `devapi.yano.markets`)

Read-only REST API (`GET` and `OPTIONS` only; other methods return `405`). No authentication required.

Local default ports: `8787` (mainnet), `8788` (devnet).

### Notes

- **Map responses:** `/api/sports`, `/api/leagues`, and filtered `/api/events` return JSON objects keyed by ID (rather than arrays).
- **Upcoming vs. all events:** `GET /api/events?all=true` only includes upcoming events (`start_time > now`) and is cached in memory for 10 seconds. The `sport` / `league` / `event` filters return all events currently in the database (finished events are pruned 3 days after `start_time` once their scores have been broadcast).
- **Market `mint` and `last_odds`:** `mint` on each market is set to the cluster's default USDC mint (`EPjFWdd5AufqSSqeM2qN1xzybapC8G4wEGGkZwyTDt1v` on mainnet, `Gh9ZwEmdLJ8DscKNTkTqPbNwLNNBjuSzaG9Vp2KGtKJr` on devnet). `last_odds` is a JSON-encoded string of a number array (e.g. `"[1.91,1.95]"`).
- **Timestamps:** `start_time` and `last_update` are Unix milliseconds.

---

### `GET /api/sports`

Returns all sports keyed by `sport_id`.

**Response (`200`):**
```json
{
  "1": {
    "id": 1,
    "name": "Soccer",
    "api_id": "football"
  }
}
```

---

### `GET /api/leagues`

Returns leagues either across all sports or for a single sport.

**Query params (one required):**

| Param | Type | Description |
| --- | --- | --- |
| `all` | `"true"` | Return all leagues, keyed by `"<sport_id>:<league_id>"`. |
| `sport` | integer | Return leagues for one sport, keyed by `"<league_id>"`. |

**Response (`200`):**
```json
{
  "1:10": {
    "id": 10,
    "sport_id": 1,
    "name": "Premier League",
    "abbr": "EPL",
    "country_code": "GB",
    "country_name": "England",
    "country_rank": 1,
    "api_id": "england-premier-league"
  }
}
```

**Errors:** `400 { "error": "..." }` if neither `all=true` nor `sport` is provided, or if `sport` is not a non-negative integer.

---

### `GET /api/events`

Returns events with their attached `markets`.

**Query params (matched in order of precedence):**

| Combination | Response shape |
| --- | --- |
| `sport={sportId}&league={leagueId}&event={eventId}` | Map keyed by `"<sport_id>:<league_id>:<event_id>"` |
| `sport={sportId}&league={leagueId}` | Map keyed by `"<sport_id>:<league_id>:<event_id>"` |
| `sport={sportId}` | Map keyed by `"<sport_id>:<league_id>:<event_id>"` |
| `all=true` | Array of grouped sports → leagues → upcoming events (10s cache) |

**Event object:**
```json
{
  "id": 12345,
  "league_id": 10,
  "sport_id": 1,
  "home_name": "Arsenal",
  "away_name": "Chelsea",
  "event_name": "Arsenal vs Chelsea",
  "start_time": 1735500000000,
  "api_id": "ext-12345",
  "home_score": null,
  "away_score": null,
  "markets": [
    {
      "id": 1,
      "event_id": 12345,
      "league_id": 10,
      "sport_id": 1,
      "period_id": 0,
      "player_id": 0,
      "player_name": "",
      "line_value": null,
      "last_odds": "[1.85,3.6,4.2]",
      "last_update": 1735499900000,
      "mkt_string": "ML",
      "operator": "YLmoSQiCt8UmM6f29DorWCx2CPqwij5XiFuWt38MnP8",
      "mint": "EPjFWdd5AufqSSqeM2qN1xzybapC8G4wEGGkZwyTDt1v"
    }
  ]
}
```

**Grouped response (`all=true`, `200`):**
```json
[
  {
    "id": 1,
    "name": "Soccer",
    "api_id": "football",
    "leagues": [
      {
        "id": 10,
        "sport_id": 1,
        "name": "Premier League",
        "abbr": "EPL",
        "country_code": "GB",
        "country_name": "England",
        "country_rank": 1,
        "api_id": "england-premier-league",
        "events": [ /* Event objects */ ]
      }
    ]
  }
]
```

**Errors:** `400 { "error": "..." }` if no valid query parameter combination is provided or if `sport` / `league` / `event` is not a non-negative integer.

---

### `GET /api/events/cards`

Lightweight batch lookup of event display names for bet cards.

**Query params:**

| Param | Required | Description |
| --- | --- | --- |
| `ids` | Yes | Comma-separated `sportId\|leagueId\|eventId` keys (non-negative integers, max **100** entries, deduplicated). |

**Response (`200`):** Array of matching events (unknown keys omitted):
```json
[
  {
    "id": 12345,
    "league_id": 10,
    "sport_id": 1,
    "home_name": "Arsenal",
    "away_name": "Chelsea",
    "event_name": "Arsenal vs Chelsea"
  }
]
```

**Errors:** `400 { "error": "..." }` if `ids` is missing, empty, exceeds 100 entries, or contains a malformed key.

---

### `GET /api/events/scores`

Batch lookup of match and period scores.

**Query params:**

| Param | Required | Description |
| --- | --- | --- |
| `ids` | Yes | Comma-separated `sportId\|leagueId\|eventId` keys (non-negative integers, max **100** entries, deduplicated). |
| `finalOnly` | No | `"true"` or `"false"`. When `"true"`, omits events where `final` is `false`. |

**Response (`200`):** Array in requested key order (unknown keys omitted):
```json
[
  {
    "id": 12345,
    "league_id": 10,
    "sport_id": 1,
    "home_name": "Arsenal",
    "away_name": "Chelsea",
    "event_name": "Arsenal vs Chelsea",
    "home_score": 2,
    "away_score": 1,
    "final": true,
    "periods": [
      {
        "period_id": 1,
        "home_score": 1,
        "away_score": 0,
        "is_void": 0,
        "final": true
      }
    ]
  }
]
```

- `final` is `true` only when both `home_score` and `away_score` are non-null. A score of `0` is a real score; `null` means not final yet.
- `is_void` is `1` when markets on that period are voided, otherwise `0`.

**Errors:** `400 { "error": "..." }` if `ids` is missing/malformed, exceeds 100 entries, or `finalOnly` is not `"true"`/`"false"`.

---

## Yano Labs API (`api.yanolabs.com` / `devapi.yanolabs.com`)

Off-chain service for the SPAMM aggregator.

- **HTTP:** `https://api.yanolabs.com` (mainnet, local port `3011`) / `https://devapi.yanolabs.com` (devnet, local port `3010`)
- **MM RFQ WebSocket:** `wss://api.yanolabs.com/ws/mm` (mainnet) / `wss://devapi.yanolabs.com/ws/mm` (devnet)

---

### `GET /api/betHistory`

Returns **closed** bets (`status` in `"claimed"`, `"cashed_out"`, `"reverted"`) for a user, newest first (`created_at DESC, id DESC`). Open bets should be loaded directly from chain.

**Query params:**

| Param | Required | Description |
| --- | --- | --- |
| `user` | Yes | User wallet address (base58). |
| `mint` | No | Filter to bets with a leg matching this token mint. |
| `operator` | No | Filter to bets with a leg matching this market operator address. |
| `limit` | No | Page size, integer `1..100` (default `50`). |
| `before` | No | Cursor `"<created_at>:<id>"` from the previous page's `next`. |

**Response (`200`):**
```json
{
  "accounts": [
    {
      "id": "<bet_pda_address>",
      "bet_id": "42",
      "type": "single",
      "user_address": "<user_pubkey>",
      "signal_signer": "11111111111111111111111111111111",
      "operator": "YLmoSQiCt8UmM6f29DorWCx2CPqwij5XiFuWt38MnP8",
      "mint": "EPjFWdd5AufqSSqeM2qN1xzybapC8G4wEGGkZwyTDt1v",
      "selections": [
        {
          "sport_id": 1,
          "league_id": 10,
          "event_id": "12345",
          "mkt_id": 1,
          "period_id": 0,
          "player_id": "0",
          "is_pregame": 1,
          "operator": "YLmoSQiCt8UmM6f29DorWCx2CPqwij5XiFuWt38MnP8",
          "mint": "EPjFWdd5AufqSSqeM2qN1xzybapC8G4wEGGkZwyTDt1v",
          "side": 0,
          "event_state_sequence": 0,
          "event_game_state": {
            "gamePhase": "Pregame",
            "homePrimary": 0,
            "awayPrimary": 0,
            "homeSecondary": 0,
            "awaySecondary": 0
          },
          "odds_scaled": "18500",
          "result": 1,
          "details": {
            "event_name": "Arsenal vs Chelsea",
            "home_name": "Arsenal",
            "away_name": "Chelsea",
            "start_time": 1735500000000,
            "home_score": 2,
            "away_score": 1,
            "final": true,
            "periods": []
          }
        }
      ],
      "amount_requested": 10000000,
      "amount_filled": 10000000,
      "min_odds_requested": 18000,
      "payout": 18500000,
      "freebet_id": 0,
      "promo_type": 0,
      "timestamp": 1735490000,
      "result": 1,
      "fillers": [
        {
          "address": "<mm_program_id>",
          "amount": 10000000,
          "odds_scaled": "18500"
        }
      ],
      "created_at": 1735490000,
      "created_sig": "<tx_sig>",
      "graded_at": 1735507200,
      "graded_sig": "<tx_sig>",
      "final_payout": 18500000,
      "claimed_at": 1735508000,
      "claimed_sig": "<tx_sig>",
      "last_update_slot": 473510000,
      "status": "claimed"
    }
  ],
  "next": "1735490000:<bet_pda_address>"
}
```

- `next` is `null` when there are no further pages.
- `signal_signer` is the System Program (`11111111111111111111111111111111`) when the bet had no signal signer.
- `selections[].details` is `null` if the operator has no plugin or the event could not be resolved.

**Errors:** `400 { "error": "..." }` on missing `user`, out-of-range `limit`, or malformed `before`.

---

### `GET /api/cashoutEscrows`

Returns cashout escrow records for a user across all statuses (`"open"`, `"claimed"`, `"reverted"`), newest first.

**Query params:** Same as `GET /api/betHistory` (`user` required; `mint`, `operator`, `limit`, `before` optional).

**Response (`200`):**
```json
{
  "accounts": [
    {
      "id": "<escrow_pda_address>",
      "orig_bet_id": "42",
      "cashout_id": "1",
      "type": "single",
      "owner_address": "<user_pubkey>",
      "operator": "YLmoSQiCt8UmM6f29DorWCx2CPqwij5XiFuWt38MnP8",
      "mint": "EPjFWdd5AufqSSqeM2qN1xzybapC8G4wEGGkZwyTDt1v",
      "amount": 10000000,
      "payout_removed": 18500000,
      "payment": 12000000,
      "market_maker": "<mm_program_id>",
      "timestamp": 1735495000,
      "created_at": 1735495000,
      "created_sig": "<tx_sig>",
      "claimed_at": 1735495060,
      "claimed_sig": "<tx_sig>",
      "last_update_slot": 473512000,
      "status": "claimed"
    }
  ],
  "next": null
}
```

**Errors:** `400 { "error": "..." }` on missing `user` or invalid pagination params.

---

### `GET /api/events`

Looks up archived event details (including final scores once finalized) for a specific market operator. Missing events and final scores for started events are lazily fetched from the operator API and persisted.

**Query params:**

| Param | Required | Description |
| --- | --- | --- |
| `operator` | Yes | Market operator address (Yano: `YLmoSQiCt8UmM6f29DorWCx2CPqwij5XiFuWt38MnP8`). |
| `ids` | Yes | Comma-separated `sport\|league\|event` keys, max **100** entries, deduplicated (`event` cannot be `"0"`). |

**Response (`200`):**
```json
{
  "events": [
    {
      "sport_id": 1,
      "league_id": 10,
      "event_id": "12345",
      "event_name": "Arsenal vs Chelsea",
      "home_name": "Arsenal",
      "away_name": "Chelsea",
      "start_time": 1735500000000,
      "home_score": 2,
      "away_score": 1,
      "final": true,
      "periods": []
    }
  ]
}
```

Events that cannot be found are omitted from `events`.

**Errors:** `400 { "error": "..." }` on missing/unknown `operator`, missing/malformed `ids`, or `> 100` keys.

---

### `POST /api/rfq`

Fans out a single-bet or parlay RFQ to all connected authenticated market makers on `/ws/mm` and collects signed quotes for up to **2,000 ms** (returning early once every connected MM replies).

**Request body (`application/json`):**
```json
{
  "user": "<user_pubkey>",
  "betId": "42",
  "amount": "10000000",
  "isNegated": false,
  "selections": [
    {
      "marketId": {
        "eventId": { "event": "12345", "league": 10, "sport": 1 },
        "player": "0",
        "mkt": 1,
        "period": 0,
        "operator": "YLmoSQiCt8UmM6f29DorWCx2CPqwij5XiFuWt38MnP8",
        "mint": "EPjFWdd5AufqSSqeM2qN1xzybapC8G4wEGGkZwyTDt1v"
      },
      "side": 0,
      "eventStateSequence": 0,
      "eventGameState": {
        "gamePhase": "Pregame",
        "homePrimary": 0,
        "awayPrimary": 0,
        "homeSecondary": 0,
        "awaySecondary": 0
      }
    }
  ]
}
```

- `selections` must contain `1` (single) to `40` (parlay) entries.
- `betId`, `amount`, `eventId.event`, and `player` are decimal integer strings.

**Response (`200`):**
```json
{
  "requestId": "<uuid>",
  "quotes": [
    {
      "mmProgramId": "<mm_program_id>",
      "maxStake": "50000000",
      "oddsScaled": "18500",
      "offerExpiry": 1735490120,
      "makerSalt": "987654321",
      "signature": "<base64_64_byte_ed25519_sig>",
      "legOddsScaled": ["18500"]
    }
  ],
  "timedOut": false,
  "mmCount": 1
}
```

- `mmCount` is the number of MM sockets the request was sent to. If `0`, returns immediately with `quotes: []`, `timedOut: false`.
- `offerExpiry` is Unix seconds. See [RFQ Signing Spec](rfq-signing-spec.md) for signature preimage formats.

**Errors:** `400 { "error": "..." }` on invalid JSON or schema validation failure.

---

### `POST /api/rfq/cashout`

Fans out a single-bet or parlay cashout RFQ to all connected MMs and collects signed cashout quotes for up to **2,000 ms**.

**Request body (`application/json`):**
```json
{
  "user": "<user_pubkey>",
  "origBetId": "42",
  "cashoutId": "1",
  "amount": "10000000",
  "minPayout": "11500000",
  "snapshots": [
    {
      "eventStateSequence": 3,
      "eventGameState": {
        "gamePhase": "InPlay",
        "homePrimary": 1,
        "awayPrimary": 0,
        "homeSecondary": 0,
        "awaySecondary": 0
      }
    }
  ],
  "marketId": { /* optional MarketIdJson for single-bet cashout context */ },
  "side": 0
}
```

- `snapshots` must contain `1` to `40` entries (1 for single cashout, 1 per leg for parlay cashout).
- `marketId` and `side` are optional.

**Response (`200`):**
```json
{
  "requestId": "<uuid>",
  "quotes": [
    {
      "mmProgramId": "<mm_program_id>",
      "maxPayment": "12000000",
      "offerExpiry": 1735495120,
      "makerSalt": "987654322",
      "signature": "<base64_64_byte_ed25519_sig>"
    }
  ],
  "timedOut": false,
  "mmCount": 1
}
```

**Errors:** `400 { "error": "..." }` on invalid JSON or schema validation failure.

---

### `GET /api/solfreeAddress`

Returns the public key of the SOL-free fee-payer signer. Clients set this address as the transaction fee payer (account 0) before signing and submitting via `POST /api/solfree/send`.

**Response (`200`):**
```json
{
  "address": "<solfree_fee_payer_pubkey>"
}
```

**Errors:** `503 { "error": "sol-free signer is not loaded" }` if the keypair is unavailable.

---

### `POST /api/solfree/send`

Verifies a user-signed transaction, co-signs it with the SOL-free fee payer, and submits it to Solana (`preflightCommitment: "confirmed"`).

**Request body (`application/json`):**
```json
{
  "tx": "<base64_encoded_user_signed_wire_transaction>"
}
```

**Response (`200`):**
```json
{
  "success": true,
  "signature": "<solana_tx_signature>"
}
```

**Errors:**
- `400 { "success": false, "error": "..." }` — invalid body, policy rejection, missing user signature, or preflight/send failure (includes decoded SPAMM error messages when applicable).
- `500 { "success": false, "error": "internal server error" }` — unexpected server error.

**Validation rules enforced before co-signing:**
- No Address Lookup Tables (ALTs).
- Transaction fee payer (static account `0`) must be the SOL-free signer.
- Version 1 transactions must not set a non-zero `priorityFeeLamports` (base fee only).
- All non-fee-payer required signers (static accounts `1..numSignerAccounts - 1`) must already have signatures attached.
- Every instruction must be one of:
  - A whitelisted SPAMM aggregator user instruction (`fillBet`, `fillParlay`, `fillRfqBet`, `fillRfqParlay`, `freebetFill*`, `boostedFill*`, `fillCashout`, `fillParlayCashout`, `fillRfqCashout`, `fillRfqParlayCashout`, `claimCashoutEscrow`, `revertCashout`, `settleBet`, `settleParlay`, `settleFreebet`, `settleFreebetParlay`, `settleBoostedBet`, `settleBoostedParlay`) with account `0` set to the SOL-free signer.
  - A Lighthouse assertion instruction (`L2TExMFKdjpN9kozasaurPirfHy9P8sbXoAN1qA3S95`).
  - *(Devnet only)* The devnet USDC faucet program (`4sN8PnN2ki2W4TFXAfzR645FWs8nimmsYeNtxM8RBK6A`).

---

### `POST /api/airdrop/sol` *(Devnet only)*

Transfers `0.05 SOL` from the donor wallet to `user` and waits for `confirmed` commitment. Returns `404` on mainnet.

**Input:** JSON body `{ "user": "<address>" }` (or query param `user={address}`).

**Response (`200`):**
```json
{
  "success": true,
  "signature": "<solana_tx_signature>"
}
```

**Errors:**
- `400 { "success": false, "error": "..." }` — missing or invalid `user` address.
- `500 { "success": false, "error": "..." }` — RPC/signing failure.

---

### `POST /api/airdrop/usdc` *(Devnet only)*

Creates the recipient's USDC ATA if needed and transfers `1 USDC` (`1_000_000` base units), limited to **one claim per wallet address**. Returns `404` on mainnet.

**Input:** JSON body `{ "user": "<address>" }` (or query param `user={address}`).

**Response (`200`):**
```json
{
  "success": true,
  "signature": "<solana_tx_signature>"
}
```

**Errors:**
- `400 { "success": false, "error": "..." }` — missing/invalid `user` address or `"user already claimed airdrop"`.
- `500 { "success": false, "error": "..." }` — RPC/signing failure (pending claim lock is released on failure).

---

### `WS /ws/mm` — Market Maker RFQ Hub

WebSocket endpoint for registered market makers to receive RFQ requests and return signed quotes.

#### 1. Authentication (`mm.hello`)

Immediately after connecting, the MM must send a signed `mm.hello` message:

```json
{
  "type": "mm.hello",
  "mmProgramId": "<mm_program_id>",
  "rfqSigner": "<rfq_signer_pubkey>",
  "timestamp": 1735490000,
  "signature": "<base64_64_byte_ed25519_sig>"
}
```

- **Signature preimage** (UTF-8, newline-separated):
  ```text
  spamm.rfq.mm.hello.v1
  <mmProgramId>
  <rfqSigner>
  <timestamp>
  ```
- **Checks performed:**
  - `|now - timestamp| <= 60` seconds; each signature is rejected on replay for 120 seconds.
  - `mmProgramId` is in the aggregator's on-chain `mm_list`, has a valid `mm_info` PDA, and is not `blacklisted`.
  - `MmAccountConfig.rfqSigner` on the MM program matches `rfqSigner` and is not the System Program. (On-chain RPC lookups are cached for 10 minutes.)
  - Ed25519 signature verifies against `rfqSigner`.
- **Connection replacement:** Only one socket is kept per `mmProgramId`. A new valid `mm.hello` closes the previous socket with close code `4000`.

**Server acknowledgement (`mm.hello.ack`):**
```json
{
  "type": "mm.hello.ack",
  "mmProgramId": "<mm_program_id>",
  "rfqSigner": "<rfq_signer_pubkey>"
}
```

#### 2. Receiving Requests (Server → MM)

- **Bet / parlay RFQ (`rfq.request`):** Same fields as `POST /api/rfq` plus `type: "rfq.request"` and `requestId`.
- **Cashout RFQ (`rfq.cashout.request`):** Same fields as `POST /api/rfq/cashout` plus `type: "rfq.cashout.request"` and `requestId`.

#### 3. Sending Quotes (MM → Server)

- **Bet / parlay quote (`rfq.quote`):**
  ```json
  {
    "type": "rfq.quote",
    "requestId": "<uuid>",
    "mmProgramId": "<mm_program_id>",
    "maxStake": "50000000",
    "oddsScaled": "18500",
    "offerExpiry": 1735490120,
    "makerSalt": "987654321",
    "signature": "<base64_64_byte_ed25519_sig>",
    "legOddsScaled": ["18500"]
  }
  ```
  - `maxStake` and `oddsScaled` must be `> 0`.
  - `legOddsScaled` entries must be `>= 0` (`0` for negated parlays) and `legOddsScaled.length` must equal the request's `selections.length`.
  - Only the first valid quote per MM per `requestId` is accepted.

- **Cashout quote (`rfq.cashout.quote`):**
  ```json
  {
    "type": "rfq.cashout.quote",
    "requestId": "<uuid>",
    "mmProgramId": "<mm_program_id>",
    "maxPayment": "12000000",
    "offerExpiry": 1735495120,
    "makerSalt": "987654322",
    "signature": "<base64_64_byte_ed25519_sig>"
  }
  ```
  - `maxPayment` must be `> 0`.

To decline an RFQ, simply do not send a reply.

#### 4. Protocol Errors (Server → MM)

```json
{
  "type": "error",
  "error": "<reason>"
}
```

After **5** protocol errors on a socket, the server closes the connection with code `1008` (`too many protocol errors`).

---

## Related Docs

- [RFQ Signing Spec](rfq-signing-spec.md)
- [ID System](id-system.md)
- [RFQ Market Maker Template](../../template_market_maker_rfq/README.md)
