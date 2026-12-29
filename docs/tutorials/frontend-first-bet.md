# Tutorial: place your first bet on devnet

In this tutorial you will connect a devnet wallet, read the SPAMM config, preview a
market maker quote, place a single bet, wait for the operator's result, and settle the
winning ticket. Every step is a command you can run from the repository.

You will use **`@solana/kit`** and **Bun**. There is no `@solana/web3.js` in this path.

## What you need

- Bun 1.2 or newer
- A devnet keypair funded with devnet SOL and devnet USDC
- The repository checked out, with dependencies installed
- The devnet USDC mint `Gh9ZwEmdLJ8DscKNTkTqPbNwLNNBjuSzaG9Vp2KGtKJr`

The example market maker on devnet is
`DUMBu4faqgx9KJWKAp8xRzKMiHEcBUvuH7pMkvMneMTt`. The aggregator is
`yanoV1SiWVpRFErBBGZiYp6LeRPM1X4CrfFKQZ1DU7k`.

## 1. Create the project

```bash
mkdir spamm-first-bet && cd spamm-first-bet
bun init -y
bun add @solana/kit spamm-aggregator-sdk
```

Create `.env`:

```bash
SOLANA_RPC_URL=https://api.devnet.solana.com
USER_KEYPAIR=./user-keypair.json
```

If you do not have a keypair, generate one and airdrop devnet SOL:

```bash
solana-keygen new -o user-keypair.json
solana airdrop 2 --url devnet
```

Fund the wallet with devnet USDC from the faucet your team uses. The tutorial expects
at least 2 USDC (2,000,000 base units).

## 2. Load the signer and client

Create `bet.ts`:

```ts
import {
   createKeyPairSignerFromBytes,
   createSolanaRpc,
   createSolanaRpcSubscriptions,
   pipe,
   createTransactionMessage,
   setTransactionMessageFeePayerSigner,
   setTransactionMessageLifetimeUsingBlockhash,
   appendTransactionMessageInstructions,
   signTransactionMessageWithSigners,
   sendAndConfirmTransactionFactory,
   getSignatureFromTransaction,
   address,
   type Instruction,
   type KeyPairSigner,
} from '@solana/kit';

const rpc = createSolanaRpc(process.env.SOLANA_RPC_URL!);
const rpcSubscriptions = createSolanaRpcSubscriptions(
   process.env.SOLANA_RPC_URL!.replace('https', 'wss'),
);

async function loadUser(): Promise<KeyPairSigner> {
   const bytes = Uint8Array.from(
      JSON.parse(await Bun.file(process.env.USER_KEYPAIR!).text()) as number[],
   );
   return createKeyPairSignerFromBytes(bytes);
}

async function send(ixs: Instruction[], signer: KeyPairSigner) {
   const { value: latestBlockhash } = await rpc.getLatestBlockhash().send();
   const message = pipe(
      createTransactionMessage({ version: 0 }),
      (m) => setTransactionMessageFeePayerSigner(signer, m),
      (m) => setTransactionMessageLifetimeUsingBlockhash(latestBlockhash, m),
      (m) => appendTransactionMessageInstructions(ixs, m),
   );
   const signed = await signTransactionMessageWithSigners(message);
   await sendAndConfirmTransactionFactory({ rpc, rpcSubscriptions })(signed, {
      commitment: 'confirmed',
   });
   return getSignatureFromTransaction(signed);
}
```

This is the same send pipeline used by `scripts/devnet-e2e/common.ts`.

## 3. Read the aggregator config

Add imports and a config check:

```ts
import { getAggregatorConfigData, getConfigPda } from 'spamm-aggregator-sdk';

const [configPda] = await getConfigPda();
const config = await getAggregatorConfigData(rpc);

console.log('config:', configPda);
console.log('active:', config.status === 1);
console.log('live cashout delay:', config.liveCashoutDelay);
```

If `status` is `0`, the program is paused. Stop here and retry later; a paused program
returns `ProgramPaused` (`1`).

## 4. Describe the market

For this tutorial use the devnet fixture market used by the end-to-end scripts:

```ts
import { getEventGameState, type MarketId } from 'spamm-aggregator-sdk';

const MINT = address('Gh9ZwEmdLJ8DscKNTkTqPbNwLNNBjuSzaG9Vp2KGtKJr');
const MM_PROGRAM = address('DUMBu4faqgx9KJWKAp8xRzKMiHEcBUvuH7pMkvMneMTt');
const OPERATOR = address('YLmo...'); // the market operator that owns this fixture

const marketId: MarketId = {
   eventId: { sport: 1, league: 999, event: 900011n },
   player: 0n,
   mkt: 1,
   period: 1,
   operator: OPERATOR,
   mint: MINT,
};

const PREGAME_STATE = getEventGameState('PG', 0, 0, 0, 0);
```

In production, discover markets from your catalog (`GET /api/events`) and build the
same `MarketId` from the returned event/league/sport/operator/mint fields. The 86-byte
wire form and PDA seeds are documented in the [ID system reference](../reference/id-system.md).

## 5. Preview the quote

The quote proxy simulates every MM's `get_quote` and returns packed odds. The SDK
builder takes the same `fill` fields you will use for the real bet:

```ts
import { getGetQuoteProxyIx } from 'spamm-aggregator-sdk';

const fill = {
   betId: BigInt(Date.now()) * 100n + 1n,
   marketId,
   side: 0,
   amount: 2_000_000n,          // 2 USDC
   minOddsScaled: 11_000n,      // 1.10x floor
   eventStateSequence: 1,
   eventGameState: PREGAME_STATE,
};

const quoteIx = await getGetQuoteProxyIx(fill, user.address, [MM_PROGRAM]);
const quoteTx = pipe(
   createTransactionMessage({ version: 0 }),
   (m) => setTransactionMessageFeePayerSigner(user, m),
   (m) => setTransactionMessageLifetimeUsingBlockhash(
      (await rpc.getLatestBlockhash().send()).value,
      m,
   ),
   (m) => appendTransactionMessageInstructions([quoteIx], m),
);
const signedQuote = await signTransactionMessageWithSigners(quoteTx);
const simulation = await rpc
   .simulateTransaction(
      Buffer.from(
         (await import('@solana/kit')).getBase64EncodedWireTransaction(signedQuote),
         'base64',
      ).toString('base64'),
      { encoding: 'base64', sigVerify: false, replaceRecentBlockhash: true },
   )
   .send();
console.log('quote simulation:', simulation.value.returnData);
```

The return data is a packed `ProxyQuoteData` list: `mm_address` (32 B),
`max_amount` (8 B), `odds_scaled` (4 B). If you do not need a preview, skip to step 6;
the fill itself auctions across MMs and enforces `min_odds_scaled`.

## 6. Build and send the bet

```ts
import { getBetPda, getBetData, getFillBetIx } from 'spamm-aggregator-sdk';

const fillIx = await getFillBetIx(
   fill,
   user.address,   // feepayer
   user.address,   // user
   [MM_PROGRAM],
   false,          // active Mode 0 netting for this event? devnet fixture uses false
);

const sig = await send([fillIx], user);
console.log('fill tx:', sig);

const [betPda] = await getBetPda(user.address, fill.betId);
const bet = await getBetData(rpc, betPda); // also accepts { user: user.address, betId: fill.betId }
console.log('ticket:', {
   pda: betPda,
   amount: bet.amount,
   payout: bet.payout,
   result: bet.result,
   fillers: bet.fillers.length,
});
```

`hasActiveNetting` must be `true` only when the MM has a real Mode 0 netting PDA for
this event, operator, and mint. For Mode 1 vaults, pass `false`. If you pass `true` for
a non-existent netting account, the program expects the system program in that slot and
the fill fails account validation.

### The same instruction in a browser

In a React app, replace the local keypair with the wallet signer from
`@solana/connector`:

```tsx
import { useKitTransactionSigner, useSolanaClient } from '@solana/connector';

function BetButton({ fill, mmProgram }: { fill: FillBetIxData; mmProgram: Address }) {
   const client = useSolanaClient();
   const signer = useKitTransactionSigner();
   return (
      <button
         onClick={async () => {
            const ix = await getFillBetIx(
               fill,
               signer.address,
               signer.address,
               [mmProgram],
               false,
            );
            const { value: blockhash } = await client.rpc.getLatestBlockhash().send();
            // build, sign, and send exactly as in send()
         }}
      >
         Place bet
      </button>
   );
}
```

## 7. Wait for the operator result

Results are write-once PDAs. The market operator posts an `EventResultPda` for
score-derived markets. In this tutorial the operator is the devnet fixture operator.

The operator runs:

```ts
import { getPostEventResultIx, getResultPdaForMarket } from 'spamm-aggregator-sdk';

const [resultPda] = await getResultPdaForMarket(marketId);
const postIx = await getPostEventResultIx(operatorSigner.address, {
   eventId: marketId.eventId,
   operator: marketId.operator,
   period: marketId.period,
   status: 1,          // Final
   homeScore: 2,
   awayScore: 0,
});
await send([postIx], operatorSigner);
```

If you do not control the operator, this step is performed by the operator and you can
poll the result PDA:

```ts
import { getEventResultData } from 'spamm-aggregator-sdk';
const result = await getEventResultData(
   rpc,
   marketId.operator,
   marketId.eventId,
   marketId.period,
);
if (result) {
   console.log('final:', result.status, result.homeScore, result.awayScore);
}
```

## 8. Settle the winning ticket

`settle_bet` resolves the single ticket directly from the result PDA; there is no
separate per-bet grading instruction in the current program.

```ts
import { getSettleBetIx, getWalletUsdcTokenBalance } from 'spamm-aggregator-sdk';

const before = await getWalletUsdcTokenBalance(rpc, user.address, MINT);
const bet = await getBetData(rpc, betPda);
const settleIx = await getSettleBetIx(user.address, betPda, bet);
const settleSig = await send([settleIx], user);
const after = await getWalletUsdcTokenBalance(rpc, user.address, MINT);

console.log('settle tx:', settleSig);
console.log('payout received:', after - before);
```

The ticket PDA is closed and its rent returns to the original feepayer. The user
receives `bet.payout`; the MM's encumbrance is released by `bet.payout`
(total payout = `stake + reserved_profit`).

## 9. Verify

You are done when all of these hold:

- `getBetData` returned a ticket with `amount = 2_000_000`, one filler, and
  `result = Pending` before settlement.
- The fill transaction succeeded and the bet PDA exists at
  `["bet", user, bet_id_le]`.
- The operator's `EventResultPda` exists at
  `["event_result", operator, event_id, period]` with `status = 1`.
- `settle_bet` succeeded, the user USDC balance increased by `payout`, and
  `getBetData` for the ticket now fails because the account is closed.

## Troubleshooting

| Symptom | Cause | Fix |
| --- | --- | --- |
| `ProgramPaused` (`1`) | Config paused | Wait for the authority to unpause |
| `NoQuotesAvailable` (`5`) | MM has no market data / stale event | Refresh the market or choose another MM |
| `SlippageExceeded` (`6`) | Best quote below `minOddsScaled` | Lower the floor or requote |
| `ResultNotPosted` (`38`) | Operator has not posted yet | Wait and retry |
| `BetNotGraded` (`4`) | Ticket still `Pending` | Post the result first |

## Next steps

- [RFQ signing spec](../reference/rfq-signing-spec.md) for signed, single-MM fills.
- [Instruction reference](../reference/instructions.md) for parlays, early loss, cashout,
  and every account and discriminator.
- [TypeScript SDK reference](../reference/ts-sdk-reference.md) for all builder and reader
  helpers.
