export type KalshiTrade = {
   trade_id: string;
   ticker: string;
   created_time: string;
   count_fp?: string;
   count?: number;
   yes_price_dollars?: string;
   no_price_dollars?: string;
   taker_side?: string;
   taker_outcome_side?: string;
   taker_book_side?: string;
   is_block_trade?: boolean;
};

export type KalshiMveLeg = {
   event_ticker: string;
   market_ticker: string;
   side: string;
   yes_settlement_value_dollars?: string;
};

export type KalshiMarket = {
   ticker: string;
   event_ticker: string;
   title?: string;
   yes_sub_title?: string;
   no_sub_title?: string;
   market_type?: string;
   status?: string;
   result?: string;
   notional_value_dollars?: string;
   volume_fp?: string;
   open_interest_fp?: string;
   created_time?: string;
   close_time?: string;
   expected_expiration_time?: string;
   latest_expiration_time?: string;
   strike_type?: string;
   floor_strike?: number | null;
   cap_strike?: number | null;
   custom_strike?: Record<string, string> | null;
   mve_collection_ticker?: string;
   allowed_leg_misses?: number | null;
   mve_selected_legs?: KalshiMveLeg[] | null;
};

export type KalshiEvent = {
   event_ticker: string;
   series_ticker?: string;
   category?: string;
   title?: string;
   sub_title?: string;
   mutually_exclusive?: boolean;
   strike_period?: string;
   markets?: KalshiMarket[];
};

export type TradesPageResponse = {
   cursor?: string;
   trades?: KalshiTrade[];
};

export type MarketsResponse = {
   cursor?: string;
   markets?: KalshiMarket[];
};

export type EventResponse = {
   event?: KalshiEvent;
   markets?: KalshiMarket[];
};
