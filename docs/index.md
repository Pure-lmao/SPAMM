# SPAMM Documentation

SPAMM (**Sports Programmatic Automated Market Makers**) is an on-chain sportsbook aggregator and market-making framework on Solana. Bettors get best-execution across competing market makers; market makers plug in their own pricing programs and get on-chain liability netting with a single settlement interface.

All TypeScript examples use **`@solana/kit`** (never `@solana/web3.js`).

## Start here

| If you are… | Start with | Then explore |
| --- | --- | --- |
| **Building a frontend or bot** | [Place your first bet](tutorials/frontend-first-bet.md) | [RFQ signing spec](reference/rfq-signing-spec.md) · [TypeScript SDK](reference/ts-sdk-reference.md) · [ID system](reference/id-system.md) · [Yano APIs (WIP/TBD)](reference/yano-apis.md) |
| **Running a market maker** | [Deploy your first market maker](tutorials/mm-deploy-first-maker.md) | [MM CPI spec](reference/mm-cpi-spec.md) · [First Mode 1 proof](tutorials/mm-first-mode1-proof.md) · [Netting Explainer](../Netting-Explainer.md) |
| **Building or tuning a netting prover** | [Netting Explainer](../Netting-Explainer.md) | [Prover crate README](../portfolio_prover/README.md) · [Mode 1 wire spec](reference/mode1-wire-spec.md) · [Limits & budgets](reference/limits-and-budgets.md) |
| **Grading results or running promos** | [Instructions](reference/instructions.md) | [Accounts](reference/accounts.md) · [ID system](reference/id-system.md) · [Errors](reference/errors.md) |
| **Getting the architecture fast (or using an AI agent)** | [System Overview](../SYSTEM_OVERVIEW.md) | [Program IDs & PDAs](reference/program-ids-and-pdas.md) · [Formal Solvency Proofs](../formal/Solvency.lean) |

## Quick reference

- **Aggregator Program ID (mainnet & devnet):** `yanoV1SiWVpRFErBBGZiYp6LeRPM1X4CrfFKQZ1DU7k`
- **Units:** Token amounts are SPL base units (e.g. `1_000_000` = 1 USDC). Odds are scaled by `10_000` (`2.50x` = `25_000`).
- **Lookups:** [Program IDs & PDAs](reference/program-ids-and-pdas.md) · [MM CPI Spec](reference/mm-cpi-spec.md) · [Instructions](reference/instructions.md) · [Accounts](reference/accounts.md) · [Mode 1 Wire Spec](reference/mode1-wire-spec.md) · [ID System](reference/id-system.md) · [Yano APIs (WIP/TBD)](reference/yano-apis.md) · [Errors](reference/errors.md)
