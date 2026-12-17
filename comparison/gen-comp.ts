import { resolve } from "node:path";
import { createInterface } from "node:readline/promises";
import { formatUsage, parseCliArgs } from "./lib/args";
import { readComparisonHtml, writeComparisonHtml } from "./lib/html";
import { fetchTeamLogoDataUri, fetchTeamLogoFromInput } from "./lib/logos";
import type { ComparisonData, ComparisonRow, VenueFetcher, VenueQuoteResult } from "./lib/types";
import { VENUE_FETCHERS, VENUE_ORDER } from "./venues";

const DEFAULT_HTML_PATH = resolve(import.meta.dir, "ui.html");

function formatTimestamp(now: Date = new Date()): string {
   const pad = (n: number): string => String(n).padStart(2, "0");
   const dd = pad(now.getUTCDate());
   const mm = pad(now.getUTCMonth() + 1);
   const hh = pad(now.getUTCHours());
   const min = pad(now.getUTCMinutes());
   return `Correct as of ${dd}/${mm} ${hh}:${min} UTC`;
}

function calcMargin(prices: readonly string[], stake: number): string {
   const nums = prices.map((p) => Number(p));
   if (nums.length === 0 || nums.some((n) => !Number.isFinite(n) || n <= 0)) {
      return "";
   }
   const overround = nums.reduce((sum, payout) => sum + stake / payout, 0) - 1;
   return (overround * 100).toFixed(1);
}

function normalizePriceCount(prices: readonly string[], count: number): string[] {
   const out = prices.slice(0, count);
   while (out.length < count) {
      out.push("");
   }
   return out;
}

function sortRowsByGroupAndMargin(rows: ComparisonRow[]): ComparisonRow[] {
   const groupRank = (r: ComparisonRow): number => (r.group === "other" ? 1 : 0);
   const marginVal = (r: ComparisonRow): number => {
      const m = Number.parseFloat(r.margin);
      return Number.isFinite(m) ? m : 1e9;
   };
   return [...rows].sort((a, b) => groupRank(a) - groupRank(b) || marginVal(a) - marginVal(b));
}

async function promptForVenueId(label: string): Promise<string | null> {
   const rl = createInterface({ input: process.stdin, output: process.stdout });
   try {
      const answer = await rl.question(`Cannot find event id on ${label}, paste event id (or Enter to skip): `);
      const trimmed = answer.trim();
      return trimmed.length > 0 ? trimmed : null;
   } finally {
      rl.close();
   }
}

async function promptForTeamLogo(teamName: string): Promise<string> {
   const rl = createInterface({ input: process.stdin, output: process.stdout });
   try {
      const answer = await rl.question(
         `Cannot find logo for "${teamName}", paste Wikipedia page or image URL (or Enter to skip): `,
      );
      return await fetchTeamLogoFromInput(answer);
   } finally {
      rl.close();
   }
}

function formatPriceList(prices: readonly string[]): string {
   return prices.map((p) => (p ? `$${p}` : "—")).join(" | ");
}

async function promptForPriceFlip(
   venueName: string,
   venuePrices: readonly string[],
   asmPrices: readonly string[],
): Promise<boolean> {
   const rl = createInterface({ input: process.stdin, output: process.stdout });
   try {
      const answer = await rl.question(
         `[${venueName}] Prices (${formatPriceList(venuePrices)}) appear flipped vs ASM (${formatPriceList(asmPrices)}). Flip ${venueName} prices? [Y/n]: `,
      );
      const trimmed = answer.trim().toLowerCase();
      return trimmed === "" || trimmed === "y" || trimmed === "yes";
   } finally {
      rl.close();
   }
}

async function checkFlippedVenuesAgainstAsm(
   venueResults: VenueQuoteResult[],
   outcomeCount: number,
   interactive: boolean,
): Promise<void> {
   const asmResult = venueResults.find((r) => r.name === "ASM");
   if (!asmResult) {
      return;
   }
   const asmPrices = normalizePriceCount(asmResult.prices, outcomeCount);
   const asmA = Number(asmPrices[0]);
   const asmB = Number(asmPrices[asmPrices.length - 1]);
   if (!Number.isFinite(asmA) || asmA <= 0 || !Number.isFinite(asmB) || asmB <= 0 || asmA === asmB) {
      return;
   }

   for (const res of venueResults) {
      if (res === asmResult) {
         continue;
      }
      const vPrices = normalizePriceCount(res.prices, outcomeCount);
      const vA = Number(vPrices[0]);
      const vB = Number(vPrices[vPrices.length - 1]);
      if (!Number.isFinite(vA) || vA <= 0 || !Number.isFinite(vB) || vB <= 0 || vA === vB) {
         continue;
      }
      if ((asmA - asmB) * (vA - vB) >= 0) {
         continue;
      }
      if (interactive && process.stdin.isTTY) {
         const shouldFlip = await promptForPriceFlip(res.name, vPrices, asmPrices);
         if (shouldFlip) {
            res.prices = [vPrices[vPrices.length - 1]!, ...vPrices.slice(1, -1), vPrices[0]!];
         }
      } else {
         console.warn(
            `  [${res.name}] Prices (${formatPriceList(vPrices)}) appear flipped vs ASM (${formatPriceList(asmPrices)})`,
         );
      }
   }
}

async function resolveVenueIds(
   venues: readonly VenueFetcher[],
   explicit: Record<string, string>,
   teamA: string | null,
   teamB: string | null,
   threeWay: boolean | null,
   network: "mainnet" | "devnet",
   interactive: boolean,
): Promise<Map<string, string>> {
   const resolved = new Map<string, string>();
   for (const v of venues) {
      if (explicit[v.key]) {
         resolved.set(v.key, explicit[v.key]!);
      }
   }

   if (!teamA || !teamB) {
      return resolved;
   }

   const toSearch = venues.filter((v) => !resolved.has(v.key));
   if (toSearch.length > 0) {
      console.log(`Searching for "${teamA} vs ${teamB}" across ${toSearch.map((v) => v.label).join(", ")}...`);
      const hits = await Promise.all(
         toSearch.map(async (v) => {
            try {
               const id = await v.search({ teamA, teamB, threeWay, network });
               return { venue: v, id };
            } catch (err: unknown) {
               const msg = err instanceof Error ? err.message : String(err);
               console.warn(`  [${v.label}] Search failed: ${msg}`);
               return { venue: v, id: null };
            }
         }),
      );

      for (const { venue, id } of hits) {
         if (id) {
            console.log(`  Found ${venue.label}: ${id}`);
            resolved.set(venue.key, id);
         } else if (interactive && process.stdin.isTTY) {
            const pasted = await promptForVenueId(venue.label);
            if (pasted) {
               resolved.set(venue.key, pasted);
            }
         } else {
            console.warn(`  Cannot find event id on ${venue.label} (skipping)`);
         }
      }
   }

   return resolved;
}

async function main(): Promise<void> {
   const opts = parseCliArgs(Bun.argv.slice(2), DEFAULT_HTML_PATH);
   if (opts.help) {
      console.log(formatUsage());
      return;
   }

   const hasExplicitVenues = Object.keys(opts.venues).length > 0;
   if (!hasExplicitVenues && opts.teamA === null) {
      console.log(formatUsage());
      process.exit(1);
   }

   const templatePath = (await Bun.file(opts.outPath).exists()) ? opts.outPath : DEFAULT_HTML_PATH;
   const { html, data: existing } = await readComparisonHtml(templatePath);

   const activeVenues = VENUE_ORDER.map((k) => VENUE_FETCHERS[k]!).filter(Boolean);
   const venueIds = await resolveVenueIds(
      activeVenues,
      opts.venues,
      opts.teamA,
      opts.teamB,
      opts.threeWay,
      opts.network,
      opts.interactive,
   );

   const fetchTasks = activeVenues
      .filter((v) => venueIds.has(v.key))
      .map(async (fetcher): Promise<VenueQuoteResult | null> => {
         const id = venueIds.get(fetcher.key)!;
         console.log(`Fetching ${fetcher.label} (${id})...`);
         try {
            return await fetcher.fetch({
               id,
               stake: opts.stake,
               threeWay: opts.threeWay,
               network: opts.network,
               rpcUrl: opts.rpcUrl,
               teamA: opts.teamA,
               teamB: opts.teamB,
            });
         } catch (err: unknown) {
            const msg = err instanceof Error ? err.message : String(err);
            console.warn(`  [${fetcher.label}] Quote failed: ${msg}`);
            return null;
         }
      });

   const venueResults = (await Promise.all(fetchTasks)).filter((r): r is VenueQuoteResult => r !== null);

   const inferredThreeWay = opts.threeWay ?? venueResults.some((r) => r.threeWay);
   const outcomeCount = inferredThreeWay ? 3 : 2;

   await checkFlippedVenuesAgainstAsm(venueResults, outcomeCount, opts.interactive);

   const fallbackTeamA = venueResults.find((r) => r.teamA)?.teamA;
   const fallbackTeamB = venueResults.find((r) => r.teamB)?.teamB;
   const teamA = opts.teamA ?? fallbackTeamA ?? existing.teamA;
   const teamB = opts.teamB ?? fallbackTeamB ?? existing.teamB;

   let leftLogo = "";
   let rightLogo = "";
   if (opts.fetchLogos) {
      console.log(`Fetching team logos for "${teamA}" and "${teamB}"...`);
      [leftLogo, rightLogo] = await Promise.all([
         fetchTeamLogoDataUri(teamA),
         fetchTeamLogoDataUri(teamB),
      ]);
      if (!leftLogo && opts.interactive && process.stdin.isTTY) {
         leftLogo = await promptForTeamLogo(teamA);
      }
      if (!rightLogo && opts.interactive && process.stdin.isTTY) {
         rightLogo = await promptForTeamLogo(teamB);
      }
      if (!leftLogo) {
         console.warn(`Could not find logo for "${teamA}"`);
      }
      if (!rightLogo) {
         console.warn(`Could not find logo for "${teamB}"`);
      }
   }

   const rows: ComparisonRow[] = venueResults.map((res) => {
      const prices = normalizePriceCount(res.prices, outcomeCount);
      return {
         logo: res.logo,
         name: res.name,
         prices,
         margin: calcMargin(prices, opts.stake),
         combos: res.combos,
         group: res.group,
      };
   });

   const updated: ComparisonData = {
      ...existing,
      eyebrow: opts.eyebrow ?? "Prediction markets · Price check",
      gSolana: existing.gSolana ?? "Solana prediction markets",
      gOther: existing.gOther ?? "Other prediction markets",
      left: leftLogo,
      right: rightLogo,
      teamA,
      teamB,
      outcomes: inferredThreeWay ? [teamA, "Draw", teamB] : [teamA, teamB],
      stake: opts.stake,
      footR: formatTimestamp(),
      rows: rows.length > 0 ? sortRowsByGroupAndMargin(rows) : existing.rows,
   };

   await writeComparisonHtml(opts.outPath, html, updated);
   console.log(`Updated ${opts.outPath}`);
   for (const row of updated.rows) {
      const priceStr = row.prices.map((p) => (p ? `$${p}` : "—")).join(" | ");
      console.log(`  ${row.name.padEnd(11)} ${priceStr}   margin: ${row.margin ? `${row.margin}%` : "—"}`);
   }
}

main().catch((err: unknown) => {
   const msg = err instanceof Error ? err.message : String(err);
   console.error(`Error: ${msg}`);
   process.exit(1);
});
