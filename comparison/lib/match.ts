const TEAM_STOP_WORDS = /\b(fc|cf|sc|ac|afc|bc|club|de|la|the|city|united|utd)\b/g;

export function normalizeTeamName(name: string): string {
   return name
      .normalize("NFD")
      .replace(/[\u0300-\u036f]/g, "")
      .toLowerCase()
      .replace(TEAM_STOP_WORDS, " ")
      .replace(/[^a-z0-9]+/g, " ")
      .trim();
}

export function compactTeamName(name: string): string {
   return normalizeTeamName(name).replace(/\s+/g, "");
}

export function teamMatchScore(candidate: string, target: string): number {
   const a = compactTeamName(candidate);
   const b = compactTeamName(target);
   if (!a || !b) {
      return 0;
   }
   if (a === b) {
      return 4;
   }
   if (a.includes(b) || b.includes(a)) {
      return 3;
   }
   const aWords = normalizeTeamName(candidate).split(" ").filter((w) => w.length >= 3);
   const bWords = normalizeTeamName(target).split(" ").filter((w) => w.length >= 3);
   if (aWords.length > 0 && bWords.length > 0) {
      const overlap = aWords.filter((w) => bWords.some((bw) => bw === w || bw.includes(w) || w.includes(bw)));
      if (overlap.length > 0) {
         return 2;
      }
   }
   return 0;
}

export function titleMatchesBothTeams(title: string, teamA: string, teamB: string): boolean {
   const hay = compactTeamName(title);
   const a = compactTeamName(teamA);
   const b = compactTeamName(teamB);
   if (!hay || !a || !b) {
      return false;
   }
   const hasA = hay.includes(a) || teamMatchScore(title, teamA) >= 2;
   const hasB = hay.includes(b) || teamMatchScore(title, teamB) >= 2;
   return hasA && hasB;
}

/**
 * Score how close an event timestamp (ms) is to "today / next 24-36h".
 * Strongly prefers upcoming events within -6h .. +36h of now (covers timezone skew).
 */
export function proximityScoreMs(eventTimeMs: number | null, nowMs: number = Date.now()): number {
   if (eventTimeMs === null || !Number.isFinite(eventTimeMs)) {
      return 0;
   }
   const diffHours = (eventTimeMs - nowMs) / 3_600_000;
   if (diffHours >= -6 && diffHours <= 36) {
      return 100 - Math.abs(diffHours);
   }
   if (diffHours > 36 && diffHours <= 168) {
      return 40 - diffHours * 0.2;
   }
   if (diffHours < -6) {
      return -100;
   }
   return 5;
}

export function orderPairByTeams<T extends { label: string }>(
   first: T,
   second: T,
   teamA: string | null,
   teamB: string | null,
): [T, T] {
   if (!teamA && !teamB) {
      return [first, second];
   }
   const direct =
      (teamA ? teamMatchScore(first.label, teamA) : 0) +
      (teamB ? teamMatchScore(second.label, teamB) : 0);
   const swapped =
      (teamA ? teamMatchScore(second.label, teamA) : 0) +
      (teamB ? teamMatchScore(first.label, teamB) : 0);
   return swapped > direct ? [second, first] : [first, second];
}
