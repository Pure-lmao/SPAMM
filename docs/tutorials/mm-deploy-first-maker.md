# Deploy your first market maker

This tutorial takes you from a clean checkout to a working market maker (MM) program
that the SPAMM aggregator can quote and fill against. You will:

1. Deploy the Pinocchio MM template and the aggregator to a local validator.
2. Create a collateral mint and fund an admin wallet.
3. Initialize the aggregator, the MM config, and one mint vault.
4. Register the MM and clear its initial blacklist.
5. Give the template a real single-bet quote.
6. Create an event state and a market data account, fund collateral, and fill a bet.

Every command assumes the repository root. The whole run takes about 20 minutes.

> **Why a local validator?** `register_mm` deliberately creates `MmInfo.blacklisted = 1`.
> A fresh MM cannot fill until the aggregator authority calls `set_mm_blacklist(0)`.
> On the hosted devnet deployment that authority is the SPAMM team. Running both
> programs locally lets you play both roles and finish the tutorial in one sitting.
> The same calls work on devnet once your MM is activated; see
> [Deploying to devnet](#deploying-to-devnet) at the end.

## Prerequisites

- Rust and the Agave/Solana CLI with `cargo build-sbf` on `PATH`.
- `solana-test-validator`, `solana-keygen`, `solana`, `spl-token`.
- [Bun](https://bun.sh) `1.2.2` or newer.
- Node types for the scripts: `bun add -d @types/node`.

Check the toolchain:

```bash
cargo build-sbf --version
solana --version
solana-test-validator --version
bun --version
```

## 1. Build both programs

```bash
cargo build-sbf --arch v3 --manifest-path aggregator/program/Cargo.toml --features devnet
cargo build-sbf --arch v3 --manifest-path template_market_maker_pinocchio/program/Cargo.toml
```

The artifacts land in each crate's `target/deploy` directory:

```text
aggregator/program/target/deploy/spamm_aggregator.so
template_market_maker_pinocchio/program/target/deploy/spamm_template_market_maker_pinocchio.so
```

Start a validator that loads both programs at their canonical IDs. The aggregator ID is
`yanoV1SiWVpRFErBBGZiYp6LeRPM1X4CrfFKQZ1DU7k`; the template's checked-in ID is
`3YwnUYagW5WK8sN5i8e9UCcvipHKifxgmF7ajUbuDuGA`.

```bash
solana-test-validator --reset \
  --bpf-program yanoV1SiWVpRFErBBGZiYp6LeRPM1X4CrfFKQZ1DU7k \
  aggregator/program/target/deploy/spamm_aggregator.so \
  --bpf-program 3YwnUYagW5WK8sN5i8e9UCcvipHKifxgmF7ajUbuDuGA \
  template_market_maker_pinocchio/program/target/deploy/spamm_template_market_maker_pinocchio.so
```

In a second terminal, point the CLI at it and fund the admin key:

```bash
solana config set --url http://127.0.0.1:8899
solana-keygen new --no-bip39-passphrase -o ~/.config/solana/spamm-admin.json
solana airdrop 20 ~/.config/solana/spamm-admin.json
```

## 2. Create the collateral mint

The aggregator accepts any SPL mint with 1–10 decimals. Create a six-decimal test mint
and give the admin 1,000 tokens. The template treats the mint as USDC base units.

```bash
MINT=$(spl-token create-token --decimals 6 | awk '/Creating token/ {print $3}')
spl-token create-account "$MINT"
spl-token mint "$MINT" 1000
echo "$MINT" > .mm-tutorial-mint
```

Add the SDK and a small script directory:

```bash
bun add spamm-aggregator-sdk @solana/kit
mkdir -p mm-tutorial
```

Create `mm-tutorial/env.ts` so the rest of the snippets share one client:

```ts
import { createSolanaRpc, createSolanaRpcSubscriptions } from '@solana/kit';

export const rpc = createSolanaRpc('http://127.0.0.1:8899');
export const rpcSubscriptions = createSolanaRpcSubscriptions('ws://127.0.0.1:8900');
export const AGGREGATOR = 'yanoV1SiWVpRFErBBGZiYp6LeRPM1X4CrfFKQZ1DU7k' as const;
export const TEMPLATE_MM = '3YwnUYagW5WK8sN5i8e9UCcvipHKifxgmF7ajUbuDuGA' as const;
```

Load the admin keypair and wire a transaction helper in `mm-tutorial/tx.ts`:

```ts
import { readFile } from 'node:fs/promises';
import { homedir } from 'node:os';
import { join } from 'node:path';
import {
   address,
   appendTransactionMessageInstructions,
   createKeyPairSignerFromBytes,
   createTransactionMessage,
   getSignatureFromTransaction,
   pipe,
   sendAndConfirmTransactionFactory,
   setTransactionMessageFeePayerSigner,
   setTransactionMessageLifetimeUsingBlockhash,
   signTransactionMessageWithSigners,
   type Instruction,
   type KeyPairSigner,
} from '@solana/kit';
import { rpc, rpcSubscriptions } from './env.ts';

export async function adminSigner(): Promise<KeyPairSigner> {
   const path = join(homedir(), '.config', 'solana', 'spamm-admin.json');
   const bytes = Uint8Array.from(JSON.parse(await readFile(path, 'utf8')));
   return createKeyPairSignerFromBytes(bytes);
}

export async function send(ixs: readonly Instruction[], payer: KeyPairSigner) {
   const { value: latestBlockhash } = await rpc.getLatestBlockhash().send();
   const message = pipe(
      createTransactionMessage({ version: 0 }),
      (m) => setTransactionMessageFeePayerSigner(payer, m),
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

## 3. Initialize the aggregator

The aggregator has no owner yet. `init_program` creates `ConfigPda` and `MmListPda`;
the signer becomes the config authority and can pause, set limits, and manage the MM
list.

```ts
// mm-tutorial/01-init-aggregator.ts
import { getInitProgramIx } from 'spamm-aggregator-sdk';
import { adminSigner, send } from './tx.ts';

const admin = await adminSigner();
const sig = await send([await getInitProgramIx(admin.address)], admin);
console.log('aggregator initialized:', sig);
```

Run it:

```bash
bun run mm-tutorial/01-init-aggregator.ts
```

## 4. Initialize the MM program

`init_program` on the MM creates its `["config"]` PDA, stores the admin, and stores the
RFQ signer. For now the admin is also the RFQ signer. Then `create_token_account`
creates the config-owned collateral ATA for the mint.

```ts
// mm-tutorial/02-init-mm.ts
import { readFile } from 'node:fs/promises';
import { address } from '@solana/kit';
import {
   getCreateTokenAccountIx,
   getInitProgramIx as getMmInitProgramIx,
} from '../../template_market_maker_pinocchio/sdk/ts/src/index.ts';
import { adminSigner, send } from './tx.ts';

const mint = address((await readFile('.mm-tutorial-mint', 'utf8')).trim());
const admin = await adminSigner();

const init = await getMmInitProgramIx(admin.address, admin.address);
const ata = await getCreateTokenAccountIx(admin.address, mint);
console.log('mm init:', await send([init, ata], admin));
```

```bash
bun run mm-tutorial/02-init-mm.ts
```

The collateral ATA is `ATA(config_pda, mint)`. Its authority is the MM config PDA, so
only your program can move collateral out.

## 5. Register and open a mint vault

Registration is an aggregator instruction. It appends your program to `MmListPda` and
creates `MmInfo` with `blacklisted = 1`, `open_vaults = 0`, and 20 empty RFQ salt slots.
`init_mm_mint_vault` then creates the encumbrance PDA and its liability ATA (defaulting to Mode 0; you can later switch an empty vault to Mode 1 or Mode 2 Hybrid with `set_vault_portfolio_mode`). To tear down an empty vault later, call `close_mm_mint_vault` before `deregister_mm`.

```ts
// mm-tutorial/03-register.ts
import { readFile } from 'node:fs/promises';
import { address } from '@solana/kit';
import {
   getInitMmMintVaultIx,
   getRegisterMmIx,
   getSetMmBlacklistIx,
} from 'spamm-aggregator-sdk';
import { adminSigner, send } from './tx.ts';
import { TEMPLATE_MM } from './env.ts';

const mint = address((await readFile('.mm-tutorial-mint', 'utf8')).trim());
const admin = await adminSigner();
const mm = address(TEMPLATE_MM);

const register = await getRegisterMmIx(admin.address, mm);
const vault = await getInitMmMintVaultIx(admin.address, mm, mint);
console.log('registered + vault:', await send([register, vault], admin));

// Tutorial shortcut: locally you are also the aggregator authority.
const activate = await getSetMmBlacklistIx(admin.address, mm, false);
console.log('activated:', await send([activate], admin));
```

```bash
bun run mm-tutorial/03-register.ts
```

Verify that registration is visible:

```ts
// mm-tutorial/04-check.ts
import { getMmInfoData, getMmListData } from 'spamm-aggregator-sdk';
import { address } from '@solana/kit';
import { rpc, TEMPLATE_MM } from './env.ts';

const list = await getMmListData(rpc);
const info = await getMmInfoData(rpc, { mmProgram: address(TEMPLATE_MM) });
console.log('listed:', list.mmProgramAddresses.includes(address(TEMPLATE_MM)));
console.log('blacklisted:', info.blacklisted, 'open vaults:', info.openVaults);
```

`listed` must be `true`, `blacklisted` must be `0`, and `open vaults` must be `1`.

## 6. Give the template a quote

The template returns `(0, 0)` from every pricing hook, which means "no quote". Replace
the single-bet hook with a fixed 2.00 quote up to 10 tokens:

```rust
// template_market_maker_pinocchio/program/src/price/single.rs
/// Single-market offer: `(max_amount, odds_scaled)`.
#[inline(always)]
pub fn offer() -> (u64, u32) {
   // 10 USDC max stake, decimal odds 2.00 (ODDS_SCALE = 10_000).
   (10_000_000, 20_000)
}
```

Rebuild and restart the validator with the new artifact:

```bash
cargo build-sbf --arch v3 --manifest-path template_market_maker_pinocchio/program/Cargo.toml
```

Stop the validator, rerun the `solana-test-validator` command from step 1, and re-run
steps 2–5. A real deployment uses the same flow with your own pricing logic; see the MM
CPI discriminators in the [Instruction reference](../reference/instructions.md#mm-cpi-discriminators).

## 7. Create an event and a market

The MM must expose an `EventState` for every event and an `MmMarketData` for every
market it quotes. Both PDAs are owned by the MM program. The template's event starts at
sequence `0`; pregame is sequence `1`.

Choose an event and a moneyline market. `operator` is the MM program ID, and `mint` is
the collateral mint — the same values a frontend will put in `MarketId`.

```ts
// mm-tutorial/05-list-market.ts
import { readFile } from 'node:fs/promises';
import { address } from '@solana/kit';
import {
   getInitEventIx,
   getInitMarketIx,
   getUpdateEventStateIx,
} from '../../template_market_maker_pinocchio/sdk/ts/src/index.ts';
import { adminSigner, send } from './tx.ts';
import { TEMPLATE_MM } from './env.ts';

const mint = address((await readFile('.mm-tutorial-mint', 'utf8')).trim());
const admin = await adminSigner();

export const eventId = { event: 1001n, league: 1, sport: 1 as const };
export const marketId = {
   eventId,
   player: 0n,
   mkt: 0,
   period: 1,
   operator: address(TEMPLATE_MM),
   mint,
};

await send([await getInitEventIx(admin.address, eventId)], admin);
await send([await getInitMarketIx(admin.address, marketId)], admin);
await send([
   await getUpdateEventStateIx(admin.address, eventId, 1, {
      gamePhase: 'PG',
      homePrimary: 0,
      awayPrimary: 0,
      homeSecondary: 0,
      awaySecondary: 0,
   }),
], admin);
console.log('event + market ready');
```

```bash
bun run mm-tutorial/05-list-market.ts
```

The event state PDA is `["event_state", event_id]`; the market data PDA is
`["market_data", market_id_body, operator, mint]`.

## 8. Fund collateral and fill a bet

A fill moves the user's stake to the MM and asks the MM program to deposit
`stake + reserved_profit` from its collateral ATA into the liability ATA. Fund the
collateral ATA with test tokens:

```bash
CONFIG=$(solana find-program-derived-address 3YwnUYagW5WK8sN5i8e9UCcvipHKifxgmF7ajUbuDuGA config)
# The SDK helper prints the same address:
# bun -e "import {getMmConfigPda} from 'spamm-aggregator-sdk'; console.log((await getMmConfigPda('3YwnUYagW5WK8sN5i8e9UCcvipHKifxgmF7ajUbuDuGA'))[0])"
```

Create the collateral ATA if it does not exist, then mint 100 tokens into it:

```bash
spl-token create-account "$MINT" --owner "$CONFIG"
spl-token mint "$MINT" 100 --recipient "$CONFIG"
```

Now place a 1-token bet at the 2.00 quote. `minOddsScaled` is your slippage floor; the
MM must quote at least that.

```ts
// mm-tutorial/06-fill.ts
import { readFile } from 'node:fs/promises';
import { address } from '@solana/kit';
import {
   getBetData,
   getFillBetIx,
   getMmEncumbranceData,
} from 'spamm-aggregator-sdk';
import { adminSigner, send } from './tx.ts';
import { TEMPLATE_MM } from './env.ts';
import { eventId, marketId } from './05-list-market.ts';

const mint = address((await readFile('.mm-tutorial-mint', 'utf8')).trim());
const admin = await adminSigner();

const fill = {
   betId: 1n,
   marketId,
   side: 0,
   amount: 1_000_000n, // 1 token at 6 decimals
   minOddsScaled: 19_000n, // accept 1.90 or better
   eventStateSequence: 1,
   eventGameState: {
      gamePhase: 'PG',
      homePrimary: 0,
      awayPrimary: 0,
      homeSecondary: 0,
      awaySecondary: 0,
   },
};

const ix = await getFillBetIx(
   fill,
   admin.address,
   admin.address,
   [address(TEMPLATE_MM)],
   false, // no Mode 0 netting account for this event
);
console.log('fill:', await send([ix], admin));

const bet = await getBetData(rpc, { user: admin.address, betId: 1n });
const enc = await getMmEncumbranceData(rpc, address(TEMPLATE_MM), mint);
console.log('bet result:', bet.result, 'payout:', bet.payout);
console.log('encumbrance mode 0:', enc.encumbranceMode0, 'mode 1:', enc.encumbranceMode1);
```

```bash
bun run mm-tutorial/06-fill.ts
```

## Verification

You are done when all of these hold:

- `getMmListData` contains your program and `getMmInfoData().blacklisted === 0`.
- The MM encumbrance PDA exists and `open_vaults === 1`.
- `getBetData(...).result` is `Pending (0)` and `payout` equals
  `amount × odds / 10_000` (2,000,000 base units for the example).
- `getMmEncumbranceData(...).encumbranceMode0` (or `encumbranceMode1` in Mode 1) increased by the total payout
  (`stake + reserved_profit`, i.e., `2,000,000` base units at 2.00x).
- The MM collateral ATA decreased by `stake + reserved profit`; the liability ATA holds
  at least that amount.

If the fill fails, check the program logs. The common first-run errors are:

| Error | Cause |
| --- | --- |
| `MmBlacklisted` | `set_mm_blacklist(0)` has not landed |
| `InvalidInstructionData` from the MM | the template's `offer()` still returns `(0, 0)` |
| `EventStateSequenceMismatch` | the bet's sequence/state does not match the MM event PDA |
| `InvalidSeeds` | `operator` or `mint` in `MarketId` does not match the MM's PDAs |
| `LiabilityUnderwater` | collateral ATA has less than the requested deposit |

## Deploying to devnet

The only difference is the program ID and the activation step:

1. Generate a program keypair and deploy:
   `solana program deploy --url devnet --program-id target/deploy/<name>-keypair.json target/deploy/<name>.so`.
2. Update the template SDK's `PINOCCHIO_TEMPLATE_MM_PROGRAM_ID` and derive the config
   PDA with `getMmConfigPda(newId)`; in `template_market_maker_pinocchio`, also update
   the hardcoded `ID` and `CONFIG_PDA` constants in `program/src/constants.rs` (or use
   `template_market_maker_rfq` for dynamic PDA derivation).
3. Call `register_mm` and `init_mm_mint_vault` with the new ID.
4. Ask the aggregator authority to call `set_mm_blacklist(newId, false)`.
5. Create event state/market data PDAs and fund the collateral ATA with devnet USDC
   (`Gh9ZwEmdLJ8DscKNTkTqPbNwLNNBjuSzaG9Vp2KGtKJr`).

## Next steps

- [Your first Mode 1 proof](mm-first-mode1-proof.md)
- [Mode 1 wire spec](../reference/mode1-wire-spec.md)
- [RFQ signing spec](../reference/rfq-signing-spec.md)
- [Instruction reference](../reference/instructions.md)
- [Accounts reference](../reference/accounts.md)
