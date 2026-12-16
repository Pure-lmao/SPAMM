import {
   BOXING_FIGHT_GRID_CELLS,
   FIGHT_METHOD_DECISION,
   FIGHT_METHOD_DQ_TECH,
   FIGHT_METHOD_SUB,
   FIGHT_WINNER_DRAW,
   MMA_FIGHT_GRID_CELLS,
   TENNIS_GAMES_PERIOD_MAX,
   TENNIS_GAMES_PERIOD_MIN,
} from '../constants.js';
import {
   NettingKind,
   Sport,
   SportFamily,
   type FightOutcome,
   type MarketId,
} from '../types.js';

export function sportFamily(sport: Sport, period: number): SportFamily {
   switch (sport) {
      case Sport.Soccer:
      case Sport.Baseball:
      case Sport.IceHockey:
      case Sport.Cs2:
      case Sport.Dota:
      case Sport.Lol:
      case Sport.Valorant:
         return SportFamily.ScorelineLow;
      case Sport.AmericanFootball:
      case Sport.Basketball:
         return SportFamily.ScorelineHigh;
      case Sport.Tennis:
         return period >= TENNIS_GAMES_PERIOD_MIN && period <= TENNIS_GAMES_PERIOD_MAX
            ? SportFamily.ScorelineHigh
            : SportFamily.ScorelineLow;
      case Sport.Mma:
      case Sport.Boxing:
         return period === 0 ? SportFamily.Combat : SportFamily.Generic;
      default:
         return SportFamily.Generic;
   }
}

export function nettingKindAllowedForFamily(kind: NettingKind, family: SportFamily): boolean {
   if (kind === NettingKind.FixedScorelineGrid) {
      return family === SportFamily.ScorelineLow;
   }
   if (kind === NettingKind.Dynamic2DStaircase || kind === NettingKind.Separate1DStaircases) {
      return family === SportFamily.ScorelineLow || family === SportFamily.ScorelineHigh;
   }
   if (kind === NettingKind.FightGrid) {
      return family === SportFamily.Combat;
   }
   return false;
}

export function fightGridCellCount(sport: Sport): number {
   if (sport === Sport.Mma) return MMA_FIGHT_GRID_CELLS;
   if (sport === Sport.Boxing) return BOXING_FIGHT_GRID_CELLS;
   return 0;
}

export function packFightOutcome(outcome: FightOutcome): { homeScore: number; awayScore: number } {
   return {
      homeScore: (outcome.winner & 0xff) | ((outcome.method & 0xff) << 8),
      awayScore: (outcome.round & 0xff) | ((outcome.half & 0xff) << 8),
   };
}

export function unpackFightOutcome(
   sport: Sport,
   homeScore: number,
   awayScore: number,
): FightOutcome {
   const winner = homeScore & 0xff;
   const method = (homeScore >> 8) & 0xff;
   const round = awayScore & 0xff;
   const half = (awayScore >> 8) & 0xff;
   if (winner > FIGHT_WINNER_DRAW || method > FIGHT_METHOD_DQ_TECH || round === 0 || half > 1) {
      throw new RangeError('invalid fight outcome fields');
   }
   if (
      winner === FIGHT_WINNER_DRAW &&
      method !== FIGHT_METHOD_DECISION &&
      method !== FIGHT_METHOD_DQ_TECH
   ) {
      throw new RangeError('draw requires decision or dq/tech method');
   }
   if (method === FIGHT_METHOD_DECISION && half !== 0) {
      throw new RangeError('decision requires half === 0');
   }
   if (sport === Sport.Boxing && method === FIGHT_METHOD_SUB) {
      throw new RangeError('submission invalid for boxing');
   }
   return { winner, method, round, half };
}

/**
 * True when `(sport, period, player, mkt)` grades deterministically from `EventResultPda`.
 * Soccer `mkt === 0` (To Qualify) and `SportFamily.Generic` route to `MarketResultPda`.
 */
export function marketUsesEventResultParts(
   sport: Sport,
   player: bigint,
   mkt: number,
   period = 0,
): boolean {
   if (player !== 0n) {
      return false;
   }
   const family = sportFamily(sport, period);
   if (family === SportFamily.Generic) {
      return false;
   }
   if (family === SportFamily.Combat) {
      return (
         mkt === 0 ||
         mkt === 1 ||
         mkt === 5 ||
         (mkt >= 600 && mkt <= 604) ||
         (mkt >= 1000 && mkt <= 1999)
      );
   }
   if (mkt === 0) {
      return sport !== Sport.Soccer;
   }
   if (mkt === 1 || mkt === 4 || mkt === 5 || mkt === 6) {
      return true;
   }
   if (mkt >= 51 && mkt <= 499) {
      return true;
   }
   if (mkt >= 1000 && mkt <= 5999) {
      return true;
   }
   if (mkt >= 10000 && mkt <= 10909) {
      return (mkt - 10000) % 100 <= 9;
   }
   return false;
}

export function marketUsesEventResult(marketId: MarketId): boolean {
   return marketUsesEventResultParts(
      marketId.eventId.sport,
      marketId.player,
      marketId.mkt,
      marketId.period,
   );
}
