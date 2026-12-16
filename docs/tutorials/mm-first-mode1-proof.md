# Your first Mode 1 proof

In this tutorial you will switch a market-maker vault to Mode 1, fill two opposing bets, and run `spamm-prover` to cut locked collateral from 4 tokens down to 2.

**Prerequisites:** You have completed [Deploy your first market maker](mm-deploy-first-maker.md), your vault is empty (`encumbrance == 0`, `open_cashout_tickets == 0`), and you have Rust installed.

## 1. Build `spamm-prover`

From the repository root:

```bash
cargo build --release -p portfolio_prover --bin spamm-prover
```

## 2. Switch your vault to Mode 1

Mode switches are only allowed on an empty vault. Pass `1` (`PORTFOLIO_MODE_STREAMING`) to `getSetVaultPortfolioModeIx`:

```ts
import { getSetVaultPortfolioModeIx, getMmEncumbranceData } from 'spamm-aggregator-sdk';

const ix = await getSetVaultPortfolioModeIx(admin.address, mmProgram, mint, 1);
await send([ix], admin);

const enc = await getMmEncumbranceData(rpc, mmProgram, mint);
console.log('mode:', enc.portfolioMode); // 1
```

## 3. Fill two opposing bets

Place 1 token at `2.00x` on Home (`side = 0`) and 1 token at `2.00x` on Away (`side = 1`). Mode 1 fills do not use a `NettingPda`, so pass `hasActiveNetting = false`:

```ts
import { getFillBetIx } from 'spamm-aggregator-sdk';

const pregame = { gamePhase: 'PG', homePrimary: 0, awayPrimary: 0, homeSecondary: 0, awaySecondary: 0 };

for (const [betId, side] of [[2n, 0], [3n, 1]] as const) {
   const ix = await getFillBetIx(
      {
         betId,
         marketId,
         side,
         amount: 1_000_000n,
         minOddsScaled: 19_000n,
         eventStateSequence: 1,
         eventGameState: pregame,
      },
      admin.address,
      admin.address,
      [mmProgram],
      false,
   );
   await send([ix], admin);
}
```

At this point, `enc.encumbrance` is `4_000_000` (4 tokens — both full payouts reserved until a proof lands).

## 4. Dry-run with `plan`

`plan` reads on-chain state and `NV1L` logs without sending any transactions:

```bash
./target/release/spamm-prover plan \
  --mm "$MM_PROGRAM" \
  --mint "$MINT" \
  --rpc http://127.0.0.1:8899
```

You should see `encumbrance=4000000 -> projected=2000000 (savings=2000000, ...)`. Because only one side can win (and a cancellation refunds both 1-token stakes), the true worst case is 2 tokens.

## 5. Run one proof cycle

```bash
./target/release/spamm-prover run --once \
  --mm "$MM_PROGRAM" \
  --mint "$MINT" \
  --keypair ~/.config/solana/spamm-admin.json \
  --rpc http://127.0.0.1:8899 \
  --min-savings 0
```

The prover automatically snapshots the vault, syncs the two `NV1L` fill deltas (atomically via `apply_log_delta` for single-tx syncs, or staged via `DeltaStagePda` for multi-tx catch-ups), proves the 1-island book, and finalizes the session. All Mode 1 proving instructions must be signed by `mm_admin` (or `config.authority`).

## 6. Confirm encumbrance dropped

```ts
const enc = await getMmEncumbranceData(rpc, mmProgram, mint);
console.log({ encumbrance: enc.encumbrance, verifiedSeq: enc.verifiedSeq, snapSeq: enc.snapSeq });
```

You should see `encumbrance === 2_000_000n` and `verifiedSeq === snapSeq`. The 2 tokens of freed collateral are now withdrawable.

## Next steps

- **Wire format and staging recovery:** [Mode 1 wire spec](../reference/mode1-wire-spec.md)
- **Limits and CU budgets:** [Limits and budgets](../reference/limits-and-budgets.md)
- **Account layouts:** [Accounts reference](../reference/accounts.md)
- **How it works under the hood:** [Netting Explainer](../../Netting-Explainer.md)
