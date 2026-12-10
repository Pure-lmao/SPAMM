export type Network = "mainnet" | "devnet";

export type VenueGroup = "solana" | "other";

export type ComparisonRow = {
   logo: string;
   name: string;
   prices: string[];
   margin: string;
   combos: boolean;
   group?: VenueGroup;
};

export type ComparisonData = {
   eyebrow: string;
   left: string;
   right: string;
   teamA: string;
   vs: string;
   teamB: string;
   hVenue: string;
   hMargin: string;
   hCombos: string;
   gSolana?: string;
   gOther?: string;
   outcomes: string[];
   stake: number;
   auto: boolean;
   footL: string;
   footR: string;
   rows: ComparisonRow[];
};

export type VenueSearchContext = {
   teamA: string;
   teamB: string;
   threeWay: boolean | null;
   network: Network;
};

export type VenueFetchContext = {
   id: string;
   stake: number;
   threeWay: boolean | null;
   network: Network;
   rpcUrl: string | null;
   teamA: string | null;
   teamB: string | null;
};

export type VenueQuoteResult = {
   name: string;
   logo: string;
   prices: string[];
   combos: boolean;
   threeWay: boolean;
   group: VenueGroup;
   teamA?: string;
   teamB?: string;
   logoAUrl?: string;
   logoBUrl?: string;
};

export type VenueFetcher = {
   key: string;
   label: string;
   combos: boolean;
   group: VenueGroup;
   search: (ctx: VenueSearchContext) => Promise<string | null>;
   fetch: (ctx: VenueFetchContext) => Promise<VenueQuoteResult>;
};

export type CliOptions = {
   matchup: string | null;
   teamA: string | null;
   teamB: string | null;
   threeWay: boolean | null;
   stake: number;
   network: Network;
   rpcUrl: string | null;
   fetchLogos: boolean;
   interactive: boolean;
   eyebrow: string | null;
   outPath: string;
   venues: Record<string, string>;
   help: boolean;
};
