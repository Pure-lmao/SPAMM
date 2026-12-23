import {
   chunkArray,
   fetchEvent,
   fetchMarketsBatch,
   fetchTradesPage,
   runWithConcurrency,
   sleep,
} from "./api";
import {
   DEFAULT_DB_PATH,
   ENRICH_DELAY_MS,
   EVENT_FETCH_CONCURRENCY,
   MARKET_FETCH_CONCURRENCY,
   MARKETS_BATCH_SIZE,
   PAGE_DELAY_MS,
} from "./constants";
import {
   createIngestRun,
   finishIngestRun,
   insertTradesBatch,
   isComboTicker,
   loadMissingComboTickers,
   loadMissingLegMarketsAndEvents,
   loadMissingNonComboTradeMarkets,
   openDatabase,
   upsertComboMarkets,
   upsertEvents,
   upsertMarkets,
} from "./db";

type CliOptions = {
   dbPath: string;
   minTs: number;
   maxTs: number;
   maxPages: number | null;
   skipEnrich: boolean;
   enrichOnly: boolean;
   skipCombos: boolean;
};

function parseArgs(argv: readonly string[]): CliOptions {
   const nowSec = Math.floor(Date.now() / 1000) - 60;
   let minutes = 60;
   let minTs: number | null = null;
   let maxTs = nowSec;
   let dbPath = DEFAULT_DB_PATH;
   let maxPages: number | null = null;
   let skipEnrich = false;
   let enrichOnly = false;
   let skipCombos = false;

   for (let i = 0; i < argv.length; i++) {
      const arg = argv[i];
      const next = argv[i + 1];
      if (arg === "--minutes" && next) {
         minutes = Number(next);
         i++;
      } else if (arg === "--start-ts" && next) {
         minTs = Number(next);
         i++;
      } else if (arg === "--end-ts" && next) {
         maxTs = Number(next);
         i++;
      } else if (arg === "--db" && next) {
         dbPath = next;
         i++;
      } else if (arg === "--max-pages" && next) {
         maxPages = Number(next);
         i++;
      } else if (arg === "--skip-enrich") {
         skipEnrich = true;
      } else if (arg === "--enrich-only") {
         enrichOnly = true;
      } else if (arg === "--skip-combos") {
         skipCombos = true;
      }
   }

   const resolvedMinTs = minTs ?? maxTs - Math.round(minutes * 60);
   if (!Number.isFinite(resolvedMinTs) || !Number.isFinite(maxTs) || resolvedMinTs >= maxTs) {
      throw new Error(`Invalid time range: minTs=${resolvedMinTs}, maxTs=${maxTs}`);
   }
   return { dbPath, minTs: resolvedMinTs, maxTs, maxPages, skipEnrich, enrichOnly, skipCombos };
}

function fmtIso(tsSec: number): string {
   return new Date(tsSec * 1000).toISOString();
}

async function main(): Promise<void> {
   const opts = parseArgs(process.argv.slice(2));
   const db = openDatabase(opts.dbPath);

   console.log(`DB: ${opts.dbPath}`);
   console.log(`Window: ${fmtIso(opts.minTs)} -> ${fmtIso(opts.maxTs)} (${Math.round((opts.maxTs - opts.minTs) / 60)} min)`);

   const runId = createIngestRun(db, opts.minTs, opts.maxTs);
   let tradesSeen = 0;
   let comboTradesSeen = 0;
   let combosFetched = 0;
   let marketsFetched = 0;
   let eventsFetched = 0;
   let page = 0;
   let cursor: string | null = null;
   let hitPageCap = false;

   try {
      if (!opts.enrichOnly) {
         while (true) {
            if (opts.maxPages !== null && page >= opts.maxPages) {
               hitPageCap = true;
               console.log(`Reached --max-pages=${opts.maxPages}, stopping trade scan.`);
               break;
            }

            const resp = await fetchTradesPage(opts.minTs, opts.maxTs, cursor);
            const trades = resp.trades ?? [];
            page++;

            if (trades.length === 0) {
               break;
            }

            insertTradesBatch(db, trades);
            tradesSeen += trades.length;
            comboTradesSeen += trades.filter((t) => isComboTicker(t.ticker)).length;

            if (page === 1 || page % 10 === 0) {
               const oldest = trades[trades.length - 1]?.created_time ?? "";
               console.log(
                  `[trades] page=${page} seen=${tradesSeen} combos=${comboTradesSeen} oldest=${oldest}`,
               );
            }

            cursor = resp.cursor ?? null;
            if (!cursor) {
               break;
            }
            await sleep(PAGE_DELAY_MS);
         }

         console.log(
            `[trades] done: pages=${page} trades_seen=${tradesSeen} combo_trades_seen=${comboTradesSeen}`,
         );
      } else {
         console.log("[trades] skipped (--enrich-only)");
      }

      if (!opts.skipEnrich) {
         if (!opts.skipCombos) {
            const missingCombos = loadMissingComboTickers(db);
            console.log(`[combos] resolving ${missingCombos.length} missing combo tickers...`);
            const comboBatches = chunkArray(missingCombos, MARKETS_BATCH_SIZE);
            let comboBatchDone = 0;
            await runWithConcurrency(comboBatches, MARKET_FETCH_CONCURRENCY, async (batch) => {
               const markets = await fetchMarketsBatch(batch);
               upsertComboMarkets(db, markets);
               combosFetched += markets.length;
               comboBatchDone++;
               if (comboBatchDone % 10 === 0 || comboBatchDone === comboBatches.length) {
                  console.log(
                     `[combos] batch ${comboBatchDone}/${comboBatches.length} fetched=${combosFetched}`,
                  );
               }
               await sleep(ENRICH_DELAY_MS);
            });
         }

         const missingNonComboMarkets = loadMissingNonComboTradeMarkets(db);
         if (missingNonComboMarkets.length > 0) {
            console.log(`[non-combo] resolving ${missingNonComboMarkets.length} missing non-combo trade markets...`);
            const nonComboBatches = chunkArray(missingNonComboMarkets, MARKETS_BATCH_SIZE);
            let done = 0;
            await runWithConcurrency(nonComboBatches, MARKET_FETCH_CONCURRENCY, async (batch) => {
               const markets = await fetchMarketsBatch(batch);
               upsertMarkets(db, markets);
               marketsFetched += markets.length;
               done++;
               if (done % 10 === 0 || done === nonComboBatches.length) {
                  console.log(`[non-combo] batch ${done}/${nonComboBatches.length} fetched=${marketsFetched}`);
               }
               await sleep(ENRICH_DELAY_MS);
            });
         }

         const { missingMarkets, missingEvents } = loadMissingLegMarketsAndEvents(db);
         console.log(
            `[legs+events] resolving ${missingMarkets.length} missing leg markets and ${missingEvents.length} missing events...`,
         );

         const eventDone = { count: 0 };
         await runWithConcurrency(missingEvents, EVENT_FETCH_CONCURRENCY, async (eventTicker) => {
            const { event, markets } = await fetchEvent(eventTicker);
            if (event) {
               upsertEvents(db, [event]);
               eventsFetched++;
            }
            if (markets.length > 0) {
               upsertMarkets(db, markets);
               marketsFetched += markets.length;
            }
            eventDone.count++;
            if (eventDone.count % 25 === 0 || eventDone.count === missingEvents.length) {
               console.log(`[events] ${eventDone.count}/${missingEvents.length} fetched=${eventsFetched}`);
            }
            await sleep(ENRICH_DELAY_MS);
         });

         const remaining = loadMissingLegMarketsAndEvents(db).missingMarkets;
         if (remaining.length > 0) {
            console.log(`[markets] resolving ${remaining.length} leg markets not included in event responses...`);
            const marketBatches = chunkArray(remaining, MARKETS_BATCH_SIZE);
            await runWithConcurrency(marketBatches, MARKET_FETCH_CONCURRENCY, async (batch) => {
               const markets = await fetchMarketsBatch(batch);
               upsertMarkets(db, markets);
               marketsFetched += markets.length;
               await sleep(ENRICH_DELAY_MS);
            });
         }
      }

      finishIngestRun(db, runId, {
         tradesSeen,
         comboTradesSeen,
         combosFetched,
         marketsFetched,
         eventsFetched,
         status: hitPageCap ? "partial" : "completed",
      });

      console.log("Run complete.");
   } catch (err) {
      finishIngestRun(db, runId, {
         tradesSeen,
         comboTradesSeen,
         combosFetched,
         marketsFetched,
         eventsFetched,
         status: "failed",
      });
      throw err;
   } finally {
      db.close();
   }
}

await main();
