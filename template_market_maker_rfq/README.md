# SPAMM RFQ-Only Market Maker Template (Pinocchio)

Minimal, ready-to-compile Pinocchio (`no_std`) market maker template built specifically for **off-chain RFQ quoting** (singles, parlays, negated parlays, single cashouts, and parlay cashouts).

Unlike `template_market_maker_pinocchio`, this template:
- Initializes `MmAccountConfig.allow_rfq_without_pdas = true` so you never need to create or maintain on-chain `EventState` or `MmMarketData` PDAs.
- Derives its `["config"]` PDA dynamically from the runtime program ID, so you can compile and deploy with any keypair without editing Rust source.
- Declines all on-chain auction quote CPIs (`120`, `122`, `140`, `142`) with `Ok(())` + zeroed return data (per the [MM CPI Spec](../docs/reference/mm-cpi-spec.md)) so multi-MM auction proxies never fail.
- Includes a TypeScript SDK (`sdk/ts/`) and a ready-to-wire Bun backend (`backend/`) for WebSocket auth, quote validation/signing, and on-chain setup.

## Layout

```text
template_market_maker_rfq/
├── program/          Pinocchio no_std Solana program (RFQ fills + admin + zero-quote stubs)
├── sdk/ts/           TypeScript SDK (@solana/kit) for program instructions, readers, and aggregator wrappers
└── backend/          Bun RFQ WebSocket worker, pricing scaffold, RPC helpers, and setup CLI
```

## On-Chain Instructions

| Disc | Instruction | Caller | Notes |
| ---: | --- | --- | --- |
| `100` | `init_program` | MM admin | Creates `["config"]` with `allow_rfq_without_pdas = true` |
| `101` | `set_rfq_signer` | MM admin | Rotates `rfq_signer` on `["config"]` |
| `102` | `create_token_account` | MM admin | Creates config-owned collateral ATA for one mint |
| `103` | `set_allow_rfq_without_pdas` | MM admin | Toggles `allow_rfq_without_pdas` (`0` / `1`) |
| `120` / `122` / `140` / `142` | Auction quote CPIs | Aggregator / proxy | Always return `Ok(())` with zeroed return data |
| `130` | `fill_bet_rfq` | Aggregator CPI | Transfers `amount_to_send` from collateral ATA to liability ATA |
| `131` | `fill_parlay_rfq` | Aggregator CPI | Transfers `amount_to_send` from collateral ATA to liability ATA |
| `144` | `fill_cashout_rfq` | Aggregator CPI | Transfers `amount_to_send` from collateral ATA to payment dest |
| `145` | `fill_cashout_parlay_rfq` | Aggregator CPI | Transfers `amount_to_send` from collateral ATA to payment dest |
| `150` | `withdraw` | MM admin | Withdraws full balance (empty data) or exact `u64` LE amount |

## Quickstart

### 1. Build and Deploy the Program

From the repository root:

```bash
cargo build-sbf --arch v3 --manifest-path template_market_maker_rfq/program/Cargo.toml
```

Generate deploy, admin, and RFQ signer keypairs (stored under the gitignored `program/keys/` directory):

```bash
solana-keygen new --no-bip39-passphrase -o template_market_maker_rfq/program/keys/program-keypair.json
solana-keygen new --no-bip39-passphrase -o template_market_maker_rfq/program/keys/admin-keypair.json
solana-keygen new --no-bip39-passphrase -o template_market_maker_rfq/program/keys/rfq-signer-keypair.json
```

Deploy to your target cluster (devnet shown):

```bash
solana program deploy \
  --url devnet \
  --keypair template_market_maker_rfq/program/keys/admin-keypair.json \
  --program-id template_market_maker_rfq/program/keys/program-keypair.json \
  template_market_maker_rfq/program/target/deploy/spamm_template_market_maker_rfq.so
```

Note the deployed **Program ID** printed by `solana program deploy`.

### 2. Configure the Backend

```bash
cd template_market_maker_rfq/sdk/ts && bun install
cd ../../backend && bun install
cp .env.example .env
```

Edit `backend/.env` and set `MM_PROGRAM_ID` (and `SPAMM_NETWORK` / keypair paths / RPC URL if needed).

### 3. Initialize, Register, and Fund Collateral

Run the setup CLI from `template_market_maker_rfq/backend/`:

```bash
# 1. Create MM config PDA (allow_rfq_without_pdas = true) and collateral ATA
bun run setup init

# 2. Register on the aggregator and open the default mint vault
bun run setup register

# 3. Inspect addresses, balances, and blacklist state
bun run setup status
```

Send collateral tokens (e.g., USDC) to the **Collateral ATA** printed by `bun run setup status`, and have the aggregator authority activate your MM (`set_mm_blacklist(mm, false)`).

To use Mode 1 streaming netting or Mode 2 Hybrid on an empty vault:

```bash
bun run setup set-portfolio-mode 1
```

### 4. Plug In Your Pricing Logic

Open `backend/src/pricing.ts` and implement `defaultRfqPricer` (`RfqPricer`):
- `priceSingleBet(req, ctx)` — returns `{ maxStake, oddsScaled, offerTtlSecs? }` or `null` to decline.
- `priceParlay(req, ctx)` — returns `{ maxStake, oddsScaled, legOddsScaled, offerTtlSecs? }` or `null`. For standard parlays, `oddsScaled` must match `parlayOddsFromLegs(legOddsScaled)`. For negated parlays (`req.isNegated === true`), every entry in `legOddsScaled` must be `0n`.
- `priceCashoutSingle(req, ctx)` — receives the fetched on-chain `BetAccountData` and `proportionalPayout`; returns `{ maxPayment, offerTtlSecs? }` or `null`.
- `priceCashoutParlay(req, ctx)` — receives the fetched on-chain `ParlayBetAccountData` and `proportionalPayout`; returns `{ maxPayment, offerTtlSecs? }` or `null`.

`backend/src/rfqClient.ts` handles:
- Startup verification of on-chain `rfq_signer`, `allow_rfq_without_pdas`, and blacklist status.
- Authenticated `mm.hello` WebSocket handshake and automatic reconnects.
- Defensive validation of every pricing decision before signing.
- Canonical Ed25519 signing for all four RFQ message kinds with fresh `makerSalt` values.

### 5. Run the RFQ Worker

```bash
cd template_market_maker_rfq/backend
bun run rfq
```

## Related Docs

- [MM CPI Spec](../docs/reference/mm-cpi-spec.md)
- [RFQ Signing Spec](../docs/reference/rfq-signing-spec.md)
- [ID System](../docs/reference/id-system.md)
- [Deploy your first market maker](../docs/tutorials/mm-deploy-first-maker.md)

## License

This template may be used commercially by market makers building and quoting on the SPAMM platform. See [`LICENSE`](../LICENSE).
