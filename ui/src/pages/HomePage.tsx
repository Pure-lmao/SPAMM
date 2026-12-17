import { useEffect, useLayoutEffect, useMemo, useRef, useState, type CSSProperties, type ReactElement } from "react";
import { Link } from "react-router-dom";
import { buildMarketLabel } from "../betting/marketLabel";
import { pickBetSide } from "../betting/outcomeSide";
import type { BetColumn, MarketRow } from "../betting/types";
import { useBetSlip } from "../betting/BetSlipContext";
import { displayEventTitle } from "../markets/eventDisplay";
import { LineWithOddsCell, MainOddsCell, EmptyTotalOddsPlaceholder } from "../markets/MarketOddsCells";
import {
   extraMarketsCount,
   filterGroupedSportsForHome,
   getMainOddsDetail,
   getSpreadOdds,
   getTotalOdds,
} from "../markets/selectors";
import { useOddsTableLabels } from "../markets/oddsTableLabels";
import { fetchActivePromos } from "../markets/fetchPromos";
import { PromoMarketsSection } from "../markets/PromoMarketsSection";
import type { UiGroupedEvent, UiGroupedLeague, UiGroupedSport, UiPromotionalMarket } from "../markets/types";
import { useI18n } from "../i18n/useI18n";
import { leagueJumpId, sportJumpId, SportsJumpNav, type SportsJumpSport } from "../layout/SportsJumpNav";
import { API_DOMAIN } from "../network";

const apiDomain = API_DOMAIN;

async function fetchGroupedTree(): Promise<UiGroupedSport[]> {
   const res = await fetch(`${apiDomain}/api/events?all=true`);
   if (!res.ok) {
      throw new Error(`${res.status} ${res.statusText}`);
   }
   const data: unknown = await res.json();
   if (!Array.isArray(data)) {
      throw new Error("Expected array from /api/events?all=true");
   }
   return data as UiGroupedSport[];
}

function filterTreeByLeague(tree: readonly UiGroupedSport[], leagueId: number): UiGroupedSport[] {
   return tree
      .map((sport) => ({
         ...sport,
         leagues: sport.leagues.filter((league) => league.id === leagueId),
      }))
      .filter((sport) => sport.leagues.length > 0);
}

function wrapLeagueEventsAsTree(leagueId: number, events: UiGroupedEvent[]): UiGroupedSport[] {
   if (events.length === 0) {
      return [];
   }
   const sportId = events[0]!.sport_id;
   const league: UiGroupedLeague = {
      id: leagueId,
      sport_id: sportId,
      name: `League ${leagueId}`,
      abbr: "",
      country_name: "",
      country_code: "",
      country_rank: 0,
      api_id: "",
      events,
   };
   return [
      {
         id: sportId,
         sport: `Sport ${sportId}`,
         name: `Sport ${sportId}`,
         api_id: "",
         leagues: [league],
      },
   ];
}

async function fetchLeagueTree(leagueId: number): Promise<UiGroupedSport[]> {
   const res = await fetch(`${apiDomain}/api/events?league=${encodeURIComponent(String(leagueId))}`);
   if (res.ok) {
      const data: unknown = await res.json();
      if (Array.isArray(data)) {
         if (data.length === 0 || (typeof data[0] === "object" && data[0] != null && "leagues" in data[0])) {
            return filterTreeByLeague(data as UiGroupedSport[], leagueId);
         }
         return wrapLeagueEventsAsTree(leagueId, data as UiGroupedEvent[]);
      }
      if (data != null && typeof data === "object") {
         if ("leagues" in data && Array.isArray((data as UiGroupedSport).leagues)) {
            return filterTreeByLeague([data as UiGroupedSport], leagueId);
         }
         if ("events" in data && Array.isArray((data as UiGroupedLeague).events)) {
            const league = data as UiGroupedLeague;
            return [
               {
                  id: league.sport_id,
                  sport: `Sport ${league.sport_id}`,
                  name: `Sport ${league.sport_id}`,
                  api_id: "",
                  leagues: [league],
               },
            ];
         }
         return wrapLeagueEventsAsTree(leagueId, Object.values(data as Record<string, UiGroupedEvent>));
      }
   }
   const fullTree = await fetchGroupedTree();
   return filterTreeByLeague(fullTree, leagueId);
}

function leagueCollapseKey(sportId: number, leagueId: number): string {
   return `${sportId}-${leagueId}`;
}

function toMarketRow(m: {
   id: number;
   mkt_string: string;
   period_id: number;
   line_value: number | null;
   player_id?: number;
   player_name?: string;
   operator: string;
   mint: string;
   sport_id: number;
}): MarketRow {
   return {
      id: m.id,
      mkt_string: m.mkt_string,
      period_id: m.period_id,
      line_value: m.line_value,
      player_id: m.player_id,
      player_name: m.player_name,
      operator: m.operator,
      mint: m.mint,
      sport_id: m.sport_id,
   };
}

/** Padding beyond widest single-line team label (cell + link inset, rounded). */
const HOME_MATCH_COL_PAD_PX = 28;
/** Keep a sliver so the away button's border is not flush with the screen edge. */
const HOME_ODDS_FIT_SLOP_PX = 8;

function cssLengthToPx(value: string): number {
   const raw = value.trim();
   const n = parseFloat(raw);
   if (!Number.isFinite(n)) {
      return 0;
   }
   if (raw.endsWith("rem")) {
      const root = parseFloat(getComputedStyle(document.documentElement).fontSize);
      return n * (Number.isFinite(root) ? root : 16);
   }
   return n;
}

/** 1X2 needs three buttons; moneyline needs two. The shared cap uses whichever is wider. */
function mainOddsSideCount(tree: readonly UiGroupedSport[]): number {
   for (const sport of tree) {
      if (sport.id === 1) {
         return 3;
      }
      for (const league of sport.leagues) {
         for (const ev of league.events) {
            const detail = getMainOddsDetail(ev.markets, sport.id);
            if (detail != null && detail.values.length === 3) {
               return 3;
            }
         }
      }
   }
   return 2;
}

/** Width of the main odds column, including its cell padding. */
function mainOddsColumnPx(scope: HTMLElement, sides: number): number {
   const buttons = scope.querySelector(".league-block .odds-buttons");
   const btn = buttons?.querySelector(".odd-btn");
   if (buttons instanceof HTMLElement && btn instanceof HTMLElement) {
      const gap = parseFloat(getComputedStyle(buttons).columnGap);
      const gapPx = Number.isFinite(gap) ? gap : 0;
      let width = sides * btn.getBoundingClientRect().width + Math.max(0, sides - 1) * gapPx;
      const cell = buttons.closest("td");
      if (cell instanceof HTMLElement) {
         const cs = getComputedStyle(cell);
         width += parseFloat(cs.paddingLeft) + parseFloat(cs.paddingRight);
      }
      return width;
   }
   const table = scope.querySelector(".events-table");
   if (!(table instanceof HTMLElement)) {
      return sides * 60;
   }
   const odd = cssLengthToPx(getComputedStyle(table).getPropertyValue("--odd-box-width"));
   const narrow = window.matchMedia("(max-width: 380px)").matches;
   const mobile = window.matchMedia("(max-width: 1100px)").matches;
   const gap = cssLengthToPx(narrow ? "0.18rem" : mobile ? "0.22rem" : "0.35rem");
   const pad = cssLengthToPx(mobile ? "0.6rem" : "1rem");
   return sides * odd + Math.max(0, sides - 1) * gap + pad;
}

export function HomePage({ leagueId }: { leagueId?: number } = {}): ReactElement {
   const { toggleSelection, isSelected } = useBetSlip();
   const { t, sportName, leagueName, formatStart } = useI18n();
   const oddsTableLabels = useOddsTableLabels();
   const [tree, setTree] = useState<UiGroupedSport[] | null>(null);
   const [promos, setPromos] = useState<UiPromotionalMarket[]>([]);
   const [err, setErr] = useState<string | null>(null);
   const [collapsedSports, setCollapsedSports] = useState<Set<number>>(() => new Set());
   const [collapsedLeagues, setCollapsedLeagues] = useState<Set<string>>(() => new Set());
   const [matchMetrics, setMatchMetrics] = useState<{ font: string; cap: number } | null>(null);
   const fontProbeRef = useRef<HTMLSpanElement>(null);
   const homeScopeRef = useRef<HTMLDivElement>(null);

   const displayTree = useMemo(() => (tree == null ? null : filterGroupedSportsForHome(tree)), [tree]);
   const jumpSports = useMemo((): SportsJumpSport[] => {
      if (displayTree == null) {
         return [];
      }
      return displayTree.map((sport) => ({
         id: sport.id,
         label: sportName(sport.id, sport.sport),
         leagues: sport.leagues.map((league) => ({
            id: league.id,
            label: leagueName(league.name),
         })),
      }));
   }, [displayTree, sportName, leagueName]);
   const pendingScrollId = useRef<string | null>(null);
   const [scrollNonce, setScrollNonce] = useState(0);

   function revealSport(sportId: number): void {
      setCollapsedSports((prev) => {
         if (!prev.has(sportId)) {
            return prev;
         }
         const next = new Set(prev);
         next.delete(sportId);
         return next;
      });
   }

   function queueScroll(id: string): void {
      pendingScrollId.current = id;
      setScrollNonce((n) => n + 1);
   }

   useLayoutEffect(() => {
      const id = pendingScrollId.current;
      if (id == null) {
         return;
      }
      const el = document.getElementById(id);
      if (el == null) {
         return;
      }
      pendingScrollId.current = null;
      const reduce = window.matchMedia("(prefers-reduced-motion: reduce)").matches;
      el.scrollIntoView({ behavior: reduce ? "auto" : "smooth", block: "start" });
   }, [scrollNonce]);

   useLayoutEffect(() => {
      const scope = homeScopeRef.current;
      if (displayTree == null || scope == null || fontProbeRef.current == null) {
         return;
      }
      const measure = () => {
         const el = homeScopeRef.current;
         const probe = fontProbeRef.current;
         if (el == null || probe == null || el.clientWidth < 80) {
            return;
         }
         const font = getComputedStyle(probe).font;
         const cap = Math.floor(el.clientWidth - mainOddsColumnPx(el, mainOddsSideCount(displayTree)) - HOME_ODDS_FIT_SLOP_PX);
         setMatchMetrics((prev) => (prev != null && prev.font === font && prev.cap === cap ? prev : { font, cap }));
      };
      measure();
      const observer = new ResizeObserver(measure);
      observer.observe(scope);
      return () => observer.disconnect();
   }, [displayTree]);

   const matchColByLeague = useMemo(() => {
      const out = new Map<string, number>();
      if (displayTree == null || matchMetrics == null) {
         return out;
      }
      const ctx = document.createElement("canvas").getContext("2d");
      if (ctx) {
         ctx.font = matchMetrics.font;
      }
      const cap = matchMetrics.cap;
      for (const sport of displayTree) {
         for (const league of sport.leagues) {
            let label = 0;
            if (ctx) {
               for (const ev of league.events) {
                  label = Math.max(label, ctx.measureText(ev.home_name).width, ctx.measureText(ev.away_name).width);
               }
            }
            const desired = Math.max(72, Math.ceil(label) + HOME_MATCH_COL_PAD_PX);
            const width = cap > 0 ? Math.min(desired, Math.max(48, cap)) : desired;
            out.set(leagueCollapseKey(sport.id, league.id), width);
         }
      }
      return out;
   }, [displayTree, matchMetrics]);

   useEffect(() => {
      let cancelled = false;
      setTree(null);
      setErr(null);
      setCollapsedSports(new Set());
      setCollapsedLeagues(new Set());
      const loadTree = leagueId != null ? fetchLeagueTree(leagueId) : fetchGroupedTree();
      loadTree
         .then((t) => {
            if (!cancelled) {
               setTree(t);
            }
         })
         .catch((e: unknown) => {
            if (!cancelled) {
               setErr(e instanceof Error ? e.message : String(e));
            }
         });
      if (leagueId == null) {
         fetchActivePromos()
            .then((rows) => {
               if (!cancelled) {
                  setPromos(rows);
               }
            })
            .catch(() => {
               if (!cancelled) {
                  setPromos([]);
               }
            });
      } else {
         setPromos([]);
      }
      return () => {
         cancelled = true;
      };
   }, [leagueId]);

   return (
      <>
         {err != null && <div className="banner-error">{err}</div>}
         {tree === null && err == null && <p className="loading">{t("home.loading")}</p>}
         {tree != null && displayTree != null && (
            <div className="home-page">
            {leagueId == null && jumpSports.length > 0 && (
               <SportsJumpNav
                  sports={jumpSports}
                  onSport={(sportId) => {
                     revealSport(sportId);
                     queueScroll(sportJumpId(sportId));
                  }}
                  onLeague={(sportId, targetLeagueId) => {
                     revealSport(sportId);
                     const key = leagueCollapseKey(sportId, targetLeagueId);
                     setCollapsedLeagues((prev) => {
                        if (!prev.has(key)) {
                           return prev;
                        }
                        const next = new Set(prev);
                        next.delete(key);
                        return next;
                     });
                     queueScroll(leagueJumpId(sportId, targetLeagueId));
                  }}
               />
            )}
            <div className="home-events-scope" ref={homeScopeRef}>
               {leagueId == null && <PromoMarketsSection promos={promos} />}
               <div className="events-table-font-probe-host" aria-hidden>
                  <table className="events-table">
                     <tbody>
                        <tr>
                           <td className="match-main">
                              <span className="teams">
                                 <span ref={fontProbeRef} className="teams__home">
                                    M
                                 </span>
                              </span>
                           </td>
                        </tr>
                     </tbody>
                  </table>
               </div>
               {displayTree.length === 0 ? (
                  <p className="loading">{t("home.noEvents")}</p>
               ) : (
                  displayTree.map((sport) => {
               const sportCollapsed = collapsedSports.has(sport.id);
               return (
                  <section key={sport.id} id={sportJumpId(sport.id)} className="sport-section" data-sport={sport.id}>
                     <button
                        type="button"
                        className="sport-title sport-title--toggle"
                        aria-expanded={!sportCollapsed}
                        onClick={() => {
                           setCollapsedSports((prev) => {
                              const next = new Set(prev);
                              if (next.has(sport.id)) {
                                 next.delete(sport.id);
                              } else {
                                 next.add(sport.id);
                              }
                              return next;
                           });
                        }}
                     >
                        <span className="collapse-chevron" aria-hidden>
                           {sportCollapsed ? "▸" : "▾"}
                        </span>
                        {sportName(sport.id, sport.sport)}
                     </button>
                     {!sportCollapsed &&
                        sport.leagues.map((league) => {
                           const lk = leagueCollapseKey(sport.id, league.id);
                           const leagueCollapsed = collapsedLeagues.has(lk);
                           const mainThreeWay =
                              sport.id === 1 ||
                              league.events.some((ev) => getMainOddsDetail(ev.markets, sport.id)?.values.length === 3);
                           return (
                              <div key={lk} id={leagueJumpId(sport.id, league.id)} className="league-block">
                                 <div className="league-row league-row--toggle">
                                    <button
                                       type="button"
                                       className="league-row__toggle"
                                       aria-expanded={!leagueCollapsed}
                                       onClick={() => {
                                          setCollapsedLeagues((prev) => {
                                             const next = new Set(prev);
                                             if (next.has(lk)) {
                                                next.delete(lk);
                                             } else {
                                                next.add(lk);
                                             }
                                             return next;
                                          });
                                       }}
                                    >
                                       <span className="collapse-chevron" aria-hidden>
                                          {leagueCollapsed ? "▸" : "▾"}
                                       </span>
                                       {leagueName(league.name)}
                                    </button>
                                    {leagueId == null && (
                                       <Link
                                          className="league-row__link"
                                          to={`/league/${league.id}`}
                                          aria-label={leagueName(league.name)}
                                          title={leagueName(league.name)}
                                       >
                                          <svg
                                             width="13"
                                             height="13"
                                             viewBox="0 0 24 24"
                                             fill="none"
                                             stroke="currentColor"
                                             strokeWidth="2.2"
                                             strokeLinecap="round"
                                             strokeLinejoin="round"
                                             aria-hidden="true"
                                          >
                                             <path d="M10 13a5 5 0 0 0 7.54.54l3-3a5 5 0 0 0-7.07-7.07l-1.72 1.71" />
                                             <path d="M14 11a5 5 0 0 0-7.54-.54l-3 3a5 5 0 0 0 7.07 7.07l1.71-1.71" />
                                          </svg>
                                       </Link>
                                    )}
                                 </div>
                                 {!leagueCollapsed && (
                                    <div className="league-table-scroll">
                                    <table
                                       className="events-table"
                                       style={
                                          matchColByLeague.has(lk)
                                             ? ({ ["--events-match-col-px"]: `${matchColByLeague.get(lk)}px` } as CSSProperties)
                                             : undefined
                                       }
                                    >
                                       <colgroup>
                                          <col className="events-table__col--match" />
                                          <col className="events-table__col--main" />
                                          <col className="events-table__col--spread" />
                                          <col className="events-table__col--total" />
                                          <col className="events-table__col--more" />
                                       </colgroup>
                                       <thead>
                                          <tr className="thead-row-primary">
                                             <th rowSpan={2} className="th-match" aria-label={oddsTableLabels.teamsAndStart} />
                                             <th>{mainThreeWay ? oddsTableLabels.main1x2 : oddsTableLabels.mainMl}</th>
                                             <th>{oddsTableLabels.spread}</th>
                                             <th>
                                                <div
                                                   className={`th-market-sub-header th-market-sub-header--total th-market-sub-header--primary-title${sport.id === 1 ? " th-market-sub-header--soccer" : ""}`}
                                                >
                                                   <span className="th-market-sub-header__line-slot" aria-hidden>
                                                      00.0
                                                   </span>
                                                   <div className="th-primary-total-title-slot">
                                                      {oddsTableLabels.total}
                                                   </div>
                                                </div>
                                             </th>
                                             <th rowSpan={2} className="th-more-markets th-more-markets--edge" aria-hidden />
                                          </tr>
                                          <tr className="thead-row-sub">
                                             <th>
                                                <div
                                                   className={`th-sub-inner th-sub-inner--grid-${mainThreeWay ? "3" : "2"}`}
                                                >
                                                   {mainThreeWay ? (
                                                      <>
                                                         <span>{oddsTableLabels.home}</span>
                                                         <span>{oddsTableLabels.draw}</span>
                                                         <span>{oddsTableLabels.away}</span>
                                                      </>
                                                   ) : (
                                                      <>
                                                         <span>{oddsTableLabels.home}</span>
                                                         <span>{oddsTableLabels.away}</span>
                                                      </>
                                                   )}
                                                </div>
                                             </th>
                                             <th>
                                                <div className="th-sub-inner th-sub-inner--grid-2">
                                                   <span>{oddsTableLabels.home}</span>
                                                   <span>{oddsTableLabels.away}</span>
                                                </div>
                                             </th>
                                             <th>
                                                <div
                                                   className={`th-market-sub-header th-market-sub-header--total${sport.id === 1 ? " th-market-sub-header--soccer" : ""}`}
                                                >
                                                   <span className="th-market-sub-header__line-slot" aria-hidden>
                                                      00.0
                                                   </span>
                                                   <div className="th-sub-inner th-sub-inner--grid-2">
                                                      <span>{oddsTableLabels.over}</span>
                                                      <span>{oddsTableLabels.under}</span>
                                                   </div>
                                                </div>
                                             </th>
                                          </tr>
                                       </thead>
                                       <tbody>
                                          {league.events.map((ev) => {
                                             const mkts = ev.markets;
                                             const sp = getSpreadOdds(mkts, sport.id);
                                             const tot = getTotalOdds(mkts, sport.id);
                                             const rawMainDetail = getMainOddsDetail(mkts, sport.id);
                                             const padMainToThreeWay = mainThreeWay && rawMainDetail?.values.length === 2;
                                             const mainDetail =
                                                rawMainDetail != null && padMainToThreeWay
                                                   ? { ...rawMainDetail, values: [rawMainDetail.values[0]!, 0, rawMainDetail.values[1]!] }
                                                   : rawMainDetail;
                                             const mainOutcome = (displayIndex: number) =>
                                                padMainToThreeWay && displayIndex === 2 ? 1 : displayIndex;
                                             const moreN = extraMarketsCount(mkts, sport.id);

                                             const toggleSheet = (
                                                column: BetColumn,
                                                row: MarketRow,
                                                outcomeIndex: number,
                                                decimalOdds: number,
                                             ) => {
                                                toggleSelection({
                                                   eventTitle: displayEventTitle(ev),
                                                   marketLabel: buildMarketLabel(
                                                      column,
                                                      row,
                                                      pickBetSide(column, row.mkt_string, outcomeIndex, row.id),
                                                      {
                                                         homeName: ev.home_name,
                                                         awayName: ev.away_name,
                                                      },
                                                   ),
                                                   displayedDecimalOdds: decimalOdds > 0 ? decimalOdds : null,
                                                   eventId: ev.id,
                                                   leagueId: league.id,
                                                   sportApiId: sport.id,
                                                   marketWireId: row.id,
                                                   periodId: row.period_id,
                                                   playerId: row.player_id ?? 0,
                                                   playerName: row.player_name ?? "",
                                                   operator: row.operator,
                                                   mint: row.mint,
                                                   column,
                                                   outcomeIndex,
                                                   mktString: row.mkt_string,
                                                });
                                             };

                                             const legSelected = (column: BetColumn, row: MarketRow, outcomeIndex: number) =>
                                                isSelected({
                                                   eventId: ev.id,
                                                   marketWireId: row.id,
                                                   periodId: row.period_id,
                                                   playerId: row.player_id ?? 0,
                                                   column,
                                                   outcomeIndex,
                                                });

                                             return (
                                                <tr key={ev.id} data-sport={sport.id}>
                                                   <td className="match-main">
                                                      <Link
                                                         className="match-main-link"
                                                         to={`/events/${sport.id}/${league.id}/${ev.id}`}
                                                         state={{ leagueName: league.name }}
                                                      >
                                                         <span className="teams">
                                                            <span className="teams__home">{ev.home_name}</span>
                                                            <span className="teams__away">{ev.away_name}</span>
                                                         </span>
                                                         <time dateTime={new Date(ev.start_time).toISOString()}>
                                                            {formatStart(ev.start_time)}
                                                         </time>
                                                      </Link>
                                                   </td>
                                                   <td className="odds-cell">
                                                      <MainOddsCell
                                                         detail={mainDetail}
                                                         sportId={sport.id}
                                                         isIndexSelected={(displayIndex) =>
                                                            mainDetail != null &&
                                                            legSelected("main", toMarketRow(mainDetail.market), mainOutcome(displayIndex))
                                                         }
                                                         onPick={(displayIndex, decimalOdds) => {
                                                            if (mainDetail == null) {
                                                               return;
                                                            }
                                                            toggleSheet(
                                                               "main",
                                                               toMarketRow(mainDetail.market),
                                                               mainOutcome(displayIndex),
                                                               decimalOdds,
                                                            );
                                                         }}
                                                      />
                                                   </td>
                                                   <td className="odds-cell">
                                                      {sp ? (
                                                         <LineWithOddsCell
                                                            line={sp.line}
                                                            values={sp.values}
                                                            sportId={sport.id}
                                                            lineKind="spread"
                                                            market={sp.market}
                                                            isIndexSelected={(outcomeIndex) =>
                                                               legSelected("spread", toMarketRow(sp.market), outcomeIndex)
                                                            }
                                                            onPick={(outcomeIndex, decimalOdds) =>
                                                               toggleSheet(
                                                                  "spread",
                                                                  toMarketRow(sp.market),
                                                                  outcomeIndex,
                                                                  decimalOdds,
                                                               )
                                                            }
                                                         />
                                                      ) : (
                                                         <div
                                                            className={`odds-line-with-buttons odds-line-with-buttons--spread odds-line-with-buttons--spread-paired${sport.id === 1 ? " odds-line-with-buttons--soccer" : ""}`}
                                                         >
                                                            <button type="button" className="odd-btn odd-btn--empty" disabled>
                                                               —
                                                            </button>
                                                            <button type="button" className="odd-btn odd-btn--empty" disabled>
                                                               —
                                                            </button>
                                                         </div>
                                                      )}
                                                   </td>
                                                   <td className="odds-cell">
                                                      {tot ? (
                                                         <LineWithOddsCell
                                                            line={tot.line}
                                                            values={tot.values}
                                                            sportId={sport.id}
                                                            lineKind="total"
                                                            isIndexSelected={(outcomeIndex) =>
                                                               legSelected("total", toMarketRow(tot.market), outcomeIndex)
                                                            }
                                                            onPick={(outcomeIndex, decimalOdds) =>
                                                               toggleSheet(
                                                                  "total",
                                                                  toMarketRow(tot.market),
                                                                  outcomeIndex,
                                                                  decimalOdds,
                                                               )
                                                            }
                                                         />
                                                      ) : (
                                                         <EmptyTotalOddsPlaceholder sportId={sport.id} />
                                                      )}
                                                   </td>
                                                   <td className="td-more-markets">
                                                      {moreN > 0 ? (
                                                         <Link
                                                            className="inline-nav-link event-more-markets-link"
                                                            to={`/events/${sport.id}/${league.id}/${ev.id}`}
                                                            state={{ leagueName: league.name }}
                                                         >
                                                            <span className="event-more-markets__line1">+{moreN} {t("home.more")}</span>
                                                            <span className="event-more-markets__line2">{t("home.markets")}</span>
                                                         </Link>
                                                      ) : (
                                                         <span className="event-more-placeholder"> </span>
                                                      )}
                                                   </td>
                                                </tr>
                                             );
                                          })}
                                       </tbody>
                                    </table>
                                    </div>
                                 )}
                              </div>
                           );
                        })}
                  </section>
               );
                  })
               )}
            </div>
            </div>
         )}
      </>
   );
}
