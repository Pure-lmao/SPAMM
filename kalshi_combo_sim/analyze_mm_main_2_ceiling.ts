import { readFileSync } from "node:fs";

const USDC_SCALE = 1_000_000;

type Cond = {
   ladIdx: number;
   kind: number; // 0=ML(0/1), 1=DC(5), 2=GE
   param: number;
   side: number;
};

type Row = {
   stake: number;
   res: number;
   gross: number;
   conds: Cond[];
   numEvents: number;
};

function condOk(val: number, c: Cond): boolean {
   if (c.kind === 0) return val === c.side;
   if (c.kind === 1) return val !== c.side;
   return c.side === 0 ? val > c.param : val < c.param;
}

function analyzeTick(label: string, lines: string[], tickMs: number, spammUsd: number): void {
   const agg = new Map<string, { stake: number; res: number; legsStr: string }>();
   let totalStake = 0;
   let totalRes = 0;

   for (const line of lines) {
      if (!line) continue;
      const p = line.split("\t");
      const cMs = Number(p[0]);
      const sMs = Number(p[1]);
      if (!(cMs <= tickMs && tickMs < sMs)) continue;
      const stake = Number(p[4]);
      const res = Number(p[5]);
      const legsStr = p[6]!;
      totalStake += stake;
      totalRes += res;
      const prev = agg.get(legsStr);
      if (prev) {
         prev.stake += stake;
         prev.res += res;
      } else {
         agg.set(legsStr, { stake, res, legsStr });
      }
   }

   const ladIdMap = new Map<string, number>();
   const ladValSets: Set<number>[] = [];
   const rows: Row[] = [];
   let sgpRes = 0;
   let multiEvRes = 0;
   const evHist = new Map<number, number>();

   function getLad(key: string): number {
      let id = ladIdMap.get(key);
      if (id === undefined) {
         id = ladValSets.length;
         ladIdMap.set(key, id);
         ladValSets.push(new Set<number>());
      }
      return id;
   }

   for (const { stake, res, legsStr } of agg.values()) {
      const evs = new Set<string>();
      const conds: Cond[] = [];
      for (const tok of legsStr.split(";")) {
         const f = tok.split(",");
         const sp = Number(f[0]);
         const lg = Number(f[1]);
         const ev = Number(f[2]);
         const pl = Number(f[3]);
         const mkt = Number(f[4]);
         const per = Number(f[5]);
         const side = Number(f[6]);
         evs.add(`${sp}:${lg}:${ev}`);

         if (pl === 0 && (mkt === 0 || mkt === 1 || mkt === 5)) {
            const id = getLad(`ML:${sp}:${lg}:${ev}:${per}`);
            ladValSets[id]!.add(0);
            ladValSets[id]!.add(1);
            if (mkt === 1 || mkt === 5) ladValSets[id]!.add(2);
            conds.push({ ladIdx: id, kind: mkt === 5 ? 1 : 0, param: mkt, side });
         } else if (pl === 0 && mkt >= 1000 && mkt <= 1999) {
            const id = getLad(`TOT:${sp}:${lg}:${ev}:${per}`);
            const line = mkt - 1000;
            ladValSets[id]!.add(line - 1);
            ladValSets[id]!.add(line + 1);
            conds.push({ ladIdx: id, kind: 2, param: line, side });
         } else if (pl === 0 && mkt >= 100 && mkt <= 299) {
            const id = getLad(`SPR:${sp}:${lg}:${ev}:${per}`);
            const thresh = 200 - mkt;
            ladValSets[id]!.add(thresh - 1);
            ladValSets[id]!.add(thresh + 1);
            conds.push({ ladIdx: id, kind: 2, param: thresh, side });
         } else {
            const pbase = Math.floor(mkt / 2000) * 2000;
            const id = getLad(`PROP:${sp}:${lg}:${ev}:${pl}:${pbase}:${per}`);
            const line = mkt - pbase;
            ladValSets[id]!.add(line - 1);
            ladValSets[id]!.add(line + 1);
            conds.push({ ladIdx: id, kind: 2, param: line, side });
         }
      }
      if (evs.size === 1) sgpRes += res;
      else multiEvRes += res;
      evHist.set(evs.size, (evHist.get(evs.size) ?? 0) + 1);
      rows.push({ stake, res, gross: stake + res, conds, numEvents: evs.size });
   }

   const nLads = ladValSets.length;
   const ladVals: number[][] = ladValSets.map((s) => [...s].sort((a, b) => a - b));
   const ladToRows: number[][] = Array.from({ length: nLads }, () => []);
   for (let i = 0; i < rows.length; i++) {
      const seen = new Set<number>();
      for (const c of rows[i]!.conds) {
         if (!seen.has(c.ladIdx)) {
            seen.add(c.ladIdx);
            ladToRows[c.ladIdx]!.push(i);
         }
      }
   }

   // Deterministic LCG PRNG
   let seed = 42;
   function rand(): number {
      seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0;
      return seed / 4294967296;
   }

   const order = Array.from({ length: nLads }, (_, i) => i);
   const state = new Int32Array(nLads);
   const rowOk = new Uint8Array(rows.length);
   let bestGross = 0;

   for (let restart = 0; restart < 40; restart++) {
      for (let k = 0; k < nLads; k++) {
         const vs = ladVals[k]!;
         state[k] = vs[Math.floor(rand() * vs.length)]!;
      }
      let curGross = 0;
      for (let i = 0; i < rows.length; i++) {
         let ok = true;
         for (const c of rows[i]!.conds) {
            if (!condOk(state[c.ladIdx]!, c)) {
               ok = false;
               break;
            }
         }
         rowOk[i] = ok ? 1 : 0;
         if (ok) curGross += rows[i]!.gross;
      }

      for (let pass = 0; pass < 8; pass++) {
         let improved = false;
         for (let i = nLads - 1; i > 0; i--) {
            const j = Math.floor(rand() * (i + 1));
            const tmp = order[i]!;
            order[i] = order[j]!;
            order[j] = tmp;
         }
         for (let oi = 0; oi < nLads; oi++) {
            const k = order[oi]!;
            const vs = ladVals[k]!;
            if (vs.length <= 1) continue;
            const affected = ladToRows[k]!;
            let baseC = 0;
            for (const ri of affected) {
               if (rowOk[ri]) baseC += rows[ri]!.gross;
            }
            const origV = state[k]!;
            let bestV = origV;
            let bestC = baseC;
            for (const v of vs) {
               if (v === origV) continue;
               state[k] = v;
               let cSum = 0;
               for (const ri of affected) {
                  let ok = true;
                  for (const c of rows[ri]!.conds) {
                     if (!condOk(state[c.ladIdx]!, c)) {
                        ok = false;
                        break;
                     }
                  }
                  if (ok) cSum += rows[ri]!.gross;
               }
               if (cSum > bestC) {
                  bestC = cSum;
                  bestV = v;
               }
            }
            state[k] = bestV;
            if (bestC > baseC) {
               curGross += bestC - baseC;
               improved = true;
               for (const ri of affected) {
                  let ok = true;
                  for (const c of rows[ri]!.conds) {
                     if (!condOk(state[c.ladIdx]!, c)) {
                        ok = false;
                        break;
                     }
                  }
                  rowOk[ri] = ok ? 1 : 0;
               }
            }
         }
         if (!improved) break;
      }
      if (curGross > bestGross) bestGross = curGross;
   }

   const naiveUsd = totalRes / USDC_SCALE;
   const minMmUsd = Math.max(0, bestGross - totalStake) / USDC_SCALE;
   const maxSavPct = ((naiveUsd - minMmUsd) / naiveUsd) * 100;
   const spammSavPct = ((naiveUsd - spammUsd) / naiveUsd) * 100;
   const capturePct = (spammSavPct / maxSavPct) * 100;

   console.log(`\n=== ${label} ===`);
   console.log(`Rows: ${rows.length} | Ladders: ${nLads} | Naive: $${Math.round(naiveUsd).toLocaleString()} | Stake: $${Math.round(totalStake / USDC_SCALE).toLocaleString()}`);
   console.log(`SGP liability: $${Math.round(sgpRes / USDC_SCALE).toLocaleString()} (${((sgpRes / totalRes) * 100).toFixed(1)}%) | Multi-event parlay liability: $${Math.round(multiEvRes / USDC_SCALE).toLocaleString()} (${((multiEvRes / totalRes) * 100).toFixed(1)}%)`);
   const histStr = [...evHist.entries()].sort((a, b) => a[0] - b[0]).slice(0, 8).map(([k, v]) => `${k}ev:${v}`).join(" ");
   console.log(`Events per combo: ${histStr}`);
   console.log(`Worst-case realized outcome (provable lower bound on min MM collateral): $${Math.round(minMmUsd).toLocaleString()}`);
   console.log(`THEORETICAL MAX SAVINGS <= ${maxSavPct.toFixed(2)}% | SPAMM ACTUAL: ${spammSavPct.toFixed(2)}% (captures ${capturePct.toFixed(1)}% of theoretical max)`);
   console.log(`Gap to theoretical ceiling: $${Math.round(spammUsd - minMmUsd).toLocaleString()} (${(maxSavPct - spammSavPct).toFixed(2)} pct pts)`);
}

const args = process.argv.slice(2);
if (args.length >= 4) {
   const [path, tickStr, spammStr, label] = args;
   const lines = readFileSync(path!, "utf8").split(/\r?\n/);
   analyzeTick(label!, lines, Number(tickStr!), Number(spammStr!));
} else {
   const lines = readFileSync("kalshi_combo_sim/data/rolling_mm_main_2.tsv", "utf8").split(/\r?\n/);
   analyzeTick("Fri Dec 19 Peak (4,352 rows)", lines, 1766116800000, 1101476.12);
   analyzeTick("Sun Dec 21 Peak (20,455 rows)", lines, 1766350800000, 5360469.91);
}
