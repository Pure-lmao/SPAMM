# Overview

A Sports Programmatic Automated Market Maker (SPAMM) is a program that offers quotes for bets on sports markets. SPAMMs are inspired by propAMMs and their ability to offer better spreads than Binance (in-depth report on this [here](https://x.com/minnus/status/2059730629319680352)). Why can't bettors get better odds than on sportsbooks? As SPAMMs compete for flow, the odds they offer will improve and eventually beat sportsbooks. By aggregating these offers, bettors will have access to great odds via a single transaction. A non-technical overview of SPAMMs can be found [here](Why-SPAMMs.md).

The idea behind the framework could be further extended to binary or vanilla options, major prediction markets with a fair reference price (elections), or my as-yet-to-be-published idea of sports line options.

This is the **SPAMM Aggregator** program and framework. The framework defines what a **SPAMM** must do to be compliant with the aggregator and how to integrate with the aggregator.
The **aggregator** is responsible for filling user bets with offers from the integrated SPAMMs. The **market operator API** is responsible for providing **event and market ids**. Each SPAMM is responsible for offering quotes on whatever markets they wish. Any client can call each SPAMM's `get_quote` function to get the offer, then build a tx to fill the bet with the **5 best** quotes. The aggregator will then call `get_quote` again to get the **best execution-time** offers and fill the bet with the quotes in order of **best to worst odds**.

**Liability** for paying out winning bets is held in a token account whose **authority is the aggregator’s encumbrance PDA** for that MM (Token Program owns the ATA). This collateral must be transferred by the SPAMM during the `fill_bet_quote` function.

Each market carries a **market operator** address on its `MarketId`; that operator (or the aggregator config `authority` fallback) posts write-once **Result PDAs** (`post_event_result` for score-derived markets, `post_market_result` for player props/non-score markets), and can execute live-only `rollback_bet` on in-play bets. Funds are transferred to the winners by calling `settle_bet` / `settle_parlay` (directly reading the Result PDA on singles or early-losing parlays, or after permissionless `apply_results_to_parlay`).

In addition to the competitive, onchain `get_quote` / `fill_bet_quote` auction, a SPAMM can fill via **RFQ**: an off-chain ed25519-signed quote (keyed by the MM’s `rfq_signer`) that the user submits through `fill_rfq_bet` / `fill_rfq_parlay`. Each signed quote carries a `maker_salt`; the aggregator consumes it into the per-MM **`mm_info`** PDA so the same salt cannot be filled twice before `offer_expiry`.

The aggregator also supports **cashout** for bets and parlays. For single bets, an onchain auction takes place between the 5 best offchain quotes and the bet is purchased by the highest bidding SPAMM. For parlays, the frontend gets the best quote and the cashout is purchased by that SPAMM. An RFQ path is also available for cashout.

A **promo issuer** can issue freebets or odds boosts to any user. A freebet is a PDA that lets a user place a bet without staking their own tokens: funds move from the issuer ATA to the bet at fill. If the user wins, they get the profit and the stake returns to the issuer. If the user loses, the market maker gets the stake. An odds boost is the same voucher shape, but the user pays the stake and the issuer ATA pays an extra slice of reserved profit only if the ticket wins. The issuer can limit either voucher to specific `Market Operators` and market makers.

There are many ways SPAMMs could work:

- one might generally quote most markets based on a sports data feed and add basic vig and risk management.
- one might try to capture losing-bettor flow by gathering lots of data and filling their config PDA with those wallets that they want to give an odds boost to.
- one might focus on a specific league such as NBA and try to quote it very tightly to get almost 100% of the flow.
- one might be run by a team that originates their own odds for a league like NFL, and quotes it with a skew vs the wider market in order to get a position without leaking alpha to the market by betting into it directly.
- one might avoid competing against sharper MMs on major markets and only offer quotes on smaller leagues and esports, where the sharper MMs are less likely to be, with higher vig.
- one might only offer parlays and quote them competitively to get most of the parlay flow.
- one might fill the config PDA and market data PDAs with lots of correlation data to offer accurate same-game parlay quotes.
- one might be run by a frontend and offer odds boosts on specific markets to specific users as a user retention method by only quoting that market and filling the market data PDA with the allowed users.
- one might be run by a frontend to offer to fill the freebets the frontend is giving out which are locked exclusively to their own SPAMM, so the wins and losses net out like a traditional sportsbook freebet.
- one might simply pull orderbooks from other exchanges, dump them in the market data PDAs, and offer based on that.
- since markets are not controlled by the actual SPAMM aggregator in any way (the API is really just "suggested" market ids so everyone is on the same page about them), a product could build on top of the framework for something niche and offer their own markets on their own SPAMM for their own frontend users (although I am always willing to add new things to the API because forcing SPAMMs to compete is what makes odds great for users)

For some example code, see the template SPAMM [README.md](https://github.com/pure-lmao/spamm-aggregator/tree/main/template_market_maker_pinocchio/README.md).

## Roles

| Role | Description |
| --- | --- |
| Aggregator | A Solana program responsible for handling bets, funds, creating accounts, netting liability, settling bets, etc. |
| Admin | The admin of the aggregator program. Can pause all aggregator functions, as well as grade bets of a delinquent `Market Operator`. |
| Market Operator | A public key that is in charge of markets. They publish them to their API and are responsible for grading bets made on those markets. Anyone can be a market operator - they just need to have at least one `Market Maker` for them and a `Frontend` to display them. Since markets are just IDs in an API, there is no limit on the number of markets they can publish - the limit is just what a `Market Maker` is willing to support. |
| Market Maker | A person or team who runs a `SPAMM`. They define how the SPAMM should work (by writing the SPAMM code) and on what markets (by having the SPAMM `Authority` key create Event and Market data PDAs). They should hook the SPAMM backend up to some odds source and update the onchain values for the markets. |
| SPAMM | A Solana program that does onchain pricing of markets based on onchain data updated by the offchain backend. |
| User | A wallet that places bets - usually via a `Frontend` but could be via pulling the API and building the transaction themselves. |
| Frontend | A way to display markets, fetch quotes, and construct Solana transactions for placing bets. Frontends might act as a `Feepayer` for users, and call `settle_bet` on behalf of the user for a better experience. |
| Feepayer | A key that pays the fees for transactions. The rent is returned to the Feepayer upon the bet being settled. |
| Promo Issuer | A key that issues freebets and odds boosts (usually a `Frontend`). Freebet stake is taken from the issuer ATA at fill. Boost stake is paid by the user; the issuer ATA pays the extra profit at a winning settle. Vouchers can be limited to specific `Market Operator`s and `Market Maker`s. |

## Deployment

The **SPAMM Aggregator** program is deployed to Solana **devnet** at `yanoV1SiWVpRFErBBGZiYp6LeRPM1X4CrfFKQZ1DU7k` and a frontend is hosted at [automaticsportsmarkets.com](https://automaticsportsmarkets.com). Each market settles in the SPL mint on its `MarketId`. A devnet USDC mint you can use is `Gh9ZwEmdLJ8DscKNTkTqPbNwLNNBjuSzaG9Vp2KGtKJr` ([faucet](https://spl-token-faucet.com/)). If the devnet SOL airdrop is 429, you can get some [here](https://faucet.solana.com/).

**Breaking changes** are to be expected. The **aggregator admin** can delete Aggregator PDAs (like Bet Accounts) at any time.

Contact pure_lmao on [X](https://x.com/pure_lmao) / [Discord](https://discord.com/users/223573305410584577) / [Telegram](https://t.me/pure_lmao) if you are interested in this idea and you can give feedback and be updated on framework changes if you build a SPAMM.

## Fees and Rebates

There are currently no fees within the system. This also means there are no rebates. Market makers profit simply by filling bets and being profitable. In the future, once there is plenty of data gathered, the aggregator may charge a small fee. If the data shows that market makers are making plenty of profit, the fee will be paid by market makers. If the data shows market makers struggle to profit, the fee will be charge to the users. The fee will likely be a small percentage of profit, paid upon settlement of the bet.

---

# SPAMM Program Framework

When this framework description uses **"MUST"** the program **MUST** adhere to the requirement. If **"should"** is used, it is a recommendation.

## Overview

A SPAMM program is a program which complies with this framework and offers quotes for bets to the aggregator on sports markets. It should take advantage of low CU oracle account updates in order to land odds/state updates at the top of the block, before compute-heavy bet filling transactions.

Quote functions are complex calculation functions. The aggregator calls them again when filling the bet to get the best odds at execution time, so fill functions only need to transfer the amount the aggregator computes.

## get_quote function

Discriminator: **120**

The `get_quote` function is called by the RPC to get the price to build the tx for the user then again by the **aggregator** when filling the bet to get best odds at **execution-time**. The second call is to prevent spoofing. The function **MUST** return data using `sol_set_return_data`. The function **MUST** NEVER return an error. You **MUST** catch all program errors and return a valid (0, 0) quote. You should use the `QuoteResult` return type, rather than `ProgramResult`, and you can wrap the response in `quote_ok` to return a `ProgramResult` in your dispatch handler.

**I will state that again: YOU MUST CATCH ALL PROGRAM ERRORS AND RETURN A VALID (0, 0) QUOTE. No program errors EVER or your SPAMM will be dropped from the lists frontends use for transactions and you will get no flow.**

Data:

```rust
struct GetQuoteIxData {
   instruction_discriminator: u8, // 120
   amount: u64,
   odds_scaled: u32,
   market_id: MarketId,
   side: u8, // based on the market id and the side of the selection (e.g. 0 for home win)
   event_game_state: EventGameState,
   event_state_sequence: u16,
}
```

The function **MUST** take the following accounts:

| Index | Account | Role | Notes |
| --- | --- | --- | --- |
| 0 | User | readonly | Pass-through for pricing; not required to sign when invoked via CPI |
| 1 | frontend | readonly | [Frontend](#frontend) |
| 2 | Clock sysvar | readonly | |
| 3 | MM Market Data PDA | readonly | Quote CPIs MUST NOT write this account |
| 4 | MM Event State PDA | readonly | Quote CPIs MUST NOT write this account |
| 5 | MM Config PDA | readonly | |

Quote CPIs (`get_quote`, `get_quote_parlay`, `get_cashout_quote`, `get_cashout_quote_parlay`) **MUST NOT** write Market Data or Event State. Those PDAs are written by Doppler (market data), `update_event_state` (event header), and fill CPIs that include them (`fill_bet_quote`, `fill_bet_rfq`, `fill_cashout_quote`, `fill_cashout_rfq`).

The function **MUST** return the following data for a valid quote:

```rust
struct GetQuoteReturnData {
   max_amount: u64, // the maximum amount the user can bet at the given odds
   odds_scaled: u32, // the decimal odds scaled by ODDS_SCALE from the perspective of the taking user
}
```

The function **MUST** return the data using `sol_set_return_data`.
If **any of these values are 0**, then nothing will attempt to be filled.

You can be filled at any amount from max_amount down to MIN_FILLER_AMOUNT ($0.10 at 6 decimals = 100_000). The auction skips any slice below MIN_FILLER_AMOUNT. You will be filled at odds_scaled.

The user is passed as a courtesy to allow you to potentially offer better odds to some users. Your Config PDA data beyond the header can be used for storing any global data you want (user profiles, global risk limits, etc). Your Market Data PDA data beyond the header can be used for storing any market-specific data you want (odds, liquidity, etc). Your Event State PDA data beyond the header can be used for storing any event-specific data you want (start times, correlation data, event exposure, etc).

## fill_bet_quote function

Discriminator: **121**

The `fill_bet_quote` function is called by the **aggregator** to fill the bet after receiving the quotes, **filtering valid quotes**, and sorting them **best to worst odds**. The function should verify that the caller is a CPI via the aggregator and that all accounts are as expected.

Data:

```rust
struct FillBetQuoteIxData {
   instruction_discriminator: u8, // 121
   amount_to_fill: u64,
   odds_scaled: u32,
   market_id: MarketId,
   side: u8,
   event_game_state: EventGameState,
   event_state_sequence: u16,
   amount_to_send: u64,
}
```

The function **MUST** take the following accounts:

| Index | Account | Role | Notes |
| --- | --- | --- | --- |
| 0 | User | readonly | |
| 1 | MM Info PDA | readonly, signer | Aggregator-owned `["mm_info", mm_program]`; verifies CPI is via aggregator for this MM |
| 2 | MM Market Data PDA | writable | |
| 3 | MM Event State PDA | writable | |
| 4 | MM Config PDA | writable | |
| 5 | MM Token Account | writable | |
| 6 | MM Liability Token Account | writable | |
| 7 | Mint | readonly | |
| 8 | Token Program | readonly | |

The function **MUST** then transfer the `amount_to_send` to the **liability token account**. This is the amount of funds required to cover the **net liability** of the position. The user's stake is pooled into the same liability token account at fill, and encumbrance is reserved in total-payout terms (stake + profit), so the amount is the shortfall between the new encumbrance and `liability balance + stake`. It will be <= the user potential profit (`amount_to_fill * (odds_scaled - ODDS_SCALE)`). If the new liability ends up being negative due to **liability netting**, the amount can be **0**.

During this function, you can change your Config PDA, Market Data PDA, and Event State PDA tail if you wish.

## get_quote_parlay function

Discriminator: **122**

The `get_quote_parlay` function is invoked the same way as `get_quote`, but for **multiple legs**: each leg has its own market data / event state accounts and `ParlayLegSel` fields in the instruction `data`. The function **MUST** return data using `sol_set_return_data`. The function **MUST** NEVER return an error. You **MUST** catch all program errors and return a valid (0, 0) quote. As with `get_quote`, you should use the `QuoteResult` return type, rather than `ProgramResult`, and you can wrap the response in `quote_ok` to return a `ProgramResult` in your dispatch handler.

Data:

```rust
struct GetQuoteParlayIxData {
   instruction_discriminator: u8, // 122
   amount: u64,
   odds_scaled: u32, // minimum acceptable combined parlay odds (scaled);
   num_legs: u8,     // 2..=MAX_PARLAY_LEGS
   legs: [ParlayLegSel; num_legs],
}
struct ParlayLegSel {
   market_id: MarketId,
   side: u8,
   event_state_sequence: u16,
   event_game_state: EventGameState,
}
```

The function **MUST** take the following accounts:

| Index | Account | Role | Notes |
| --- | --- | --- | --- |
| 0 | User | readonly | Pass-through for pricing; not required to sign when invoked via CPI |
| 1 | frontend | readonly | [Frontend](#frontend) |
| 2 | Clock sysvar | readonly | |
| 3 | MM Config PDA | readonly | |

Then for each leg:

| Index | Account | Role | Notes |
| --- | --- | --- | --- |
| 0 | MM Market Data PDA | readonly | |
| 1 | MM Event State PDA | readonly | |

The function **MUST** return the following data for a valid quote:

```rust
struct GetQuoteParlayReturnData {
   max_amount: u64, // the maximum amount the user can bet at the given combined odds
   odds_scaled: u32, // the combined decimal odds scaled by ODDS_SCALE from the perspective of the taking user. Must be = Π(leg_odds_scaled)
   num_legs: u8, // 2..=MAX_PARLAY_LEGS (max 20)
   leg_odds_scaled: [u32; num_legs], // per-leg decimal odds scaled by ODDS_SCALE
}
```

The function **MUST** return the data using `sol_set_return_data`.
If `max_amount` or `odds_scaled` are **0**, then nothing will attempt to be filled.

The MM should validate each leg’s market data / event state PDAs and that per-leg `event_game_state` and `event_state_sequence` match the instruction (and the on-chain event-state account). The MM should be careful when quoting parlays with legs in the same event (Same-Game Parlays - SGPs), but this is not policed at the aggregator level. If there are multiple legs with the same event id, only one leg is required to have odds, and the others can have 0 - this links the grading of them together such that one being cancelled, all legs from that event are cancelled. The example MM simply combines per-leg scaled odds from market data.

## fill_parlay_quote function

Discriminator: **123**

The `fill_parlay_quote` function is called by the aggregator after a valid `get_quote_parlay` response, to move collateral from the MM token account to the aggregator’s MM liability ATA for the parlay stake. Parlay fills cannot be netted in any way. The function should verify that the caller is a CPI via the aggregator and that all accounts are as expected.

Data:

```rust
struct FillParlayQuoteIxData {
   instruction_discriminator: u8, // 123
   amount_to_fill: u64,
   odds_scaled: u32,
   amount_to_send: u64,
}
```

The function **MUST** take these accounts:

| Index | Account | Role | Notes |
| --- | --- | --- | --- |
| 0 | User | readonly | |
| 1 | MM Info PDA | readonly, signer | Aggregator-owned `["mm_info", mm_program]`; verifies CPI is via aggregator for this MM |
| 2 | MM Config PDA | writable | |
| 3 | MM Token Account | writable | MM collateral source |
| 4 | MM Liability Token Account | writable | Aggregator-owned destination |
| 5 | Mint | readonly | |
| 6 | Token program | readonly | |

The MM **MUST** transfer `amount_to_send` to the liability account. The amount to send may be less than the calculated user profit (or 0) if you have free collateral in the MM liability account.

## set_rfq_signer function

Discriminator: **101**

The `set_rfq_signer` function updates the `rfq_signer` pubkey on the MM config PDA. That key signs off-chain RFQ quote messages; the aggregator verifies the signature against the on-chain config when filling `fill_rfq_bet` / `fill_rfq_parlay`, and records `maker_salt`s in the aggregator-owned `mm_info` PDA created during `register_mm`.

Data: `None`

Accounts:

| Index | Account | Role | Notes |
| --- | --- | --- | --- |
| 0 | Admin | writable, signer | must match config `admin` |
| 1 | MM Config PDA | writable | |
| 2 | RFQ signer | readonly | new pubkey written into the config header |

`init_program` will also set the initial `rfq_signer` (defaults to admin if omitted).

## fill_bet_rfq function

Discriminator: **130**

The `fill_bet_rfq` function is the MM CPI entry for a single-market RFQ fill. It is invoked by the aggregator under parent instruction `fill_rfq_bet` (disc **12**). Authenticity comes from the ed25519 signature checked by the aggregator before CPI.

Data:

```rust
struct FillRfqIxData {
   instruction_discriminator: u8, // 130
   amount_to_send: u64,
}
```

Accounts **(10)**:

| Index | Account | Role | Notes |
| --- | --- | --- | --- |
| 0 | User | readonly | |
| 1 | frontend | readonly | [Frontend](#frontend) |
| 2 | MM Info PDA | readonly, signer | Aggregator-owned `["mm_info", mm_program]` |
| 3 | MM Market Data PDA | writable | reserved for MM market updates |
| 4 | MM Event State PDA | writable | reserved for MM event updates |
| 5 | MM Config PDA | writable | |
| 6 | MM Token Account | writable | |
| 7 | MM Liability Token Account | writable | |
| 8 | Mint | readonly | |
| 9 | Token Program | readonly | |

The function **MUST** transfer `amount_to_send` from the MM token account to the liability account (config PDA as signer), same liability rules as `fill_bet_quote`.

## fill_parlay_rfq function

Discriminator: **131**

The `fill_parlay_rfq` function is the MM CPI entry for a multi-leg RFQ fill. It is invoked by the aggregator under parent instruction `fill_rfq_parlay` (disc **13**).

Data:

```rust
struct FillRfqIxData {
   instruction_discriminator: u8, // 131
   amount_to_send: u64,
}
```

Accounts **(8)** — omits **both** `mm_market_data_pda` and `mm_event_state_pda` present on `fill_bet_rfq` **(10)**:

| Index | Account | Role | Notes |
| --- | --- | --- | --- |
| 0 | User | readonly | |
| 1 | frontend | readonly | [Frontend](#frontend) |
| 2 | MM Info PDA | readonly, signer | Aggregator-owned `["mm_info", mm_program]` |
| 3 | MM Config PDA | writable | |
| 4 | MM Token Account | writable | |
| 5 | MM Liability Token Account | writable | |
| 6 | Mint | readonly | |
| 7 | Token Program | readonly | |

## get_cashout_quote function

Discriminator: **140**

The `get_cashout_quote` function is called by the RPC / proxy to price a cashout, then again by the **aggregator** under `fill_cashout` to get the best **payment** at execution-time. The second call is to prevent spoofing. The function **MUST** return data using `sol_set_return_data`. The function **MUST** NEVER return an error. You **MUST** catch all program errors and return a valid `max_payment = 0` quote. You should use the `QuoteResult` return type, rather than `ProgramResult`, and you can wrap the response in `quote_ok` to return a `ProgramResult` in your dispatch handler.

Data:

```rust
struct GetCashoutQuoteIxData {
   instruction_discriminator: u8, // 140
   amount: u64,                   // stake slice being cashed
   payout: u64,                   // proportional payout removed from the ticket
   min_payout: u64,               // floor on payment; return 0 if you cannot meet it
   market_id: MarketId,
   side: u8,
   event_game_state: EventGameState,
   event_state_sequence: u16,
}
```

The function **MUST** take the following accounts (same six-account layout as `get_quote`):

| Index | Account | Role | Notes |
| --- | --- | --- | --- |
| 0 | User | readonly | Pass-through for pricing; not required to sign when invoked via CPI |
| 1 | frontend | readonly | [Frontend](#frontend) |
| 2 | Clock sysvar | readonly | |
| 3 | MM Market Data PDA | readonly | Quote CPIs MUST NOT write this account |
| 4 | MM Event State PDA | readonly | Quote CPIs MUST NOT write this account |
| 5 | MM Config PDA | readonly | |

Quote CPIs **MUST NOT** write Market Data or Event State (same rule as `get_quote`).

The function **MUST** return the following data for a valid quote:

```rust
struct CashoutQuoteReturn {
   max_payment: u64, // maximum tokens the MM will pay for this cashout slice
}
```

The function **MUST** return the data using `sol_set_return_data`.
If `max_payment` is **0**, the aggregator will not use that MM’s cashout quote for the fill.

## fill_cashout_quote function

Discriminator: **141**

The `fill_cashout_quote` function is called by the **aggregator** under parent `fill_cashout` after selecting the best `get_cashout_quote` payment. The aggregator may already have paid free liability into the payment dest; this CPI transfers `amount_to_send` (the remainder, which may be **0**) from the MM token ATA. The function should verify that the caller is a CPI via the aggregator and that all accounts are as expected.

Data:

```rust
struct FillCashoutQuoteIxData {
   instruction_discriminator: u8, // 141
   amount: u64,                   // stake slice being cashed
   amount_to_send: u64,           // remainder after free liability; may be 0
   market_id: MarketId,
   side: u8,
   event_game_state: EventGameState,
   event_state_sequence: u16,
}
```

The function **MUST** take the following accounts:

| Index | Account | Role | Notes |
| --- | --- | --- | --- |
| 0 | User | readonly | |
| 1 | MM Info PDA | readonly, signer | Aggregator-owned `["mm_info", mm_program]`; verifies CPI is via aggregator for this MM |
| 2 | MM Market Data PDA | writable | |
| 3 | MM Event State PDA | writable | Unverified; MM may write the account tail on fill |
| 4 | MM Config PDA | writable | |
| 5 | MM Token Account | writable | MM collateral source for remainder |
| 6 | Payment dest | writable | User ATA (pregame) or escrow ATA (live delay) |
| 7 | Mint | readonly | |
| 8 | Token Program | readonly | |

The function **MUST** transfer `amount_to_send` from the MM token account to the **payment dest** when `amount_to_send > 0` (config PDA as signer). The CPI **MUST** still run when `amount_to_send` is **0**.

During this function, you can change your Config PDA, Market Data PDA, and Event State PDA tail if you wish.

## fill_cashout_rfq function

Discriminator: **144**

The `fill_cashout_rfq` function is the MM CPI entry for a single-market RFQ cashout fill. It is invoked by the aggregator under parent instruction `fill_rfq_cashout` (disc **92**). Authenticity comes from the ed25519 signature checked by the aggregator before CPI. The aggregator may already have paid free liability into the payment dest; this CPI transfers `amount_to_send` (remainder, may be **0**) from the MM token ATA.

Data:

```rust
struct FillRfqIxData {
   instruction_discriminator: u8, // 144
   amount_to_send: u64,
}
```

Accounts **(10)**:

| Index | Account | Role | Notes |
| --- | --- | --- | --- |
| 0 | User | readonly | |
| 1 | frontend | readonly | [Frontend](#frontend) |
| 2 | MM Info PDA | readonly, signer | Aggregator-owned `["mm_info", mm_program]` |
| 3 | MM Market Data PDA | writable | reserved for MM market updates |
| 4 | MM Event State PDA | writable | Unverified; MM may write the account tail on fill |
| 5 | MM Config PDA | writable | |
| 6 | MM Token Account | writable | MM collateral source for remainder |
| 7 | Payment dest | writable | User ATA (pregame) or escrow ATA (live delay) |
| 8 | Mint | readonly | |
| 9 | Token Program | readonly | |

The function **MUST** transfer `amount_to_send` from the MM token account to the payment dest when `amount_to_send > 0` (config PDA as signer).

## get_cashout_quote_parlay function

Discriminator: **142**

Parlay twin of `get_cashout_quote`. Soft-fail: catch all errors and return `max_payment = 0`. Quote CPIs **MUST NOT** write market-data or event-state.

Data:

```rust
struct GetCashoutQuoteParlayIxData {
   instruction_discriminator: u8, // 142
   amount: u64,                   // stake slice being cashed
   payout: u64,                   // proportional payout removed from the ticket
   min_payout: u64,               // floor on payment
   num_legs: u8,                  // 2..=MAX_PARLAY_LEGS
   legs: [ParlayLegSel; num_legs],
}
```

Accounts **(4 + 2×L)** where `L` is `num_legs` (2..=20):

| Index | Account | Role | Notes |
| --- | --- | --- | --- |
| 0 | User | readonly | Pass-through for pricing |
| 1 | frontend | readonly | [Frontend](#frontend) |
| 2 | Clock sysvar | readonly | |
| 3 | MM Config PDA | readonly | |
| 4+2*i | MM Market Data PDA | readonly | Per leg *i* |
| 5+2*i | MM Event State PDA | readonly | Per leg *i* |

Return data: 8-byte LE `max_payment` (`CashoutQuoteReturn`).

## fill_cashout_parlay_quote function

Discriminator: **143**

Called by the aggregator under parent `fill_parlay_cashout` after selecting the best `get_cashout_quote_parlay` payment. Transfers `amount_to_send` (remainder after free liability; may be **0**).

Data:

```rust
struct FillCashoutParlayQuoteIxData {
   instruction_discriminator: u8, // 143
   amount: u64,
   amount_to_send: u64,
}
```

Accounts **(7)**:

| Index | Account | Role | Notes |
| --- | --- | --- | --- |
| 0 | User | readonly | |
| 1 | MM Info PDA | readonly, signer | Aggregator-owned `["mm_info", mm_program]`; verifies CPI is via aggregator for this MM |
| 2 | MM Config PDA | writable | |
| 3 | MM Token Account | writable | |
| 4 | Payment dest | writable | User ATA (pregame) or escrow ATA (live delay) |
| 5 | Mint | readonly | |
| 6 | Token Program | readonly | |

## fill_cashout_parlay_rfq function

Discriminator: **145**

MM CPI entry for a multi-leg RFQ cashout fill under parent `fill_rfq_parlay_cashout` (disc **93**). Authenticity comes from the ed25519 signature checked by the aggregator before CPI.

Data:

```rust
struct FillRfqIxData {
   instruction_discriminator: u8, // 145
   amount_to_send: u64,
}
```

Accounts **(8)**:

| Index | Account | Role | Notes |
| --- | --- | --- | --- |
| 0 | User | readonly | |
| 1 | frontend | readonly | [Frontend](#frontend) |
| 2 | MM Info PDA | readonly, signer | Aggregator-owned `["mm_info", mm_program]` |
| 3 | MM Config PDA | writable | |
| 4 | MM Token Account | writable | |
| 5 | Payment dest | writable | |
| 6 | Mint | readonly | |
| 7 | Token Program | readonly | |

## Frontend

Account index 1 on quote / RFQ fill CPIs is `frontend`. On the **outer** aggregator instruction it can be any account; it does not have to sign.

The aggregator checks `is_signer` on the outer transaction:

- If `frontend` signed, its address is passed to the SPAMM in the CPI.
- If it did not sign, the Solana system program (`11111111111111111111111111111111`) is passed as a placeholder. This requires the system program account to be present on the outer instruction (it is a fixed account on fill, cashout and proxy instructions).

The signer bit is **never** set on this account in the CPI into the SPAMM. The SPAMM therefore **MUST NOT** require `is_signer` on it.

How a SPAMM should use it:

1. If `frontend` is the system program: treat as no frontend (anonymous / default pricing).
2. If it is some other pubkey: a frontend that signed the outer tx. Compare it to allowlists / profiles in your Config (or other) PDA if you offer frontend-specific odds. This could be used by frontends or apps to signal the bet originated on their platform.
## Config PDA

The **config PDA** is a PDA owned by the mm program. It **MUST** be of the seeds `["config"]`.
It contains the following data:

```rust
struct Config {
   discriminator: u8 = 101,
   bump: u8,
   admin: Address, // used for interacting with the aggregator program for non-quoting functions
   rfq_signer: Address, // pubkey that signs off-chain RFQ quotes (set at init_program or via set_rfq_signer)
   //...
   //...anything else you want
   // for example
   global_risk_limit: u64,
   global_risk: u64, // updated on fill_bet_quote
   favourable_bettors: [Address; N], // read on get_quote to safely offer them a 5% bonus odds to increase chance of being filled, knowing they are losing bettors
   smart_bettors: [Address; N], // read on get_quote to reduce odds, knowing that fills are usually unfavourable from these bettors
}
```

The on-wire MM config header used by the aggregator is `MmAccountConfig`: `discriminator`, `bump`, `admin`, `rfq_signer`. Anything after that header is free for the SPAMM.

## Event Liability Netting PDA

The **event liability netting PDA** is a PDA owned by the **aggregator**. It **MUST** be of the seeds `["netting", mm_program_address, event_id]`.

It is created by the admin of the mm program calling the create_netting_account function.

See the Liability Netting section below for more details.

## Market Data PDA

Each market **MUST** have a **Market Data PDA** owned by mm.

```rust
struct MarketData {
   discriminator: u8 = 100,
   bump: u8,
   // anything else you want
   // e.g.
   // calculate the odds you want to offer offchain and just list them
   last_update: i64, //ensure each new update is greater than the last so old txs cant land late
   odds0: u32, // updated in oracle hot path
   odds1: u32, // updated in oracle hot path
   position0: i64, // updated on fill_bet_quote
   position1: i64 // updated on fill_bet_quote

   // or skew from midpoint
   last_valid_timestamp: i64, // oracle hot path
   midpoint_odds: u32, // oracle hot path
   liability: i64, // on fill_bet_quote
   market_risk_grade: u8 // set on init_market

   // or per-update inventory
   slot: u64, // oracle hot path
   odds0: u32, // oracle hot path
   odds1: u32, // oracle hot path
   remaining0: // reset on oracle hot path then decrement on fill_bet_quote
   remaining1: // reset on oracle hot path then decrement on fill_bet_quote
}
```

It **MUST** have the seeds `["market_data", market_id_body_wire, operator, mint]`. The full on-wire `MarketId` includes an `operator` and a `mint` (see Market Operators). Because Solana PDA seeds are capped at 32 bytes each, the market-id body (everything before those two addresses) is one seed — helpers: `market_id_pda_seed_parts` / SDK `getMmMarketDataPda`. The account can contain any data that you want to store for the market. The **aggregator verifies** the Market Data PDA exists with the expected seed.

It is recommended you use something like Doppler ([https://github.com/blueshift-gg/doppler](https://github.com/blueshift-gg/doppler)) for 21 CU updates and incorporate it as a hot path into your program (although you must modify it to include the bump seed in the account data. This can be seen in the example market maker program). You can hot update the odds at the top of the account and then slow-update other data in the account via an instruction or the fill_bet_quote function.

## Event State PDA

An **Event State PDA** **MUST** start with the on-wire header `EventStateData` (see `spamm_aggregator::state::EventStateData`). The account **may be longer**; bytes after the header are MM-chosen (exposure, clocks, bettor stats, …). The aggregator verifies **only the header** (discriminator, bump/PDA, `sequence`, `game_state`) on **quote** paths. Quote CPIs **MUST NOT** write this account. Write paths: `update_event_state` (header), fill CPIs that include event-state (`fill_bet_quote`, `fill_bet_rfq`, `fill_cashout_quote`, `fill_cashout_rfq` — tail only; the aggregator does not re-verify on fill). `init_event` writes the header then any extra body supplied in the instruction. You can add an `update_event_body` instruction to update the bytes outside the header however you want.

```rust
struct EventStateDataHeader {
   discriminator: u8 = 104,
   bump: u8,
   event_id: EventId,
   sequence: u16,
   game_state: EventGameState,
}
```

```rust
struct EventGameState {
   game_phase: [u8; 4], // 4 ASCII bytes, 0-padded right
   home_primary: u8, // main score
   away_primary: u8, // main score
   home_secondary: u8, // sport-dependent extras (for example red cards in soccer)
   away_secondary: u8, // sport-dependent extras (for example red cards in soccer)
}
```

The sequence is incremented by 1 for each new state. The initial state has a sequence of 0 and the following activities increment the state:

- Event quoting starts (sequence 1, game_phase is `"PG"` scores are 0-0, 0-0)
- Event starts (sequence 2, game_phase is sport initial period scores are 0-0, 0-0)
- Goal is scored (soccer, ice hockey)
- Red card (soccer)
- Goal is cancelled (soccer, ice hockey)
- Red card is cancelled (soccer)
- Any points increase (american football)
- Any points increase is cancelled (american football)
- Run is scored (baseball)
- Run is cancelled (baseball)
- Match period progress (All sports - per the list below)

An activity being cancelled refers to when the data feed updates to show the activity has happened and then reverted, NOT when the activity is pending. This is to allow reverting bets which are placed at odds which should not have existed.

For example, if the state is 1-0 "1H", with sequence of 3 (1 - initial state of pregame, 2 - event started, 3 - first goal scored) and the data feed updates to show a goal is scored, the state should be updated to 1-1 "1H" with sequence of 4. If the data feed then updates to show the goal is cancelled, the state should be updated to 1-0 "1H" with sequence of 5. Any bets or cashouts with a sequence of 4 are invalid and will be rolled back.

The `(sequence, EventGameState)` of a market maker event PDA **must match** the `(sequence, EventGameState)` used to construct the fill tx (typically from the aggregator API snapshot), or the market maker is considered **to not be in sync** and **won't be used to fill bets**.

`EventGameState` is constructed based on data which varies by sport:
(P prefix meaning "pre-")

```rust
soccer (sport_id = 1): {
   game_phase: "PG"|"1H"|"HT"|"2H"|"PET"|"1ET"|"HTET"|"2ET"|"PPen"|"Pen" encoded as [u8; 4],
   home_primary: home team score,
   away_primary: away team score,
   home_secondary: home team red cards,
   away_secondary: away team red cards,
}

american_football (sport_id = 2): {
   game_phase: "PG"|"1Q"|"P2Q"|"2Q"|"HT"|"3Q"|"P4Q"|"4Q"|"POT"|"OT" encoded as [u8; 4],
   home_primary: home team score,
   away_primary: away team score,
   home_secondary: 0,
   away_secondary: 0,
}

baseball (sport_id = 3): {
   game_phase: "PG"|"T1"|"B1"|"P2"|"T2"|"B2"|"P3"... encoded as [u8; 4],
   home_primary: home team score,
   away_primary: away team score,
   home_secondary: 0,
   away_secondary: 0,
}

basketball (sport_id = 4): {
   game_phase: "PG"|"1Q"|"P2Q"|"2Q"|"HT"|"3Q"|"P4Q"|"4Q"|"POT"|"OT"|"POTx"|"OTx" encoded as [u8; 4],
   home_primary: 0, // score is omitted as constant updates would be excessive
   away_primary: 0,
   home_secondary: 0,
   away_secondary: 0,
}

ice_hockey (sport_id = 5): {
   game_phase: "PG"|"1P"|"P2P"|"2P"|"P3P"|"3P"|"POT"|"OT"|"PSO"|"SO" encoded as [u8; 4],
   home_primary: home team score,
   away_primary: away team score,
   home_secondary: 0,
   away_secondary: 0,
}

tennis (sport_id = 6): {
   game_phase: "PG"|"1S"|"P2S"|"2S"|"P3S"|"3S"|"P4S"|"4S"|"P5S"|"5S" encoded as [u8; 4],
   home_primary: home player sets won,
   away_primary: away player sets won,
   home_secondary: home player games won in current set,
   away_secondary: away player games won in current set,
}

cs2 (sport_id = 101): {
   game_phase: "PG"|"Maps"|"1M"|"P2M"|"2M"|"P3M"|"3M"|"P4M"|"4M"|"P5M"|"5M" encoded as [u8; 4],
   home_primary: home team maps won,
   away_primary: away team maps won,
   home_secondary: home team rounds won in current map,
   away_secondary: away team rounds won in current map,
}

dota (sport_id = 102): {
   game_phase: "PG"|"P1M"||"1M"|"P2M"|"2M"|"P3M"|"3M"|"P4M"|"4M"|"P5M"|"5M" encoded as [u8; 4],
   home_primary: home team games won,
   away_primary: away team games won,
   home_secondary: 0,
   away_secondary: 0,
}

lol (sport_id = 103): {
   game_phase: "PG"|"P1M"|"1M"|"P2M"|"2M"|"P3M"|"3M"|"P4M"|"4M"|"P5M"|"5M" encoded as [u8; 4],
   home_primary: home team games won,
   away_primary: away team games won,
   home_secondary: 0,
   away_secondary: 0,
}

valorant (sport_id = 104): {
   game_phase: "PG"|"Maps"|"P1M"|"1M"|"P2M"|"2M"|"P3M"|"3M"|"P4M"|"4M"|"P5M"|"5M" encoded as [u8; 4],
   home_primary: home team maps won,
   away_primary: away team maps won,
   home_secondary: home team rounds won in current map,
   away_secondary: away team rounds won in current map,
}

```

## Accounts at a Glance

MM-owned account discriminators are **≥ 100** so they are not confused with aggregator accounts. A token account whose authority is a program PDA must be that PDA’s canonical ATA.

| Account | Discriminator | Seed | Notes |
| --- | --- | --- | --- |
| MM Market Data PDA | 100 | ["market_data", market_id_body, operator, mint] | created in init_market with a custom body |
| MM Config PDA | 101 | ["config"] | created in init_program |
| MM Event State | 104 | ["event_state", event_id] | `EventStateData` header + optional MM body; created in `init_event` at **sequence 0**; admin advances `game_state` / `sequence` via `update_event_state` |
| MM Token Account | n/a | ATA(config_pda, mint) | authority is the MM Config PDA; one per mint via `create_token_account` |

MM accounts owned by the aggregator:

| Account | Discriminator | Seed | Notes |
| --- | --- | --- | --- |
| MM Encumbrance PDA | 5 | ["encumbrance", mm_program_address, mint] | one per mint; `init_mm_mint_vault`; `encumbrance` plus `open_cashout_tickets` |
| MM Liability Token Account | n/a | ATA(encumbrance_pda, mint) | authority is the MM Encumbrance PDA; created with the vault |
| MM Info PDA | 13 | ["mm_info", mm_program_address] | created in `register_mm`; `blacklisted`, `open_vaults`, 20-slot RFQ salt register, and per-MM CPI signer |

## MM program instruction discriminators (router)

The Oracle hot-path in the example implementation is a (very efficient) suggestion. It uses xx CU per update. You can update your Market Data PDAs how you want, and might use 2 functions: one Doppler for frequent odds updates then a more complex function for less frequent updates.
The first byte of instruction data routes the MM program (oracle hot-path **0** is handled separately in implementations that use **Doppler**). Values **MUST** match `spamm_market_maker` and the CPI bytes embedded in `spamm_aggregator` for quote instructions.

| Discriminator | Instruction | Notes |
| --- | --- | --- |
| 0 | Oracle hot path | Doppler / similar; **not** in the Pinocchio router. Triggered by **2 accounts**, not by this disc table |
| 100 | `init_program` | Creates config PDA; may set `rfq_signer` |
| 101 | `set_rfq_signer` | Admin updates config `rfq_signer` |
| 102 | `create_token_account` | MM config ATA for one mint |
| 110 | `init_event` | Creates event state PDA `["event_state", event_id]` at **sequence 0**; optional extra body after the header |
| 111 | `init_market` | Creates market/oracle body under `["market_data", market_id_body, operator, mint]` |
| 112 | `close_event` | |
| 113 | `close_market` | |
| 114 | `update_event_state` | |
| 120 | `get_quote` | Single market; CPI from aggregator `fill_bet` or RPC to build tx |
| 121 | `fill_bet_quote` | Single market; CPI from aggregator `fill_bet` |
| 122 | `get_quote_parlay` | Multi-leg; CPI from aggregator `fill_parlay` or RPC to build tx |
| 123 | `fill_parlay_quote` | Multi-leg; CPI from aggregator `fill_parlay` |
| 130 | `fill_bet_rfq` | CPI from aggregator `fill_rfq_bet`; collateral transfer |
| 131 | `fill_parlay_rfq` | CPI from aggregator `fill_rfq_parlay`; collateral transfer |
| 140 | `get_cashout_quote` | Soft-fail; return 8-byte LE `max_payment`; CPI from `fill_cashout` / proxy |
| 141 | `fill_cashout_quote` | Transfer `amount_to_send` remainder from MM ATA; CPI from aggregator `fill_cashout` |
| 142 | `get_cashout_quote_parlay` | Soft-fail parlay cashout quote; return 8-byte LE `max_payment` |
| 143 | `fill_cashout_parlay_quote` | Transfer `amount_to_send` remainder; CPI from aggregator `fill_parlay_cashout` |
| 144 | `fill_cashout_rfq` | Transfer `amount_to_send` remainder; CPI from aggregator `fill_rfq_cashout` |
| 145 | `fill_cashout_parlay_rfq` | Transfer `amount_to_send` remainder; CPI from aggregator `fill_rfq_parlay_cashout` |
| 150 | `withdraw_from_token_account` | Admin withdraw from MM collateral ATA |
| 254 | `write_arbitrary_data` | Admin / dev tooling; may grow PDA |
| 255 | `force_close_pda` | Admin / dev tooling |

## Integration Lifecycle

1. Write your SPAMM program and ensure that account structs/headers match as expected and you have implemented `get_quote` / `fill_bet_quote` and, if you support parlays, `get_quote_parlay` / `fill_parlay_quote` correctly. If you support RFQ, implement `fill_bet_rfq` / `fill_parlay_rfq` and set an `rfq_signer`. If you support cashout, implement `get_cashout_quote` / `fill_cashout_quote`, `get_cashout_quote_parlay` / `fill_cashout_parlay_quote`, and for RFQ cashout `fill_cashout_rfq` / `fill_cashout_parlay_rfq`.
2. Deploy the SPAMM program.
3. Init the required SPAMM-owned accounts.
4. Register the SPAMM with the aggregator by calling `register_mm`. This creates the aggregator-owned `mm_info` PDA (`blacklisted = 1` initially).
5. Have the aggregator authority enable the SPAMM via `set_mm_blacklist` (`blacklisted = 0`), and open a mint vault per mint via `init_mm_mint_vault`.
6. Connect to an operator API to get events and markets. For RFQ, connect to the market-maker WebSocket (`/ws/mm`) with a signed `mm.hello`.
7. Create event state PDAs for events you wish to quote.
8. Create market data PDAs for markets you wish to quote.
9. If you want to net liabilities on a market, create a liability netting PDA for the event by calling `create_netting_account` and add lines to the netting account by calling `add_line_to_netting_account` (passing `period` and `mkt` for each spread/total line you want reserved). The main win market (FT in soccer, ML in non-soccer) is added by default.
10. Update the Event State PDA (`game_state` and `sequence`) as the event progresses, at least to sequence 1 for pre-game (accounts are initialized to sequence 0 to signal preparation stage).
11. Update the Market Data PDA as the market odds change.
12. Clients can now call the get_quote function of your SPAMM to get quotes for markets you are quoting. You should verify accounts that are passed and calculate the odds you want to offer based on the Market Data PDA and any data you have stored in your Config PDA and Event State PDA. For RFQ, clients POST `/api/rfq` and your MM replies with a signed quote over the WebSocket (include a fresh `maker_salt` per offer).
13. If your quote is in the top 5, the client will build a tx to attempt to fill the user bet. The aggregator will call the `get_quote` function again to get the best execution-time offers and then the `fill_bet_quote` function if you are still offering the best odds. You can update the Config PDA, Market Data PDA, and Event State PDA tail here if you wish. RFQ fills use `fill_rfq_bet` / `fill_rfq_parlay` instead (one MM, signed quote; salt consumed into `mm_info`).
14. You can close the netting account by calling `close_netting_account` once an event is over. To fully leave the aggregator, close all mint vaults (`close_mm_mint_vault`) and then call `deregister_mm` once no active (unexpired) RFQ salts remain.
15. You can manage your own Event State and Market Data PDAs as needed.

---

# SPAMM Aggregator

The aggregator is responsible for filling user bets with offers from the integrated SPAMMs. **Market operators** grade outcomes on their markets; the aggregator config `authority` will grade only as a fallback when an operator is delinquent. Anyone may settle graded tickets.

## Design Decisions

To be honest, I did not want the aggregator to be responsible for **grading** the bets or **holding any funds**, to reflect how propAMMs and their aggregators are designed. However, they are also simpler in that the only info needed for the quote is the two token mints, and once the swap is complete, that is the interaction over with. For betting, linking an **event/market id** for every single SPAMM using their own system would be nearly impossible, never mind trying to do it onchain. Therefore a **unified system of ids** is needed that **all SPAMMs must use**. This already puts the aggregator in a position of **responsibility for the bets**.

By offering **liability netting** on most markets, the aggregator massively improves the **capital efficiency** of each SPAMM and encourages them to try to **balance liabilities** which can increase the quality of the quotes offered. Without netting, each SPAMM would need to have a lot more capital on hand to be able to fill every bet. With the netting, the aggregator **must hold on to some of the funds** in order to distribute them to the winners. This puts **more responsibility on the aggregator**.

Settling bets could be the responsibility of the SPAMM if netting was not involved, but I believe it is a major improvement to have. As it is, the aggregator already holds a lot of responsibility so settling bets fairly is a natural extension. The alternative is no netting, SPAMMs hold the bet accounts, and users specify which SPAMMs are allowed to fill the bet based on the user trust of the SPAMM (similar to users opting out of Singbet filling orders on Mollybet since they are known to cancel bets for no reason). Forcing the user to profile every SPAMM is not a good user experience and would hinder new SPAMMs joining the network.

Parlays use two leg caps. A transaction holds **64 accounts**. **Auction fills** (`fill_parlay`) allow `MAX_PARLAY_LEGS = 20`. **RFQ parlays** (`fill_rfq_parlay`) allow `MAX_RFQ_PARLAY_LEGS = 40` because the instruction is a fixed **18** accounts at any leg count.

Event start times are **not** published onchain as part of the Event Id despite it probably being useful. The reason for this is that event times can change, like tennis and esports where the schedule is flexible, or due to weather etc. Market makers are likely to use event start time (as minutes until event start) as part of the quoting and, if the event time was published onchain, the aggregator would be responsible for keeping this correct. It is beyond the scope of the aggregator responsibility to keep this up to date to manage market maker risk, so market makers should be responsible for managing their own understanding of the event start time by posting it in the event state or market data PDAs. The onchain aggregator program should be as minimal as possible. Event start times (of best effort) are provided in the API, along with any other non-essential metadata.

## Market Operators

Every `MarketId` includes an `operator` address — the key responsible for grading bets on that market:

```rust
struct MarketId {
   event_id: EventId,
   player: u64,
   mkt: u16,
   period: u8,
   is_pregame: bool,
   operator: Address, // grades this market
   mint: Address,     // classic SPL mint this market settles in
}
```

The operator and mint are baked into the market id at fill time (auction and RFQ paths alike). MM market-data PDAs derive from `["market_data", market_id_body_wire, operator, mint]`. Mints are classic SPL Token only, with 1–10 decimals. The minimum stake or filler slice is `10^(decimals - 1)` (0.1 of the token). Every leg of a parlay must use that same mint.

`grade_bets` and `grade_parlay` accept a signer that is either that market’s `operator` or the aggregator config `authority` (fallback). For parlays, authority is checked **per graded leg** against that leg’s `market_id.operator`.

## Trust Assumptions

The **aggregator API** is responsible for providing **event and market ids** and linking them to a **real-world event**. The SPAMMs and users access this API and **trust these will be correct**. Each market’s **operator** grades bets; the aggregator `authority` is a fallback only. Everyone must trust that **bet grading** will reflect the **true outcome** of the market.

Since the aggregator **checks quotes at execution-time** and only selects the **best valid quotes**, **spoofing** quote responses to the client at the tx-building stage is **pointless**.

For **RFQ parlays**, fill-time trust is the MM `rfq_signer`: the aggregator does not re-verify on-chain market-data / event-state PDAs against the leg, only that the quote passed is correctly signed by the `rfq_signer`.

Everyone must trust that the **aggregator program** will **not** be upgraded to a **malicious version** that will steal the funds in pending bets and the liability token accounts.

## Pricing and Game Theory

Every bet is priced using a blind auction. Each SPAMM must offer their best price to win the right to fill the bet during the RPC tx-building stage, and then again during the actual onchain execution stage. A SPAMM could, theoretically, tell the difference between the two calls and lie during the tx-building stage but they would not get filled as other SPAMMs would be offering a better price. This makes the Nash Equilibrium of the SPAMM behaviour reach being honest at all times, and offering the most competitive price possible.

The addition of `min_odds_scaled` in the instruction data also ensures that all SPAMMs cannot collaborate to show a good price but then offer worse odds during the execution stage other than griefing. However, it just takes one honest SPAMM to act honestly and the bet would be filled.

## User Bet Flow

The **user bet flow** is as follows (single-leg `fill_bet`; parlay `fill_parlay` is the same pattern with multi-leg quotes and **no netting**):

1. The user (or UI) uses the aggregator API to find an event and market.
2. The user (or UI) uses the RPC to call the get_quote function of each SPAMM.
3. The user (or UI) uses these quotes to build a tx, including the 5 best quotes which fills the desired amount.
4. The user signs the tx and sends it to the network.
5. The aggregator checks the `get_quote` function of each SPAMM to ensure the user's fill is **as good as can be** at **execution-time**.
6. The aggregator works through the **valid quotes** in order and calls the `fill_bet_quote` function of each SPAMM to fill as much as possible of the bet amount at odds **no worse than requested**.
7. The aggregator ensures that the `fill_bet_quote` function was **successful** and the funds were transferred to the **mm liability token account**.
8. If the market is FT/ML, total or spread (pre-game or live), the aggregator will net the liability on the market for each market maker if they have opted into position netting for the event by creating a netting account data PDA. Encumbrance is always measured in total-payout terms (stake + profit), because the stake sits in the same liability token account that pays the winner.
9. The aggregator creates a bet PDA for the user, and the stake is transferred to the filling MM’s liability token account.
10. After the result is known, the bet is graded (`grade_bets` for single bets; `grade_parlay` for parlays).
11. Anyone can settle a graded ticket (`settle_bet` / `settle_parlay`).

### RFQ bet flow

RFQ is an alternate fill path for a **single MM** that has already signed a firm quote off-chain:

1. The MM sets `rfq_signer` on its config (`init_program` or `set_rfq_signer`), registers via `register_mm` (creating `mm_info`), is enabled via `set_mm_blacklist`, and connects to the aggregator RFQ WebSocket with a signed `mm.hello`.
2. The user (or UI) POSTs an RFQ request to `/api/rfq` with selections.
3. The hub fans the request to connected MMs; each MM may reply with a signed quote (`maxStake`, `oddsScaled`, `offerExpiry`, `makerSalt`, signature, and for parlays `legOddsScaled`).
4. The client picks a quote and builds `fill_rfq_bet` or `fill_rfq_parlay` (amount ≤ `maxStake`, before `offerExpiry`).
5. The aggregator verifies `!blacklisted` on `mm_info`, verifies the ed25519 signature over the canonical RFQ message against the MM’s on-chain `rfq_signer`, consumes `maker_salt` into `mm_info` (rejects duplicates / full register), CPIs `fill_bet_rfq` / `fill_parlay_rfq` (signed by `mm_info`) for collateral, then opens the bet PDA (one filler). Netting on single-bet RFQ follows the same rules as `fill_bet`. `fill_rfq_parlay` does **not** pass or re-check market-data / event-state PDAs — the signed message (including each leg’s `market_id`, `event_game_state`, and `event_state_sequence`) is the source of truth at fill.

### Freebet flow

Issuer-sponsored stake: the **issuer ATA** (not the user ATA) funds the bet. Ticket headers store that freebet PDA in `promo_account`. Fills are **all-or-nothing** (`ix.amount` must equal the freebet PDA amount and the auction/RFQ must fill that exact stake). Each fill is also gated by the voucher’s **MM whitelist** and **operator whitelist** (market `operator` on every leg). Freebets cannot be cashed out. Settle uses `settle_freebet` / `settle_freebet_parlay`: if the bet wins, the profit is paid to the user and the stake is returned to the issuer. If the bet loses, the stake goes to the market maker. Push / Cancelled / RolledBack reinstates the voucher (same amount, expiry `now + 3 days`). HalfWon / HalfLost reinstates at `amount / 2`.

1. Issuer auth calls `init_freebet_issuer`, `create_promo_issuer_ata` for the mint, deposits tokens, then `issue_freebet`.
2. User calls `freebet_fill_bet` / `freebet_fill_parlay` / RFQ siblings. Ix data is `freebet_id: u32` then the existing fill body; RFQ message signatures stay the same.
3. Grade as usual (`grade_bets` / `grade_parlay`).
4. Anyone calls `settle_freebet` / `settle_freebet_parlay`.

### Boost flow

The user pays the stake from their own ATA. The requested fill amount may be below `max_stake`, and the auction must fill that requested amount in full. At a winning settle the issuer ATA pays `actual_profit * boost_bps / 10_000`. `actual_profit` is the profit the market-maker liability ATA paid on that settle: each filler's win or half-win profit on a single, and the liability payment on a parlay, including a reduced `ModifiedWin`. `10_000` is 100% of that profit. Any non-zero `boost_bps` is accepted. Push / Cancelled / RolledBack reinstates the voucher (`expiry = now + 3 days`). Whitelists match freebets. Parlay odds are the product of each leg's `odds_scaled`. Boosts cannot be cashed out.

1. Issuer auth calls `init_freebet_issuer`, `create_promo_issuer_ata`, deposits tokens, then `issue_boost`.
2. User calls `boosted_fill_bet` / `boosted_fill_parlay` / RFQ siblings. Ix data is `boost_id: u32` then the existing fill body. The ticket stores that boost PDA in `promo_account`. Settle checks `issuer_auth` against the boost, and rent returns there.
3. Grade as usual.
4. Anyone calls `settle_boosted_bet` / `settle_boosted_parlay`, giving the user their usual profit from the market maker plus the extra profit from the issuer ATA.

## Liability Netting

SPAMM supports two mutually exclusive per-`(mm, mint)` vault netting modes (toggled via `set_vault_portfolio_mode` when the vault is empty). Both require the market `operator` to be approved on `ConfigPda.netting_operators` (`set_netting_operator_approved`, disc `134`), ensuring outcome consistency across netted tickets.

**MM-vault stake pooling.** At fill the user's stake moves straight into the filling MM's liability ATA, and the MM tops up only the shortfall (`compute_liability_shortfall(liability + stake, encumbrance, delta)`). Encumbrance, netting cells, and proofs are all expressed as **total payout** (`stake + profit`): a winning settle pays `stake + profit` from the liability ATA, a push / cancel / rollback refunds the stake from it, and a losing settle moves no tokens (the stake stays with the MM).

**Bucketed live rollback windows.** Every live fill stamps a `u64` `rollback_deadline = ((now / bucket) + 2) * bucket` (`config.live_rollback_bucket_secs`, default `300` s, max `3600` s, set via `set_live_rollback_bucket_secs` disc `8`; `0` keeps live legs rollbackable until settle). Until that deadline a losing (or half-losing) live leg keeps its stake (singles) or modified payout (parlays) reserved:
- **Mode 0:** once `now > rollback_deadline`, permissionless `crank_live_netting` (`131`) drops the live-rollback reserve on Mode 0 `NettingPda`s, reduces encumbrance, and sets `mode0_live_cranked = true` (leaving `rollback_deadline` intact for any Mode 1 co-fillers). A subsequent late `rollback_bet` restores the reserve (passing the 4-account stride with `mm_netting_pda`), bumps encumbrance, and requires the MM liability ATA to cover the new encumbrance (`LateRollbackInsufficientBuffer`).
- **Mode 1:** once a proof session starts after `rollback_deadline`, the leg is graded like a pregame leg and its rollback reserve drops automatically. `rollback_bet` emits an atomic `LOG_OP_ROLLBACK` (`3`, `NV1L` v2) re-keying the ticket to `rollback_deadline = u64::MAX`: zero encumbrance bump on-time; late rollbacks also bump `encumbrance` & `cum_payout_added`, and `finalize_proof_session` pulls any resulting collateral shortfall from the MM collateral ATA via `fill_parlay_rfq` CPI.

### Mode 0 — Instant Per-Event Grids & Dynamic Staircases (`portfolio_mode = 0`)

Instant same-slot netting for singles and same-game parlays (SGPs) on `(mm_program, event_id, period, operator, mint)` (`["netting", mm_program, event_id, period, operator, mint]`, disc `6`):

- **Kind 1 — `FixedScorelineGrid` (687 B):** 83-cell 2D Home × Away scoreline grid (`0..=7 × 0..=7` exact + `8+` overflow tail) for low-scoring sports (Soccer, Hockey, Baseball). Nets 1X2, BTTS, DC, FT+BTTS, OU/AH (including `.25`/`.75` half-wins), team totals, combo markets, Correct Score, and SGPs simultaneously.
- **Kind 2 — `Dynamic2DStaircase` (starts at 217 B, reallocs lazily):** Margin × Total 2D grid that starts with 0 cutpoints and losslessly inserts new spread/total cutpoints on first bet (duplicating split columns/rows), skipping impossible `(margin, total)` boxes. Ideal for NBA/NFL moving lines and SGPs.
- **Kind 3 — `Separate1DStaircases` (1,329 B):** Independent Margin 1D (`≤ 64` cuts) + Total 1D (`≤ 64` cuts) staircases for high-volatility live markets without 2D cell growth.

Cells hold total payouts: a winning single adds `stake + profit`, a push adds `stake`, and while live-rollbackable (`!is_pregame && !mode0_live_cranked`), both `Lost` and `HalfLost` reserve full `stake` (`2 * stake` in `2x` half-atoms). Once `now > rollback_deadline`, permissionless `crank_live_netting` (`131`) drops `2 * stake` from `Lost` cells and `stake` from `HalfLost` cells, reduces encumbrance, and sets `mode0_live_cranked = true`. The netting header also tracks `event_cancelled_payout` (the refund owed if the whole event is cancelled), and the effective peak is `max(grid_peak, event_cancelled_payout)` (`max(margin_peak + total_peak, event_cancelled_payout)` for `Separate1DStaircases`). Pregame SGPs put their full payout in the grid and their stake in the cancel total. Live same-game SGPs reserve `stake + p_mod` unnetted (`p_mod` is the worst-case single-leg rollback `ModifiedWin` profit) and grid the remaining `profit - p_mod`, so live rollbacks never cause underfunding. Close requires all cells to unwind to zero (`close_netting_account`).

### Mode 1 — Whole-Portfolio Streaming Proofs (`portfolio_mode = 1`)

Whole-portfolio netting across multi-game parlays, combined SGPs, and singles:

- Every fill/settle/rollback appends an `O(1)` rolling SHA-256 commitment (`log_hash`, `seq`, `open_total_payout`, `cum_payout_added`, `cum_payouts_paid`) to `MmEncumbrancePda` (191 B) and unconditionally emits a structured `NV1L` v2 `sol_log_data` event (`94 B` for `REMOVE`; `96 + 67 * num_legs` bytes for `ADD`; `128 + 67 * num_legs` bytes for `LOG_OP_ROLLBACK`, up to 40 legs; each canonical leg carries its `u64` `rollback_deadline`) even when `feature = "log"` is disabled on mainnet. Fills add the full `stake + reserved_profit` to encumbrance; settles decrement `encumbrance` only by the actual payout transferred out of the liability ATA (`0` on losses), guaranteeing settlement-order solvency.
- An off-chain solver (`portfolio_prover/` / `spamm-prover` CLI & daemon) hydrates `BookMirror` directly from on-chain `ActiveBookRowsPda` (`17`) + `ActiveBookLegsPda` (`18`), indexes ordered `NV1L` deltas via RPC (`getSignaturesForAddress` + `getTransaction`), verifies `fold_log_hash` / `fold_rollback_log_hash` locally, snapshots the vault (`140`), replays packed `DeltaOp`s (`141` single-tx or `147–149` multi-tx staged; ops `0..=4` including `ROLLBACK_EXISTING` / `ROLLBACK_NEW`), opens a temporary `ProofSessionPda` (`19`, via `142`), partitions live rows into `<= 256`-row islands (`143`, cluster-aware for oversized components), and streams CU-chunked DFS `TreeOp`s (`144`: `SplitMarket`, `LeafSum`, `LeafCliques`, `LeafEventGrid`, `LeafEventStaircase`, `LeafFightGrid`) tracking `full_mask`, `mod_mask`, `stake_only_mask` (rows that can only return their stake: pushed, cancelled, or rollbackable live singles), and `PathDrop`s for cancellations, pushes, quarter-ball halves, and live rollbacks. `LeafEventStaircase` projects every ML / spread / total / SGP row on one `(operator, event, period)` onto a stack-local Margin x Total staircase (up to `12 x 12` cuts), so multi-line NBA/NFL games net in a single op. Rollback windows are evaluated at the session's `snap_ts`.
- `finalize_proof_session` (`145`, 15 accounts) verifies full book coverage, updates `encumbrance = min(encumbrance, (running_total_c + added_since).saturating_sub(paid_since))` so trading never pauses during proof verification, and pulls any post-rollback collateral shortfall (`next_enc - liability_balance`) from the MM collateral ATA via `fill_parlay_rfq` CPI. Stale/abandoned sessions are cancelled via `abort_proof_session` (`146`).
- Benchmarks (Mollusk `ix_portfolio_realistic_weekend`, 60 games, 1,056 bets): the MM-funded share of collateral (requirement minus pooled open stake) drops by **84.1%** when the whole slate is proved at once and by **81.4% / 86.8% / 86.6%** across the three settlement waves; measured on total payout (stakes included) the requirement drops by 53–56%. A multi-line NFL game (ML, -3.0, -3.5, -6.5, 44.5, 47.5 + SGPs) nets to its exact worst case with one `LeafEventStaircase` op in about 61k CU.
- Run the standalone prover via `cargo run --manifest-path portfolio_prover/Cargo.toml --bin spamm-prover -- <run|daemon|plan>` (`run --once`, multi-vault `daemon --config vaults.json`, or `plan --json` for TypeScript/Bun bots using `aggregator/sdk/ts`).

## API

The **operator API** will be responsible for providing:

- a map of sports to sport ids
- a map of leagues to league ids
- a map of events to event ids
- a defined system of period ids
- a defined system of market ids
- a map of players to player ids
- the `EventGameState` snapshot and `sequence` for each event

**SPAMMs should NOT** rely on the published snapshot in reflecting reality to the millisecond. If you have access to a **faster data feed**, you should use it to advance `sequence` and refresh `game_state` so your quotes **match reality** as closely as possible. Keep your Market Data PDA and Event State PDA in sync with each other to avoid filling at **stale odds or stale game state**.

### RFQ bet flow

The API hosts an RFQ collect path for signed-quote fills:

- `POST /api/rfq` — fan-out the request to connected MMs, wait up to **2 seconds** (`RFQ_COLLECT_TIMEOUT_MS`), return `{ requestId, quotes, timedOut, mmCount }`.
- `WS /ws/mm` — market-maker sockets. On connect, send signed `mm.hello` (`mmProgramId`, `rfqSigner`, `timestamp`); the hub checks the MM is on the aggregator `mm_list`, that on-chain `rfq_signer` matches, and that the ed25519 hello signature verifies (`|Δt| ≤ 60s`). Ack: `mm.hello.ack`. Quotes arrive as `rfq.quote` replies to hub `rfq.request` messages.

Request body shape: `{ user, betId, amount, selections[] }` — each selection carries `marketId`, `side`, `eventStateSequence`, `eventGameState`. Quote shape: `{ mmProgramId, maxStake, oddsScaled, offerExpiry, makerSalt, signature (base64), legOddsScaled[] }` (parlay quotes must supply one scaled odds per leg).

`maker_salt` is a per-offer unique `u64` chosen by the MM and included in the signed message. On fill, the aggregator records `(offer_expiry, maker_salt)` in the MM’s `mm_info` PDA (`["mm_info", mm_program]`, **20** slots). Duplicate salts fail with `RfqMakerIdAlreadyUsed`; a full register with no expired slots fails with `RfqRegisterFull`. Expired lines are pruned on consume, so keep `offer_expiry` short.

Offer expiry is unix seconds; the tx must land before it. In practice set it about 10–60 seconds ahead — enough for the UI to show the offer and the user to sign. Too long and a held quote can be filled after odds move; too short and slow signers miss the window.

| `RFQ_NETWORK_DOMAIN` | Cluster |
| --- | --- |
| 1 | mainnet |
| 2 | devnet |
| 3 | local |

| `Kind` | Message |
| --- | --- |
| 1 | bet |
| 2 | parlay |
| 3 | cashout bet |
| 4 | cashout parlay |

## Accounts at a Glance

| Account | Discriminator | Seed/Auth | Notes |
| --- | --- | --- | --- |
| Bet PDA Accounts | 1 | ["bet", user_address, bet_id] | created in fill_bet / fill_rfq_bet |
| Parlay Bet PDA Accounts | 2 | ["parlay", user_address, bet_id] | header + `num_legs` live `ParlayLegWire`s |
| MM List PDA | 3 | ["mm_list"] | created in init_program, used by clients to find SPAMMs to reach for quotes |
| Config PDA | 4 | ["config"] | 1,067 B; status, authority, live_cashout_delay, live_rollback_bucket_secs, and up to 32 approved netting operators |
| MM Encumbrance PDA | 5 | ["encumbrance", mm_program_address, mint] | 191 B; `encumbrance`, `open_cashout_tickets`, `portfolio_mode`, and Mode 1 rolling log + snapshot state |
| MM Liability Token Account | n/a | ATA(encumbrance_pda, mint) | authority is the MM Encumbrance PDA |
| MM Netting PDA | 6 | ["netting", mm_program_address, event_id, period, operator, mint] | Mode 0 grid/staircase (`FixedScorelineGrid`, `Dynamic2DStaircase`, or `Separate1DStaircases`) |
| Cashout Escrow PDA | 7 | ["cashout_escrow", user_address, orig_bet_id, is_parlay] | live cashout delay escrow; holds payment until claim/revert |
| Cashout Account PDA | 8 | ["cashout", filling_mm, cashout_id] | novated single-bet slice owned by filling MM; settleable like a bet |
| Cashout Parlay Account PDA | 9 | ["cashout_parlay", filling_mm, cashout_id] | novated parlay slice owned by filling MM (carries SGP netting fields) |
| Promo Issuer PDA | 10 | ["promo_issuer", auth] | promo fund authority; `open_count` of in-flight freebets and boosts |
| Freebet PDA | 11 | ["freebet", auth, mint, freebet_id] | Available/Used voucher; trailing MM whitelist (`num_mms == 0` = any MM) then operator whitelist (`num_operators == 0` = any operator) |
| Boost PDA | 12 | ["boost", auth, mint, boost_id] | Same voucher shape as a freebet, plus `boost_bps` |
| MM Info PDA | 13 | ["mm_info", mm_program_address] | created in `register_mm`; `blacklisted`, `open_vaults`, 20 lines of `(expiry, maker_salt)`, and per-MM CPI signer |
| Event Result PDA | 14 | ["event_result", operator, event_id, period] | 15 B write-once final score or `Cancelled` for all score-derived markets on `(operator, event, period)` |
| Market Result PDA | 15 | ["market_result", operator, event_id, player_le, mkt_le, period] | 12 B write-once outcome for player props and non-score markets (including Soccer To Qualify `mkt 0`) |
| Event Seq PDA | 16 | ["event_seq", operator, event_id] | Strictly append-only `(seq: u16, max_valid_ts: u64)` cutoffs; live bets with `timestamp > max_valid_ts` or skipped `seq` fail settle with `BetOutsideValidSeqRange` until rolled back |
| Active Book Rows PDA | 17 | ["active_book_rows", mm_program, mint] | Mode 1 header + canonical `BookRow` array (`64 B` each) |
| Active Book Legs PDA | 18 | ["active_book_legs", mm_program, mint] | Mode 1 compact `BookLeg` pool (`36 B` each, including the leg's `u64` `rollback_deadline`) |
| Proof Session PDA | 19 | ["proof_session", mm_program, mint] | 4,554 B temporary Mode 1 streaming DFS verification state (`24 × 144 B` `StackFrame`s) |
| Delta Stage PDA | 20 | ["delta_stage", mm_program, mint] | Temporary multi-tx Mode 1 delta staging buffer (`147–149`) |
| Issuer Token Account | n/a | ATA(promo_issuer_pda, mint) | one per mint; funds freebet stake at fill and boost profit at settle |

## Aggregator Instructions

The first byte of aggregator instruction `data` selects the handler.

| Discriminator | Instruction |
| --- | --- |
| 0 | `init_program` |
| 1 | `change_config_status` |
| 2 | `register_mm` |
| 3 | `deregister_mm` |
| 4 | `init_mm_mint_vault` |
| 5 | `close_mm_mint_vault` |
| 6 | `set_mm_blacklist` |
| 7 | `set_live_cashout_delay` |
| 8 | `set_live_rollback_bucket_secs` |
| 10 | `fill_bet` |
| 11 | `fill_parlay` |
| 12 | `fill_rfq_bet` |
| 13 | `fill_rfq_parlay` |
| 20 | `freebet_fill_bet` |
| 21 | `freebet_fill_parlay` |
| 22 | `freebet_fill_rfq_bet` |
| 23 | `freebet_fill_rfq_parlay` |
| 30 | `boosted_fill_bet` |
| 31 | `boosted_fill_parlay` |
| 32 | `boosted_fill_rfq_bet` |
| 33 | `boosted_fill_rfq_parlay` |
| 90 | `fill_cashout` |
| 91 | `fill_parlay_cashout` |
| 92 | `fill_rfq_cashout` |
| 93 | `fill_rfq_parlay_cashout` |
| 94 | `claim_cashout_escrow` |
| 95 | `revert_cashout` |
| 102 | `post_event_result` |
| 103 | `post_market_result` |
| 104 | `rollback_bet` |
| 105 | `apply_results_to_parlay` |
| 106 | `close_old_result` |
| 107 | `post_event_seq` |
| 110 | `settle_bet` |
| 111 | `settle_parlay` |
| 112 | `settle_freebet` |
| 113 | `settle_freebet_parlay` |
| 114 | `settle_boosted_bet` |
| 115 | `settle_boosted_parlay` |
| 130 | `create_netting_account` |
| 131 | `crank_live_netting` |
| 133 | `close_netting_account` |
| 134 | `set_netting_operator_approved` |
| 135 | `set_vault_portfolio_mode` |
| 136 | `grow_active_book` |
| 137 | `compact_active_book` |
| 138 | `close_active_book` |
| 140 | `snapshot_portfolio` |
| 141 | `apply_log_delta` |
| 142 | `start_proof_session` |
| 143 | `start_island` |
| 144 | `step_verify_tree` |
| 145 | `finalize_proof_session` |
| 146 | `abort_proof_session` |
| 147 | `stage_log_delta` |
| 148 | `commit_staged_deltas` |
| 149 | `abort_delta_stage` |
| 150 | `withdraw_from_liability_account` |
| 160 | `init_freebet_issuer` |
| 161 | `remove_freebet_issuer` |
| 162 | `withdraw_freebet_funds` |
| 163 | `create_promo_issuer_ata` |
| 164 | `close_promo_issuer_ata` |
| 165 | `issue_freebet` |
| 166 | `revoke_freebet` |
| 167 | `issue_boost` |
| 168 | `revoke_boost` |
| 200 | `get_quote_proxy` |
| 201 | `get_parlay_quote_proxy` |
| 202 | `get_market_quotes_proxy` |
| 203 | `get_cashout_quote_proxy` |
| 204 | `get_parlay_cashout_quote_proxy` |
| 220 | `message` |
| 254 | `write_arbitrary_data` |
| 255 | `force_close_pda` |

### init_program

Discriminator: **0**

This is called by the aggregator admin to initialize the program and set up program-owned accounts.

Data: `None`

Accounts:

| Index | Account | Role | Notes |
| --- | --- | --- | --- |
| 0 | aggregator authority | writable, signer | Set as initial `authority` in config PDA |
| 1 | config pda | writable | Must be uninitialized. |
| 2 | mm list pda | writable | Must be uninitialized. |
| 3 | rent sysvar | readonly | Must be the rent sysvar |
| 4 | system program | readonly | Must be the system program |

### change_config_status

Discriminator: **1**

This is called by the aggregator admin to change the status of the aggregator config.

Data:

```rust
struct ChangeConfigStatusIxData {
   discriminator: u8, // 1
   status: u8, // 0 = paused, 1 = unpaused
}
```

Accounts:

| Index | Account | Role | Notes |
| --- | --- | --- | --- |
| 0 | aggregator authority | signer | Must match `authority` in config PDA |
| 1 | config pda | writable | |
| 2 | system program | readonly | Placeholder |

### register_mm

Discriminator: **2**

This is called by a SPAMM admin to register the SPAMM with the aggregator. Registration **verifies** the signer matches the MM config `admin`; it does **not** set or change that field. It creates the aggregator-owned `mm_info` PDA (`blacklisted = 1`, `open_vaults = 0`, 20 empty RFQ salt slots). The aggregator authority must call `set_mm_blacklist` (`0`) before the MM can fill bets. It does **not** open a mint vault — call `init_mm_mint_vault` once per mint.

Data: `None`

Accounts (**8**):

| Index | Account | Role | Notes |
| --- | --- | --- | --- |
| 0 | mm admin | writable, signer | Pays list resize and `mm_info` rent; must match MM config `admin` |
| 1 | mm program | readonly | Must be executable (a program) |
| 2 | mm config pda | readonly | Must be **initialized**; signer verified as MM config `admin` |
| 3 | aggregator config pda | readonly | Must be the Aggregator Config PDA |
| 4 | mm list pda | writable | |
| 5 | rent sysvar | readonly | Must be the rent sysvar |
| 6 | system program | readonly | Must be the system program |
| 7 | mm info pda | writable | Must be uninitialized; seeds `["mm_info", mm_program]` |

### deregister_mm

Discriminator: **3**

Removes an MM program id from `mm_list` and closes its `mm_info` PDA (rent to `mm_admin`). All mint vaults must be closed first via `close_mm_mint_vault` (`open_vaults == 0`) and no active (unexpired) RFQ salts may remain. Callable by `aggregator_authority` or by `mm_admin` (when the MM is not blacklisted).

Data: `None`

Accounts (**10**):

| Index | Account | Role | Notes |
| --- | --- | --- | --- |
| 0 | aggregator authority | writable | Signer for aggregator-authority path; must match `authority` in aggregator config PDA if signing |
| 1 | mm admin | writable | Signer for self-deregister path; receives shrunk `mm_list` and closed `mm_info` rent; must match MM config `admin` |
| 2 | mm program | readonly | Must be executable |
| 3 | mm config pda | readonly | |
| 4 | aggregator config pda | readonly | |
| 5 | mm list pda | writable | MM program id removed from list |
| 6 | rent sysvar | readonly | |
| 7 | system program | readonly | |
| 8 | mm info pda | writable | `open_vaults` must be 0 and no active RFQ salts; closed on success |
| 9 | clock sysvar | readonly | Used to check active RFQ salts |

### init_mm_mint_vault

Discriminator: **4**

Called by the MM admin, once per mint, after `register_mm`. The MM config ATA for that mint must already exist (`create_token_account`). Opens the encumbrance PDA and its liability ATA, and increments `open_vaults` on `mm_info`.

Data: `None`

Accounts (**13**):

| Index | Account | Role | Notes |
| --- | --- | --- | --- |
| 0 | mm admin | writable, signer | Must match MM config `admin` |
| 1 | mm program | readonly | Must be executable and on `mm_list` |
| 2 | mm config pda | readonly | |
| 3 | mm list pda | readonly | |
| 4 | mm encumbrance pda | writable | Must be uninitialized; seeds `["encumbrance", mm_program, mint]` |
| 5 | mm liability token account | writable | Must be uninitialized; ATA of the encumbrance PDA |
| 6 | mm token account | readonly | Existing config ATA for this mint |
| 7 | mint | readonly | Classic SPL mint |
| 8 | token program | readonly | |
| 9 | associated token program | readonly | |
| 10 | rent sysvar | readonly | |
| 11 | system program | readonly | |
| 12 | mm info pda | writable | Increments `open_vaults` |

### close_mm_mint_vault

Discriminator: **5**

Called by the MM admin or aggregator authority to close one mint vault without removing the MM from the list. `encumbrance` and `open_cashout_tickets` on the encumbrance PDA must be **0**. Decrements `open_vaults` on `mm_info`.

Data: `None`

Accounts (**13**):

| Index | Account | Role | Notes |
| --- | --- | --- | --- |
| 0 | authority | signer | MM config `admin` or aggregator config `authority` |
| 1 | mm admin | writable | Receives ATA dust and PDA rent; must match MM config `admin` |
| 2 | mm program | readonly | |
| 3 | mm config pda | readonly | |
| 4 | aggregator config pda | readonly | |
| 5 | mm encumbrance pda | writable | `encumbrance` and `open_cashout_tickets` must be 0 |
| 6 | mm liability token account | writable | Closed after the token balance moves to the config ATA |
| 7 | mm token account | writable | Config ATA; receives leftover tokens |
| 8 | mint | readonly | |
| 9 | token program | readonly | |
| 10 | associated token program | readonly | |
| 11 | system program | readonly | |
| 12 | mm info pda | writable | Decrements `open_vaults` |

### set_mm_blacklist

Discriminator: **6**

Called by the aggregator authority to set `blacklisted` (`0` = active, `1` = blacklisted) on an MM’s `mm_info` PDA. Blacklisted MMs cannot fill new bets or cashouts (`MmBlacklisted`).

Data (1 byte):

```rust
struct SetMmBlacklistIxData {
   discriminator: u8, // 6
   blacklisted: u8,   // 0 = active, 1 = blacklisted
}
```

Accounts (**4**):

| Index | Account | Role | Notes |
| --- | --- | --- | --- |
| 0 | aggregator authority | signer | Must match `authority` in aggregator config PDA |
| 1 | aggregator config pda | readonly | |
| 2 | mm program | readonly | Must be executable |
| 3 | mm info pda | writable | Seeds `["mm_info", mm_program]` |

`mm_info` layout (324 bytes): discriminator **13**, `bump: u8`, `blacklisted: u8`, `open_vaults: u8`, then **20** lines of packed `(expiry: u64, maker_salt: u64)`. Empty RFQ salt slots use `expiry == 0`.

### set_live_cashout_delay

Discriminator: **7**

Called by the aggregator authority to set `live_cashout_delay` (seconds, `<= 3600`) on the aggregator config PDA.

Data (4 bytes):

```rust
struct SetLiveCashoutDelayIxData {
   discriminator: u8,       // 7
   live_cashout_delay: u32, // seconds, <= 3600
}
```

Accounts (**3**):

| Index | Account | Role | Notes |
| --- | --- | --- | --- |
| 0 | aggregator authority | signer | Must match `authority` in aggregator config PDA |
| 1 | config pda | writable | |
| 2 | system program | readonly | Placeholder |

`config` PDA layout prefix: discriminator **4**, `status: u8`, `authority: Address`, `live_cashout_delay: u32`, `live_rollback_bucket_secs: u32`, then the netting operator table.

### set_live_rollback_bucket_secs

Discriminator: **8**

Called by the aggregator authority to set `live_rollback_bucket_secs` (seconds, `<= 3600`, default `300`) on the aggregator config PDA. Live fills stamp `rollback_deadline = ((now / bucket) + 2) * bucket`, giving every live bet an unconditional rollback window of 1–2 buckets. `0` keeps live legs rollbackable until settle.

Data (4 bytes): `live_rollback_bucket_secs: u32` (little-endian).

Accounts (**3**): `authority` (signer; must match config `authority`), `config_pda` (writable), `system_program` (readonly placeholder).

### init_freebet_issuer

Discriminator: **160**

Called by an issuer authority to create the promo issuer PDA. Auth pays rent. Create each mint's ATA with `create_promo_issuer_ata`.

Data: `None`

Accounts:

| Index | Account | Role | Notes |
| --- | --- | --- | --- |
| 0 | auth | writable, signer | Pays rent; becomes issuer `auth` |
| 1 | issuer pda | writable | Must be uninitialized; seeds `["promo_issuer", auth]` |
| 2 | rent sysvar | readonly | |
| 3 | system program | readonly | |

### remove_freebet_issuer

Discriminator: **161**

Requires `open_count == 0`. Closes the issuer PDA (rent to auth). Close every issuer ATA first with `close_promo_issuer_ata`.

Data: `None`

Accounts:

| Index | Account | Role | Notes |
| --- | --- | --- | --- |
| 0 | auth | writable, signer | Must match issuer PDA `auth`; receives rent |
| 1 | issuer pda | writable | Closed |

### create_promo_issuer_ata

Discriminator: **163**

Called by the issuer auth to create the issuer ATA for one mint. Call again for each extra mint.

Data: `None`

Accounts:

| Index | Account | Role | Notes |
| --- | --- | --- | --- |
| 0 | auth | writable, signer | Pays rent |
| 1 | issuer pda | readonly | ATA wallet |
| 2 | issuer ata | writable | Must be uninitialized |
| 3 | mint | readonly | |
| 4 | token program | readonly | |
| 5 | associated token program | readonly | |
| 6 | system program | readonly | |

### close_promo_issuer_ata

Discriminator: **164**

Drains one issuer ATA to `dest_ata` and closes it. Requires `open_count == 0`.

Data: `None`

Accounts:

| Index | Account | Role | Notes |
| --- | --- | --- | --- |
| 0 | auth | writable, signer | Must match issuer PDA `auth` |
| 1 | issuer pda | readonly | Signs the close |
| 2 | issuer ata | writable | Drained then closed |
| 3 | dest ata | writable | Receives the token balance |
| 4 | mint | readonly | |
| 5 | token program | readonly | |

### withdraw_freebet_funds

Discriminator: **162**

Transfers `amount` from the issuer ATA to the dest ATA (issuer PDA signs). No encumbrance math.

Data:

```rust
struct WithdrawFreebetFundsIxData {
   discriminator: u8, // 162
   amount: u64,
}
```

Accounts:

| Index | Account | Role | Notes |
| --- | --- | --- | --- |
| 0 | auth | signer | Must match issuer PDA `auth` |
| 1 | issuer pda | readonly | PDA signer for the transfer |
| 2 | issuer ata | writable | Source |
| 3 | dest ata | writable | Must be auth-owned ATA for the mint |
| 4 | mint | readonly | |
| 5 | token program | readonly | |

### issue_freebet

Discriminator: **165**

Creates a freebet PDA for `user` and increments issuer `open_count`. Max **10** MMs and **5** operators.

Data:

```rust
struct IssueFreebetIxData {
   discriminator: u8, // 165
   freebet_id: u32,   // must be > 0
   expiry: u64,       // unix seconds; must be > now
   amount: u64,
   min_odds_scaled: u32,
   max_odds_scaled: u32,
   min_legs: u8,
   num_mms: u8,       // 0..=10; 0 = any MM
   num_operators: u8, // 0..=5; 0 = any market operator
   allowed_mms: [Address; num_mms],
   allowed_operators: [Address; num_operators],
}
```

Accounts:

| Index | Account | Role | Notes |
| --- | --- | --- | --- |
| 0 | auth | writable, signer | Must match issuer PDA `auth` |
| 1 | issuer pda | writable | |
| 2 | user | readonly | Recipient; not required to sign |
| 3 | freebet pda | writable | Must be uninitialized; seeds `["freebet", auth, mint, freebet_id]` |
| 4 | mint | readonly | |
| 5 | rent sysvar | readonly | |
| 6 | system program | readonly | |
| 7 | clock sysvar | readonly | Expiry must be in the future |

### revoke_freebet

Discriminator: **166**

Auth-only revoke.

Data:

```rust
struct RevokeFreebetIxData {
   discriminator: u8, // 166
   freebet_id: u32,
}
```

Accounts:

| Index | Account | Role | Notes |
| --- | --- | --- | --- |
| 0 | auth | writable, signer | Must match freebet `issuer_auth`; receives rent |
| 1 | issuer pda | writable | |
| 2 | freebet pda | writable | Must be `Available` |

### issue_boost

Discriminator: **167**

Creates a boost PDA for `user` and increments issuer `open_count`. Max **10** MMs and **5** operators. See Boost flow for `boost_bps`.

Data:

```rust
struct IssueBoostIxData {
   discriminator: u8, // 167
   boost_id: u32,     // must be > 0
   expiry: u64,       // unix seconds; must be > now
   max_stake: u64,
   min_odds_scaled: u32,
   max_odds_scaled: u32,
   boost_bps: u32,    // must be > 0; 10_000 = 100% of reserved profit
   min_legs: u8,
   num_mms: u8,       // 0..=10; 0 = any MM
   num_operators: u8, // 0..=5; 0 = any market operator
   allowed_mms: [Address; num_mms],
   allowed_operators: [Address; num_operators],
}
```

Accounts:

| Index | Account | Role | Notes |
| --- | --- | --- | --- |
| 0 | auth | writable, signer | Must match issuer PDA `auth` |
| 1 | issuer pda | writable | |
| 2 | user | readonly | Recipient; not required to sign |
| 3 | boost pda | writable | Must be uninitialized; seeds `["boost", auth, mint, boost_id]` |
| 4 | mint | readonly | |
| 5 | rent sysvar | readonly | |
| 6 | system program | readonly | |
| 7 | clock sysvar | readonly | Expiry must be in the future |

### revoke_boost

Discriminator: **168**

Auth-only revoke of an `Available` boost. Decrements issuer `open_count`.

Data:

```rust
struct RevokeBoostIxData {
   discriminator: u8, // 168
   boost_id: u32,
}
```

Accounts:

| Index | Account | Role | Notes |
| --- | --- | --- | --- |
| 0 | auth | writable, signer | Must match boost `issuer_auth`; receives rent |
| 1 | issuer pda | writable | |
| 2 | boost pda | writable | Must be `Available` |
| 3 | mint | readonly | |

### fill_bet

Discriminator: **10**

This is called by a user to place a bet.

Data:

```rust
struct FillBetIxData {
   discriminator: u8, // 10
   bet_id: u64,
   market_id: MarketId,
   side: u8, // two-outcome: 0 or 1; three-sided mkt 1 or 5: 0, 1, or 2
   amount: u64,
   min_odds_scaled: u32,
   event_state_sequence: u16,
   event_game_state: EventGameState,
}
```

Accounts:

| Index | Account | Role | Notes |
| --- | --- | --- | --- |
| 0 | feepayer | writable, signer | Pays rent for bet PDA and extra netting-line rent if a fill inserts a new line |
| 1 | frontend | readonly | [Frontend](#frontend) |
| 2 | user | readonly, signer | Must match user ATA owner |
| 3 | user ata | writable | |
| 4 | bet pda | writable | Must be uninitialized |
| 5 | config pda | readonly | Aggregator config |
| 6 | mint | readonly | |
| 7 | token program | readonly | |
| 8 | rent sysvar | readonly | |
| 9 | system program | readonly | |
| 10 | Clock sysvar | readonly | Passed through to MM `get_quote` CPI |

Then for each MM:

| Index | Account | Role | Notes |
| --- | --- | --- | --- |
| 0 | mm program | readonly | Must be executable (a program) |
| 1 | mm config pda | writable | |
| 2 | mm event state pda | writable | Forwarded to MM `fill_bet_quote` (unverified on fill) |
| 3 | mm market data pda | writable | |
| 4 | mm encumbrance pda | writable | |
| 5 | mm liability token account | writable | |
| 6 | mm token account | writable | |
| 7 | mm netting pda | writable | Must match expected but can be uninitialized |
| 8 | mm info pda | readonly | Seeds `["mm_info", mm_program]`; checked `!blacklisted` and signs fill CPI |

### fill_parlay

Discriminator: **11**

This is called by a user to place a multi-leg parlay.

Data:

```rust
struct FillParlayIxData {
   discriminator: u8, // 11
   bet_id: u64,
   amount: u64,
   min_odds_scaled: u32,
   num_legs: u8,         // L, must be 2..=MAX_PARLAY_LEGS (20)
   legs: [ParlayLegSel; L],
}
```

Accounts:

| Index | Account | Role | Notes |
| --- | --- | --- | --- |
| 0 | feepayer | writable, signer | Pays rent for parlay bet PDA |
| 1 | frontend | readonly | [Frontend](#frontend) |
| 2 | user | readonly, signer | Must match user ATA owner |
| 3 | user ata | writable | Stake source |
| 4 | bet pda | writable | Must be uninitialized |
| 5 | config pda | readonly | Aggregator config |
| 6 | mint | readonly | |
| 7 | token program | readonly | |
| 8 | rent sysvar | readonly | |
| 9 | system program | readonly | |
| 10 | Clock sysvar | readonly | Passed through to MM `get_quote_parlay` CPI |

Then the MM:

| Index | Account | Role | Notes |
| --- | --- | --- | --- |
| 0 | mm program | readonly | Must be executable (a program) |
| 1 | mm config pda | writable | |
| 2 | mm encumbrance pda | writable | |
| 3 | mm liability token account | writable | |
| 4 | mm token account | writable | |
| 5 | mm info pda | readonly | Seeds `["mm_info", mm_program]`; checked `!blacklisted` and signs fill CPI |
| 6 | mm netting pda | writable | Mode 0 same-game SGP netting PDA, or system program if none |

Then for each leg:

| Index | Account | Role | Notes |
| --- | --- | --- | --- |
| 0 | mm market data | readonly | |
| 1 | mm event state | readonly | |

### fill_rfq_bet

Discriminator: **12**

Signed-quote single-market fill against **one** MM (no competitive auction). The aggregator verifies `!blacklisted` on `mm_info`, verifies an ed25519 signature over the canonical RFQ message using the MM config’s `rfq_signer`, consumes `maker_salt` into `mm_info`, CPIs MM `fill_bet_rfq` (signed by `mm_info`), then opens the bet PDA with that MM as the sole filler. Netting uses the same rules as `fill_bet`.

Data:

```rust
struct FillRfqBetIxData {
   discriminator: u8, // 12
   bet_id: u64,
   market_id: MarketId,
   side: u8,
   amount: u64,         // MIN_BET_AMOUNT ≤ amount requested by the user ≤ max_stake
   odds_scaled: u32,
   event_state_sequence: u16,
   event_game_state: EventGameState,
   max_stake: u64,        // signed amount offered by the mm; max offered by the mm
   offer_expiry: u64,        // unix seconds; tx must execute before this
   maker_salt: u64,          // unique per offer; consumed into mm_info
   signature: [u8; 64],
}
```

Canonical signed message

`domain | kind=1 | user_address | bet_id | market_id | event_game_state | event_state_sequence | side | max_stake | odds_scaled | offer_expiry | maker_salt | mm_program_id`

Note: fill `amount` is **not** in the signed message — only `max_stake`.

Accounts (**11** fixed):

| Index | Account | Role | Notes |
| --- | --- | --- | --- |
| 0 | feepayer | writable, signer | Pays rent for bet PDA and extra netting-line rent if a fill inserts a new line |
| 1 | frontend | readonly | [Frontend](#frontend) |
| 2 | user | readonly, signer | Must match user ATA owner |
| 3 | user ata | writable | |
| 4 | bet pda | writable | Must be uninitialized |
| 5 | config pda | readonly | Aggregator config |
| 6 | mint | readonly | |
| 7 | token program | readonly | |
| 8 | rent sysvar | readonly | |
| 9 | system program | readonly | |
| 10 | Clock sysvar | readonly | Offer expiry check; passed through to MM CPI |

Then the MM (**9**):

| Index | Account | Role | Notes |
| --- | --- | --- | --- |
| 0 | mm program | readonly | Must be executable |
| 1 | mm config pda | writable | Holds `rfq_signer` |
| 2 | mm event state pda | writable | Aggregator verifies (`verify_event_state`) before MM CPI; MM CPI may ignore |
| 3 | mm market data pda | writable | Aggregator verifies (`verify_mm_market_data_pda`) before MM CPI; MM CPI may ignore |
| 4 | mm encumbrance pda | writable | |
| 5 | mm liability token account | writable | |
| 6 | mm token account | writable | |
| 7 | mm netting pda | writable | Real netting PDA, or system program if none |
| 8 | mm info pda | writable | Seeds `["mm_info", mm_program]`; checked `!blacklisted`, consumes `maker_salt`, signs fill CPI |

### fill_rfq_parlay

Discriminator: **13**

Signed-quote multi-leg fill against **one** MM. Verifies ed25519 over the parlay RFQ message, consumes `maker_salt`, CPIs MM `fill_parlay_rfq`, opens a parlay bet PDA. No netting. `num_legs` must be **2..=MAX_RFQ_PARLAY_LEGS (40)**; product of per-leg `odds_scaled` must match the ticket `odds_scaled`.

**No** per-leg market-data or event-state accounts — those values are assumed to be verified offchain by the mm before signature.

Data:

```rust
struct FillRfqParlayIxHeader {
   bet_id: u64,
   amount: u64,
   odds_scaled: u32,
   max_stake: u64,
   offer_expiry: u64,
   maker_salt: u64,
   num_legs: u8,
   legs: [ParlayLegQuoted; num_legs],
   signature: [u8; 64],
}
```

Canonical signed message (real legs only — **not** padded; kind **2**):

`domain | kind=2 | user | bet_id | max_stake | odds_scaled | offer_expiry | maker_salt | mm_program_id | num_legs | (market_id | side | event_state_sequence | event_game_state | odds_scaled)×num_legs`

Accounts (**11** fixed — no per-leg PDAs):

| Index | Account | Role | Notes |
| --- | --- | --- | --- |
| 0 | feepayer | writable, signer | Pays rent for parlay bet PDA |
| 1 | frontend | readonly | [Frontend](#frontend) |
| 2 | user | readonly, signer | Must match user ATA owner |
| 3 | user ata | writable | Stake source |
| 4 | bet pda | writable | Must be uninitialized |
| 5 | config pda | readonly | Aggregator config |
| 6 | mint | readonly | |
| 7 | token program | readonly | |
| 8 | rent sysvar | readonly | |
| 9 | system program | readonly | |
| 10 | Clock sysvar | readonly | Offer expiry check; passed through to MM CPI |

Then the MM (**7**):

| Index | Account | Role | Notes |
| --- | --- | --- | --- |
| 0 | mm program | readonly | |
| 1 | mm config pda | writable | |
| 2 | mm encumbrance pda | writable | |
| 3 | mm liability token account | writable | |
| 4 | mm token account | writable | |
| 5 | mm info pda | writable | Seeds `["mm_info", mm_program]`; checked `!blacklisted`, consumes `maker_salt`, signs fill CPI |
| 6 | mm netting pda | writable | Mode 0 same-game SGP netting PDA, or system program if none |

### fill_cashout

Discriminator: **90**

Auction cashout of an open single-bet ticket. CPIs each MM’s `get_cashout_quote`, picks the best **payment**, then pays that amount to the dest (user ATA pregame, or escrow ATA when live delay applies): the aggregator spends **free** tokens on the filling MM’s liability ATA first (`balance − max(encumbrance, 0)`), then CPIs `fill_cashout_quote` with `amount_to_send` = remainder from the MM token ATA (CPI still runs when remainder is 0). Dest must rise by the **full** quoted payment. Novates the cashed slice onto a **Cashout Account** owned by the filling MM. On pregame self-fills, the aggregator runs the MM CPI first (read-only netting preview so failing/underpaying candidates leave state untouched), then unwinds the self-filled slice (Mode 0 `NettingPda`, Mode 1 `NV1L REMOVE` with `min(next_enc, next_open)` cap, or unnetted drop), frees the liability balance, and burns the slice (zeroing the slot in place on multi-filler bets, or skipping `CashoutAccount` creation and `open_cashout_tickets` bump on full self-fills).

- **Pregame** (market `is_pregame` and both ticket and quoted event sequence `< 2`): payment is sent immediately to the user; full cashout closes the original bet; partial leaves remaining stake `Pending`.
- **Live** (not pregame, or either sequence ≥ 2): payment lands in a **Cashout Escrow** for `live_cashout_delay` seconds (configured on the aggregator config PDA). Full cashout sets original `result = CashedOut (9)`; claim closes escrow (+ original if still `CashedOut`) and unwinds deferred self-fill slices. `RolledBack` on original or cashout → claim fails with `CashoutMustRevert`; use `revert_cashout`.
- Quoted `event_state_sequence` must be **≥** the original ticket (or per-leg) sequence (`InvalidInstructionData` if older).

Data:

```rust
struct FillCashoutIxData {
   orig_bet_id: u64,
   cashout_id: u64,
   amount: u64,       // stake slice to cash (≤ ticket amount)
   min_payout: u64,   // floor on payment
   event_state_sequence: u16, // must be >= ticket sequence
   event_game_state: EventGameState,
}
```

Accounts (**16** fixed, then **9 × N** MM blocks; `N` ≤ `MAX_NUMBER_OF_MMS` **(5)**):

| Index | Account | Role | Notes |
| --- | --- | --- | --- |
| 0 | feepayer | writable, signer | Pays rent for cashout (+ escrow if live) |
| 1 | frontend | readonly | [Frontend](#frontend) |
| 2 | ticket feepayer | writable | Original ticket `feepayer`; rent dest on full pregame close |
| 3 | user | readonly, signer | Ticket owner |
| 4 | user ata | writable | Receives payment pregame |
| 5 | bet pda | writable | Original ticket |
| 6 | cashout pda | writable | Seeds: `["cashout", filling_mm, cashout_id]` |
| 7 | escrow pda | writable | Can be system program if original bet and current event state are not live |
| 8 | escrow ata | writable | Can be system program if original bet and current event state are not live |
| 9 | config pda | readonly | |
| 10 | mint | readonly | |
| 11 | token program | readonly | |
| 12 | associated token program | readonly | |
| 13 | rent sysvar | readonly | |
| 14 | system program | readonly | |
| 15 | clock sysvar | readonly | |

Then for each MM:

| Index | Account | Role | Notes |
| --- | --- | --- | --- |
| 0 | mm program | readonly | |
| 1 | mm config pda | writable | |
| 2 | mm event state pda | writable | |
| 3 | mm market data pda | writable | |
| 4 | mm encumbrance pda | writable | |
| 5 | mm liability token account | writable | |
| 6 | mm token account | writable | |
| 7 | mm info pda | writable | Seeds `["mm_info", mm_program]`; checked `!blacklisted` and signs fill CPI |
| 8 | mm netting pda | writable | Mode 0 netting PDA if netted self-fill, else system program |

### fill_parlay_cashout

Discriminator: **91**

Single-MM cashout of an open parlay. Same delay / escrow / novation rules; cashout PDA seeds `["cashout_parlay", filling_mm, cashout_id]`. Same free-liability-then-remainder payment as `fill_cashout`.

Data:

```rust
struct FillParlayCashoutIxData {
   orig_bet_id: u64,
   cashout_id: u64,
   amount: u64,       // stake slice to cash (≤ ticket amount)
   min_payout: u64,   // floor on payment
   num_legs: u8,      // must be 2..=MAX_PARLAY_LEGS (20)
   snapshots: [CashoutSnapshot; num_legs],
}

struct CashoutSnapshot {
   event_state_sequence: u16, // must be >= that leg’s ticket sequence
   event_game_state: EventGameState,
}
```

Accounts (**16** fixed):

| Index | Account | Role | Notes |
| --- | --- | --- | --- |
| 0 | feepayer | writable, signer | Pays rent for cashout (+ escrow if live) |
| 1 | frontend | readonly | [Frontend](#frontend) |
| 2 | ticket feepayer | writable | Original ticket `feepayer`; rent dest on full pregame close |
| 3 | user | readonly, signer | Ticket owner |
| 4 | user ata | writable | Receives payment pregame |
| 5 | bet pda | writable | Original parlay ticket |
| 6 | cashout pda | writable | Seeds: `["cashout_parlay", filling_mm, cashout_id]` |
| 7 | escrow pda | writable | Can be system program if not live |
| 8 | escrow ata | writable | Can be system program if not live |
| 9 | config pda | readonly | |
| 10 | mint | readonly | |
| 11 | token program | readonly | |
| 12 | associated token program | readonly | |
| 13 | rent sysvar | readonly | |
| 14 | system program | readonly | |
| 15 | clock sysvar | readonly | |

Then the MM:

| Index | Account | Role | Notes |
| --- | --- | --- | --- |
| 0 | mm program | readonly | |
| 1 | mm config pda | writable | |
| 2 | mm encumbrance pda | writable | |
| 3 | mm liability token account | writable | |
| 4 | mm token account | writable | |
| 5 | mm info pda | readonly | Seeds `["mm_info", mm_program]`; checked `!blacklisted` and signs fill CPI |
| 6 | mm netting pda | writable | Mode 0 same-game SGP netting PDA, or system program if none |

Then for each leg:

| Index | Account | Role | Notes |
| --- | --- | --- | --- |
| 0 | mm market data | readonly | |
| 1 | mm event state | readonly | |

### fill_rfq_cashout

Discriminator: **92**

Signed RFQ cashout of a single bet against one MM. Verifies ed25519 over the cashout RFQ message (signed `max_payment` is the **full** cash), consumes `maker_salt`, then spends free liability first and CPIs MM `fill_cashout_rfq` (disc **144**) with `amount_to_send` = remainder.

Canonical signed message:

`domain | kind=3 | user | orig_bet_id | cashout_id | amount | max_payment | offer_expiry | maker_salt | event_state_sequence | event_game_state | market_id | side | orig_amount | orig_payout | orig_timestamp | mm_program_id`

`market_id`, `side`, `orig_amount`, `orig_payout`, and `orig_timestamp` are taken from the original ticket header (not from ix data).

Data:

```rust
struct FillRfqCashoutIxData {
   orig_bet_id: u64,
   cashout_id: u64,
   amount: u64,
   min_payout: u64,
   max_payment: u64,   // signed full cash; payment dest must rise by this
   offer_expiry: u64,
   maker_salt: u64,
   event_state_sequence: u16,
   event_game_state: EventGameState,
   signature: [u8; 64],
}
```

Accounts (**16** fixed):

| Index | Account | Role | Notes |
| --- | --- | --- | --- |
| 0 | feepayer | writable, signer | Pays rent for cashout (+ escrow if live) |
| 1 | frontend | readonly | [Frontend](#frontend) |
| 2 | ticket feepayer | writable | Original ticket `feepayer`; rent dest on full pregame close |
| 3 | user | readonly, signer | Ticket owner |
| 4 | user ata | writable | Receives payment pregame |
| 5 | bet pda | writable | Original ticket |
| 6 | cashout pda | writable | Seeds: `["cashout", filling_mm, cashout_id]` |
| 7 | escrow pda | writable | Unused pregame (may be system program) |
| 8 | escrow ata | writable | Unused pregame (may be system program) |
| 9 | config pda | readonly | |
| 10 | mint | readonly | |
| 11 | token program | readonly | |
| 12 | associated token program | readonly | |
| 13 | rent sysvar | readonly | |
| 14 | system program | readonly | |
| 15 | clock sysvar | readonly | |

Then the MM (**9**):

| Index | Account | Role | Notes |
| --- | --- | --- | --- |
| 0 | mm program | readonly | |
| 1 | mm config pda | writable | |
| 2 | mm event state pda | writable | |
| 3 | mm market data pda | writable | |
| 4 | mm encumbrance pda | writable | |
| 5 | mm liability token account | writable | |
| 6 | mm token account | writable | |
| 7 | mm info pda | writable | Seeds `["mm_info", mm_program]`; checked `!blacklisted`, consumes `maker_salt`, signs fill CPI |
| 8 | mm netting pda | writable | Mode 0 netting PDA if netted self-fill, else system program |

### fill_rfq_parlay_cashout

Discriminator: **93**

Signed RFQ cashout of a parlay. Consumes `maker_salt`, then CPIs MM `fill_cashout_parlay_rfq` with `amount_to_send` remainder after free liability. Signed `max_payment` is the full cash.

Canonical signed message (real legs only — **not** padded; kind **4**):

`domain | kind=4 | user | orig_bet_id | cashout_id | amount | max_payment | offer_expiry | maker_salt | filler_address | orig_amount | orig_payout | orig_timestamp | mm_program_id | num_legs | (market_id | side | event_state_sequence | event_game_state | odds_scaled)×num_legs`

`filler_address`, `orig_amount`, `orig_payout`, and `orig_timestamp` come from the original parlay ticket. Per-leg `market_id`, `side`, and `odds_scaled` come from the ticket legs; per-leg `event_state_sequence` and `event_game_state` come from the ix `CashoutSnapshot`s.

Data:

```rust
struct FillRfqParlayCashoutIxData {
   orig_bet_id: u64,
   cashout_id: u64,
   amount: u64,
   min_payout: u64,
   max_payment: u64,
   offer_expiry: u64,
   maker_salt: u64,
   num_legs: u8,      // 2..=MAX_RFQ_PARLAY_LEGS (40)
   snapshots: [CashoutSnapshot; num_legs],
   signature: [u8; 64],
}
```

Accounts (**16** fixed):

| Index | Account | Role | Notes |
| --- | --- | --- | --- |
| 0 | feepayer | writable, signer | Pays rent for cashout (+ escrow if live) |
| 1 | frontend | readonly | [Frontend](#frontend) |
| 2 | ticket feepayer | writable | Original ticket `feepayer`; rent dest on full pregame close |
| 3 | user | readonly, signer | Ticket owner |
| 4 | user ata | writable | Receives payment pregame |
| 5 | bet pda | writable | Original parlay ticket |
| 6 | cashout pda | writable | Seeds: `["cashout_parlay", filling_mm, cashout_id]` |
| 7 | escrow pda | writable | Unused pregame (may be system program) |
| 8 | escrow ata | writable | Unused pregame (may be system program) |
| 9 | config pda | readonly | |
| 10 | mint | readonly | |
| 11 | token program | readonly | |
| 12 | associated token program | readonly | |
| 13 | rent sysvar | readonly | |
| 14 | system program | readonly | |
| 15 | clock sysvar | readonly | |

Then the MM (**7** — no per-leg PDAs):

| Index | Account | Role | Notes |
| --- | --- | --- | --- |
| 0 | mm program | readonly | |
| 1 | mm config pda | writable | |
| 2 | mm encumbrance pda | writable | |
| 3 | mm liability token account | writable | |
| 4 | mm token account | writable | |
| 5 | mm info pda | writable | Seeds `["mm_info", mm_program]`; checked `!blacklisted`, consumes `maker_salt`, signs fill CPI |
| 6 | mm netting pda | writable | Mode 0 same-game SGP netting PDA, or system program if none |

### claim_cashout_escrow

Discriminator: **94**

Permissionless claim after `config.live_cashout_delay` seconds. Closes escrow ATA → user ATA and escrow PDA → `rent_recipient` (must equal stored `escrow.feepayer`). If original ticket `result == CashedOut`, closes the original bet PDA. Also unwinds deferred live self-fill slices (Mode 0 `NettingPda` grid/SGP, Mode 1 `NV1L REMOVE` with `min(next_enc, next_open)` cap, or unnetted drop), closing `cashout_pda` and decrementing `open_cashout_tickets` on full self-fills or zeroing the self-filled slot in place on multi-filler single bets. Fails with `CashoutDelayNotElapsed` too early; `CashoutMustRevert` if original or cashout is `RolledBack`.

Data: `None`

Accounts (**16**):

| Index | Account | Role | Notes |
| --- | --- | --- | --- |
| 0 | feepayer | writable, signer | Tx fee payer; not the rent destination |
| 1 | rent recipient | writable | Must equal `escrow.feepayer`; receives escrow PDA / ATA close lamports |
| 2 | ticket feepayer | writable | Original ticket `feepayer`; receives orig PDA rent on full cashout |
| 3 | user | readonly | Escrow owner |
| 4 | user ata | writable | Receives escrowed payment |
| 5 | escrow pda | writable | |
| 6 | escrow ata | writable | |
| 7 | original bet pda | writable | Closed if result is `CashedOut` |
| 8 | cashout pda | writable | `RolledBack` blocks claim; closed on full self-fill, zeroed in place on partial |
| 9 | config pda | readonly | |
| 10 | mint | readonly | |
| 11 | token program | readonly | |
| 12 | system program | readonly | |
| 13 | clock sysvar | readonly | Delay elapsed check |
| 14 | mm encumbrance pda | writable | `escrow.market_maker` encumbrance PDA for `escrow.mint` |
| 15 | mm netting pda | writable | Mode 0 netting PDA if netted self-fill, else system program |

### revert_cashout

Discriminator: **95**

Permissionless when original or cashout is `RolledBack`. Restores stake/fillers onto the original ticket, returns escrowed payment to the filling MM **liability ATA**, closes the cashout PDA and the escrow PDA/ATA.

Data: `None`

Accounts:

| Index | Account | Role | Notes |
| --- | --- | --- | --- |
| 0 | feepayer | writable, signer | Tx fee payer; not the rent destination |
| 1 | rent recipient | writable | Must equal `escrow.feepayer` |
| 2 | user | readonly | Original ticket owner / escrow owner |
| 3 | user ata | writable | Dust destination for ATA closes |
| 4 | original bet pda | writable | |
| 5 | cashout pda | writable | |
| 6 | escrow pda | writable | |
| 7 | escrow ata | writable | |
| 8 | mm program | readonly | Filling MM |
| 9 | mm config pda | readonly | |
| 10 | mm encumbrance pda | writable | Filling MM vault; `open_cashout_tickets` decrements when the cashout closes |
| 11 | mm liability token account | writable | Receives escrowed payment |
| 12 | config pda | readonly | |
| 13 | mint | readonly | |
| 14 | token program | readonly | |
| 15 | system program | readonly | |

### get_quote_proxy

Discriminator: **200**

Read-only quote aggregation for the UI: CPI each MM’s `get_quote`, collect valid quotes, and return them via `sol_set_return_data` (no bet PDA, no token moves). `bet_id` is decoded but **not used**.

Data:

```rust
struct FillBetIxData {
   bet_id: u64,           // decoded but unused
   market_id: MarketId,
   side: u8,
   amount: u64,
   min_odds_scaled: u32,
   event_state_sequence: u16,
   event_game_state: EventGameState,
}
```

Accounts:

| Index | Account | Role | Notes |
| --- | --- | --- | --- |
| 0 | user | readonly | Passed to each MM `get_quote` CPI |
| 1 | frontend | readonly | [Frontend](#frontend) |
| 2 | Clock sysvar | readonly | Passed to each MM `get_quote` CPI |
| 3 | system program | readonly | CPI placeholder when `frontend` is not a signer |

Then for each MM:

| Index | Account | Role | Notes |
| --- | --- | --- | --- |
| 0 | mm program | readonly | |
| 1 | mm config pda | readonly | |
| 2 | mm event state pda | readonly | |
| 3 | mm market data pda | readonly | |

Return data: concatenation of zero or more:

```rust
struct ProxyQuoteData {
   mm_address: Address,   // MM program id
   max_amount: u64,
   odds_scaled: u32,
}
```

Invalid or empty MM quotes are skipped; duplicate MM program ids fail the instruction.

### get_market_quotes_proxy

Discriminator: **202**

Like `get_quote_proxy`, but CPIs each MM’s `get_quote` once per side for the market (`mkt` → side count per `id-system.md`).

Data:

```rust
struct FillBetIxData {
   bet_id: u64,           // decoded but unused
   market_id: MarketId,
   side: u8,              // decoded but unused
   amount: u64,
   min_odds_scaled: u32,
   event_state_sequence: u16,
   event_game_state: EventGameState,
}
```

Accounts:

| Index | Account | Role | Notes |
| --- | --- | --- | --- |
| 0 | user | readonly | Passed to each MM `get_quote` CPI |
| 1 | frontend | readonly | [Frontend](#frontend) |
| 2 | Clock sysvar | readonly | Passed to each MM `get_quote` CPI |
| 3 | system program | readonly | CPI placeholder when `frontend` is not a signer |

Then for each MM:

| Index | Account | Role | Notes |
| --- | --- | --- | --- |
| 0 | mm program | readonly | |
| 1 | mm config pda | readonly | |
| 2 | mm event state pda | readonly | |
| 3 | mm market data pda | readonly | |

`N` must be ≤ `min(20, floor(1024 / (32 + num_sides × 4)))` so return data fits the 1024-byte cap (e.g. at most **15** MMs for 9-side markets, **20** for 2-side markets).

Return data: concatenation of MM chunks:

```rust
struct MarketQuotesProxyChunk {
   mm_address: Address,
   odds_scaled: [u32; num_sides], // amounts are not returned
}
```

MMs with no valid quote on any side are omitted. Failed sides for an included MM are zero-filled.

### get_parlay_quote_proxy

Discriminator: **201**

CPIs MM `get_quote_parlay` for each registered MM. `bet_id` is decoded but unused.

Data:

```rust
struct FillParlayIxData {
   bet_id: u64,           // decoded but unused
   amount: u64,
   min_odds_scaled: u32,
   num_legs: u8,         // 2..=MAX_PARLAY_LEGS (20)
   legs: [ParlayLegSel; num_legs],
}
```

Accounts:

| Index | Account | Role | Notes |
| --- | --- | --- | --- |
| 0 | user | readonly | |
| 1 | frontend | readonly | [Frontend](#frontend) |
| 2 | Clock sysvar | readonly | |
| 3 | system program | readonly | CPI placeholder when `frontend` is not a signer |

Then for each MM:

| Index | Account | Role | Notes |
| --- | --- | --- | --- |
| 0 | mm program | readonly | |
| 1 | mm config pda | readonly | |

Then for each leg of that MM:

| Index | Account | Role | Notes |
| --- | --- | --- | --- |
| 0 | mm market data | readonly | |
| 1 | mm event state | readonly | |

Return data: concatenation of zero or more `ProxyParlayQuoteData` entries. Entries are **variable length** — each carries only its own `num_legs` odds, so decoders must read `num_legs` at offset 44 and advance by `45 + num_legs × 4` rather than assuming a fixed stride.

```rust
struct ProxyParlayQuoteData {
   mm_address: Address,   // MM program id
   max_amount: u64,
   odds_scaled: u32,      // combined ticket odds
   num_legs: u8,
   leg_odds: [u32; num_legs],
}
```

### get_cashout_quote_proxy

Discriminator: **203**

Simulate-only auction for cashout of an open single ticket. Soft-fails dead MMs (same as other proxies). `cashout_id` is decoded but unused.

Data:

```rust
struct FillCashoutIxData {
   orig_bet_id: u64,
   cashout_id: u64,       // decoded but unused
   amount: u64,
   min_payout: u64,
   event_state_sequence: u16,
   event_game_state: EventGameState,
}
```

Accounts:

| Index | Account | Role | Notes |
| --- | --- | --- | --- |
| 0 | user | readonly | |
| 1 | frontend | readonly | [Frontend](#frontend) |
| 2 | Clock sysvar | readonly | |
| 3 | system program | readonly | CPI placeholder when `frontend` is not a signer |
| 4 | original bet pda | readonly | |

Then for each MM:

| Index | Account | Role | Notes |
| --- | --- | --- | --- |
| 0 | mm program | readonly | |
| 1 | mm config pda | readonly | |
| 2 | mm event state pda | readonly | |
| 3 | mm market data pda | readonly | |

Return data: concatenation of:

```rust
struct ProxyCashoutQuoteData {
   mm_address: Address,  // MM program id
   max_payment: u64,     // payment the MM will pay
}
```

### get_parlay_cashout_quote_proxy

Discriminator: **204**

Simulate-only auction for cashout of an open parlay. Soft-fails dead MMs (same as other proxies).

Data:

```rust
struct FillParlayCashoutIxData {
   orig_bet_id: u64,
   cashout_id: u64,
   amount: u64,
   min_payout: u64,
   num_legs: u8,
   snapshots: [CashoutSnapshot; num_legs], // event_state_sequence + event_game_state per leg
}
```

Accounts:

| Index | Account | Role | Notes |
| --- | --- | --- | --- |
| 0 | user | readonly | |
| 1 | frontend | readonly | [Frontend](#frontend) |
| 2 | Clock sysvar | readonly | |
| 3 | system program | readonly | CPI placeholder when `frontend` is not a signer |
| 4 | original parlay pda | readonly | |

Then for each MM:

| Index | Account | Role | Notes |
| --- | --- | --- | --- |
| 0 | mm program | readonly | |
| 1 | mm config pda | readonly | |

Then for each leg of that MM:

| Index | Account | Role | Notes |
| --- | --- | --- | --- |
| 0 | mm market data | readonly | |
| 1 | mm event state | readonly | |

Return data: concatenation of:

```rust
struct ProxyCashoutQuoteData {
   mm_address: Address,
   max_payment: u64,
}
```

### post_event_result

Discriminator: **102**

Creates a write-once `EventResultPda` (`["event_result", operator, event_id, period]`, 15 B) holding the final `(home_score, away_score)` or `Cancelled` status for all score-derived markets on `(operator, event_id, period)`. Re-posting fails with `ResultAlreadyPosted`.

Data (`PostEventResultIxData`, 49 B): `event_id: EventId`, `operator: Address`, `period: u8`, `status: u8 (1=Final, 2=Cancelled)`, `home_score: u16`, `away_score: u16`.

Accounts (**6**): `authority` (ws; `operator` or `config.authority`), `config_pda` (ro), `event_result_pda` (rw), `rent_sysvar` (ro), `system_program` (ro), `clock_sysvar` (ro).

### post_market_result

Discriminator: **103**

Creates a write-once `MarketResultPda` (`["market_result", operator, event_id, player_le, mkt_le, period]`, 12 B) for player props and non-score markets (including Soccer To Qualify `mkt 0`). Rejects markets governed by `EventResultPda`.

Data (`PostMarketResultIxData`, 56 B): `event_id: EventId`, `operator: Address`, `player: u64`, `mkt: u16`, `period: u8`, `status: u8 (1=Resolved, 2=Cancelled, 3=Push, 4=HalfWin)`, `winning_side: u8`.

Accounts (**6**): `authority` (ws; `operator` or `config.authority`), `config_pda` (ro), `market_result_pda` (rw), `rent_sysvar` (ro), `system_program` (ro), `clock_sysvar` (ro).

### rollback_bet

Discriminator: **104**

Marks a **live** (`!market_id.is_pregame`) single bet/cashout or live parlay leg(s) as `BetResult::RolledBack` (cannot write any other grade). For parlays, the ticket stays active and continues as `ModifiedWin` on the remaining legs.

Data: empty for single bet / cashout; `[leg_idx_0, ...]` (`1..=N` bytes) for parlay / cashout-parlay.

Accounts (**4 + 3F** or **4 + 4F**): `authority` (rs; `operator` or `config.authority`), `config_pda` (ro), `ticket_account` (rw), `clock_sysvar` (ro), then per active filler either a 3-account triple `(mm_program (ro), mm_encumbrance_pda (rw), mm_liability_token_account (ro))` or a 4-account group adding `mm_netting_pda (rw)` (required when restoring a `mode0_live_cranked` Mode 0 ticket; pass `SYSTEM_ID` for non-cranked fillers). Trailing filler accounts are required whenever `rollback_deadline` is finite (`!= u64::MAX`).

Mode 0 behaviour:
- If `mode0_live_cranked == true`, restores the live-rollback reserve on `mm_netting_pda`, bumps encumbrance, enforces `liability_ata >= new_encumbrance` (`LateRollbackInsufficientBuffer`), clears `mode0_live_cranked`, and pins `rollback_deadline = u64::MAX`.

Mode 1 behaviour:
- **On time** (`now <= rollback_deadline`): emits atomic `LOG_OP_ROLLBACK` (`3`) re-keying the ticket to `rollback_deadline = u64::MAX` with zero encumbrance bump, because every proof inside the window already reserved the rollback.
- **Late** (`now > rollback_deadline`): emits atomic `LOG_OP_ROLLBACK` (`3`), bumps encumbrance (the stake for singles; `stake + mod_max` or the full payout for parlays) and adds the bump to `cum_payout_added`. Any resulting shortfall is pulled from the MM collateral ATA on `finalize_proof_session`.

### apply_results_to_parlay

Discriminator: **105**

Permissionlessly evaluates posted Result PDAs onto a `Parlay` or `CashoutParlay` ticket and folds the ticket-level `result` (skipping legs already marked `RolledBack`).

Data (`K` bytes): `[leg_idx_0, ..., leg_idx_{K-1}]`.

Accounts (**2 + K**): `config_pda` (ro), `parlay_account` (rw), then `K` readonly `result_pda_i` accounts.

### close_old_result

Discriminator: **106**

Closes an `EventResultPda`, `MarketResultPda`, or `EventSeqPda` after `RESULT_PDA_HOLD_OPEN_HOURS` (72 hours) and returns rent to `config.authority`. Strictly gated to `config.authority`.

Data: `None`

Accounts (**5**): `authority` (ws), `config_pda` (ro), `result_pda` (rw), `clock_sysvar` (ro), `system_program` (ro).

### post_event_seq

Discriminator: **107**

Creates or strictly appends sorted `(seq: u16, max_valid_ts: u64)` cutoffs to `EventSeqPda` (`["event_seq", operator, event_id]`, disc `16`, max `512` entries). Incoming `seq` values must be strictly ascending and greater than the existing tail `seq` (gaps are allowed for skipped/invalid sequences). Live bets whose `timestamp > max_valid_ts` for their `event_state_sequence` (or whose `seq` was skipped) are rejected at settle time with `BetOutsideValidSeqRange` (`50`) until rolled back.

Data (`43 + 10 × N` B): `event_id: EventId`, `operator: Address`, then `[EventSeqEntry { seq: u16, max_valid_ts: u64 }; N]` (`N >= 1`).

Accounts (**6**): `authority` (ws; `operator` or `config.authority`), `config_pda` (ro), `event_seq_pda` (rw), `rent_sysvar` (ro), `system_program` (ro), `clock_sysvar` (ro).

`BetResult` values:

```rust
enum BetResult {
   Pending = 0,
   Won = 1,
   Lost = 2,
   HalfWon = 3,
   HalfLost = 4,
   Push = 5,
   Cancelled = 6,
   RolledBack = 7,
   ModifiedWin = 8, // parlay ticket only — voids/halves; settle recomputes payout
   CashedOut = 9,   // original ticket fully cashout-escrowed; only set by cashing out
}
```

### settle_bet

Discriminator: **110**

Called by **anyone** to settle a single bet or cashout ticket. Evaluates the ticket's outcome directly from `result_pda` (unless already `RolledBack`), moves funds, unwinds encumbrance / Mode 0 grid / Mode 1 log, and closes the bet PDA (rent to `bet_feepayer`).

Data: `None`

Accounts (fixed prefix, **12**):

| Index | Account | Role | Notes |
| --- | --- | --- | --- |
| 0 | signer | readonly, signer | Anyone |
| 1 | bet pda | writable | |
| 2 | bet feepayer | writable | Must match `feepayer` stored on bet |
| 3 | user | readonly | Ticket owner; on a cashout ticket this is the filling MM program id |
| 4 | user ata | writable | User ATA, or filling-MM **liability ATA** on cashout settle |
| 5 | config pda | readonly | |
| 6 | mint | readonly | |
| 7 | token program | readonly | |
| 8 | cashout escrow pda | readonly | Must be unused for this ticket |
| 9 | dest encumbrance | writable on cashout | Filling MM encumbrance on cashout settle; else system program |
| 10 | result pda | readonly | `EventResultPda` / `MarketResultPda`, or system program if `RolledBack` |
| 11 | event seq pda | readonly | `EventSeqPda` for live non-`RolledBack` bets; else system program |

Then for each filler (**5** each). Pass only live fillers — no padded unused slots.

| Index | Account | Role | Notes |
| --- | --- | --- | --- |
| 0 | mm program | readonly, executable | Must match that filler’s `mm_address` |
| 1 | mm config pda | readonly | |
| 2 | mm encumbrance pda | writable | |
| 3 | mm liability token account | writable | |
| 4 | mm netting pda | writable if netted, else readonly | Mode 0 netting PDA if netted; otherwise system program |

### settle_parlay

Discriminator: **111**

Called by **anyone** to settle a folded parlay/cashout-parlay, or to settle a still-`Pending` parlay in one tx via the early-loss fast path (pass 1-byte `[losing_leg_idx]` + that leg's `result_pda`).

Data: empty for already-folded tickets, or 1 byte `[losing_leg_idx]` for early-loss fast path.

Accounts (**16 + E**, where `E` is the count of deduped `EventSeqPda`s for live non-`RolledBack` legs in leg order — or `1` for a live early-loss leg):

| Index | Account | Role | Notes |
| --- | --- | --- | --- |
| 0 | signer | readonly, signer | Anyone |
| 1 | parlay bet pda | writable | |
| 2 | bet feepayer | writable | Must match `feepayer` stored on bet |
| 3 | user | readonly | Bet owner; filling MM program id on cashout |
| 4 | user ata | writable | User ATA, or filling-MM liability ATA on cashout |
| 5 | config pda | readonly | |
| 6 | mint | readonly | |
| 7 | token program | readonly | |
| 8 | mm program | readonly | Must match `filler_address` on the parlay bet |
| 9 | mm config pda | readonly | |
| 10 | mm encumbrance pda | writable | |
| 11 | mm liability token account | writable | |
| 12 | cashout escrow pda | readonly | Must be unused for this ticket |
| 13 | dest encumbrance | writable on cashout | Filling MM encumbrance on cashout settle; else system program |
| 14 | mm netting pda | writable if SGP-netted, else readonly | Mode 0 SGP netting PDA if netted; else system program |
| 15 | result pda | readonly | Losing leg's Result PDA on early-loss fast path; else system program |
| 16.. | event seq pdas | readonly | Deduped `EventSeqPda` per live non-`RolledBack` `(operator, event_id)` in leg order (or 1 for live early-loss leg) |

### settle_freebet

Discriminator: **112**

Requires `promo_type == PROMO_FREEBET`. Stake goes to the **issuer ATA** on win; profit goes to **user ATA**. Fixed prefix is **15** accounts (same as `settle_bet` plus the issuer and freebet accounts, with `result_pda` readonly at index `13` and `event_seq_pda` readonly at index `14`), followed by **5 × N** filler accounts.

Data: `None`

### settle_freebet_parlay

Discriminator: **113**

**19 + E** accounts (`settle_parlay`'s accounts plus the issuer and freebet accounts, with `mm_netting_pda` at index `17`, `result_pda` at index `18`, and trailing deduped live `event_seq_pdas` from index `19`). Data: empty or 1-byte `[losing_leg_idx]` for early-loss fast path.

### settle_boosted_bet

Discriminator: **114**

Same shape as `settle_freebet` (**15** fixed including `result_pda` at index `13` and `event_seq_pda` at index `14`, then **5 × N** fillers), with `boost_pda` in the freebet slot.

Data: `None`

### settle_boosted_parlay

Discriminator: **115**

Same **19 + E** accounts and 0/1-byte early-loss data as `settle_freebet_parlay`, with `boost_pda` in the freebet slot.

### freebet_fill_bet

Discriminator: **20**

Same as `fill_bet`, except stake comes from the issuer ATA and:
- All-or-nothing: `ix.amount` must equal the voucher and the tx must fill that exact stake.
- Auction MMs not on the MM whitelist are skipped like a bad quote, if MM whitelist is not empty.
- A market whose `operator` is not on the operator whitelist fails if operator whitelist is not empty.
- Marks the freebet **Used**.

Data:

```rust
struct FreebetFillBetIxData {
   freebet_id: u32,                  // must be > 0
   bet_id: u64,
   market_id: MarketId,
   side: u8,
   amount: u64,
   min_odds_scaled: u32,
   event_state_sequence: u16,
   event_game_state: EventGameState,
}
```

Accounts (**13** fixed — replaces `user_ata` with issuer + freebet accounts):

| Index | Account | Role | Notes |
| --- | --- | --- | --- |
| 0 | feepayer | writable, signer | Pays netting PDA rent if a fill inserts a new line |
| 1 | frontend | readonly | [Frontend](#frontend) |
| 2 | user | readonly, signer | |
| 3 | issuer pda | readonly | PDA signer for the stake transfer |
| 4 | issuer ata | writable | Stake source |
| 5 | freebet pda | writable | Marked used after a successful fill |
| 6 | bet pda | writable | |
| 7 | config pda | readonly | |
| 8 | mint | readonly | |
| 9 | token program | readonly | |
| 10 | rent sysvar | readonly | |
| 11 | system program | readonly | |
| 12 | clock sysvar | readonly | |

Then for each MM:

| Index | Account | Role | Notes |
| --- | --- | --- | --- |
| 0 | mm program | readonly | Must be executable |
| 1 | mm config pda | writable | |
| 2 | mm event state pda | writable | |
| 3 | mm market data pda | writable | |
| 4 | mm encumbrance pda | writable | |
| 5 | mm liability token account | writable | |
| 6 | mm token account | writable | |
| 7 | mm netting pda | writable | Must match expected but can be uninitialized |
| 8 | mm info pda | readonly | Seeds `["mm_info", mm_program]`; checked `!blacklisted` and signs fill CPI |

### freebet_fill_parlay

Discriminator: **21**

Same as `fill_parlay`, except stake comes from the issuer ATA.

Data:

```rust
struct FreebetFillParlayIxData {
   freebet_id: u32,                  // must be > 0
   bet_id: u64,
   amount: u64,
   min_odds_scaled: u32,
   num_legs: u8,
   legs: [ParlayLegSel; num_legs],
}
```

Accounts (**13** fixed — replaces `user_ata` with issuer + freebet accounts):

| Index | Account | Role | Notes |
| --- | --- | --- | --- |
| 0 | feepayer | writable, signer | Pays netting PDA rent if a fill inserts a new line |
| 1 | frontend | readonly | [Frontend](#frontend) |
| 2 | user | readonly, signer | |
| 3 | issuer pda | readonly | PDA signer for the stake transfer |
| 4 | issuer ata | writable | Stake source |
| 5 | freebet pda | writable | Marked used after a successful fill |
| 6 | bet pda | writable | |
| 7 | config pda | readonly | |
| 8 | mint | readonly | |
| 9 | token program | readonly | |
| 10 | rent sysvar | readonly | |
| 11 | system program | readonly | |
| 12 | clock sysvar | readonly | |

Then the MM:

| Index | Account | Role | Notes |
| --- | --- | --- | --- |
| 0 | mm program | readonly | Must be executable |
| 1 | mm config pda | writable | |
| 2 | mm encumbrance pda | writable | |
| 3 | mm liability token account | writable | |
| 4 | mm token account | writable | |
| 5 | mm info pda | readonly | Seeds `["mm_info", mm_program]`; checked `!blacklisted` and signs fill CPI |
| 6 | mm netting pda | writable | Mode 0 same-game SGP netting PDA, or system program if none |

Then for each leg:

| Index | Account | Role | Notes |
| --- | --- | --- | --- |
| 0 | mm market data | readonly | |
| 1 | mm event state | readonly | |

### freebet_fill_rfq_bet

Discriminator: **22**

Same as `fill_rfq_bet`, except stake comes from the issuer ATA. RFQ ed25519 still verifies the **unprefixed** message (no `freebet_id` in the signed bytes).

Data:

```rust
struct FreebetFillRfqBetIxData {
   freebet_id: u32,                  // must be > 0
   bet_id: u64,
   market_id: MarketId,
   side: u8,
   amount: u64,
   odds_scaled: u32,
   event_state_sequence: u16,
   event_game_state: EventGameState,
   max_stake: u64,
   offer_expiry: u64,
   maker_salt: u64,
   signature: [u8; 64],
}
```

Accounts (**13** fixed — replaces `user_ata` with issuer + freebet accounts):

| Index | Account | Role | Notes |
| --- | --- | --- | --- |
| 0 | feepayer | writable, signer | Pays netting PDA rent if a fill inserts a new line |
| 1 | frontend | readonly | [Frontend](#frontend) |
| 2 | user | readonly, signer | |
| 3 | issuer pda | readonly | PDA signer for the stake transfer |
| 4 | issuer ata | writable | Stake source |
| 5 | freebet pda | writable | Marked used after a successful fill |
| 6 | bet pda | writable | |
| 7 | config pda | readonly | |
| 8 | mint | readonly | |
| 9 | token program | readonly | |
| 10 | rent sysvar | readonly | |
| 11 | system program | readonly | |
| 12 | clock sysvar | readonly | |

Then the MM (**9**):

| Index | Account | Role | Notes |
| --- | --- | --- | --- |
| 0 | mm program | readonly | Must be executable |
| 1 | mm config pda | writable | |
| 2 | mm event state pda | writable | |
| 3 | mm market data pda | writable | |
| 4 | mm encumbrance pda | writable | |
| 5 | mm liability token account | writable | |
| 6 | mm token account | writable | |
| 7 | mm netting pda | writable | Real netting PDA, or system program if none |
| 8 | mm info pda | writable | Seeds `["mm_info", mm_program]`; checked `!blacklisted`, consumes `maker_salt`, signs fill CPI |

### freebet_fill_rfq_parlay

Discriminator: **23**

Same as `fill_rfq_parlay`, except stake comes from the issuer ATA. RFQ ed25519 still verifies the **unprefixed** message (no `freebet_id` in the signed bytes).

Data:

```rust
struct FreebetFillRfqParlayIxData {
   freebet_id: u32,                  // must be > 0
   bet_id: u64,
   amount: u64,
   odds_scaled: u32,
   max_stake: u64,
   offer_expiry: u64,
   maker_salt: u64,
   num_legs: u8,
   legs: [ParlayLegQuoted; num_legs],
   signature: [u8; 64],
}
```

Accounts (**13** fixed — replaces `user_ata` with issuer + freebet accounts):

| Index | Account | Role | Notes |
| --- | --- | --- | --- |
| 0 | feepayer | writable, signer | Pays netting PDA rent if a fill inserts a new line |
| 1 | frontend | readonly | [Frontend](#frontend) |
| 2 | user | readonly, signer | |
| 3 | issuer pda | readonly | PDA signer for the stake transfer |
| 4 | issuer ata | writable | Stake source |
| 5 | freebet pda | writable | Marked used after a successful fill |
| 6 | bet pda | writable | |
| 7 | config pda | readonly | |
| 8 | mint | readonly | |
| 9 | token program | readonly | |
| 10 | rent sysvar | readonly | |
| 11 | system program | readonly | |
| 12 | clock sysvar | readonly | |

Then the MM (**7**):

| Index | Account | Role | Notes |
| --- | --- | --- | --- |
| 0 | mm program | readonly | |
| 1 | mm config pda | writable | |
| 2 | mm encumbrance pda | writable | |
| 3 | mm liability token account | writable | |
| 4 | mm token account | writable | |
| 5 | mm info pda | writable | Seeds `["mm_info", mm_program]`; checked `!blacklisted`, consumes `maker_salt`, signs fill CPI |
| 6 | mm netting pda | writable | Mode 0 same-game SGP netting PDA, or system program if none |

### boosted_fill_bet

Discriminator: **30**

Same as `fill_bet`, except the user pays the stake and the issuer ATA is checked, not debited. See Boost flow.

Data:

```rust
struct BoostedFillBetIxData {
   boost_id: u32,                    // must be > 0
   bet_id: u64,
   market_id: MarketId,
   side: u8,
   amount: u64,
   min_odds_scaled: u32,
   event_state_sequence: u16,
   event_game_state: EventGameState,
}
```

Accounts (**14** fixed — `fill_bet`'s 11 with issuer + boost accounts after `user_ata`):

| Index | Account | Role | Notes |
| --- | --- | --- | --- |
| 0 | feepayer | writable, signer | Pays netting PDA rent if a fill inserts a new line |
| 1 | frontend | readonly | [Frontend](#frontend) |
| 2 | user | readonly, signer | |
| 3 | user ata | writable | Stake source |
| 4 | issuer pda | readonly | |
| 5 | issuer ata | readonly | Checked, not debited |
| 6 | boost pda | writable | Marked used after a successful fill |
| 7 | bet pda | writable | |
| 8 | config pda | readonly | |
| 9 | mint | readonly | |
| 10 | token program | readonly | |
| 11 | rent sysvar | readonly | |
| 12 | system program | readonly | |
| 13 | clock sysvar | readonly | |

Per MM accounts match `fill_bet` (**9** each).

### boosted_fill_parlay

Discriminator: **31**

Same fixed accounts as `boosted_fill_bet`. Per-MM accounts match `fill_parlay` (**7 + 2 × L**). Data is `boost_id: u32` then `FillParlayIxData`.

### boosted_fill_rfq_bet

Discriminator: **32**

Same fixed accounts as `boosted_fill_bet`. The MM tail matches `fill_rfq_bet` (**9**, including `mm_info`). Data is `boost_id: u32` then the RFQ fill body. The ed25519 signature stays over the unprefixed message.

### boosted_fill_rfq_parlay

Discriminator: **33**

Same fixed accounts as `boosted_fill_bet`. The MM tail matches `fill_rfq_parlay` (**7**, including `mm_info` and `mm_netting_pda`; no per-leg PDAs). Data is `boost_id: u32` then the RFQ parlay fill body.

### create_netting_account

Discriminator: **130**

Creates a Mode 0 netting PDA (`["netting", mm_program, event_id, period, operator, mint]`) for a vault in `portfolio_mode == 0`. Requires `operator` to be on `config.netting_operators`.

Data (`CreateNettingIxData`, 77 B): `event_id: EventId`, `period: u8`, `operator: Address`, `mint: Address`, `netting_kind: u8 (1=FixedScorelineGrid, 2=Dynamic2DStaircase, 3=Separate1DStaircases, 4=FightGrid)`.

Accounts (**8**): `mm_admin` (ws), `mm_program` (ro), `mm_config_pda` (ro), `config_pda` (ro), `mm_encumbrance_pda` (ro), `netting_pda` (rw), `rent_sysvar` (ro), `system_program` (ro).

### crank_live_netting

Discriminator: **131**

Permissionlessly drops the live-rollback reserve on Mode 0 `NettingPda`s for a live single `Bet` or `Cashout` ticket once `now > rollback_deadline`. Subtracts `2 * stake` from `Lost` cells and `stake` from `HalfLost` cells (`2x` half-atoms), lowers encumbrance by `old_peak - new_peak`, and sets `mode0_live_cranked = true` (leaving `rollback_deadline` intact for any Mode 1 co-fillers). Rejects pregame, already-cranked, non-pending, or zero-eligible-filler tickets.

Data: `None`

Accounts (**2 + 3F**, where `F >= 1` is the count of active Mode 0 netted fillers): `ticket_account` (rw), `clock_sysvar` (ro), then per active Mode 0 netted filler: `(mm_program (ro), mm_encumbrance_pda (rw), mm_netting_pda (rw))`.

### close_netting_account

Discriminator: **133**

Closes an empty Mode 0 netting PDA (all cells zero) and returns rent to `mm_admin`.

Data (`NettingScopeIxData`, 76 B): `event_id: EventId`, `period: u8`, `operator: Address`, `mint: Address`.

Accounts (**5**): `mm_admin` (ws), `mm_program` (ro), `mm_config_pda` (ro), `netting_pda` (rw), `system_program` (ro).

### Mode 1 & Vault Admin Instructions (`134–138`, `140–149`)

- **`134` `set_netting_operator_approved`:** Aggregator authority approves/revokes an operator on `ConfigPda.netting_operators` (2 accounts: `authority`, `config_pda`; data: `operator (32B) + approved (u8)`).
- **`135` `set_vault_portfolio_mode`:** MM admin switches an empty `(mm, mint)` vault between Mode 0 (`0`) and Mode 1 (`1`) (7 accounts; data: `u8`).
- **`136` `grow_active_book` / `137` `compact_active_book` / `138` `close_active_book`:** Lazily allocate/realloc (`≤ 10,240 B`/tx), compact dead rows, and close empty `ActiveBookRowsPda` + `ActiveBookLegsPda`.
- **`140` `snapshot_portfolio` / `141` `apply_log_delta` / `147` `stage_log_delta` / `148` `commit_staged_deltas` / `149` `abort_delta_stage`:** Freeze `(seq, log_hash, cum_payout_added, cum_payouts_paid, snap_ts)` on `MmEncumbrancePda` and replay packed `DeltaOp`s (`0` ADD_EXISTING, `1` ADD_NEW, `2` REMOVE, `3` ROLLBACK_EXISTING, `4` ROLLBACK_NEW) into the Active Book (single-tx or multi-tx staged via `DeltaStagePda`).
- **`142` `start_proof_session` / `143` `start_island` / `144` `step_verify_tree` / `145` `finalize_proof_session` / `146` `abort_proof_session`:** Lock the synced Active Book, stream DFS verification (`SplitMarket`, `LeafSum`, `LeafCliques`, `LeafEventGrid`, `LeafEventStaircase`, `LeafFightGrid`) across islands, apply the async catch-up encumbrance update on finalize (15 accounts; pulls any post-rollback shortfall from MM collateral ATA via `fill_parlay_rfq` CPI), or abort stale sessions.

### withdraw_from_liability_account

Discriminator: **150**

This is called by the SPAMM admin to withdraw excess funds from the liability token account.

Data:

```rust
struct WithdrawFromLiabilityAccountIxData {
   discriminator: u8, // 150
   amount: u64,
}
```

Accounts:

| Index | Account | Role | Notes |
| --- | --- | --- | --- |
| 0 | mm authority | writable, signer | Must match MM admin in MM Config PDA |
| 1 | mm program | readonly | Must be executable (a program) |
| 2 | mm config pda | readonly | Not written; ATA owner for the MM token account |
| 3 | mm encumbrance pda | writable | Signs the liability → MM token transfer |
| 4 | mm liability token account | writable | |
| 5 | mm token account | writable | Destination of the transfer |
| 6 | config pda | readonly | Aggregator config; pause-checked |
| 7 | mint | readonly | |
| 8 | token program | readonly | |

### message

Discriminator: **220**

This can be called by any signer to post a message in the transaction so it can be indexed by third parties. It is a no-op: the instruction data is not interpreted, and no account data is read or modified. This could be used by a Market Operator to link event ids to event names or event results permanently onchain. Indexers should filter by sender since there is no auth check in the program. The encoding and struct of the message are entirely up to the sender.

Data:

```rust
struct MessageIxData {
   discriminator: u8, // 220
   message: [u8; N], // N = message length in bytes; opaque payload, no length prefix
}
```

The payload is opaque bytes (encoding is chosen by the market operator) and is bounded only by the transaction size limit.

Accounts:

| Index | Account | Role | Notes |
| --- | --- | --- | --- |
| 0 | market operator | readonly, signer | Any signer; not checked against a market or the config PDA |

### write_arbitrary_data

Discriminator: **254**

This is called by the aggregator admin to write arbitrary data to a PDA on devnet.

Data:

```rust
struct WriteArbitraryDataIxData {
   discriminator: u8, // 254
   data: [u8; N], // N = number of bytes to write
}
```

Accounts:

| Index | Account | Role | Notes |
| --- | --- | --- | --- |
| 0 | aggregator authority | writable, signer | Must match `authority` in config PDA |
| 1 | config pda | readonly | |
| 2 | account | writable | Any program-owned account to write to |

### force_close_pda

Discriminator: **255**

This is called by the aggregator admin to force close a PDA on devnet.

Data: `None`

Accounts:

| Index | Account | Role | Notes |
| --- | --- | --- | --- |
| 0 | aggregator authority | writable, signer | Must match `authority` in the aggregator Config PDA |
| 1 | config pda | readonly | |
| 2 | pda | writable | Any program-owned PDA to close |
| 3 | system program | readonly | |

## Custom errors

Failures a client is expected to branch on return `ProgramError::Custom(code)`. Everything else (bad account count, malformed instruction data, seed mismatch, overflow) keeps its built-in `ProgramError` variant. Codes are stable and append-only; see `aggregator/program/src/errors.rs` and the `SpammErrorCode` mirror in `aggregator/sdk/ts/src/errors.ts`.

| Code | Name | Meaning |
| --- | --- | --- |
| 1 | `ProgramPaused` | Aggregator config status is PAUSED |
| 2 | `MmNotRegistered` | MM config PDA is not a valid PDA of the given MM program |
| 3 | `AccountAlreadyExists` | PDA for this seed already exists |
| 4 | `BetNotGraded` | Settle attempted before grading |
| 5 | `NoQuotesAvailable` | No MM returned a usable quote, or nothing could be filled |
| 6 | `SlippageExceeded` | Quoted odds came back below `min_odds_scaled` |
| 7 | `InsufficientMmLiquidity` | MM could not cover the potential payout |
| 8 | `StakeExceedsMaxStake` | `amount` exceeds the signed `max_stake` |
| 9 | `QuoteExpired` | RFQ `offer_expiry` is in the past |
| 10 | `InvalidRfqSignature` | RFQ ed25519 signature did not verify |
| 11 | `InvalidParlayLegCount` | `num_legs` outside the allowed range |
| 12 | `ParlayOddsMismatch` | Leg odds product ≠ ticket `odds_scaled` |
| 13 | `ParlayEventRuleViolation` | An event group has no positive-odds leg, or the ticket has duplicate `MarketId`s |
| 14 | `CashoutDelayNotElapsed` | Live cashout escrow claim before `config.live_cashout_delay` has elapsed |
| 15 | `InvalidCashout` | Cashout amount, floor, ticket state, or escrow invalid |
| 16 | `CashoutMustRevert` | Escrow/ticket RolledBack — use `revert_cashout` |
| 17 | `FreebetExpired` | Freebet `expiry` is in the past |
| 18 | `FreebetNotAvailable` | Freebet is `Used` (or not `Available`) |
| 19 | `FreebetAmountMismatch` | Fill `amount` does not match the freebet PDA |
| 20 | `FreebetOddsOutOfRange` | Quoted / filled odds outside `[min_odds, max_odds]` |
| 21 | `FreebetLegCount` | Ticket has fewer legs than the freebet requires |
| 22 | `FreebetMmNotAllowed` | Filling MM is not on the freebet allow list |
| 23 | `InvalidFreebet` | Wrong settle/cashout path, or freebet accounts mismatch |
| 24 | `FreebetOperatorNotAllowed` | Market operator is not on the freebet allow list |
| 25 | `BoostExpired` | Boost `expiry` is in the past |
| 26 | `BoostNotAvailable` | Boost is `Used` (or not `Available`) |
| 27 | `BoostAmountMismatch` | Fill stake is above the boost `max_stake` |
| 28 | `BoostOddsOutOfRange` | Quoted / filled odds outside `[min_odds, max_odds]` |
| 29 | `BoostLegCount` | Ticket has fewer legs than the boost requires |
| 30 | `BoostMmNotAllowed` | Filling MM is not on the boost allow list |
| 31 | `InvalidBoost` | Wrong settle path, or boost accounts mismatch |
| 32 | `BoostOperatorNotAllowed` | Market operator is not on the boost allow list |
| 33 | `RfqMakerIdAlreadyUsed` | RFQ `maker_salt` is already recorded in `mm_info` |
| 34 | `RfqRegisterFull` | `mm_info` RFQ salt register has no free/expired slots for a new salt |
| 35 | `MmBlacklisted` | MM `mm_info` PDA has `blacklisted != 0` |
| 36 | `LiabilityUnderwater` | Liability ATA balance is below encumbrance (`withdraw_from_liability_account`) |
| 37 | `ResultAlreadyPosted` | Event or market result PDA was already posted (write-once) |
| 38 | `ResultNotPosted` | Expected event or market result PDA has not been posted yet |
| 39 | `OperatorNotNettingApproved` | Market operator is not on `config.netting_operators` |
| 40 | `PortfolioModeMismatch` | Vault `portfolio_mode` does not permit this netting/proof instruction |
| 41 | `PortfolioBookNotEmpty` | Vault or active book must be empty before changing mode or closing |
| 42 | `ProofSessionActive` | Active Mode 1 proof session locks the book |
| 43 | `ProofSessionMismatch` | Proof session snapshot or island state does not match vault/book |
| 44 | `ProofLeafCapExceeded` | Leaf evaluation exceeded claimed `island_cap_c` |
| 45 | `ProofLogHashMismatch` | Replayed log delta does not match snapshot `log_hash` |
| 46 | `ProofCoverageIncomplete` | Not every live row in `ActiveBookRowsPda` was covered by an island |
| 47 | `ProofStackOverflow` | DFS proof stack exceeded `MAX_STACK_DEPTH` or underflowed |
| 48 | `MarketNotSplittable` | Target market cannot be split with `SplitMarket` |
| 49 | `LateRollbackInsufficientBuffer` | Late rollback after `rollback_deadline` requires vault buffer covering the new encumbrance |
| 50 | `BetOutsideValidSeqRange` | Live bet timestamp exceeds `max_valid_ts` for its `event_state_sequence` (or `seq` was skipped) in `EventSeqPDA` |

## Tests

- **Mollusk SBF integration suite (`301` tests):** `aggregator/program/tests/spamm_mollusk/` — executes compiled BPF `.so` files (including Result PDAs, Mode 0 grids/staircases, Mode 1 streaming proofs, live `NV1L` `sol_log_data` capture & cold-start hydration, and the 24-game dual-MM Weekend Simulation).
- **Standalone Mode 1 Prover (`portfolio_prover/`, `6` unit tests):** `cargo test --manifest-path portfolio_prover/Cargo.toml` — tests `NV1L` wire codec, RPC log ordering/hashing, `BookMirror::from_onchain_accounts`, cluster-aware oversized island splitting, rollout LB + binary-search tolerance, `plan --json`, and Ed25519 legacy tx signing.
- **Rust `proptest` solvency fuzzing (`7` suites):** `aggregator/program/tests/fuzz_solvency.rs` — runs natively via `cargo test --manifest-path aggregator/program/Cargo.toml --test fuzz_solvency`.
- **Lean 4 formal solvency proofs:** `formal/Solvency.lean` — standalone machine-checkable proofs for Mode 0 grids/staircases, Mode 1 DFS & island soundness, async catch-up, and settlement-order solvency.

**Prerequisites:** Solana/Agave toolchain with `cargo build-sbf` on PATH.

**Build both artifacts** (from repo root; re-run after changing aggregator or example MM):

```powershell
cargo build-sbf --arch v3 --manifest-path aggregator/program/Cargo.toml --features devnet
cargo build-sbf --arch v3 --manifest-path market_maker/program/Cargo.toml
```

Devnet is the default (`--features devnet`). For mainnet deploys: `--no-default-features --features bpf-entrypoint,mainnet`.

**Run** (from `aggregator/program`; `--features test-sbf` is required):

```powershell
cargo test -p spamm_aggregator --features test-sbf --test spamm_mollusk -- --test-threads=1
```

On Windows use `--test-threads=1` to avoid file-lock errors while the harness copies `spamm_market_maker.so` into `aggregator/program/target/deploy/`. The harness prefers the MM artifact at `market_maker/program/target/deploy/spamm_market_maker.so` — rebuild the MM crate after MM changes, not only the aggregator.

Coverage is decent for fill/settle/RFQ/cashout/freebet/boost paths via the example SPAMM; routing across multiple real MM programs is not exercised. See also `.agents/rules/mollusk-tests.md` and `SYSTEM_OVERVIEW.md`.

## Token

There is no token. I'm only saying this because people made a token claiming to be a previous project claiming to be real and hopefully this stops it happening here.
