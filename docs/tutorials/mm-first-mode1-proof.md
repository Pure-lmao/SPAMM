# Your first Mode 1 proof

In this tutorial you will switch a market-maker vault to Mode 1, fill two opposing bets, and run `spamm-prover` to cut locked collateral from 4 tokens down to 2.

**Prerequisites:** You have completed [Deploy your first market maker](mm-deploy-first-maker.md), your vault is empty (`encumbrance == 0`, `open_cashout_tickets == 0`), and you have Rust installed.

## 1. Build `spamm-prover`

From the repository root:

```bash
cargo build --release -p portfolio_prover --bin spamm-prover
```

## 2. Switch your vault to Mode 1

Mode switches are only allowed on an empty vault. Pass `1` (`PORTFOLIO_MODE_STREAMING`) to `getSetVaultPortfolioModeIx` (or `2` for Hybrid Mode, which allows Mode 0 netting PDAs alongside Mode 1 proofs):

```ts
import { getSetVaultPortfolioModeIx, getMmEncumbranceData } from 'spamm-aggregator-sdk';

const ix = await getSetVaultPortfolioModeIx(admin.address, mmProgram, mint, 1);
await send([ix], admin);

const enc = await getMmEncumbranceData(rpc, mmProgram, mint);
console.log('mode:', enc.portfolioMode); // 1
```

Optionally, pre-allocate an on-chain `NRB1` ring buffer on the encumbrance PDA with `grow_mode1_log_buf` (discriminator `139`) so `spamm-prover` can recover recent `NV1L` deltas directly from account bytes with zero extra RPC calls.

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

At this point, `enc.encumbranceMode1` is `4_000_000` (4 tokens — both full payouts reserved until a proof lands). In Mode 2 (Hybrid), total locked encumbrance is `enc.encumbranceMode0 + enc.encumbranceMode1`.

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

The prover automatically snapshots the vault, syncs the two `NV1L` fill deltas (from the `NRB1` ring buffer when present, or self-CPI `innerInstructions`; atomically via `apply_log_delta` for single-tx syncs or staged via `DeltaStagePda` for multi-tx catch-ups), resizes `ProofSessionPda` with `grow_proof_session` (`151`) when needed, proves the 1-island book, and finalizes the session. For large recurring books, the aggregator also supports incremental island caching via `carry_clean_islands` (`154`) and `cache_last_island` (`155`) so unchanged verified islands do not need to be re-proved. All Mode 1 proving instructions must be signed by `mm_admin` (or `config.authority`).

## 6. Confirm encumbrance dropped

```ts
const enc = await getMmEncumbranceData(rpc, mmProgram, mint);
console.log({
   encumbranceMode1: enc.encumbranceMode1,
   encumbranceMode0: enc.encumbranceMode0,
   verifiedSeq: enc.verifiedSeq,
   snapSeq: enc.snapSeq,
});
```

You should see `encumbranceMode1 === 2_000_000n` and `verifiedSeq === snapSeq`. The 2 tokens of freed collateral are now withdrawable.

## Next steps

- **Prover crate, CLI, and extension points:** [`portfolio_prover/README.md`](../../portfolio_prover/README.md)
- **Wire format and staging recovery:** [Mode 1 wire spec](../reference/mode1-wire-spec.md)
- **Limits and CU budgets:** [Limits and budgets](../reference/limits-and-budgets.md)
- **Account layouts:** [Accounts reference](../reference/accounts.md)
- **How it works under the hood:** [Netting Explainer](../../Netting-Explainer.md)
