# SPAMM Documentation

SPAMM (**Sports Programmatic Automated Market Makers**) is an on-chain sportsbook aggregator and market-making framework on Solana. Bettors get best-execution across competing market makers; market makers plug in their own pricing programs and get on-chain liability netting with a single settlement interface.

All TypeScript examples use **`@solana/kit`** (never `@solana/web3.js`).

## Start here

| If you are… | Start with | Then explore |
| --- | --- | --- |
| **Building a frontend or bot** | [Place your first bet](tutorials/frontend-first-bet.md) | [RFQ signing spec](reference/rfq-signing-spec.md) · [TypeScript SDK](reference/ts-sdk-reference.md) · [ID system](reference/id-system.md) |
| **Running a market maker** | [Deploy your first market maker](tutorials/mm-deploy-first-maker.md) | [First Mode 1 proof](tutorials/mm-first-mode1-proof.md) · [Mode 1 wire spec](reference/mode1-wire-spec.md) · [Netting Explainer](../Netting-Explainer.md) |
| **Grading results or running promos** | [Instructions](reference/instructions.md) | [Accounts](reference/accounts.md) · [ID system](reference/id-system.md) · [Errors](reference/errors.md) |
| **Checking limits & specs** | [Limits and budgets](reference/limits-and-budgets.md) | [Program IDs & PDAs](reference/program-ids-and-pdas.md) · [Mode 1 wire spec](reference/mode1-wire-spec.md) |

## Quick reference

- **Aggregator Program ID (mainnet & devnet):** `yanoV1SiWVpRFErBBGZiYp6LeRPM1X4CrfFKQZ1DU7k`
- **Units:** Token amounts are SPL base units (e.g. `1_000_000` = 1 USDC). Odds are scaled by `10_000` (`2.50x` = `25_000`).
- **Lookups:** [Program IDs & PDAs](reference/program-ids-and-pdas.md) · [Instructions](reference/instructions.md) · [Accounts](reference/accounts.md) · [ID System](reference/id-system.md) · [Errors](reference/errors.md)
