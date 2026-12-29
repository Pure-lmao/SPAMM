# SPAMM — Sports Programmatic Automated Market Makers

A **Sports Programmatic Automated Market Maker (SPAMM)** is an on-chain Solana program that quotes sports bets. Inspired by prop AMMs on Solana, SPAMMs compete on-chain for bettor flow so that odds tighten and eventually beat traditional sportsbooks—accessible to bettors in a single transaction via this aggregator.

For a non-technical motivation, see [Why-SPAMMs.md](Why-SPAMMs.md). For an AI-agent and contributor architecture map, see [SYSTEM_OVERVIEW.md](SYSTEM_OVERVIEW.md).

---

## How It Works

This repository contains the **SPAMM Aggregator** program, TypeScript SDK (`@solana/kit`), standalone Mode 1 **portfolio prover** (`portfolio_prover`), **Lean 4 formal solvency proofs** (`formal/Solvency.lean`), and starter **SPAMM market-maker templates** (Pinocchio and Anchor).

- **On-Chain Auctions:** Any frontend or bot can query integrated SPAMMs via `get_quote` / `get_quote_parlay` and submit a fill transaction with the top quotes (up to 5 MMs for singles; 1 MM for parlays). The aggregator re-quotes on-chain at execution time and fills best-to-worst odds, preventing quote spoofing.
- **Off-Chain RFQ:** Market makers can also sign firm off-chain ed25519 quotes (keyed by their on-chain `rfq_signer`), supporting singles and up to 40-leg parlays (including **negated parlays**, where the bettor wins if *any* leg loses) with per-offer replay protection (`maker_salt`) in `mm_info`.
- **On-Chain Liability Custody & Netting:** Bettor stakes and MM profit collateral pool in a per-`(mm, mint)` **liability ATA** controlled by the aggregator's encumbrance PDA. Vaults choose **Mode 0** (instant per-event scoreline grids / 2D staircases / fight grids), **Mode 1** (asynchronous whole-portfolio streaming proofs across singles, SGPs, props, and cross-game parlays), or **Mode 2 Hybrid** (per-ticket routing with live Mode 0 ↔ Mode 1 migration and route freezes). See [Netting-Explainer.md](Netting-Explainer.md).
- **Cashout, Freebets & Boosts:** Bettors can cash out singles or parlays (auction or RFQ, with instant self-fill netting). Promo issuers can fund **freebets** (issuer funds stake; profit to user, stake back to issuer on win) and **odds boosts** (user funds stake; issuer pays extra profit on win), optionally scoped to specific operators and market makers.
- **Permissionless Settlement:** Each `MarketId` embeds a **market operator** pubkey who posts write-once `EventResultPda` (score/fight-derived markets), `MarketResultPda` (player props / non-score markets), and append-only `EventSeqPda` (live sequence cutoffs), plus live-only `rollback_bet`. Anyone can apply results and settle tickets deterministically.

### Example SPAMM Strategies

- Quote major leagues tightly from an odds feed with basic vig and inventory skew.
- Specialize in one league (e.g., NBA or NFL) or originate proprietary lines to build positions without leaking alpha.
- Focus on smaller leagues, esports, or parlays / same-game parlays (SGPs) using custom correlation tables in Event State PDAs.
- Offer targeted odds boosts or exclusive freebet fills for a frontend's users.
- Mirror external orderbooks into Market Data PDAs and quote against them.
- Launch custom niche markets with your own market operator key and SPAMM—markets are just IDs, not permissioned by the aggregator.

---

## Quickstart by Role

| I want to… | Start here | Reference & Code |
| --- | --- | --- |
| **Build a frontend or betting bot** | [Place your first bet](docs/tutorials/frontend-first-bet.md) | [TypeScript SDK](docs/reference/ts-sdk-reference.md) · [RFQ Signing Spec](docs/reference/rfq-signing-spec.md) · [ID System](docs/reference/id-system.md) |
| **Build and deploy a SPAMM market maker** | [Deploy your first market maker](docs/tutorials/mm-deploy-first-maker.md) | [MM CPI Spec](docs/reference/mm-cpi-spec.md) · [Pinocchio Template](template_market_maker_pinocchio/README.md) · [Anchor Template](template_market_maker_anchor/README.md) |
| **Understand netting or build a custom prover** | [Netting Explainer & Solver Guide](Netting-Explainer.md) | [Prover Crate README](portfolio_prover/README.md) · [First Mode 1 Proof](docs/tutorials/mm-first-mode1-proof.md) · [Mode 1 Wire Spec](docs/reference/mode1-wire-spec.md) |
| **Explore the full protocol spec (or onboard an AI agent)** | [System Overview](SYSTEM_OVERVIEW.md) | [Docs Index](docs/index.md) · [Instructions](docs/reference/instructions.md) · [Accounts](docs/reference/accounts.md) · [Errors](docs/reference/errors.md) · [Limits & Budgets](docs/reference/limits-and-budgets.md) |

---

## Roles

| Role | Description |
| --- | --- |
| **Aggregator** | Solana program (`no_std` Pinocchio) that routes fills, custodies MM liability, verifies netting proofs, and settles tickets. |
| **Admin** | Aggregator config authority. Can pause the program, blacklist/unblacklist MMs, approve netting operators, and act as grading fallback. |
| **Market Operator** | Pubkey embedded in `MarketId`. Publishes market IDs and posts immutable Result PDAs and live `EventSeqPda` cutoffs. Permissionless to create; just needs an MM and a frontend. |
| **Market Maker (MM)** | Runs a SPAMM program, updates on-chain Event/Market Data PDAs (or signs off-chain RFQs), and optionally runs a Mode 1 prover. |
| **SPAMM** | Solana program implementing the [MM CPI contract](docs/reference/mm-cpi-spec.md) (`get_quote`, `fill_bet_quote`, etc.). Quote CPIs must **never** return an error. |
| **Frontend** | Displays markets, fetches quotes/RFQs, constructs Solana transactions, and may act as `Feepayer` or `Promo Issuer`. |
| **Feepayer** | Pays transaction fees and ticket PDA rent; rent is returned on settlement. |
| **Promo Issuer** | Funds freebets and odds boosts, optionally restricted to specific operators and MMs. |

---

## Deployment

- **Aggregator Program ID (devnet & mainnet):** `yanoV1SiWVpRFErBBGZiYp6LeRPM1X4CrfFKQZ1DU7k`
- **Live Frontend:** [automaticsportsmarkets.com](https://automaticsportsmarkets.com)
- **Devnet USDC Mint:** `Gh9ZwEmdLJ8DscKNTkTqPbNwLNNBjuSzaG9Vp2KGtKJr` ([SPL faucet](https://spl-token-faucet.com/), [SOL faucet](https://faucet.solana.com/))

On devnet, breaking changes are to be expected and the aggregator admin can close devnet PDAs via devnet-only tooling (`254`/`255`, compiled out on mainnet).

Contact `pure_lmao` on [X](https://x.com/pure_lmao) / [Discord](https://discord.com/users/223573305410584577) / [Telegram](https://t.me/pure_lmao) for feedback or updates if you are building a SPAMM or frontend.

## Fees and Rebates

There are currently no protocol fees or rebates. Market makers profit directly from their spread and pricing edge. If a fee is introduced in the future based on live data, it will be a small percentage of settled profit.

---

## Repository Layout

| Path | Description |
| --- | --- |
| [`aggregator/program/`](aggregator/program/) | Pinocchio (`no_std`) SPAMM Aggregator program + Mollusk SBF integration suite + `proptest` solvency fuzzer |
| [`aggregator/sdk/ts/`](aggregator/sdk/ts/) | TypeScript SDK built on `@solana/kit` (codecs, instruction builders, PDA helpers, RFQ signers/verifiers, account readers) |
| [`portfolio_prover/`](portfolio_prover/) | Standalone Rust Mode 1 portfolio prover (`spamm-prover`): `NRB1`/inner-ix indexer, `BookMirror`, island solver, CU/wire tx packer |
| [`formal/Solvency.lean`](formal/Solvency.lean) | Machine-checked Lean 4 formal solvency proofs (Mode 0, Mode 1 DFS, async catch-up, Mode 2 migration, cached islands, settlement order) |
| [`template_market_maker_rfq/`](template_market_maker_rfq/README.md) | RFQ-only Pinocchio SPAMM starter template + TS SDK |
| [`template_market_maker_pinocchio/`](template_market_maker_pinocchio/README.md) | Recommended minimal Pinocchio SPAMM starter template + TS SDK |
| [`template_market_maker_anchor/`](template_market_maker_anchor/README.md) | Illustrative Anchor port of the SPAMM starter template |
| [`market_maker/`](market_maker/) | Legacy example SPAMM used by the Mollusk integration harness |
| [`docs/`](docs/index.md) | Full protocol reference, wire specs, and step-by-step tutorials |

---

## Testing & Verification

### 1. Mollusk SBF Integration Tests (`aggregator/program/`)
Requires the Solana/Agave toolchain with `cargo build-sbf` on `PATH`. Build both programs from the repo root:

```powershell
cargo build-sbf --arch v3 --manifest-path aggregator/program/Cargo.toml --features devnet
cargo build-sbf --arch v3 --manifest-path market_maker/program/Cargo.toml
```

For mainnet deploys, build the aggregator with `--no-default-features --features bpf-entrypoint,mainnet`.

Run the Mollusk suite (`--test-threads=1` recommended on Windows):

```powershell
cargo test --manifest-path aggregator/program/Cargo.toml --features test-sbf --test spamm_mollusk -- --test-threads=1
```

### 2. Standalone Mode 1 Prover Unit Tests (`portfolio_prover/`)

```powershell
cargo test --manifest-path portfolio_prover/Cargo.toml
```

### 3. Native `proptest` Solvency Fuzzing (`aggregator/program/`)

```powershell
cargo test --manifest-path aggregator/program/Cargo.toml --test fuzz_solvency
```

### 4. TypeScript SDK (`aggregator/sdk/ts/`)

```powershell
cd aggregator/sdk/ts && bun run check && bun run build
```

### 5. Formal Solvency Proofs (`formal/Solvency.lean`)

```powershell
lean formal/Solvency.lean
```

---

## License

- **Core Protocol (Aggregator, SDK, Formal Proofs):** Licensed under **CC-BY-NC-4.0** (Non-Commercial).
- **Market Maker Templates & Portfolio Prover (`template_market_maker_rfq`, `template_market_maker_pinocchio`, `template_market_maker_anchor`, `market_maker`, `portfolio_prover`):** May be modified and used **commercially** by market makers building, deploying, quoting, and proving vaults on the SPAMM platform.

See [`LICENSE`](LICENSE) for full terms and scope.

---

## Token

There is no token. I'm only saying this because people made a token claiming to be a previous project claiming to be real and hopefully this stops it happening here.
