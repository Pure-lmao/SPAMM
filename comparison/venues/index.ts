import type { VenueFetcher } from "../lib/types";
import { asmVenue } from "./asm";
import { jupiterVenue } from "./jupiter";
import { kalshiVenue } from "./kalshi";
import { pascalVenue } from "./pascal";
import { polymarketVenue } from "./polymarket";

export const VENUE_FETCHERS: Record<string, VenueFetcher> = {
   asm: asmVenue,
   pascal: pascalVenue,
   jupiter: jupiterVenue,
   kalshi: kalshiVenue,
   polymarket: polymarketVenue,
};

export const VENUE_ORDER = ["asm", "pascal", "jupiter", "kalshi", "polymarket"] as const;
