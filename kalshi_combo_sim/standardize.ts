import type { Database } from "bun:sqlite";
import { DEFAULT_DB_PATH } from "./constants";
import { openDatabase } from "./db";

const ODDS_SCALE = 10_000;
const USDC_SCALE = 1_000_000;
const DEFAULT_MAX_LEGS = 40;

const STD_SCHEMA_SQL = `
DROP TABLE IF EXISTS std_row_legs;
DROP TABLE IF EXISTS std_rows;
DROP TABLE IF EXISTS std_events;

CREATE TABLE std_events (
   event_key TEXT PRIMARY KEY,
   sport INTEGER NOT NULL,
   league INTEGER NOT NULL,
   event_id INTEGER NOT NULL,
   home_code TEXT NOT NULL,
   away_code TEXT NOT NULL
);

CREATE TABLE std_rows (
   trade_id TEXT PRIMARY KEY,
   mm_id TEXT NOT NULL,
   kind INTEGER NOT NULL,
   is_combo INTEGER NOT NULL,
   ticker TEXT NOT NULL,
   stake INTEGER NOT NULL,
   reserved_profit INTEGER NOT NULL,
   odds_scaled INTEGER NOT NULL,
   leg_count INTEGER NOT NULL,
   created_ts_ms INTEGER NOT NULL
);

CREATE INDEX idx_std_rows_mm ON std_rows (mm_id);

CREATE TABLE std_row_legs (
   trade_id TEXT NOT NULL,
   leg_index INTEGER NOT NULL,
   sport INTEGER NOT NULL,
   league INTEGER NOT NULL,
   event_id INTEGER NOT NULL,
   player INTEGER NOT NULL,
   mkt INTEGER NOT NULL,
   period INTEGER NOT NULL,
   side INTEGER NOT NULL,
   odds_scaled INTEGER NOT NULL,
   PRIMARY KEY (trade_id, leg_index)
);
`;

type MarketRow = {
   ticker: string;
   event_ticker: string;
   yes_sub_title: string | null;
   floor_strike: number | null;
   series_ticker: string | null;
   category: string | null;
   event_title: string | null;
   mutually_exclusive: number | null;
};

type ParsedSeries = {
   sport: number;
   league: number;
   matchKind: "game" | "spread" | "total" | "prop";
   period: number;
   propBase?: number;
   fixedStrike?: number;
   isThreeWaySoccer?: boolean;
};

type ParsedLeg = {
   eventKey: string;
   sport: number;
   league: number;
   eventId: number;
   player: number;
   mkt: number;
   period: number;
   side: number;
};

type EventTeamInfo = {
   eventId: number;
   homeCode: string;
   awayCode: string;
   hasTie: boolean;
};

const SPORT_SOCCER = 1;
const SPORT_FOOTBALL = 2;
const SPORT_BASEBALL = 3;
const SPORT_BASKETBALL = 4;
const SPORT_HOCKEY = 5;
const SPORT_CS2 = 101;
const SPORT_DOTA2 = 102;
const SPORT_LOL = 103;
const SPORT_VALORANT = 104;

function parseSeries(seriesTicker: string): ParsedSeries | null {
   const s = seriesTicker.toUpperCase();

   // Basketball (sport = 4)
   if (s === "KXNBAGAME") return { sport: SPORT_BASKETBALL, league: 1, matchKind: "game", period: 0 };
   if (s === "KXNBASPREAD") return { sport: SPORT_BASKETBALL, league: 1, matchKind: "spread", period: 0 };
   if (s === "KXNBATOTAL") return { sport: SPORT_BASKETBALL, league: 1, matchKind: "total", period: 0 };
   if (s === "KXNBAPTS" || s === "KXNBAPTSPROT") return { sport: SPORT_BASKETBALL, league: 1, matchKind: "prop", period: 0, propBase: 11_000 };
   if (s === "KXNBAREB" || s === "KXNBAREBPROT") return { sport: SPORT_BASKETBALL, league: 1, matchKind: "prop", period: 0, propBase: 13_000 };
   if (s === "KXNBAAST" || s === "KXNBAASTPROT") return { sport: SPORT_BASKETBALL, league: 1, matchKind: "prop", period: 0, propBase: 15_000 };
   if (s === "KXNBA3PT" || s === "KXNBA3PTPROT") return { sport: SPORT_BASKETBALL, league: 1, matchKind: "prop", period: 0, propBase: 17_000 };

   if (s === "KXNCAAMBGAME") return { sport: SPORT_BASKETBALL, league: 2, matchKind: "game", period: 0 };
   if (s === "KXNCAAMBSPREAD") return { sport: SPORT_BASKETBALL, league: 2, matchKind: "spread", period: 0 };
   if (s === "KXNCAAMBTOTAL") return { sport: SPORT_BASKETBALL, league: 2, matchKind: "total", period: 0 };
   if (s === "KXNCAAMB1HSPREAD") return { sport: SPORT_BASKETBALL, league: 2, matchKind: "spread", period: 2 };
   if (s === "KXNCAAMB1HTOTAL") return { sport: SPORT_BASKETBALL, league: 2, matchKind: "total", period: 2 };

   if (s === "KXNCAAWBGAME") return { sport: SPORT_BASKETBALL, league: 3, matchKind: "game", period: 0 };
   if (s === "KXNCAAWBSPREAD") return { sport: SPORT_BASKETBALL, league: 3, matchKind: "spread", period: 0 };
   if (s === "KXNCAAWBTOTAL") return { sport: SPORT_BASKETBALL, league: 3, matchKind: "total", period: 0 };

   if (s === "KXEUROLEAGUEGAME") return { sport: SPORT_BASKETBALL, league: 4, matchKind: "game", period: 0 };
   if (s === "KXEUROLEAGUESPREAD") return { sport: SPORT_BASKETBALL, league: 4, matchKind: "spread", period: 0 };
   if (s === "KXEUROLEAGUETOTAL") return { sport: SPORT_BASKETBALL, league: 4, matchKind: "total", period: 0 };
   if (s === "KXEUROCUPGAME") return { sport: SPORT_BASKETBALL, league: 5, matchKind: "game", period: 0 };
   if (s === "KXEBASKETBALLGAME") return { sport: SPORT_BASKETBALL, league: 6, matchKind: "game", period: 0 };
   if (s === "KXCBAGAME") return { sport: SPORT_BASKETBALL, league: 7, matchKind: "game", period: 0 };

   // American Football (sport = 2)
   if (s === "KXNFLGAME") return { sport: SPORT_FOOTBALL, league: 1, matchKind: "game", period: 0 };
   if (s === "KXNFLSPREAD") return { sport: SPORT_FOOTBALL, league: 1, matchKind: "spread", period: 0 };
   if (s === "KXNFLTOTAL") return { sport: SPORT_FOOTBALL, league: 1, matchKind: "total", period: 0 };
   if (s === "KXNFLPASSYDS") return { sport: SPORT_FOOTBALL, league: 1, matchKind: "prop", period: 0, propBase: 21_000 };
   if (s === "KXNFLRSHYDS") return { sport: SPORT_FOOTBALL, league: 1, matchKind: "prop", period: 0, propBase: 23_000 };
   if (s === "KXNFLRECYDS") return { sport: SPORT_FOOTBALL, league: 1, matchKind: "prop", period: 0, propBase: 25_000 };
   if (s === "KXNFLREC") return { sport: SPORT_FOOTBALL, league: 1, matchKind: "prop", period: 0, propBase: 27_000 };
   if (s === "KXNFLPASSTDS") return { sport: SPORT_FOOTBALL, league: 1, matchKind: "prop", period: 0, propBase: 29_000 };
   if (s === "KXNFLANYTD") return { sport: SPORT_FOOTBALL, league: 1, matchKind: "prop", period: 0, propBase: 31_000, fixedStrike: 0.5 };
   if (s === "KXNFL2TD") return { sport: SPORT_FOOTBALL, league: 1, matchKind: "prop", period: 0, propBase: 31_000, fixedStrike: 1.5 };
   if (s === "KXNFLFIRSTTD") return { sport: SPORT_FOOTBALL, league: 1, matchKind: "prop", period: 0, propBase: 33_000, fixedStrike: 0.5 };
   if (s === "KXNCAAFGAME") return { sport: SPORT_FOOTBALL, league: 2, matchKind: "game", period: 0 };
   if (s === "KXNCAAFSPREAD") return { sport: SPORT_FOOTBALL, league: 2, matchKind: "spread", period: 0 };
   if (s === "KXNCAAFTOTAL") return { sport: SPORT_FOOTBALL, league: 2, matchKind: "total", period: 0 };
   if (s === "KXNCAAF1HSPREAD") return { sport: SPORT_FOOTBALL, league: 2, matchKind: "spread", period: 2 };
   if (s === "KXNCAAF1HTOTAL") return { sport: SPORT_FOOTBALL, league: 2, matchKind: "total", period: 2 };

   // Ice Hockey (sport = 5)
   if (s === "KXNHLGAME") return { sport: SPORT_HOCKEY, league: 1, matchKind: "game", period: 0 };
   if (s === "KXNHLSPREAD") return { sport: SPORT_HOCKEY, league: 1, matchKind: "spread", period: 0 };
   if (s === "KXNHLTOTAL") return { sport: SPORT_HOCKEY, league: 1, matchKind: "total", period: 0 };
   if (s === "KXNHLGOAL") return { sport: SPORT_HOCKEY, league: 1, matchKind: "prop", period: 0, propBase: 35_000, fixedStrike: 0.5 };

   // Baseball (sport = 3)
   if (s === "KXMLBGAME") return { sport: SPORT_BASEBALL, league: 1, matchKind: "game", period: 0 };
   if (s === "KXMLBSPREAD") return { sport: SPORT_BASEBALL, league: 1, matchKind: "spread", period: 0 };
   if (s === "KXMLBTOTAL") return { sport: SPORT_BASEBALL, league: 1, matchKind: "total", period: 0 };

   // Esports
   if (s === "KXVALORANTGAME") return { sport: SPORT_VALORANT, league: 1, matchKind: "game", period: 0 };
   if (s === "KXCS2GAME") return { sport: SPORT_CS2, league: 1, matchKind: "game", period: 0 };
   if (s === "KXLOLGAME") return { sport: SPORT_LOL, league: 1, matchKind: "game", period: 0 };
   if (s === "KXDOTA2GAME") return { sport: SPORT_DOTA2, league: 1, matchKind: "game", period: 0 };

   // Soccer (sport = 1, regular time period = 1)
   const soccerLeagues: Record<string, number> = {
      KXEPL: 11827,
      KXEFLCHAMPIONSHIP: 11828,
      KXLALIGA: 11724,
      KXSERIEA: 11380,
      KXBUNDESLIGA: 11276,
      KXLIGUE1: 11250,
      KXLIGAPORTUGAL: 11620,
      KXEGYPL: 11818,
      KXUCL: 11901,
      KXUEL: 21901,
      KXESOCCER: 19501,
   };
   for (const [prefix, league] of Object.entries(soccerLeagues)) {
      if (s === `${prefix}GAME`) {
         return { sport: SPORT_SOCCER, league, matchKind: "game", period: 1, isThreeWaySoccer: true };
      }
      if (s === `${prefix}TOTAL`) {
         return { sport: SPORT_SOCCER, league, matchKind: "total", period: 1 };
      }
      if (s === `${prefix}SPREAD`) {
         return { sport: SPORT_SOCCER, league, matchKind: "spread", period: 1 };
      }
   }

   return null;
}

function extractGameSuffix(eventTicker: string): string | null {
   const dashIdx = eventTicker.indexOf("-");
   if (dashIdx === -1 || dashIdx === eventTicker.length - 1) {
      return null;
   }
   return eventTicker.slice(dashIdx + 1);
}

function extractMarketOutcomeCode(ticker: string): string | null {
   const lastDash = ticker.lastIndexOf("-");
   if (lastDash === -1 || lastDash === ticker.length - 1) {
      return null;
   }
   return ticker.slice(lastDash + 1).toUpperCase();
}

function extractSpreadTeamCode(ticker: string): string | null {
   const code = extractMarketOutcomeCode(ticker);
   if (!code) {
      return null;
   }
   const m = code.match(/^([A-Z]+)\d+$/);
   return m ? m[1]! : null;
}

function hashStringToU32(s: string): number {
   let h = 2166136261 >>> 0;
   for (let i = 0; i < s.length; i++) {
      h ^= s.charCodeAt(i);
      h = Math.imul(h, 16777619) >>> 0;
   }
   return h >>> 0;
}

function main(): void {
   const args = process.argv.slice(2);
   let dbPath = DEFAULT_DB_PATH;
   let maxLegs = DEFAULT_MAX_LEGS;
   let onlyMm: string | null = null;
   for (let i = 0; i < args.length; i++) {
      if (args[i] === "--db" && args[i + 1]) {
         dbPath = args[i + 1]!;
         i++;
      } else if (args[i] === "--max-legs" && args[i + 1]) {
         maxLegs = Number(args[i + 1]!);
         i++;
      } else if (args[i] === "--mm" && args[i + 1]) {
         onlyMm = args[i + 1]!;
         i++;
      }
   }

   const db = openDatabase(dbPath);
   console.log(`DB: ${dbPath} | maxLegs=${maxLegs}${onlyMm ? ` | mm=${onlyMm}` : ""}`);

   const markets = db
      .prepare(
         `SELECT m.ticker, m.event_ticker, m.yes_sub_title, m.floor_strike,
                 e.series_ticker, e.category, e.title AS event_title, e.mutually_exclusive
          FROM markets m
          JOIN events e ON e.event_ticker = m.event_ticker
          WHERE e.category = 'Sports'`,
      )
      .all() as MarketRow[];

   const marketMap = new Map<string, MarketRow>();
   const eventOutcomes = new Map<string, Set<string>>();

   for (const m of markets) {
      marketMap.set(m.ticker, m);
      if (!m.series_ticker) {
         continue;
      }
      const parsed = parseSeries(m.series_ticker);
      if (!parsed || parsed.matchKind !== "game") {
         continue;
      }
      const gameSuffix = extractGameSuffix(m.event_ticker);
      const code = extractMarketOutcomeCode(m.ticker);
      if (!gameSuffix || !code) {
         continue;
      }
      const key = `${parsed.sport}:${parsed.league}:${gameSuffix}`;
      let set = eventOutcomes.get(key);
      if (!set) {
         set = new Set();
         eventOutcomes.set(key, set);
      }
      set.add(code);
   }

   // Build deterministic EventId map with canonical home/away ordering (alphabetical)
   const eventInfos = new Map<string, EventTeamInfo>();
   let nextEventId = 1;
   for (const [key, codes] of eventOutcomes.entries()) {
      const hasTie = codes.has("TIE") || codes.has("DRAW");
      const teams = [...codes].filter((c) => c !== "TIE" && c !== "DRAW").sort();
      if (teams.length !== 2) {
         continue;
      }
      eventInfos.set(key, {
         eventId: nextEventId++,
         homeCode: teams[0]!,
         awayCode: teams[1]!,
         hasTie,
      });
   }

   const parsedLegCache = new Map<string, ParsedLeg | null>();

   function parseLeg(marketTicker: string, rawSide: string): ParsedLeg | null {
      const cacheKey = `${marketTicker}|${rawSide}`;
      if (parsedLegCache.has(cacheKey)) {
         return parsedLegCache.get(cacheKey)!;
      }
      const result = computeLeg(marketTicker, rawSide);
      parsedLegCache.set(cacheKey, result);
      return result;
   }

   function computeLeg(marketTicker: string, rawSide: string): ParsedLeg | null {
      const m = marketMap.get(marketTicker);
      if (!m || !m.series_ticker || m.category !== "Sports") {
         return null;
      }
      const ps = parseSeries(m.series_ticker);
      if (!ps) {
         return null;
      }
      const gameSuffix = extractGameSuffix(m.event_ticker);
      if (!gameSuffix) {
         return null;
      }
      const eventKey = `${ps.sport}:${ps.league}:${gameSuffix}`;
      const evInfo = eventInfos.get(eventKey);
      if (!evInfo) {
         return null;
      }
      const isYes = rawSide === "yes";
      if (!isYes && rawSide !== "no") {
         return null;
      }

      if (ps.matchKind === "game") {
         const code = extractMarketOutcomeCode(marketTicker);
         if (!code) {
            return null;
         }
         const isTie = code === "TIE" || code === "DRAW";
         if (ps.isThreeWaySoccer && evInfo.hasTie) {
            const idx = isTie ? 2 : code === evInfo.homeCode ? 0 : code === evInfo.awayCode ? 1 : -1;
            if (idx === -1) {
               return null;
            }
            return {
               eventKey,
               sport: ps.sport,
               league: ps.league,
               eventId: evInfo.eventId,
               player: 0,
               mkt: isYes ? 1 : 5, // 1X2 or Double Chance
               period: ps.period,
               side: idx,
            };
         }
         if (isTie) {
            return null;
         }
         const isHome = code === evInfo.homeCode;
         const isAway = code === evInfo.awayCode;
         if (!isHome && !isAway) {
            return null;
         }
         const side = isYes ? (isHome ? 0 : 1) : isHome ? 1 : 0;
         return {
            eventKey,
            sport: ps.sport,
            league: ps.league,
            eventId: evInfo.eventId,
            player: 0,
            mkt: 0, // 2-way ML
            period: ps.period,
            side,
         };
      }

      if (ps.matchKind === "total") {
         if (m.floor_strike === null || !Number.isFinite(m.floor_strike)) {
            return null;
         }
         const lineH = Math.round(m.floor_strike * 2);
         const mkt = 1000 + lineH;
         if (mkt < 1000 || mkt > 1999) {
            return null;
         }
         return {
            eventKey,
            sport: ps.sport,
            league: ps.league,
            eventId: evInfo.eventId,
            player: 0,
            mkt,
            period: ps.period,
            side: isYes ? 0 : 1, // 0 = over, 1 = under
         };
      }

      if (ps.matchKind === "spread") {
         if (m.floor_strike === null || !Number.isFinite(m.floor_strike) || m.floor_strike <= 0) {
            return null;
         }
         const teamCode = extractSpreadTeamCode(marketTicker);
         if (!teamCode) {
            return null;
         }
         const isHomeFav = teamCode === evInfo.homeCode;
         const isAwayFav = teamCode === evInfo.awayCode;
         if (!isHomeFav && !isAwayFav) {
            return null;
         }
         const lineAbsH = Math.round(m.floor_strike * 2);
         // evaluate_score_market: diff_h = 2*(h-a) + (mkt - 200); side 0 = home, 1 = away
         const mkt = isHomeFav ? 200 - lineAbsH : 200 + lineAbsH;
         if (mkt < 100 || mkt > 299) {
            return null;
         }
         const side = isYes ? (isHomeFav ? 0 : 1) : isHomeFav ? 1 : 0;
         return {
            eventKey,
            sport: ps.sport,
            league: ps.league,
            eventId: evInfo.eventId,
            player: 0,
            mkt,
            period: ps.period,
            side,
         };
      }

      if (ps.matchKind === "prop" && ps.propBase !== undefined) {
         const strike = ps.fixedStrike !== undefined ? ps.fixedStrike : m.floor_strike;
         if (strike === null || !Number.isFinite(strike)) {
            return null;
         }
         const parts = marketTicker.split("-");
         if (parts.length < 3) {
            return null;
         }
         const playerCode = parts[2]!;
         const lineH = Math.round(strike * 2);
         const mkt = ps.propBase + lineH;
         if (mkt < ps.propBase || mkt >= ps.propBase + 2000 || mkt > 65_535) {
            return null;
         }
         return {
            eventKey,
            sport: ps.sport,
            league: ps.league,
            eventId: evInfo.eventId,
            player: hashStringToU32(playerCode) || 1,
            mkt,
            period: ps.period,
            side: isYes ? 0 : 1,
         };
      }

      return null;
   }

   // Preload all combo legs for allowed_leg_misses = 0 and leg_count <= maxLegs
   const comboLegMap = new Map<string, Array<{ market_ticker: string; side: string }>>();
   const legRows = db
      .prepare(
         `SELECT l.combo_ticker, l.market_ticker, l.side
          FROM combo_legs l
          JOIN combos c ON c.ticker = l.combo_ticker
          WHERE COALESCE(c.allowed_leg_misses, 0) = 0
            AND c.leg_count >= 2
            AND c.leg_count <= ?
          ORDER BY l.combo_ticker, l.leg_index`,
      )
      .all(maxLegs) as Array<{ combo_ticker: string; market_ticker: string; side: string }>;

   for (const r of legRows) {
      let arr = comboLegMap.get(r.combo_ticker);
      if (!arr) {
         arr = [];
         comboLegMap.set(r.combo_ticker, arr);
      }
      arr.push({ market_ticker: r.market_ticker, side: r.side });
   }

   const skipReasons = new Map<string, number>();
   const bumpSkip = (reason: string) => {
      skipReasons.set(reason, (skipReasons.get(reason) ?? 0) + 1);
   };

   db.exec(STD_SCHEMA_SQL);

   const trades = (
      onlyMm
         ? db
              .prepare(
                 `SELECT t.trade_id, a.mm_id, t.is_combo, t.ticker, t.created_ts_ms,
                         t.count_fp, t.yes_price_dollars, t.no_price_dollars, t.taker_side
                  FROM trades t
                  JOIN trade_mm_assignments a ON a.trade_id = t.trade_id
                  WHERE a.mm_id = ?
                  ORDER BY t.created_ts_ms, t.trade_id`,
              )
              .all(onlyMm)
         : db
              .prepare(
                 `SELECT t.trade_id, a.mm_id, t.is_combo, t.ticker, t.created_ts_ms,
                         t.count_fp, t.yes_price_dollars, t.no_price_dollars, t.taker_side
                  FROM trades t
                  JOIN trade_mm_assignments a ON a.trade_id = t.trade_id
                  ORDER BY t.created_ts_ms, t.trade_id`,
              )
              .all()
   ) as Array<{
         trade_id: string;
         mm_id: string;
         is_combo: number;
         ticker: string;
         created_ts_ms: number;
         count_fp: string;
         yes_price_dollars: string;
         no_price_dollars: string;
         taker_side: string;
      }>;

   const eventStmt = db.prepare(
      `INSERT INTO std_events (event_key, sport, league, event_id, home_code, away_code)
       VALUES (?, ?, ?, ?, ?, ?)`,
   );
   const rowStmt = db.prepare(
      `INSERT INTO std_rows (
         trade_id, mm_id, kind, is_combo, ticker, stake, reserved_profit, odds_scaled, leg_count, created_ts_ms
      ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)`,
   );
   const legStmt = db.prepare(
      `INSERT INTO std_row_legs (
         trade_id, leg_index, sport, league, event_id, player, mkt, period, side, odds_scaled
      ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)`,
   );

   let keptCombos = 0;
   let keptSingles = 0;

   const tx = db.transaction(() => {
      for (const [key, info] of eventInfos.entries()) {
         const [sportStr, leagueStr] = key.split(":");
         eventStmt.run(key, Number(sportStr), Number(leagueStr), info.eventId, info.homeCode, info.awayCode);
      }

      for (const t of trades) {
         const contracts = Number(t.count_fp);
         if (!Number.isFinite(contracts) || contracts <= 0) {
            bumpSkip("invalid_contracts");
            continue;
         }

         if (t.is_combo === 1) {
            if (t.taker_side !== "yes") {
               bumpSkip("combo_taker_no");
               continue;
            }
            const rawLegs = comboLegMap.get(t.ticker);
            if (!rawLegs) {
               bumpSkip("combo_misses_or_too_many_legs");
               continue;
            }
            const parsedLegs: ParsedLeg[] = [];
            let ok = true;
            for (const rl of rawLegs) {
               const pl = parseLeg(rl.market_ticker, rl.side);
               if (!pl) {
                  ok = false;
                  break;
               }
               parsedLegs.push(pl);
            }
            if (!ok || parsedLegs.length < 2) {
               bumpSkip("combo_unmapped_or_nonsports_leg");
               continue;
            }
            const price = Number(t.yes_price_dollars);
            if (!Number.isFinite(price) || price <= 0 || price >= 1) {
               bumpSkip("invalid_price");
               continue;
            }
            const gross = Math.round(contracts * USDC_SCALE);
            const stake = Math.max(1, Math.round(gross * price));
            const reservedProfit = Math.max(0, gross - stake);
            const oddsScaled = Math.max(ODDS_SCALE, Math.round(ODDS_SCALE / price));
            const perLegOdds = Math.max(
               ODDS_SCALE,
               Math.round(Math.pow(1 / price, 1 / parsedLegs.length) * ODDS_SCALE),
            );

            rowStmt.run(
               t.trade_id,
               t.mm_id,
               1,
               1,
               t.ticker,
               stake,
               reservedProfit,
               oddsScaled,
               parsedLegs.length,
               t.created_ts_ms,
            );
            for (let i = 0; i < parsedLegs.length; i++) {
               const leg = parsedLegs[i]!;
               legStmt.run(
                  t.trade_id,
                  i,
                  leg.sport,
                  leg.league,
                  leg.eventId,
                  leg.player,
                  leg.mkt,
                  leg.period,
                  leg.side,
                  perLegOdds,
               );
            }
            keptCombos++;
         } else {
            const pl = parseLeg(t.ticker, t.taker_side);
            if (!pl) {
               bumpSkip("single_unmapped_or_nonsports");
               continue;
            }
            const price = t.taker_side === "yes" ? Number(t.yes_price_dollars) : Number(t.no_price_dollars);
            if (!Number.isFinite(price) || price <= 0 || price >= 1) {
               bumpSkip("invalid_price");
               continue;
            }
            const gross = Math.round(contracts * USDC_SCALE);
            const stake = Math.max(1, Math.round(gross * price));
            const reservedProfit = Math.max(0, gross - stake);
            const oddsScaled = Math.max(ODDS_SCALE, Math.round(ODDS_SCALE / price));

            rowStmt.run(
               t.trade_id,
               t.mm_id,
               0,
               0,
               t.ticker,
               stake,
               reservedProfit,
               oddsScaled,
               1,
               t.created_ts_ms,
            );
            legStmt.run(
               t.trade_id,
               0,
               pl.sport,
               pl.league,
               pl.eventId,
               pl.player,
               pl.mkt,
               pl.period,
               pl.side,
               oddsScaled,
            );
            keptSingles++;
         }
      }
   });

   tx();

   console.log("\n=== Standardization Result ===");
   console.log({
      std_events: eventInfos.size,
      kept_combos: keptCombos,
      kept_singles: keptSingles,
      kept_total: keptCombos + keptSingles,
   });
   console.log("\n=== Skipped Trades ===");
   console.table(
      [...skipReasons.entries()]
         .sort((a, b) => b[1] - a[1])
         .map(([reason, count]) => ({ reason, count })),
   );

   const byMm = db
      .prepare(
         `SELECT mm_id,
                 SUM(CASE WHEN is_combo = 1 THEN 1 ELSE 0 END) AS combos,
                 SUM(CASE WHEN is_combo = 0 THEN 1 ELSE 0 END) AS singles,
                 ROUND(SUM(reserved_profit) / 1000000.0, 2) AS naive_mm_liability_usd
          FROM std_rows
          GROUP BY mm_id
          ORDER BY naive_mm_liability_usd DESC`,
      )
      .all();
   console.log("\n=== Standardized Rows by MM ===");
   console.table(byMm);

   db.close();
}

main();
