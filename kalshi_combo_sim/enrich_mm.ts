import {
   chunkArray,
   fetchEvent,
   fetchHistoricalMarketsBatch,
   runWithConcurrency,
   sleep,
} from "./api";
import {
   DEFAULT_DB_PATH,
   ENRICH_DELAY_MS,
   EVENT_FETCH_CONCURRENCY,
   MARKET_FETCH_CONCURRENCY,
   MARKETS_BATCH_SIZE,
} from "./constants";
import {
   openDatabase,
   upsertComboMarkets,
   upsertEvents,
   upsertMarkets,
} from "./db";

function parseArgs(argv: readonly string[]): { dbPath: string; mmId: string } {
   let dbPath = DEFAULT_DB_PATH;
   let mmId = "mm_small_4";
   for (let i = 0; i < argv.length; i++) {
      if (argv[i] === "--db" && argv[i + 1]) {
         dbPath = argv[++i]!;
      } else if (argv[i] === "--mm" && argv[i + 1]) {
         mmId = argv[++i]!;
      }
   }
   return { dbPath, mmId };
}

async function main(): Promise<void> {
   const { dbPath, mmId } = parseArgs(process.argv.slice(2));
   const db = openDatabase(dbPath);

   // 1. Resolve missing combo tickers touched by `mmId`
   const missingCombos = (
      db
         .prepare(
            `SELECT DISTINCT t.ticker
             FROM trades t
             JOIN trade_mm_assignments a ON a.trade_id = t.trade_id
             LEFT JOIN combos c ON c.ticker = t.ticker
             WHERE a.mm_id = ? AND t.is_combo = 1 AND c.ticker IS NULL`,
         )
         .all(mmId) as Array<{ ticker: string }>
   ).map((r) => r.ticker);

   console.log(`[enrich_mm] ${mmId}: ${missingCombos.length} missing combo tickers`);
   const comboBatches = chunkArray(missingCombos, MARKETS_BATCH_SIZE);
   let comboDone = 0;
   let combosFetched = 0;
   await runWithConcurrency(comboBatches, 4, async (batch) => {
      const markets = await fetchHistoricalMarketsBatch(batch);
      upsertComboMarkets(db, markets);
      combosFetched += markets.length;
      comboDone++;
      if (comboDone % 50 === 0 || comboDone === comboBatches.length) {
         console.log(`[combos] ${comboDone}/${comboBatches.length} fetched=${combosFetched}`);
      }
      await sleep(80);
   });

   // 2. Resolve missing non-combo trade markets touched by `mmId`
   const missingNonCombo = (
      db
         .prepare(
            `SELECT DISTINCT t.ticker
             FROM trades t
             JOIN trade_mm_assignments a ON a.trade_id = t.trade_id
             LEFT JOIN markets m ON m.ticker = t.ticker
             WHERE a.mm_id = ? AND t.is_combo = 0 AND m.ticker IS NULL`,
         )
         .all(mmId) as Array<{ ticker: string }>
   ).map((r) => r.ticker);

   console.log(`[enrich_mm] ${mmId}: ${missingNonCombo.length} missing non-combo markets`);
   const ncBatches = chunkArray(missingNonCombo, MARKETS_BATCH_SIZE);
   let ncDone = 0;
   let ncFetched = 0;
   await runWithConcurrency(ncBatches, 4, async (batch) => {
      const markets = await fetchHistoricalMarketsBatch(batch);
      upsertMarkets(db, markets);
      ncFetched += markets.length;
      ncDone++;
      if (ncDone % 40 === 0 || ncDone === ncBatches.length) {
         console.log(`[non-combo] ${ncDone}/${ncBatches.length} fetched=${ncFetched}`);
      }
      await sleep(80);
   });

   // 3. Resolve missing parent events for `mmId`'s markets & combo legs
   const missingEvents = (
      db
         .prepare(
            `SELECT DISTINCT ev FROM (
                SELECT m.event_ticker AS ev
                FROM trades t
                JOIN trade_mm_assignments a ON a.trade_id = t.trade_id
                JOIN markets m ON m.ticker = t.ticker
                WHERE a.mm_id = ? AND t.is_combo = 0
                UNION
                SELECT cl.event_ticker AS ev
                FROM trades t
                JOIN trade_mm_assignments a ON a.trade_id = t.trade_id
                JOIN combo_legs cl ON cl.combo_ticker = t.ticker
                WHERE a.mm_id = ? AND t.is_combo = 1
             ) sub
             LEFT JOIN events e ON e.event_ticker = sub.ev
             WHERE sub.ev IS NOT NULL AND sub.ev != '' AND e.event_ticker IS NULL`,
         )
         .all(mmId, mmId) as Array<{ ev: string }>
   ).map((r) => r.ev);

   console.log(`[enrich_mm] ${mmId}: ${missingEvents.length} missing events`);
   let evDone = 0;
   let evFetched = 0;
   await runWithConcurrency(missingEvents, EVENT_FETCH_CONCURRENCY, async (eventTicker) => {
      const { event, markets } = await fetchEvent(eventTicker);
      if (event) {
         upsertEvents(db, [event]);
         evFetched++;
      }
      if (markets.length > 0) {
         upsertMarkets(db, markets);
      }
      evDone++;
      if (evDone % 50 === 0 || evDone === missingEvents.length) {
         console.log(`[events] ${evDone}/${missingEvents.length} fetched=${evFetched}`);
      }
      await sleep(ENRICH_DELAY_MS);
   });

   // 4. Resolve any remaining leg markets not returned by event fetches
   const missingLegMarkets = (
      db
         .prepare(
            `SELECT DISTINCT cl.market_ticker
             FROM trades t
             JOIN trade_mm_assignments a ON a.trade_id = t.trade_id
             JOIN combo_legs cl ON cl.combo_ticker = t.ticker
             LEFT JOIN markets m ON m.ticker = cl.market_ticker
             WHERE a.mm_id = ? AND t.is_combo = 1 AND m.ticker IS NULL`,
         )
         .all(mmId) as Array<{ market_ticker: string }>
   ).map((r) => r.market_ticker);

   if (missingLegMarkets.length > 0) {
      console.log(`[enrich_mm] ${mmId}: ${missingLegMarkets.length} remaining leg markets`);
      const legBatches = chunkArray(missingLegMarkets, MARKETS_BATCH_SIZE);
      await runWithConcurrency(legBatches, MARKET_FETCH_CONCURRENCY, async (batch) => {
         const markets = await fetchHistoricalMarketsBatch(batch);
         upsertMarkets(db, markets);
         await sleep(150);
      });
   }

   db.close();
   console.log(`[enrich_mm] Done for ${mmId}!`);
}

await main();
