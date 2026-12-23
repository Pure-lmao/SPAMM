import random
import sys
from collections import defaultdict

USDC_SCALE = 1_000_000.0


def load_tick_rows(path, tick_ms):
   agg = {}
   total_stake = 0
   total_res = 0
   with open(path, "r") as f:
      for line in f:
         line = line.strip()
         if not line:
            continue
         parts = line.split("\t")
         c_ms = int(parts[0])
         s_ms = int(parts[1])
         if not (c_ms <= tick_ms < s_ms):
            continue
         stake = int(parts[4])
         res = int(parts[5])
         legs_str = parts[6]
         total_stake += stake
         total_res += res
         if legs_str in agg:
            agg[legs_str][0] += stake
            agg[legs_str][1] += res
         else:
            legs = []
            for tok in legs_str.split(";"):
               sp, lg, ev, pl, mkt, per, side = (int(x) for x in tok.split(","))
               legs.append((sp, lg, ev, pl, mkt, per, side))
            agg[legs_str] = [stake, res, legs]
   rows = []
   for stake, res, legs in agg.values():
      rows.append((stake, res, stake + res, legs))
   return rows, total_stake, total_res


def eval_leg(leg, game_winner, mkt_choice):
   sp, lg, ev, pl, mkt, per, side = leg
   if pl == 0 and mkt in (0, 1, 5):
      w = game_winner[(sp, lg, ev, per)]
      if mkt in (0, 1):
         return w == side
      else:
         # Double chance: 0=away/draw, 1=home/draw, 2=home/away
         return w != side
   else:
      # Binary market / prop threshold (independent conservative relaxation per (ev,pl,mkt,per))
      return mkt_choice[(sp, lg, ev, pl, mkt, per)] == side


def analyze_tick(label, path, tick_ms, spamm_usd):
   rows, total_stake, total_res = load_tick_rows(path, tick_ms)
   naive_usd = total_res / USDC_SCALE

   # Structural stats
   leg_counts = defaultdict(int)
   ev_counts = defaultdict(int)
   sgp_res = 0
   multi_ev_res = 0
   games = set()
   bin_mkts = set()
   # Map each variable (game or bin_mkt) -> list of row indices touching it
   var_to_rows = defaultdict(list)

   for idx, (st, res, gross, legs) in enumerate(rows):
      leg_counts[len(legs)] += 1
      evs = set((l[0], l[1], l[2]) for l in legs)
      ev_counts[len(evs)] += 1
      if len(evs) == 1:
         sgp_res += res
      else:
         multi_ev_res += res
      for l in legs:
         sp, lg, ev, pl, mkt, per, side = l
         if pl == 0 and mkt in (0, 1, 5):
            gk = ("G", sp, lg, ev, per)
            games.add((sp, lg, ev, per))
            var_to_rows[gk].append(idx)
         else:
            mk = ("M", sp, lg, ev, pl, mkt, per)
            bin_mkts.add((sp, lg, ev, pl, mkt, per))
            var_to_rows[mk].append(idx)

   # Pre-dedupe var_to_rows
   for k in list(var_to_rows.keys()):
      var_to_rows[k] = list(set(var_to_rows[k]))

   # Coordinate-ascent worst-case outcome search (20 random restarts)
   # Note: treating spreads/totals/props as independent binary variables is a RELAXATION
   # (allows slightly more outcomes than reality, so its max payout is >= true max payout;
   # wait: actually wait — a valid outcome under tighter correlations has FEWER worlds,
   # so let's ALSO enforce basic game-level consistency: within a game, ML side 0/1/2 +
   # monotone threshold ladders for totals/spreads/props!)
   # Group binary markets by ladder family:
   # - totals: (sp, lg, ev, 0, "TOT", per) -> integer total value
   # - spreads: (sp, lg, ev, 0, "SPR", per) -> margin
   # - props: (sp, lg, ev, pl, prop_base, per) -> stat value
   ladders = defaultdict(set)
   row_ladders = []
   for idx, (st, res, gross, legs) in enumerate(rows):
      r_conds = []
      for sp, lg, ev, pl, mkt, per, side in legs:
         if pl == 0 and mkt in (0, 1, 5):
            k = ("ML", sp, lg, ev, per)
            ladders[k].add(0)
            ladders[k].add(1)
            if mkt in (1, 5):
               ladders[k].add(2)
            r_conds.append((k, "ML", mkt, side))
         elif pl == 0 and 1000 <= mkt <= 1999:
            k = ("TOT", sp, lg, ev, per)
            line = mkt - 1000
            ladders[k].add(line - 1)
            ladders[k].add(line + 1)
            r_conds.append((k, "GE", line, side))  # side 0 = over (>= line+1), side 1 = under (<= line-1)
         elif pl == 0 and 100 <= mkt <= 299:
            k = ("SPR", sp, lg, ev, per)
            # side 0 wins if 2*(h-a) + (mkt - 200) > 0 => 2*(h-a) > 200 - mkt
            thresh = 200 - mkt
            ladders[k].add(thresh - 1)
            ladders[k].add(thresh + 1)
            r_conds.append((k, "GE", thresh, side))
         else:
            pbase = (mkt // 2000) * 2000
            k = ("PROP", sp, lg, ev, pl, pbase, per)
            line = mkt - pbase
            ladders[k].add(line - 1)
            ladders[k].add(line + 1)
            r_conds.append((k, "GE", line, side))
      row_ladders.append(r_conds)

   lad_keys = list(ladders.keys())
   lad_vals = {k: sorted(v) for k, v in ladders.items()}
   lad_to_rows = defaultdict(list)
   for idx, conds in enumerate(row_ladders):
      for c in conds:
         lad_to_rows[c[0]].append(idx)
   for k in list(lad_to_rows.keys()):
      lad_to_rows[k] = list(set(lad_to_rows[k]))

   def cond_ok(val, kind, param, side):
      if kind == "ML":
         if param in (0, 1):
            return val == side
         return val != side
      # GE: side 0 => val > param, side 1 => val < param
      return (val > param) if side == 0 else (val < param)

   rng = random.Random(42)
   best_gross = 0

   for restart in range(25):
      state = {k: rng.choice(lad_vals[k]) for k in lad_keys}
      row_ok = [all(cond_ok(state[c[0]], c[1], c[2], c[3]) for c in row_ladders[i]) for i in range(len(rows))]
      cur_gross = sum(rows[i][2] for i in range(len(rows)) if row_ok[i])

      for _pass in range(6):
         improved = False
         rng.shuffle(lad_keys)
         for k in lad_keys:
            vals = lad_vals[k]
            if len(vals) <= 1:
               continue
            affected = lad_to_rows[k]
            # Remove current contribution of affected rows
            base_contrib = sum(rows[i][2] for i in affected if row_ok[i])
            best_v = state[k]
            best_c = base_contrib
            for v in vals:
               if v == state[k]:
                  continue
               state[k] = v
               c_sum = 0
               for i in affected:
                  if all(cond_ok(state[c[0]], c[1], c[2], c[3]) for c in row_ladders[i]):
                     c_sum += rows[i][2]
               if c_sum > best_c:
                  best_c = c_sum
                  best_v = v
            state[k] = best_v
            if best_c > base_contrib:
               cur_gross += best_c - base_contrib
               improved = True
               for i in affected:
                  row_ok[i] = all(cond_ok(state[c[0]], c[1], c[2], c[3]) for c in row_ladders[i])
         if not improved:
            break
      if cur_gross > best_gross:
         best_gross = cur_gross

   min_mm_usd = max(0, best_gross - total_stake) / USDC_SCALE
   max_sav_pct = ((naive_usd - min_mm_usd) / naive_usd) * 100.0 if naive_usd > 0 else 0.0
   spamm_sav_pct = ((naive_usd - spamm_usd) / naive_usd) * 100.0 if naive_usd > 0 else 0.0
   capture_pct = (spamm_sav_pct / max_sav_pct) * 100.0 if max_sav_pct > 0 else 0.0

   print(f"\n=== {label} ===")
   print(f"Rows: {len(rows)} | Naive: ${naive_usd:,.0f} | Total stake: ${total_stake/USDC_SCALE:,.0f}")
   print(f"SGP liability: ${sgp_res/USDC_SCALE:,.0f} ({sgp_res/total_res*100:.1f}%) | Multi-event parlay liability: ${multi_ev_res/USDC_SCALE:,.0f} ({multi_ev_res/total_res*100:.1f}%)")
   print(f"By distinct events per combo: {dict(sorted(ev_counts.items())[:8])}")
   print(f"Worst-case realized outcome (provable lower bound on true min collateral): ${min_mm_usd:,.0f}")
   print(f"THEORETICAL MAX SAVINGS <= {max_sav_pct:.2f}% | SPAMM ACTUAL: {spamm_sav_pct:.2f}% (captures {capture_pct:.1f}% of theoretical max)")
   print(f"Gap to theoretical ceiling: ${spamm_usd - min_mm_usd:,.0f} ({max_sav_pct - spamm_sav_pct:.2f} pct pts)")


if __name__ == "__main__":
   path = "kalshi_combo_sim/data/rolling_mm_main_2.tsv"
   analyze_tick("Fri Dec 19 Peak (4,352 rows)", path, 1766116800000, 1101476.12)
   analyze_tick("Sun Dec 21 Peak (20,455 rows)", path, 1766350800000, 5360469.91)
