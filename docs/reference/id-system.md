# ID system: sports, events, markets, and sides

Every bet is identified by a packed `MarketId`. This page specifies the wire layout,
the `EventId` and `MarketId` fields, the sport families that control grading and
netting, and the market/side numbering used across the API and SDK.

Source: `aggregator/program/src/state/ids.rs` and
`aggregator/program/src/state/grading/account_result.rs`.

## `EventId` — 11 bytes

| Offset | Size | Field | Type |
| ---: | ---: | --- | --- |
| `0` | 8 | `event` | `u64` LE |
| `8` | 2 | `league` | `u16` LE |
| `10` | 1 | `sport` | `u8` |

`EventId` is used directly as a PDA seed (`event_state`, `event_result`,
`netting`) and as the leading bytes of `MarketId`.

## `MarketId` — 87 bytes

| Offset | Size | Field | Type |
| ---: | ---: | --- | --- |
| `0` | 8 | `event.event` | `u64` LE |
| `8` | 2 | `event.league` | `u16` LE |
| `10` | 1 | `event.sport` | `u8` |
| `11` | 8 | `player` | `u64` LE |
| `19` | 2 | `mkt` | `u16` LE |
| `21` | 1 | `period` | `u8` |
| `22` | 1 | `is_pregame` | `bool` (`0` / `1`) |
| `23` | 32 | `operator` | `Address` |
| `55` | 32 | `mint` | `Address` |

The first 23 bytes are the **market body**, used as the first seed of the MM
`market_data` PDA. `player == 0` identifies a team/event market; a non-zero
`player` identifies a player prop.

`is_pregame = true` markets cannot be rolled back. Setting it to `false` opts the
ticket into live rollback rules and a bucketed `rollback_deadline`.

## Sport IDs

| ID | Sport | Family |
| ---: | --- | --- |
| `0` | Invalid | Generic |
| `1` | Soccer | ScorelineLow |
| `2` | American Football | ScorelineHigh |
| `3` | Baseball | ScorelineLow |
| `4` | Basketball | ScorelineHigh |
| `5` | Ice Hockey | ScorelineLow |
| `6` | Tennis | ScorelineLow (sets) / ScorelineHigh (games, period 30–39) |
| `7` | Golf | Generic |
| `8` | Motorsports | Generic |
| `9` | Cricket | Generic |
| `10` | MMA | Combat at period `0`, otherwise Generic |
| `11` | Boxing | Combat at period `0`, otherwise Generic |
| `101` | Counter-Strike 2 | ScorelineLow |
| `102` | Dota 2 | ScorelineLow |
| `103` | League of Legends | ScorelineLow |
| `104` | Valorant | ScorelineLow |

Any other sport ID is `Generic`.

### `SportFamily`

`SportFamily` is computed from `(sport, period)` and determines which result PDA
grades the market and which netting structures are legal:

| Family | Value | Result source | Netting structures |
| --- | ---: | --- | --- |
| `ScorelineLow` | `1` | `EventResultPda` | Mode 0 `FixedScorelineGrid`, `Dynamic2DStaircase`, `Separate1DStaircases`; Mode 1 `LeafEventGrid`, `LeafEventStaircase`, `SplitMarket` |
| `ScorelineHigh` | `2` | `EventResultPda` | Mode 0 `Dynamic2DStaircase`, `Separate1DStaircases`; Mode 1 `LeafEventStaircase`, `SplitMarket` |
| `Combat` | `3` | `EventResultPda` (packed fight outcome) | Mode 0 `FightGrid`; Mode 1 `LeafFightGrid`, `SplitMarket` |
| `Generic` | `4` | `MarketResultPda` | Same-market `SplitMarket` and `LeafCliques` only |

MMA and Boxing are only `Combat` when `period == 0`. A round-specific or
"method of victory" style market at another period falls back to `Generic`.

## Periods

| Period | Meaning |
| ---: | --- |
| `0` | Full match including overtime (American sports; also the Combat full fight) |
| `1` | Full-time result, regular time only (Soccer) |
| `2` | First half |
| `3` | Second half (points in this period only) |
| `11`–`13` | Quarter / period / set / inning / map 1–3 |
| `21` | Overtime / extra time (points in this period only) |
| `22` | First half of extra time (Soccer) |
| `23` | Second half of extra time (Soccer) |
| `24` | Penalty shootout (Soccer) |
| `25` | First 10 penalties (Soccer) |
| `30`–`39` | Tennis games betting (`30` = full match games, `31`+ = set games) |

`MarketId::is_full_time_period` returns `period == 1` for Soccer and `period == 0`
for every other sport.

## Market (`mkt`) ranges

`sides` is the number of legal `side` values. `L` is the encoded line.

| `mkt` range | Market | Sides | Side meaning |
| --- | --- | ---: | --- |
| `0` | Moneyline | 2 | `0` home, `1` away |
| `1` | 1X2 | 3 | `0` home, `1` away, `2` draw |
| `4` | Both teams to score | 2 | `0` yes, `1` no |
| `5` | Double chance | 3 | `0` not home, `1` not away, `2` not draw |
| `6` | FT + BTTS | 6 | h-y, a-y, d-y, h-n, a-n, d-n |
| `7` | HT/FT | 9 | h/h, h/a, h/d, a/h, a/a, a/d, d/h, d/a, d/d |
| `9` | Promo | 1 | yes |
| `10`–`50` | Margin of victory / outright / non-scoreline 2-way (`MarketResultPda`) | 2 | win, not win |
| `51`–`99` | Total, quarter lines (Soccer) | 2 | over, under |
| `100`–`299` | Asian handicap, half lines (non-quarterball sports: Basketball, Baseball, NFL, etc.) | 2 | home, away |
| `300`–`499` | Asian handicap, quarter lines (Soccer) | 2 | home, away |
| `600` | Goes the distance (Combat) | 2 | yes, no |
| `601` | Method of victory (Combat) | 4 | KO/TKO, submission, decision, DQ/tech |
| `602` | Fighter + method (Combat) | 9 | A-KO, A-sub, A-dec, A-DQ, B-KO, B-sub, B-dec, B-DQ, draw |
| `603` | Winning round (Combat) | 13 | rounds 1–12 stoppage, decision |
| `604` | Fighter + round (Combat) | 27 | A r1–r12, B r1–r12, A-dec, B-dec, draw |
| `1000`–`1999` | Total, half lines (non-quarterball sports: Basketball, Baseball, NFL, etc.) | 2 | over, under |
| `2000`–`2999` | Home team total | 2 | over, under |
| `3000`–`3999` | Away team total | 2 | over, under |
| `4000`–`4999` | BTTS + total | 4 | y-o, y-u, n-o, n-u |
| `5000`–`5999` | FT result + total | 6 | h-o, a-o, d-o, h-u, a-u, d-u |
| `10000`–`10909` | Correct score | 1 | `10000 + home*100 + away`, scores `0..=9` |
| `11000`–`65535` | Player props | 2 | over, under |

Line encoding (verified in `evaluate_score_market`):

- Quarter total `51..=99`: `line_q = mkt - 50`; `diff_q = 4*(home+away) - line_q`.
- Half handicap `100..=299`: `line_h = mkt - 200`; `diff_h = 2*(home-away) + line_h`.
- Quarter handicap `300..=499`: `line_q = mkt - 400`; `diff_q = 4*(home-away) + line_q`.
- Half total `1000..=1999`: `diff_h = 2*(home+away) - (mkt - 1000)`.
- Home total `2000..=2999`: `diff_h = 2*home - (mkt - 2000)`.
- Away total `3000..=3999`: `diff_h = 2*away - (mkt - 3000)`.

**Sport-specific selection:** Soccer always uses quarter-line ranges (`51..=99` for O/U and `300..=499` for Asian handicap spreads). Non-quarterball sports (such as Basketball, Baseball, and American Football/NFL) use the half-line ranges (`100..=299` for spreads and `1000..=1999` for O/U).

`sides` per market is implemented by `num_sides_for_mkt`. Markets outside these
ranges return `None` and are rejected.

## Player props

Player prop ids are `11000 + 100*stat + line`. The stat block names live in
`aggregator/sdk/ts/src/display.ts` and `id-system.md`. Examples:

| Range | Stat |
| --- | --- |
| `11100+N` | Nth scorer (`99` = last scorer) |
| `11200` | Goals scored |
| `11300` | Shots on target |
| `12000` | Saves |
| `13000` | Touchdowns |
| `15000` | Home runs |
| `20000` | Passing yards |
| `25000` | Receiving yards |
| `29000` | Fantasy points |

Player prop markets always grade from `MarketResultPda`, never from
`EventResultPda`.

## Side ordering and 1X2 display

On-chain `side` is market-defined as above. For historical reasons the UI column
order for 1X2 is **home, draw, away**, while the chain order is **home, away,
draw**. `ONE_X2_DISPLAY_COLUMN_TO_CHAIN_SIDE = [0, 2, 1]` maps a display column to
a chain side. The helper `orderOneX2WireToDisplay` converts a wire-ordered array
into display order.

For a two-outcome market, `side` `0` and `1` are always "first listed" and "second
listed" as shown in the table. For three-sided markets `mkt 1` and `mkt 5`, draw or
"not draw" is side `2`.

## Event game state — 8 bytes

`EventGameState` is carried in every fill and in MM `event_state` accounts:

| Offset | Size | Field |
| ---: | ---: | --- |
| `0` | 4 | `game_phase` (4 ASCII bytes, e.g. `PG`, `1H`, `2H`, `FT`) |
| `4` | 1 | `home_primary` |
| `5` | 1 | `away_primary` |
| `6` | 1 | `home_secondary` |
| `7` | 1 | `away_secondary` |

`sequence` is a separate `u16`: `0` uninitiated, `1` pregame, `2` game started, `3+`
after each scoring event. The aggregator requires the user's supplied sequence and
state to match the MM's on quote and fill.

## Fight outcome packing

For `SportFamily::Combat` at period `0`, `EventResultPda` reuses `home_score` and
`away_score` as four bytes:

```text
home_score = winner | (method << 8)
away_score = round  | (half   << 8)
```

| Field | Values |
| --- | --- |
| `winner` | `0` fighter A, `1` fighter B, `2` draw |
| `method` | `0` KO/TKO, `1` submission, `2` decision, `3` DQ/technical |
| `round` | `1..=12`; must be non-zero |
| `half` | `0` or `1`; must be `0` for a decision |

Validation rules (`unpack_fight_outcome`):

- A draw may only be a decision or DQ/technical.
- A decision must have `half == 0`.
- Boxing cannot end by submission.

## Result statuses

`EventResultStatus`: `Pending = 0`, `Final = 1`, `Cancelled = 2`.

`MarketResultStatus`: `Resolved = 1`, `Cancelled = 2`, `Push = 3`, `HalfWin = 4`.

`BetResult` (ticket-level): `Pending = 0`, `Won = 1`, `Lost = 2`, `HalfWon = 3`,
`HalfLost = 4`, `Push = 5`, `Cancelled = 6`, `RolledBack = 7`, `ModifiedWin = 8`,
`CashedOut = 9`.

## Related pages

- [Program IDs and PDAs](program-ids-and-pdas.md)
- [Instructions](instructions.md)
- [Place your first bet](../tutorials/frontend-first-bet.md)
