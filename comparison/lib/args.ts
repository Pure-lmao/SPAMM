import { join } from "node:path";
import type { CliOptions, Network } from "./types";

const DEFAULT_STAKE = 10;

const VENUE_FLAG_ALIASES: Record<string, string> = {
   asm: "asm",
   yano: "asm",
   pascal: "pascal",
   jup: "jupiter",
   jupiter: "jupiter",
   kalshi: "kalshi",
   poly: "polymarket",
   polymarket: "polymarket",
};

function parseBoolFlag(value: string | undefined): { parsed: boolean; consumedNext: boolean } {
   if (value === undefined || value.startsWith("--")) {
      return { parsed: true, consumedNext: false };
   }
   const lower = value.toLowerCase();
   if (lower === "true" || lower === "1" || lower === "yes") {
      return { parsed: true, consumedNext: true };
   }
   if (lower === "false" || lower === "0" || lower === "no") {
      return { parsed: false, consumedNext: true };
   }
   return { parsed: true, consumedNext: false };
}

function parseNetwork(raw: string | undefined): Network {
   const normalized = (raw ?? process.env.NETWORK ?? "mainnet").trim().toLowerCase();
   return normalized === "devnet" ? "devnet" : "mainnet";
}

export function splitMatchup(matchup: string): { teamA: string; teamB: string } | null {
   const parts = matchup.split(/\s+(?:vs\.?|v\.?|@|-)\s+/i).map((s) => s.trim()).filter(Boolean);
   if (parts.length !== 2) {
      return null;
   }
   return { teamA: parts[0]!, teamB: parts[1]! };
}

export function parseCliArgs(argv: readonly string[], defaultOutPath: string): CliOptions {
   const venues: Record<string, string> = {};
   let matchup: string | null = null;
   let threeWay: boolean | null = null;
   let stake = DEFAULT_STAKE;
   let network: Network = parseNetwork(undefined);
   let rpcUrl: string | null = null;
   let fetchLogos = true;
   let interactive = true;
   let eyebrow: string | null = null;
   let outPath = defaultOutPath;
   let help = false;

   for (let i = 0; i < argv.length; i++) {
      const arg = argv[i]!;
      if (arg === "-h" || arg === "--help") {
         help = true;
         continue;
      }
      if (arg === "--no-logos") {
         fetchLogos = false;
         continue;
      }
      if (arg === "--no-prompt") {
         interactive = false;
         continue;
      }
      if (arg === "--3way") {
         const { parsed, consumedNext } = parseBoolFlag(argv[i + 1]);
         threeWay = parsed;
         if (consumedNext) {
            i++;
         }
         continue;
      }
      if (arg.startsWith("--3way=")) {
         threeWay = parseBoolFlag(arg.slice("--3way=".length)).parsed;
         continue;
      }
      if (arg === "--stake" && argv[i + 1] !== undefined) {
         const n = Number(argv[++i]);
         if (!Number.isFinite(n) || n <= 0) {
            throw new Error(`Invalid --stake value: ${argv[i]}`);
         }
         stake = n;
         continue;
      }
      if (arg === "--network" && argv[i + 1] !== undefined) {
         network = parseNetwork(argv[++i]);
         continue;
      }
      if (arg === "--rpc" && argv[i + 1] !== undefined) {
         rpcUrl = argv[++i]!;
         continue;
      }
      if (arg === "--eyebrow" && argv[i + 1] !== undefined) {
         eyebrow = argv[++i]!;
         continue;
      }
      if (arg === "--out" && argv[i + 1] !== undefined) {
         outPath = join(process.cwd(), argv[++i]!);
         continue;
      }
      if (arg.startsWith("--")) {
         const key = arg.slice(2).toLowerCase();
         const venueKey = VENUE_FLAG_ALIASES[key];
         if (venueKey !== undefined) {
            const next = argv[++i];
            if (!next || next.startsWith("--")) {
               throw new Error(`Missing ID value for --${key}`);
            }
            venues[venueKey] = next;
            continue;
         }
         throw new Error(`Unknown flag: ${arg}`);
      }
      if (matchup === null) {
         matchup = arg;
      } else {
         throw new Error(`Unexpected positional argument: ${arg}`);
      }
   }

   let teamA: string | null = null;
   let teamB: string | null = null;
   if (matchup !== null) {
      const split = splitMatchup(matchup);
      if (!split) {
         throw new Error(`Could not parse matchup "${matchup}". Expected format like "Arsenal vs Chelsea".`);
      }
      teamA = split.teamA;
      teamB = split.teamB;
   }

   return {
      matchup,
      teamA,
      teamB,
      threeWay,
      stake,
      network,
      rpcUrl,
      fetchLogos,
      interactive,
      eyebrow,
      outPath,
      venues,
      help,
   };
}

export function formatUsage(): string {
   return [
      'Usage: bun gen-comp.ts "Team A vs Team B" [options]',
      "",
      "Options:",
      "  --3way [true|false]       3-way market (Home / Draw / Away) vs 2-way",
      "  --stake <amount>          Stake in USD for payout calculation (default: 10)",
      "  --asm <sport/league/id>   Override ASM/Yano event ID (auto-searched if omitted)",
      "  --pascal <symbol>         Override Pascal event symbol (auto-searched if omitted)",
      "  --jup <id>                Override Jupiter event ID (auto-searched if omitted)",
      "  --kalshi <ticker>         Override Kalshi event ticker (auto-searched if omitted)",
      "  --poly <slug>             Override Polymarket event slug (auto-searched if omitted)",
      "  --network <mainnet|devnet> Solana cluster for ASM quotes (default: mainnet)",
      "  --rpc <url>               Custom Solana RPC URL (or set SOLANA_RPC_URL)",
      "  --eyebrow <text>          Override card eyebrow text",
      "  --no-logos                Skip fetching team logos",
      "  --no-prompt               Do not prompt interactively when an event is not found",
      "  --out <path>              Target HTML file (default: comparison/ui.html)",
      "  -h, --help                Show this help",
   ].join("\n");
}
