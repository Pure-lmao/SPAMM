/-!
# SPAMM Grading & Liability Netting — Formal Solvency Model (Lean 4)

Standalone (zero external dependencies, zero `sorry`) machine-checked proofs of the core solvency
theorems for SPAMM's Mode 0 (per-event scoreline grids & dynamic staircases) and Mode 1
(whole-portfolio streaming DFS proofs). Every amount is a **total payout** (`stake + profit`): user
stakes are pooled in the MM liability ATA at fill, and every reserve, cell and settle is measured in
the same unit.

1. **Mode 0 Fixed Scoreline Grid & Exact 83-Cell Evaluator Invariance**
   - Total coverage of the 83-cell `FixedScorelineGrid` (`fixedGridCell_lt_83`)
   - Exact cell-representative invariance (`fixedGridRep_invariant`) across all 14 eligible market
     families (`evaluate_score_market` evaluates identically on `(h, a)` and `fixedGridRep`)
   - Soundness of `isImpossible2DBox` (never discards any reachable `(h, a)` scoreline)
   - Lossless 1D & 2D dynamic cutpoint insertion (`dynCutSplit_preserves_val`,
     `dyn2dInsertMargin_preserves_val`, `dyn2dInsertTotal_preserves_val`)
   - Effective peak `max(grid_peak, event_cancelled_payout) + unnetted` bounds the actual payout
2. **Mode 1 `LeafEventStaircase`, Cutpoint Band-Invariance & 1D Margin/Total Implications**
   - Exact band-crossing lemma (`band_same_side_of_cut`) & band-representative invariance
     (`staircaseBand_invariant`) across all 8 staircase market families (ML, 1X2, DC, OU x.25,
     AH x.5, AH x.25, OU x.5, FT+OU)
   - Both Mode 0 (`t * (|M|+1) + m`) and Mode 1 (`m * (|T|+1) + t`) cell index bounds
   - Concrete soundness of `targetMarginBounds` / `legLosesOnMarginBounds` and
     `targetTotalBounds` / `legLosesOnTotalBounds` against `evalScoreMarket`
3. **Mode 1 `full_mask` + `mod_mask` + `stake_only_mask` DFS, Island & Fractional Cover Soundness**
   - Concrete `SplitMarket` child-transition theorem (`splitSingleLosingMode_sound`) discharging
     `hcover` for non-rollbackable losers (`.dead`) and rollbackable live losers (`.stakeOnly`)
   - Structural induction over arbitrary `SplitMarket` / `LeafSum` / leaf-oracle trees
   - Subadditivity over any integral or fractional (`FRAC_WEIGHT_DENOM = 10_000` bps, ceiling-scaled
     via `scale_book_row_ceil`) island cover of the active book (`island_cover_sound`,
     `scaleCeil_sum_ge`, `fractional_cover_sound`)
4. **Async Catch-Up Soundness**
   - `(c_snap + added_since) - paid_since >= remaining_worst_case` under arbitrary mid-proof fills & settles
5. **Settlement-Order Solvency with Stake Pooling & Option 2 Late Rollbacks**
   - Invariant `remainingOwed <= openTotalPayout ∧ remainingOwed <= encumbrance ∧ encumbrance <= balance`
     preserved across arbitrary sequences of pooled fills, withdrawals, proof finalizations, settles
     in any order, empty-book resets, and buffer-gated late rollbacks (including the on-chain
     `min(open_total_payout, encumbrance + bump)` cap).
-/

namespace SpammSolvency

-- ============================================================================
-- 0. Score Market Outcomes & Exact Evaluators (`account_result.rs`)
-- ============================================================================

/-- Exact graded outcome of a single market leg (`BetResult`). -/
inductive BetOutcome where
   | won
   | lost
   | push
   | halfWon
   | halfLost
   deriving DecidableEq, Repr

/-- Exact model of `account_result::eval_half_diff`. -/
def evalHalfDiff (diffH : Int) (side : Nat) : BetOutcome :=
   if diffH > 0 then
      if side = 0 then .won else .lost
   else if diffH = 0 then
      .push
   else if side = 0 then
      .lost
   else
      .won

/-- Exact model of `account_result::eval_quarter_diff`. -/
def evalQuarterDiff (diffQ : Int) (side : Nat) : BetOutcome :=
   if diffQ >= 2 then
      if side = 0 then .won else .lost
   else if diffQ = 1 then
      if side = 0 then .halfWon else .halfLost
   else if diffQ = 0 then
      .push
   else if diffQ = -1 then
      if side = 0 then .halfLost else .halfWon
   else if side = 0 then
      .lost
   else
      .won

private theorem evalHalfDiff_eq_of_iff (a b : Int) (side : Nat)
   (hpos : a > 0 ↔ b > 0) (hzero : a = 0 ↔ b = 0) :
   evalHalfDiff a side = evalHalfDiff b side := by
   unfold evalHalfDiff
   by_cases ha : a > 0
   · simp only [ha, hpos.mp ha, ↓reduceIte]
   · have hb : ¬ (b > 0) := fun h => ha (hpos.mpr h)
     by_cases haz : a = 0
     · simp only [haz, hzero.mp haz, ↓reduceIte]
     · have hbz : b ≠ 0 := fun h => haz (hzero.mpr h)
       simp only [ha, hb, haz, hbz, ↓reduceIte]

private theorem evalQuarterDiff_eq_of_iff (a b : Int) (side : Nat)
   (hge2 : a >= 2 ↔ b >= 2) (h1 : a = 1 ↔ b = 1)
   (h0 : a = 0 ↔ b = 0) (hm1 : a = -1 ↔ b = -1) :
   evalQuarterDiff a side = evalQuarterDiff b side := by
   unfold evalQuarterDiff
   by_cases c2 : a >= 2
   · simp only [c2, hge2.mp c2, ↓reduceIte]
   · have c2' : ¬ (b >= 2) := fun h => c2 (hge2.mpr h)
     by_cases c1 : a = 1
     · simp only [c1, h1.mp c1, ↓reduceIte]
     · have c1' : b ≠ 1 := fun h => c1 (h1.mpr h)
       by_cases c0 : a = 0
       · simp only [c0, h0.mp c0, ↓reduceIte]
       · have c0' : b ≠ 0 := fun h => c0 (h0.mpr h)
         by_cases cm1 : a = -1
         · simp only [cm1, hm1.mp cm1, ↓reduceIte]
         · have cm1' : b ≠ -1 := fun h => cm1 (hm1.mpr h)
           simp only [c2, c2', c1, c1', c0, c0', cm1, cm1', ↓reduceIte]

private theorem ediv2_spec (x : Int) : 2 * Int.ediv x 2 + Int.emod x 2 = x ∧ 0 <= Int.emod x 2 ∧ Int.emod x 2 < 2 := by
   refine ⟨?_, Int.emod_nonneg x (by decide), Int.emod_lt_of_pos x (by decide)⟩
   have h := Int.emod_add_mul_ediv x 2
   change Int.emod x 2 + 2 * Int.ediv x 2 = x at h
   omega

private theorem ediv4_spec (x : Int) : 4 * Int.ediv x 4 + Int.emod x 4 = x ∧ 0 <= Int.emod x 4 ∧ Int.emod x 4 < 4 := by
   refine ⟨?_, Int.emod_nonneg x (by decide), Int.emod_lt_of_pos x (by decide)⟩
   have h := Int.emod_add_mul_ediv x 4
   change Int.emod x 4 + 4 * Int.ediv x 4 = x at h
   omega

private theorem evalHalfDiff_zero_iff (d1 d2 : Int) (h : evalHalfDiff d1 0 = evalHalfDiff d2 0) :
   (d1 = 0 ↔ d2 = 0) ∧ (d1 > 0 ↔ d2 > 0) := by
   unfold evalHalfDiff at h
   by_cases p1 : d1 > 0 <;> by_cases p2 : d2 > 0
   · exact ⟨by omega, ⟨fun _ => p2, fun _ => p1⟩⟩
   · by_cases z2 : d2 = 0 <;> simp only [p1, p2, z2, ↓reduceIte] at h <;> cases h
   · by_cases z1 : d1 = 0 <;> simp only [p1, p2, z1, ↓reduceIte] at h <;> cases h
   · by_cases z1 : d1 = 0 <;> by_cases z2 : d2 = 0
     · exact ⟨⟨fun _ => z2, fun _ => z1⟩, by omega⟩
     · simp only [p2, z1, z2, ↓reduceIte] at h; cases h
     · simp only [p1, z1, z2, ↓reduceIte] at h; cases h
     · exact ⟨⟨fun h1 => absurd h1 z1, fun h2 => absurd h2 z2⟩, by omega⟩

private theorem evalHalfDiff_pos (d : Int) (side : Nat) (h : d > 0) :
   evalHalfDiff d side = if side = 0 then .won else .lost := by
   unfold evalHalfDiff; simp only [h, ↓reduceIte]

private theorem evalHalfDiff_neg (d : Int) (side : Nat) (h : d < 0) :
   evalHalfDiff d side = if side = 0 then .lost else .won := by
   unfold evalHalfDiff
   simp only [show ¬ (d > 0) by omega, show ¬ (d = 0) by omega, ↓reduceIte]

private theorem evalQuarterDiff_ge2 (d : Int) (side : Nat) (h : d >= 2) :
   evalQuarterDiff d side = if side = 0 then .won else .lost := by
   unfold evalQuarterDiff; simp only [h, ↓reduceIte]

private theorem evalQuarterDiff_le_neg2 (d : Int) (side : Nat) (h : d <= -2) :
   evalQuarterDiff d side = if side = 0 then .lost else .won := by
   unfold evalQuarterDiff
   simp only [show ¬ (d >= 2) by omega, show ¬ (d = 1) by omega,
      show ¬ (d = 0) by omega, show ¬ (d = -1) by omega, ↓reduceIte]

private theorem ite_prop_congr {α : Type} {p q : Prop} [Decidable p] [Decidable q]
   (h : p ↔ q) (a b : α) :
   (if p then a else b) = (if q then a else b) := by
   by_cases hp : p
   · simp only [hp, h.mp hp, ↓reduceIte]
   · simp only [hp, show ¬ q from fun hq => hp (h.mpr hq), ↓reduceIte]

/-- Exact model of `account_result::evaluate_score_market` for all score-derived markets. -/
def evalScoreMarket (mkt side h a : Nat) : BetOutcome :=
   let hi : Int := h
   let ai : Int := a
   if mkt = 0 then
      if h = a then .push
      else if (h > a ∧ side = 0) ∨ (a > h ∧ side = 1) then .won
      else .lost
   else if mkt = 1 then
      let winner : Nat := if h > a then 0 else if a > h then 1 else 2
      if side = winner then .won else .lost
   else if mkt = 4 then
      let winner : Nat := if h >= 1 ∧ a >= 1 then 0 else 1
      if side = winner then .won else .lost
   else if mkt = 5 then
      let won : Prop :=
         if side = 0 then a >= h
         else if side = 1 then h >= a
         else h ≠ a
      if won then .won else .lost
   else if mkt = 6 then
      let resIdx : Nat := if h > a then 0 else if a > h then 1 else 2
      let bttsOff : Nat := if h >= 1 ∧ a >= 1 then 0 else 3
      if side = resIdx + bttsOff then .won else .lost
   else if 51 <= mkt ∧ mkt <= 99 then
      evalQuarterDiff (4 * (hi + ai) - ((mkt : Int) - 50)) side
   else if 100 <= mkt ∧ mkt <= 299 then
      evalHalfDiff (2 * (hi - ai) + ((mkt : Int) - 200)) side
   else if 300 <= mkt ∧ mkt <= 499 then
      evalQuarterDiff (4 * (hi - ai) + ((mkt : Int) - 400)) side
   else if 1000 <= mkt ∧ mkt <= 1999 then
      evalHalfDiff (2 * (hi + ai) - ((mkt : Int) - 1000)) side
   else if 2000 <= mkt ∧ mkt <= 2999 then
      evalHalfDiff (2 * hi - ((mkt : Int) - 2000)) side
   else if 3000 <= mkt ∧ mkt <= 3999 then
      evalHalfDiff (2 * ai - ((mkt : Int) - 3000)) side
   else if 4000 <= mkt ∧ mkt <= 4999 then
      if (h >= 1 ∧ a >= 1) ↔ side < 2 then
         let diffH : Int := 2 * (hi + ai) - ((mkt : Int) - 4000)
         if diffH = 0 then .push
         else if (diffH > 0 ↔ side % 2 = 0) then .won
         else .lost
      else
         .lost
   else if 5000 <= mkt ∧ mkt <= 5999 then
      let actual1x2 : Nat := if h > a then 0 else if a > h then 1 else 2
      if actual1x2 ≠ side % 3 then
         .lost
      else
         let diffH : Int := 2 * (hi + ai) - ((mkt : Int) - 5000)
         if diffH = 0 then .push
         else if (diffH > 0 ↔ side < 3) then .won
         else .lost
   else if 10000 <= mkt ∧ mkt <= 10909 then
      let n : Nat := mkt - 10000
      if h = n / 100 ∧ a = n % 100 then .won else .lost
   else
      .lost

/-- Exact model of `netting_grids::evaluate_margin_total_market`. -/
def evalMarginTotalMarket (mkt side : Nat) (m t : Int) : BetOutcome :=
   if mkt = 0 then
      if m = 0 then .push
      else if (m > 0 ∧ side = 0) ∨ (m < 0 ∧ side = 1) then .won
      else .lost
   else if mkt = 1 then
      let winner : Nat := if m > 0 then 0 else if m < 0 then 1 else 2
      if side = winner then .won else .lost
   else if mkt = 5 then
      let won : Prop :=
         if side = 0 then m <= 0
         else if side = 1 then m >= 0
         else m ≠ 0
      if won then .won else .lost
   else if 51 <= mkt ∧ mkt <= 99 then
      evalQuarterDiff (4 * t - ((mkt : Int) - 50)) side
   else if 100 <= mkt ∧ mkt <= 299 then
      evalHalfDiff (2 * m + ((mkt : Int) - 200)) side
   else if 300 <= mkt ∧ mkt <= 499 then
      evalQuarterDiff (4 * m + ((mkt : Int) - 400)) side
   else if 1000 <= mkt ∧ mkt <= 1999 then
      evalHalfDiff (2 * t - ((mkt : Int) - 1000)) side
   else if 5000 <= mkt ∧ mkt <= 5999 then
      let actual1x2 : Nat := if m > 0 then 0 else if m < 0 then 1 else 2
      if actual1x2 ≠ side % 3 then
         .lost
      else
         let diffH : Int := 2 * t - ((mkt : Int) - 5000)
         if diffH = 0 then .push
         else if (diffH > 0 ↔ side < 3) then .won
         else .lost
   else
      .lost

private theorem evalScoreMarket_spread (mkt side h a : Nat) (hr : 100 <= mkt ∧ mkt <= 299) :
   evalScoreMarket mkt side h a = evalHalfDiff (2 * ((h : Int) - (a : Int)) + ((mkt : Int) - 200)) side := by
   unfold evalScoreMarket
   simp only [show mkt ≠ 0 by omega, show mkt ≠ 1 by omega, show mkt ≠ 4 by omega,
      show mkt ≠ 5 by omega, show mkt ≠ 6 by omega, show ¬ (51 <= mkt ∧ mkt <= 99) by omega,
      hr, and_self, ↓reduceIte]

private theorem evalScoreMarket_total (mkt side h a : Nat) (hr : 1000 <= mkt ∧ mkt <= 1999) :
   evalScoreMarket mkt side h a = evalHalfDiff (2 * ((h : Int) + (a : Int)) - ((mkt : Int) - 1000)) side := by
   unfold evalScoreMarket
   simp only [show mkt ≠ 0 by omega, show mkt ≠ 1 by omega, show mkt ≠ 4 by omega,
      show mkt ≠ 5 by omega, show mkt ≠ 6 by omega, show ¬ (51 <= mkt ∧ mkt <= 99) by omega,
      show ¬ (100 <= mkt ∧ mkt <= 299) by omega, show ¬ (300 <= mkt ∧ mkt <= 499) by omega,
      hr, and_self, ↓reduceIte]

private theorem score_1x2_eq_margin_1x2 (h a : Nat) :
   (if (h : Int) - (a : Int) > 0 then 0 else if (h : Int) - (a : Int) < 0 then 1 else 2) =
      (if h > a then 0 else if a > h then 1 else 2) := by
   by_cases hgt : h > a
   · simp only [hgt, show (h : Int) - (a : Int) > 0 by omega, ↓reduceIte]
   · by_cases hlt : a > h
     · simp only [hgt, hlt, show ¬ ((h : Int) - (a : Int) > 0) by omega,
          show (h : Int) - (a : Int) < 0 by omega, ↓reduceIte]
     · simp only [hgt, hlt, show ¬ ((h : Int) - (a : Int) > 0) by omega,
          show ¬ ((h : Int) - (a : Int) < 0) by omega, ↓reduceIte]

/-- Exact equivalence between `evalScoreMarket` and `evalMarginTotalMarket` on all staircase markets. -/
theorem evalMarginTotal_eq_evalScore (mkt side h a : Nat)
   (hmkt : mkt = 0 ∨ mkt = 1 ∨ mkt = 5 ∨ (51 <= mkt ∧ mkt <= 99) ∨
      (100 <= mkt ∧ mkt <= 299) ∨ (300 <= mkt ∧ mkt <= 499) ∨
      (1000 <= mkt ∧ mkt <= 1999) ∨ (5000 <= mkt ∧ mkt <= 5999)) :
   evalMarginTotalMarket mkt side ((h : Int) - (a : Int)) ((h : Int) + (a : Int)) =
      evalScoreMarket mkt side h a := by
   rcases hmkt with rfl | rfl | rfl | h51 | h100 | h300 | h1000 | h5000
   · unfold evalMarginTotalMarket evalScoreMarket
     simp only [↓reduceIte]
     by_cases heq : h = a
     · simp only [heq, show (a : Int) - (a : Int) = 0 by omega, ↓reduceIte]
     · simp only [heq, show ¬ ((h : Int) - (a : Int) = 0) by omega, ↓reduceIte]
       exact ite_prop_congr (by omega) _ _
   · unfold evalMarginTotalMarket evalScoreMarket
     simp only [show (1 : Nat) ≠ 0 by omega, ↓reduceIte, score_1x2_eq_margin_1x2]
   · unfold evalMarginTotalMarket evalScoreMarket
     simp only [show (5 : Nat) ≠ 0 by omega, show (5 : Nat) ≠ 1 by omega, show (5 : Nat) ≠ 4 by omega, ↓reduceIte]
     by_cases hs0 : side = 0
     · subst hs0; simp only [↓reduceIte]; exact ite_prop_congr (by omega) _ _
     · by_cases hs1 : side = 1
       · subst hs1; simp only [show (1 : Nat) ≠ 0 by omega, ↓reduceIte]; exact ite_prop_congr (by omega) _ _
       · simp only [hs0, hs1, ↓reduceIte]; exact ite_prop_congr (by omega) _ _
   · unfold evalMarginTotalMarket evalScoreMarket
     simp only [show mkt ≠ 0 by omega, show mkt ≠ 1 by omega, show mkt ≠ 4 by omega,
        show mkt ≠ 5 by omega, show mkt ≠ 6 by omega, h51, and_self, ↓reduceIte]
   · unfold evalMarginTotalMarket
     rw [evalScoreMarket_spread mkt side h a h100]
     simp only [show mkt ≠ 0 by omega, show mkt ≠ 1 by omega, show mkt ≠ 5 by omega,
        show ¬ (51 <= mkt ∧ mkt <= 99) by omega, h100, and_self, ↓reduceIte]
   · unfold evalMarginTotalMarket evalScoreMarket
     simp only [show mkt ≠ 0 by omega, show mkt ≠ 1 by omega, show mkt ≠ 4 by omega,
        show mkt ≠ 5 by omega, show mkt ≠ 6 by omega, show ¬ (51 <= mkt ∧ mkt <= 99) by omega,
        show ¬ (100 <= mkt ∧ mkt <= 299) by omega, h300, and_self, ↓reduceIte]
   · unfold evalMarginTotalMarket
     rw [evalScoreMarket_total mkt side h a h1000]
     simp only [show mkt ≠ 0 by omega, show mkt ≠ 1 by omega, show mkt ≠ 5 by omega,
        show ¬ (51 <= mkt ∧ mkt <= 99) by omega, show ¬ (100 <= mkt ∧ mkt <= 299) by omega,
        show ¬ (300 <= mkt ∧ mkt <= 499) by omega, h1000, and_self, ↓reduceIte]
   · unfold evalMarginTotalMarket evalScoreMarket
     simp only [show mkt ≠ 0 by omega, show mkt ≠ 1 by omega, show mkt ≠ 4 by omega,
        show mkt ≠ 5 by omega, show mkt ≠ 6 by omega, show ¬ (51 <= mkt ∧ mkt <= 99) by omega,
        show ¬ (100 <= mkt ∧ mkt <= 299) by omega, show ¬ (300 <= mkt ∧ mkt <= 499) by omega,
        show ¬ (1000 <= mkt ∧ mkt <= 1999) by omega, show ¬ (2000 <= mkt ∧ mkt <= 2999) by omega,
        show ¬ (3000 <= mkt ∧ mkt <= 3999) by omega, show ¬ (4000 <= mkt ∧ mkt <= 4999) by omega,
        h5000, and_self, ↓reduceIte, score_1x2_eq_margin_1x2]

-- ============================================================================
-- 1. Mode 0 Grid, Exact 83-Cell Rep Invariance & Dynamic Staircase Soundness
-- ============================================================================

/-- Canonical 83-cell scoreline map (`netting_grids::fixed_grid_cell_for_score`). -/
def fixedGridCell (h a : Nat) : Nat :=
   if h <= 7 ∧ a <= 7 then
      h * 8 + a
   else if h >= 8 ∧ a <= 4 then
      64 + a
   else if a >= 8 ∧ h <= 4 then
      69 + h
   else
      let margin : Int := (h : Int) - (a : Int)
      let clamped : Int :=
         if margin < -4 then -4
         else if margin > 4 then 4
         else margin
      74 + (clamped + 4).toNat

/-- Representative scoreline `(h', a')` for cell `idx` (`netting_grids::fixed_grid_rep_score`). -/
def fixedGridRep (idx : Nat) : Nat × Nat :=
   if idx < 64 then
      (idx / 8, idx % 8)
   else if idx < 69 then
      (8, idx - 64)
   else if idx < 74 then
      (idx - 69, 8)
   else
      let m : Int := ((idx : Int) - 74) - 4
      if m >= 0 then
         (8 + m.toNat, 8)
      else
         (8, 8 + (-m).toNat)

/-- Theorem 1a: Every non-negative scoreline `(h, a)` maps into a valid cell `< 83`. -/
theorem fixedGridCell_lt_83 (h a : Nat) : fixedGridCell h a < 83 := by
   unfold fixedGridCell
   split
   · omega
   · split
     · omega
     · split
       · omega
       · dsimp only
         split
         · omega
         · split <;> omega

/-- Master geometric invariant of `(h', a') = fixedGridRep (fixedGridCell h a)`. -/
structure FixedGridRepRel (h a h' a' : Nat) : Prop where
   exactSmall : h <= 7 ∧ a <= 7 → h' = h ∧ a' = a
   smallIff : (h <= 7 ∧ a <= 7) ↔ (h' <= 7 ∧ a' <= 7)
   hSmall : h <= 4 → h' = h
   hBig : h >= 5 → h' >= 5
   aSmall : a <= 4 → a' = a
   aBig : a >= 5 → a' >= 5
   bttsIff : (h >= 1 ∧ a >= 1) ↔ (h' >= 1 ∧ a' >= 1)
   totSmall : h + a <= 7 → h' + a' = h + a
   totBig : h + a >= 8 → h' + a' >= 8
   marginNeg4 : (h : Int) - a <= -4 → (h' : Int) - a' <= -4
   marginPos4 : (h : Int) - a >= 4 → (h' : Int) - a' >= 4
   marginMid : -3 <= (h : Int) - a ∧ (h : Int) - a <= 3 → (h' : Int) - a' = (h : Int) - a

private theorem fixedGridRep_rel_of_eq (h a h' a' : Nat)
   (heq : fixedGridRep (fixedGridCell h a) = (h', a'))
   (hrel : FixedGridRepRel h a h' a') :
   FixedGridRepRel h a (fixedGridRep (fixedGridCell h a)).1 (fixedGridRep (fixedGridCell h a)).2 := by
   rw [heq]; exact hrel

theorem fixedGridRep_rel (h a : Nat) :
   FixedGridRepRel h a (fixedGridRep (fixedGridCell h a)).1 (fixedGridRep (fixedGridCell h a)).2 := by
   by_cases h1 : h <= 7 ∧ a <= 7
   · have hcell : fixedGridCell h a = h * 8 + a := by
        unfold fixedGridCell; simp only [h1, and_self, ↓reduceIte]
     have hrep : fixedGridRep (fixedGridCell h a) = (h, a) := by
        rw [hcell]; unfold fixedGridRep
        simp only [show h * 8 + a < 64 by omega, ↓reduceIte]
        exact Prod.ext (by omega) (by omega)
     exact fixedGridRep_rel_of_eq h a h a hrep ⟨by omega, by omega, by omega, by omega, by omega,
        by omega, by omega, by omega, by omega, by omega, by omega, by omega⟩
   · by_cases h2 : h >= 8 ∧ a <= 4
     · have hcell : fixedGridCell h a = 64 + a := by
          unfold fixedGridCell; simp only [h1, h2, and_self, ↓reduceIte]
       have hrep : fixedGridRep (fixedGridCell h a) = (8, a) := by
          rw [hcell]; unfold fixedGridRep
          simp only [show ¬ (64 + a < 64) by omega, show 64 + a < 69 by omega, ↓reduceIte]
          exact Prod.ext rfl (by omega)
       exact fixedGridRep_rel_of_eq h a 8 a hrep ⟨by omega, by omega, by omega, by omega, by omega,
          by omega, by omega, by omega, by omega, by omega, by omega, by omega⟩
     · by_cases h3 : a >= 8 ∧ h <= 4
       · have hcell : fixedGridCell h a = 69 + h := by
            unfold fixedGridCell; simp only [h1, h2, h3, and_self, ↓reduceIte]
         have hrep : fixedGridRep (fixedGridCell h a) = (h, 8) := by
            rw [hcell]; unfold fixedGridRep
            simp only [show ¬ (69 + h < 64) by omega, show ¬ (69 + h < 69) by omega,
               show 69 + h < 74 by omega, ↓reduceIte]
            exact Prod.ext (by omega) rfl
         exact fixedGridRep_rel_of_eq h a h 8 hrep ⟨by omega, by omega, by omega, by omega, by omega,
            by omega, by omega, by omega, by omega, by omega, by omega, by omega⟩
       · by_cases hltm : (h : Int) - (a : Int) < -4
         · have hcell : fixedGridCell h a = 74 := by
              unfold fixedGridCell; simp only [h1, h2, h3, hltm, ↓reduceIte]; rfl
           have hrep : fixedGridRep (fixedGridCell h a) = (8, 12) := by rw [hcell]; decide
           exact fixedGridRep_rel_of_eq h a 8 12 hrep ⟨by omega, by omega, by omega, by omega, by omega,
              by omega, by omega, by omega, by omega, by omega, by omega, by omega⟩
         · by_cases hgtm : (h : Int) - (a : Int) > 4
           · have hcell : fixedGridCell h a = 82 := by
                unfold fixedGridCell; simp only [h1, h2, h3, hltm, hgtm, ↓reduceIte]; rfl
             have hrep : fixedGridRep (fixedGridCell h a) = (12, 8) := by rw [hcell]; decide
             exact fixedGridRep_rel_of_eq h a 12 8 hrep ⟨by omega, by omega, by omega, by omega, by omega,
                by omega, by omega, by omega, by omega, by omega, by omega, by omega⟩
           · let idx := 74 + ((h : Int) - (a : Int) + 4).toNat
             have hcell : fixedGridCell h a = idx := by
                unfold fixedGridCell; simp only [h1, h2, h3, hltm, hgtm, ↓reduceIte]; rfl
             have hmEq : ((idx : Int) - 74) - 4 = (h : Int) - (a : Int) := by omega
             by_cases hge0 : (h : Int) - (a : Int) >= 0
             · have hrep : fixedGridRep (fixedGridCell h a) = (8 + ((h : Int) - (a : Int)).toNat, 8) := by
                  rw [hcell]; unfold fixedGridRep
                  simp only [show ¬ (idx < 64) by omega, show ¬ (idx < 69) by omega,
                     show ¬ (idx < 74) by omega, ↓reduceIte, hmEq, hge0]
               exact fixedGridRep_rel_of_eq h a (8 + ((h : Int) - (a : Int)).toNat) 8 hrep
                  ⟨by omega, by omega, by omega, by omega, by omega, by omega,
                   by omega, by omega, by omega, by omega, by omega, by omega⟩
             · have hrep : fixedGridRep (fixedGridCell h a) = (8, 8 + (-((h : Int) - (a : Int))).toNat) := by
                  rw [hcell]; unfold fixedGridRep
                  simp only [show ¬ (idx < 64) by omega, show ¬ (idx < 69) by omega,
                     show ¬ (idx < 74) by omega, ↓reduceIte, hmEq, hge0]
               exact fixedGridRep_rel_of_eq h a 8 (8 + (-((h : Int) - (a : Int))).toNat) hrep
                  ⟨by omega, by omega, by omega, by omega, by omega, by omega,
                   by omega, by omega, by omega, by omega, by omega, by omega⟩

/-- Exact market eligibility predicate matching `netting_grids::fixed_grid_market_eligible` (with `player == 0`). -/
def fixedGridEligible (mkt : Nat) : Prop :=
   mkt = 0 ∨ mkt = 1 ∨ mkt = 4 ∨ mkt = 5 ∨ mkt = 6 ∨
   (51 <= mkt ∧ mkt <= 80) ∨
   (193 <= mkt ∧ mkt <= 207) ∨
   (386 <= mkt ∧ mkt <= 414) ∨
   (1000 <= mkt ∧ mkt <= 1015) ∨
   (2000 <= mkt ∧ mkt <= 2009) ∨
   (3000 <= mkt ∧ mkt <= 3009) ∨
   (4000 <= mkt ∧ mkt <= 4015) ∨
   (5000 <= mkt ∧ mkt <= 5015) ∨
   (10000 <= mkt ∧ mkt <= 10707 ∧ (mkt - 10000) % 100 <= 7)

/-- Theorem 1b (Exact 83-cell lossless invariance): For EVERY non-negative scoreline `(h, a)` and
EVERY eligible market `mkt` and `side`, `evalScoreMarket` evaluates identically on `(h, a)` and on
its cell representative `fixedGridRep (fixedGridCell h a)`. -/
theorem fixedGridRep_invariant (mkt side h a : Nat) (helig : fixedGridEligible mkt) :
   evalScoreMarket mkt side h a =
      evalScoreMarket mkt side (fixedGridRep (fixedGridCell h a)).1 (fixedGridRep (fixedGridCell h a)).2 := by
   have rel := fixedGridRep_rel h a
   generalize fixedGridRep (fixedGridCell h a) = p at rel ⊢
   rcases p with ⟨h', a'⟩
   dsimp only at rel ⊢
   have hSignGt : (h > a) ↔ (h' > a') := by
      constructor <;> intro hg
      · by_cases h4 : (h : Int) - a >= 4
        · have := rel.marginPos4 h4; omega
        · have := rel.marginMid (by omega); omega
      · by_cases h4 : (h : Int) - a >= 4
        · omega
        · by_cases hn4 : (h : Int) - a <= -4
          · have := rel.marginNeg4 hn4; omega
          · have := rel.marginMid (by omega); omega
   have hSignLt : (a > h) ↔ (a' > h') := by
      constructor <;> intro hl
      · by_cases hn4 : (h : Int) - a <= -4
        · have := rel.marginNeg4 hn4; omega
        · have := rel.marginMid (by omega); omega
      · by_cases hn4 : (h : Int) - a <= -4
        · omega
        · by_cases h4 : (h : Int) - a >= 4
          · have := rel.marginPos4 h4; omega
          · have := rel.marginMid (by omega); omega
   have h1x2Eq : (if h > a then 0 else if a > h then 1 else 2) =
      (if h' > a' then 0 else if a' > h' then 1 else 2) := by
      by_cases hg : h > a
      · simp only [hg, hSignGt.mp hg, ↓reduceIte]
      · have hg' : ¬ (h' > a') := fun x => hg (hSignGt.mpr x)
        by_cases hl : a > h
        · simp only [hg, hg', hl, hSignLt.mp hl, ↓reduceIte]
        · have hl' : ¬ (a' > h') := fun x => hl (hSignLt.mpr x)
          simp only [hg, hg', hl, hl', ↓reduceIte]
   have hBttsEq : (if h >= 1 ∧ a >= 1 then 0 else 1) = (if h' >= 1 ∧ a' >= 1 then 0 else 1) :=
      ite_prop_congr rel.bttsIff 0 1
   have hBttsOffEq : (if h >= 1 ∧ a >= 1 then 0 else 3) = (if h' >= 1 ∧ a' >= 1 then 0 else 3) :=
      ite_prop_congr rel.bttsIff 0 3
   rcases helig with rfl | rfl | rfl | rfl | rfl | h51 | h193 | h386 | h1000 | h2000 | h3000 | h4000 | h5000 | h10000
   · unfold evalScoreMarket
     simp only [↓reduceIte]
     by_cases he : h = a
     · simp only [he, show h' = a' by omega, ↓reduceIte]
     · simp only [he, show h' ≠ a' by omega, ↓reduceIte]
       exact ite_prop_congr (by omega) _ _
   · unfold evalScoreMarket
     simp only [show (1 : Nat) ≠ 0 by omega, ↓reduceIte, h1x2Eq]
   · unfold evalScoreMarket
     simp only [show (4 : Nat) ≠ 0 by omega, show (4 : Nat) ≠ 1 by omega, ↓reduceIte, hBttsEq]
   · unfold evalScoreMarket
     simp only [show (5 : Nat) ≠ 0 by omega, show (5 : Nat) ≠ 1 by omega, show (5 : Nat) ≠ 4 by omega, ↓reduceIte]
     by_cases hs0 : side = 0
     · subst hs0; simp only [↓reduceIte]; exact ite_prop_congr (by omega) _ _
     · by_cases hs1 : side = 1
       · subst hs1; simp only [show (1 : Nat) ≠ 0 by omega, ↓reduceIte]; exact ite_prop_congr (by omega) _ _
       · simp only [hs0, hs1, ↓reduceIte]; exact ite_prop_congr (by omega) _ _
   · unfold evalScoreMarket
     simp only [show (6 : Nat) ≠ 0 by omega, show (6 : Nat) ≠ 1 by omega, show (6 : Nat) ≠ 4 by omega,
        show (6 : Nat) ≠ 5 by omega, ↓reduceIte, h1x2Eq, hBttsOffEq]
   · unfold evalScoreMarket
     simp only [show mkt ≠ 0 by omega, show mkt ≠ 1 by omega, show mkt ≠ 4 by omega,
        show mkt ≠ 5 by omega, show mkt ≠ 6 by omega, show 51 <= mkt ∧ mkt <= 99 by omega, and_self, ↓reduceIte]
     by_cases htot : h + a <= 7
     · have ht := rel.totSmall htot
       have hEq : 4 * ((h : Int) + (a : Int)) - ((mkt : Int) - 50) =
          4 * ((h' : Int) + (a' : Int)) - ((mkt : Int) - 50) := by omega
       rw [hEq]
     · have ht := rel.totBig (by omega)
       rw [evalQuarterDiff_ge2 _ _ (by omega), evalQuarterDiff_ge2 _ _ (by omega)]
   · rw [evalScoreMarket_spread mkt side h a (by omega), evalScoreMarket_spread mkt side h' a' (by omega)]
     by_cases hm4 : (h : Int) - a >= 4
     · have hm4' := rel.marginPos4 hm4
       rw [evalHalfDiff_pos _ _ (by omega), evalHalfDiff_pos _ _ (by omega)]
     · by_cases hmn4 : (h : Int) - a <= -4
       · have hmn4' := rel.marginNeg4 hmn4
         rw [evalHalfDiff_neg _ _ (by omega), evalHalfDiff_neg _ _ (by omega)]
       · rw [rel.marginMid (by omega)]
   · unfold evalScoreMarket
     simp only [show mkt ≠ 0 by omega, show mkt ≠ 1 by omega, show mkt ≠ 4 by omega,
        show mkt ≠ 5 by omega, show mkt ≠ 6 by omega, show ¬ (51 <= mkt ∧ mkt <= 99) by omega,
        show ¬ (100 <= mkt ∧ mkt <= 299) by omega, show 300 <= mkt ∧ mkt <= 499 by omega, and_self, ↓reduceIte]
     by_cases hm4 : (h : Int) - a >= 4
     · have hm4' := rel.marginPos4 hm4
       rw [evalQuarterDiff_ge2 _ _ (by omega), evalQuarterDiff_ge2 _ _ (by omega)]
     · by_cases hmn4 : (h : Int) - a <= -4
       · have hmn4' := rel.marginNeg4 hmn4
         rw [evalQuarterDiff_le_neg2 _ _ (by omega), evalQuarterDiff_le_neg2 _ _ (by omega)]
       · rw [rel.marginMid (by omega)]
   · rw [evalScoreMarket_total mkt side h a (by omega), evalScoreMarket_total mkt side h' a' (by omega)]
     by_cases htot : h + a <= 7
     · have ht := rel.totSmall htot
       have hEq : 2 * ((h : Int) + (a : Int)) - ((mkt : Int) - 1000) =
          2 * ((h' : Int) + (a' : Int)) - ((mkt : Int) - 1000) := by omega
       rw [hEq]
     · have ht := rel.totBig (by omega)
       rw [evalHalfDiff_pos _ _ (by omega), evalHalfDiff_pos _ _ (by omega)]
   · unfold evalScoreMarket
     simp only [show mkt ≠ 0 by omega, show mkt ≠ 1 by omega, show mkt ≠ 4 by omega,
        show mkt ≠ 5 by omega, show mkt ≠ 6 by omega, show ¬ (51 <= mkt ∧ mkt <= 99) by omega,
        show ¬ (100 <= mkt ∧ mkt <= 299) by omega, show ¬ (300 <= mkt ∧ mkt <= 499) by omega,
        show ¬ (1000 <= mkt ∧ mkt <= 1999) by omega, show 2000 <= mkt ∧ mkt <= 2999 by omega, and_self, ↓reduceIte]
     by_cases hs : h <= 4
     · rw [rel.hSmall hs]
     · have hh := rel.hBig (by omega)
       rw [evalHalfDiff_pos _ _ (by omega), evalHalfDiff_pos _ _ (by omega)]
   · unfold evalScoreMarket
     simp only [show mkt ≠ 0 by omega, show mkt ≠ 1 by omega, show mkt ≠ 4 by omega,
        show mkt ≠ 5 by omega, show mkt ≠ 6 by omega, show ¬ (51 <= mkt ∧ mkt <= 99) by omega,
        show ¬ (100 <= mkt ∧ mkt <= 299) by omega, show ¬ (300 <= mkt ∧ mkt <= 499) by omega,
        show ¬ (1000 <= mkt ∧ mkt <= 1999) by omega, show ¬ (2000 <= mkt ∧ mkt <= 2999) by omega,
        show 3000 <= mkt ∧ mkt <= 3999 by omega, and_self, ↓reduceIte]
     by_cases hs : a <= 4
     · rw [rel.aSmall hs]
     · have ha := rel.aBig (by omega)
       rw [evalHalfDiff_pos _ _ (by omega), evalHalfDiff_pos _ _ (by omega)]
   · unfold evalScoreMarket
     simp only [show mkt ≠ 0 by omega, show mkt ≠ 1 by omega, show mkt ≠ 4 by omega,
        show mkt ≠ 5 by omega, show mkt ≠ 6 by omega, show ¬ (51 <= mkt ∧ mkt <= 99) by omega,
        show ¬ (100 <= mkt ∧ mkt <= 299) by omega, show ¬ (300 <= mkt ∧ mkt <= 499) by omega,
        show ¬ (1000 <= mkt ∧ mkt <= 1999) by omega, show ¬ (2000 <= mkt ∧ mkt <= 2999) by omega,
        show ¬ (3000 <= mkt ∧ mkt <= 3999) by omega, show 4000 <= mkt ∧ mkt <= 4999 by omega, and_self, ↓reduceIte]
     have hbIff : ((h >= 1 ∧ a >= 1) ↔ side < 2) ↔ ((h' >= 1 ∧ a' >= 1) ↔ side < 2) := by
        rw [rel.bttsIff]
     by_cases hb : (h >= 1 ∧ a >= 1) ↔ side < 2
     · simp only [hb, hbIff.mp hb, ↓reduceIte]
       by_cases htot : h + a <= 7
       · have ht := rel.totSmall htot
         have hEq : 2 * ((h : Int) + (a : Int)) - ((mkt : Int) - 4000) =
            2 * ((h' : Int) + (a' : Int)) - ((mkt : Int) - 4000) := by omega
         rw [hEq]
       · have ht := rel.totBig (by omega)
         simp only [show ¬ (2 * ((h : Int) + (a : Int)) - ((mkt : Int) - 4000) = 0) by omega,
            show ¬ (2 * ((h' : Int) + (a' : Int)) - ((mkt : Int) - 4000) = 0) by omega, ↓reduceIte]
         exact ite_prop_congr (by constructor <;> intro _ <;> omega) _ _
     · simp only [hb, show ¬ ((h' >= 1 ∧ a' >= 1) ↔ side < 2) from fun x => hb (hbIff.mpr x), ↓reduceIte]
   · unfold evalScoreMarket
     simp only [show mkt ≠ 0 by omega, show mkt ≠ 1 by omega, show mkt ≠ 4 by omega,
        show mkt ≠ 5 by omega, show mkt ≠ 6 by omega, show ¬ (51 <= mkt ∧ mkt <= 99) by omega,
        show ¬ (100 <= mkt ∧ mkt <= 299) by omega, show ¬ (300 <= mkt ∧ mkt <= 499) by omega,
        show ¬ (1000 <= mkt ∧ mkt <= 1999) by omega, show ¬ (2000 <= mkt ∧ mkt <= 2999) by omega,
        show ¬ (3000 <= mkt ∧ mkt <= 3999) by omega, show ¬ (4000 <= mkt ∧ mkt <= 4999) by omega,
        show 5000 <= mkt ∧ mkt <= 5999 by omega, and_self, ↓reduceIte, h1x2Eq]
     by_cases hres : (if h' > a' then 0 else if a' > h' then 1 else 2) = side % 3
     · simp only [ne_eq, hres, not_true_eq_false, ↓reduceIte]
       by_cases htot : h + a <= 7
       · have ht := rel.totSmall htot
         have hEq : 2 * ((h : Int) + (a : Int)) - ((mkt : Int) - 5000) =
            2 * ((h' : Int) + (a' : Int)) - ((mkt : Int) - 5000) := by omega
         rw [hEq]
       · have ht := rel.totBig (by omega)
         simp only [show ¬ (2 * ((h : Int) + (a : Int)) - ((mkt : Int) - 5000) = 0) by omega,
            show ¬ (2 * ((h' : Int) + (a' : Int)) - ((mkt : Int) - 5000) = 0) by omega, ↓reduceIte]
         exact ite_prop_congr (by constructor <;> intro _ <;> omega) _ _
     · simp only [ne_eq, hres, not_false_eq_true, ↓reduceIte]
   · unfold evalScoreMarket
     simp only [show mkt ≠ 0 by omega, show mkt ≠ 1 by omega, show mkt ≠ 4 by omega,
        show mkt ≠ 5 by omega, show mkt ≠ 6 by omega, show ¬ (51 <= mkt ∧ mkt <= 99) by omega,
        show ¬ (100 <= mkt ∧ mkt <= 299) by omega, show ¬ (300 <= mkt ∧ mkt <= 499) by omega,
        show ¬ (1000 <= mkt ∧ mkt <= 1999) by omega, show ¬ (2000 <= mkt ∧ mkt <= 2999) by omega,
        show ¬ (3000 <= mkt ∧ mkt <= 3999) by omega, show ¬ (4000 <= mkt ∧ mkt <= 4999) by omega,
        show ¬ (5000 <= mkt ∧ mkt <= 5999) by omega, show 10000 <= mkt ∧ mkt <= 10909 by omega, and_self, ↓reduceIte]
     have htH : (mkt - 10000) / 100 <= 7 := by omega
     have htA : (mkt - 10000) % 100 <= 7 := h10000.2.2
     by_cases hs : h <= 7 ∧ a <= 7
     · have hex := rel.exactSmall hs
       rw [hex.1, hex.2]
     · have hs' : ¬ (h' <= 7 ∧ a' <= 7) := fun x => hs (rel.smallIff.mpr x)
       simp only [show ¬ (h = (mkt - 10000) / 100 ∧ a = (mkt - 10000) % 100) by omega,
          show ¬ (h' = (mkt - 10000) / 100 ∧ a' = (mkt - 10000) % 100) by omega, ↓reduceIte]

/-- Exact model of `netting_grids::is_impossible_2d_box`. -/
def isImpossible2DBox (mLo mHi tLo tHi : Option Int) : Bool :=
   let minAbsFail : Bool :=
      match tHi with
      | none => false
      | some th =>
         if th < 0 then
            true
         else
            let minAbsM : Int :=
               match mLo, mHi with
               | some ml, some mh =>
                  if ml > 0 then ml
                  else if mh < 0 then -mh
                  else 0
               | some ml, none => if ml > 0 then ml else 0
               | none, some mh => if mh < 0 then -mh else 0
               | none, none => 0
            decide (minAbsM > th)
   let parityFail : Bool :=
      match mLo, mHi, tLo, tHi with
      | some ml, some mh, some tl, some th =>
         decide (ml == mh && tl == th && (ml + tl) % 2 != 0)
      | _, _, _, _ => false
   minAbsFail || parityFail

/-- Containment of `(m, t)` inside optional inclusive bounds `(mLo..=mHi) x (tLo..=tHi)`. -/
def inBounds (x : Int) (lo hi : Option Int) : Prop :=
   (match lo with | none => True | some l => l <= x) ∧
   (match hi with | none => True | some u => x <= u)

/-- Theorem 1c: `isImpossible2DBox` never discards any box containing a real `(h, a : Nat)` scoreline. -/
theorem impossible2DBox_sound
   (h a : Nat)
   (mLo mHi tLo tHi : Option Int)
   (hm : inBounds ((h : Int) - (a : Int)) mLo mHi)
   (ht : inBounds ((h : Int) + (a : Int)) tLo tHi) :
   isImpossible2DBox mLo mHi tLo tHi = false := by
   unfold isImpossible2DBox inBounds at *
   rcases hm with ⟨hmLo, hmHi⟩
   rcases ht with ⟨htLo, htHi⟩
   rw [Bool.or_eq_false_iff]
   constructor
   · cases tHi with
     | none => rfl
     | some th =>
        dsimp only at htHi ⊢
        have hthNonNeg : ¬ (th < 0) := by omega
        simp only [hthNonNeg, ↓reduceIte, decide_eq_false_iff_not]
        cases mLo with
        | some ml =>
           cases mHi with
           | some mh =>
              dsimp only at hmLo hmHi ⊢
              by_cases hpos : ml > 0
              · simp only [hpos, ↓reduceIte]; omega
              · by_cases hneg : mh < 0
                · simp only [hpos, hneg, ↓reduceIte]; omega
                · simp only [hpos, hneg, ↓reduceIte]; omega
           | none =>
              dsimp only at hmLo ⊢
              by_cases hpos : ml > 0
              · simp only [hpos, ↓reduceIte]; omega
              · simp only [hpos, ↓reduceIte]; omega
        | none =>
           cases mHi with
           | some mh =>
              dsimp only at hmHi ⊢
              by_cases hneg : mh < 0
              · simp only [hneg, ↓reduceIte]; omega
              · simp only [hneg, ↓reduceIte]; omega
           | none =>
              dsimp only
              omega
   · cases mLo <;> cases mHi <;> cases tLo <;> cases tHi <;> simp at hmLo hmHi htLo htHi ⊢
     omega

/-- Band index of integer `x` in a sorted list of cutpoints `cuts`. -/
def bandIndex (cuts : List Int) (x : Int) : Nat :=
   match cuts with
   | [] => 0
   | c :: rest => if x <= c then 0 else 1 + bandIndex rest x

/-- Insert a cut `k` into a sorted list of cutpoints (no-op if already present). -/
def insertCut (cuts : List Int) (k : Int) : List Int :=
   match cuts with
   | [] => [k]
   | c :: rest =>
      if k < c then k :: c :: rest
      else if k = c then c :: rest
      else c :: insertCut rest k

/-- Duplicate element at index `idx` inside a cell vector (lossless 1D staircase split). -/
def duplicateAt (cells : List Nat) (idx : Nat) : List Nat :=
   match cells, idx with
   | [], _ => []
   | v :: rest, 0 => v :: v :: rest
   | v :: rest, n + 1 => v :: duplicateAt rest n

/-- Read cell `i` with default `0`. -/
def cellAt (cells : List Nat) (i : Nat) : Nat :=
   cells.getD i 0

theorem cellAt_duplicateAt (cells : List Nat) (k i : Nat) (hk : k < cells.length) :
   cellAt (duplicateAt cells k) i =
      if i <= k then cellAt cells i else cellAt cells (i - 1) := by
   induction cells generalizing k i with
   | nil => simp at hk
   | cons v rest ih =>
      cases k with
      | zero =>
         cases i with
         | zero => simp [duplicateAt, cellAt]
         | succ i' =>
            cases i' with
            | zero => simp [duplicateAt, cellAt]
            | succ i'' => simp [duplicateAt, cellAt]
      | succ k' =>
         cases i with
         | zero => simp [duplicateAt, cellAt]
         | succ i' =>
            have hk' : k' < rest.length := by simp at hk; omega
            have hstep := ih k' i' hk'
            simp only [duplicateAt, cellAt, List.getD_cons_succ] at hstep ⊢
            by_cases hle : i' <= k'
            · have hle' : i' + 1 <= k' + 1 := by omega
              simp [hle, hle'] at hstep ⊢
              exact hstep
            · have hgt' : ¬ (i' + 1 <= k' + 1) := by omega
              simp [hle, hgt'] at hstep ⊢
              cases i' with
              | zero => omega
              | succ i'' =>
                 simp only [Nat.add_sub_cancel] at hstep ⊢
                 exact hstep

/-- Index where `k` is inserted into sorted `cuts`. -/
def insertPos (cuts : List Int) (k : Int) : Nat :=
   match cuts with
   | [] => 0
   | c :: rest => if k <= c then 0 else 1 + insertPos rest k

theorem insertPos_le_length (cuts : List Int) (k : Int) :
   insertPos cuts k <= cuts.length := by
   induction cuts with
   | nil => simp [insertPos]
   | cons c rest ih =>
      simp only [insertPos, List.length_cons]
      split <;> omega

theorem bandIndex_insertCut_eq (cuts : List Int) (k x : Int) (hnotmem : k ∉ cuts) :
   (if bandIndex (insertCut cuts k) x <= insertPos cuts k then
       bandIndex (insertCut cuts k) x
    else
       bandIndex (insertCut cuts k) x - 1) = bandIndex cuts x := by
   induction cuts with
   | nil =>
      simp only [insertPos, insertCut, bandIndex]
      split <;> simp
   | cons c rest ih =>
      simp only [List.mem_cons, not_or] at hnotmem
      rcases hnotmem with ⟨hne, hnotrest⟩
      by_cases hlt : k < c
      · have hle : k <= c := by omega
        simp only [insertCut, insertPos, hlt, hle, ↓reduceIte, bandIndex]
        by_cases hxk : x <= k
        · have hxc : x <= c := by omega
          simp [hxk, hxc]
        · by_cases hxc : x <= c
          · simp [hxk, hxc]
          · simp [hxk, hxc]
      · have hgt : ¬ (k <= c) := by omega
        have hcut : insertCut (c :: rest) k = c :: insertCut rest k := by
           simp [insertCut, hlt, hne]
        have hpos : insertPos (c :: rest) k = 1 + insertPos rest k := by
           simp [insertPos, hgt]
        rw [hcut, hpos]
        simp only [bandIndex]
        by_cases hxc : x <= c
        · simp [hxc]
        · simp only [hxc, ↓reduceIte]
          have hsub := ih hnotrest
          split at hsub
          · next h1 =>
             have h1' : 1 + bandIndex (insertCut rest k) x <= 1 + insertPos rest k := by omega
             simp only [h1', ↓reduceIte]
             omega
          · next h2 =>
             have h2' : ¬ (1 + bandIndex (insertCut rest k) x <= 1 + insertPos rest k) := by omega
             simp only [h2', ↓reduceIte]
             omega

/-- Theorem 1d: Lossless 1D dynamic cutpoint insertion. -/
theorem dynCutSplit_preserves_val
   (cuts : List Int)
   (cells : List Nat)
   (k x : Int)
   (hlen : cells.length = cuts.length + 1)
   (hnotmem : k ∉ cuts) :
   cellAt (duplicateAt cells (insertPos cuts k)) (bandIndex (insertCut cuts k) x) =
      cellAt cells (bandIndex cuts x) := by
   have hpos_lt : insertPos cuts k < cells.length := by
      have hle := insertPos_le_length cuts k
      omega
   rw [cellAt_duplicateAt cells (insertPos cuts k) (bandIndex (insertCut cuts k) x) hpos_lt]
   have hidx := bandIndex_insertCut_eq cuts k x hnotmem
   split at hidx
   · next h1 =>
      simp only [h1, ↓reduceIte]
      exact congrArg (cellAt cells) hidx
   · next h2 =>
      simp only [h2, ↓reduceIte]
      exact congrArg (cellAt cells) hidx

/-- 2D grid represented as a list of rows (each row is a list of margin-band cells), matching
Mode 0 `Dynamic2DStaircase` row-major layout (`r * cols + c`). -/
def grid2dAt (grid : List (List Nat)) (r c : Nat) : Nat :=
   cellAt (grid.getD r []) c

def grid2dInsertMargin (grid : List (List Nat)) (ins : Nat) : List (List Nat) :=
   grid.map (fun row => duplicateAt row ins)

def grid2dInsertTotal (grid : List (List Nat)) (ins : Nat) : List (List Nat) :=
   match grid, ins with
   | [], _ => []
   | r :: rest, 0 => r :: r :: rest
   | r :: rest, n + 1 => r :: grid2dInsertTotal rest n

theorem getD_map_row (grid : List (List Nat)) (f : List Nat → List Nat) (r : Nat) (hr : r < grid.length) :
   (grid.map f).getD r [] = f (grid.getD r []) := by
   induction grid generalizing r with
   | nil => simp at hr
   | cons row rest ih =>
      cases r with
      | zero => simp
      | succ r' =>
         simp only [List.map_cons, List.getD_cons_succ]
         exact ih r' (by simp at hr; omega)

theorem getD_grid2dInsertTotal (grid : List (List Nat)) (k i : Nat) (hk : k < grid.length) :
   (grid2dInsertTotal grid k).getD i [] =
      if i <= k then grid.getD i [] else grid.getD (i - 1) [] := by
   induction grid generalizing k i with
   | nil => simp at hk
   | cons v rest ih =>
      cases k with
      | zero =>
         cases i with
         | zero => simp [grid2dInsertTotal]
         | succ i' =>
            cases i' with
            | zero => simp [grid2dInsertTotal]
            | succ i'' => simp [grid2dInsertTotal]
      | succ k' =>
         cases i with
         | zero => simp [grid2dInsertTotal]
         | succ i' =>
            have hk' : k' < rest.length := by simp at hk; omega
            have hstep := ih k' i' hk'
            simp only [grid2dInsertTotal, List.getD_cons_succ] at hstep ⊢
            by_cases hle : i' <= k'
            · have hle' : i' + 1 <= k' + 1 := by omega
              simp [hle, hle'] at hstep ⊢
              exact hstep
            · have hgt' : ¬ (i' + 1 <= k' + 1) := by omega
              simp [hle, hgt'] at hstep ⊢
              cases i' with
              | zero => omega
              | succ i'' =>
                 simp only [Nat.add_sub_cancel] at hstep ⊢
                 exact hstep

theorem bandIndex_le_length (cuts : List Int) (x : Int) : bandIndex cuts x <= cuts.length := by
   induction cuts with
   | nil => simp [bandIndex]
   | cons c rest ih =>
      simp only [bandIndex, List.length_cons]
      split <;> omega

theorem getD_mem_of_lt {α : Type} (xs : List α) (d : α) (i : Nat) (hi : i < xs.length) :
   xs.getD i d ∈ xs := by
   induction xs generalizing i with
   | nil => simp at hi
   | cons v rest ih =>
      cases i with
      | zero => simp
      | succ i' =>
         simp only [List.getD_cons_succ]
         exact List.mem_cons_of_mem v (ih i' (by simp at hi; omega))

/-- Theorem 1e: Lossless 2D margin cutpoint insertion (`dyn2d_insert_margin_cut`). -/
theorem dyn2dInsertMargin_preserves_val
   (mCuts tCuts : List Int)
   (grid : List (List Nat))
   (k m t : Int)
   (hrows : grid.length = tCuts.length + 1)
   (hcols : ∀ row ∈ grid, row.length = mCuts.length + 1)
   (hnotmem : k ∉ mCuts) :
   grid2dAt (grid2dInsertMargin grid (insertPos mCuts k)) (bandIndex tCuts t) (bandIndex (insertCut mCuts k) m) =
      grid2dAt grid (bandIndex tCuts t) (bandIndex mCuts m) := by
   have hr : bandIndex tCuts t < grid.length := by
      have := bandIndex_le_length tCuts t
      omega
   unfold grid2dAt grid2dInsertMargin
   rw [getD_map_row grid _ (bandIndex tCuts t) hr]
   have hmem : grid.getD (bandIndex tCuts t) [] ∈ grid := getD_mem_of_lt grid [] _ hr
   exact dynCutSplit_preserves_val mCuts _ k m (hcols _ hmem) hnotmem

/-- Theorem 1f: Lossless 2D total cutpoint insertion (`dyn2d_insert_total_cut`). -/
theorem dyn2dInsertTotal_preserves_val
   (mCuts tCuts : List Int)
   (grid : List (List Nat))
   (k m t : Int)
   (hrows : grid.length = tCuts.length + 1)
   (hnotmem : k ∉ tCuts) :
   grid2dAt (grid2dInsertTotal grid (insertPos tCuts k)) (bandIndex (insertCut tCuts k) t) (bandIndex mCuts m) =
      grid2dAt grid (bandIndex tCuts t) (bandIndex mCuts m) := by
   have hpos_lt : insertPos tCuts k < grid.length := by
      have := insertPos_le_length tCuts k
      omega
   unfold grid2dAt
   rw [getD_grid2dInsertTotal grid (insertPos tCuts k) (bandIndex (insertCut tCuts k) t) hpos_lt]
   have hidx := bandIndex_insertCut_eq tCuts k t hnotmem
   split at hidx
   · next h1 =>
      simp only [h1, ↓reduceIte]
      rw [hidx]
   · next h2 =>
      simp only [h2, ↓reduceIte]
      rw [hidx]

/-- Peak of a list of cell exposures. -/
def listMax (xs : List Nat) : Nat :=
   xs.foldl Nat.max 0

theorem foldl_max_ge_init (xs : List Nat) (acc : Nat) :
   acc <= xs.foldl Nat.max acc := by
   induction xs generalizing acc with
   | nil => exact Nat.le_refl acc
   | cons v rest ih =>
      simp only [List.foldl_cons]
      exact Nat.le_trans (Nat.le_max_left acc v) (ih (Nat.max acc v))

theorem getD_le_foldl_max (xs : List Nat) (acc i : Nat) :
   xs.getD i 0 <= xs.foldl Nat.max acc := by
   induction xs generalizing acc i with
   | nil => simp
   | cons v rest ih =>
      cases i with
      | zero =>
         simp only [List.getD_cons_zero, List.foldl_cons]
         exact Nat.le_trans (Nat.le_max_right acc v) (foldl_max_ge_init rest (Nat.max acc v))
      | succ n =>
         simp only [List.getD_cons_succ, List.foldl_cons]
         exact ih (Nat.max acc v) n

theorem cellAt_le_listMax (cells : List Nat) (i : Nat) : cellAt cells i <= listMax cells :=
   getD_le_foldl_max cells 0 i

/-- Theorem 1g: Mode 0 effective peak covers both scorelines and the event-cancel world. -/
theorem effectivePeak_bounds_scoreline
   (cells : List Nat) (idx cancel unnetted actual : Nat)
   (hcell : actual <= cellAt cells idx + unnetted) :
   actual <= Nat.max (listMax cells) cancel + unnetted := by
   have h1 := cellAt_le_listMax cells idx
   have h2 : listMax cells <= Nat.max (listMax cells) cancel := Nat.le_max_left _ _
   omega

theorem effectivePeak_bounds_cancel
   (cells : List Nat) (cancel unnetted actual : Nat)
   (hcancel : actual <= cancel + unnetted) :
   actual <= Nat.max (listMax cells) cancel + unnetted := by
   have h2 : cancel <= Nat.max (listMax cells) cancel := Nat.le_max_right _ _
   omega

-- ============================================================================
-- 2. Mode 1 LeafEventStaircase, Cutpoint Band-Invariance & SplitMarket Implications
-- ============================================================================

/-- Mode 0 row-major staircase cell (`t * (|M|+1) + m`). -/
def staircaseCell (mCuts tCuts : List Int) (m t : Int) : Nat :=
   bandIndex tCuts t * (mCuts.length + 1) + bandIndex mCuts m

/-- Mode 1 margin-major staircase cell (`m * (|T|+1) + t`). -/
def mode1StaircaseCell (mCuts tCuts : List Int) (m t : Int) : Nat :=
   bandIndex mCuts m * (tCuts.length + 1) + bandIndex tCuts t

theorem staircaseCell_lt (mCuts tCuts : List Int) (m t : Int) :
   staircaseCell mCuts tCuts m t < (mCuts.length + 1) * (tCuts.length + 1) := by
   unfold staircaseCell
   have hm := bandIndex_le_length mCuts m
   have ht := bandIndex_le_length tCuts t
   have hmul : bandIndex tCuts t * (mCuts.length + 1) <= tCuts.length * (mCuts.length + 1) :=
      Nat.mul_le_mul_right _ ht
   have hexp : (mCuts.length + 1) * (tCuts.length + 1)
      = tCuts.length * (mCuts.length + 1) + (mCuts.length + 1) := by
      rw [Nat.mul_comm, Nat.succ_mul]
   omega

theorem mode1StaircaseCell_lt (mCuts tCuts : List Int) (m t : Int) :
   mode1StaircaseCell mCuts tCuts m t < (mCuts.length + 1) * (tCuts.length + 1) := by
   unfold mode1StaircaseCell
   have hm := bandIndex_le_length mCuts m
   have ht := bandIndex_le_length tCuts t
   have hmul : bandIndex mCuts m * (tCuts.length + 1) <= mCuts.length * (tCuts.length + 1) :=
      Nat.mul_le_mul_right _ hm
   have hexp : (mCuts.length + 1) * (tCuts.length + 1)
      = mCuts.length * (tCuts.length + 1) + (tCuts.length + 1) := by
      rw [Nat.succ_mul]
   omega

/-- Theorem 2a: `LeafEventStaircase` soundness. -/
theorem leafEventStaircase_sound
   (mCuts tCuts : List Int) (cells : List Nat) (cancel other actual : Nat) (m t : Int)
   (hcell : actual <= cellAt cells (mode1StaircaseCell mCuts tCuts m t) + other) :
   actual <= Nat.max (listMax cells) cancel + other :=
   effectivePeak_bounds_scoreline cells _ cancel other actual hcell

/-- Strictly increasing cut list predicate. -/
def CutsSorted : List Int → Prop
   | [] => True
   | c :: rest => (∀ r ∈ rest, c < r) ∧ CutsSorted rest

/-- Exact band-crossing lemma on strictly sorted `cuts`: two integers in the same band lie on the
same side of EVERY cut `k ∈ cuts`. -/
theorem band_same_side_of_cut (cuts : List Int) (x y k : Int)
   (hsorted : CutsSorted cuts)
   (hband : bandIndex cuts x = bandIndex cuts y)
   (hk : k ∈ cuts) :
   (x <= k) ↔ (y <= k) := by
   induction cuts with
   | nil => cases hk
   | cons c rest ih =>
      rcases hsorted with ⟨hlt, hrestSorted⟩
      simp only [bandIndex] at hband
      cases hk with
      | head =>
         by_cases hx : x <= k <;> by_cases hy : y <= k
         · exact ⟨fun _ => hy, fun _ => hx⟩
         · simp only [hx, hy, ↓reduceIte] at hband; omega
         · simp only [hx, hy, ↓reduceIte] at hband; omega
         · exact ⟨fun h => absurd h hx, fun h => absurd h hy⟩
      | tail _ hmem =>
         have hck : c < k := hlt k hmem
         by_cases hx : x <= c <;> by_cases hy : y <= c
         · constructor <;> intro _ <;> omega
         · simp only [hx, hy, ↓reduceIte] at hband; omega
         · simp only [hx, hy, ↓reduceIte] at hband; omega
         · simp only [hx, hy, ↓reduceIte] at hband
           exact ih hrestSorted (by omega) hmem

/-- Exact required cuts predicate matching `netting_grids::staircase_cuts_for_market`. -/
def hasHalfCuts (cuts : List Int) (negLineH : Int) (nonneg : Bool) : Prop :=
   if Int.emod negLineH 2 ≠ 0 then
      Int.ediv (negLineH - 1) 2 ∈ cuts
   else
      let p : Int := Int.ediv negLineH 2
      if nonneg = true ∧ p <= 0 then
         (0 : Int) ∈ cuts
      else
         (p - 1) ∈ cuts ∧ p ∈ cuts

def hasQuarterCuts (cuts : List Int) (q : Int) (nonneg : Bool) : Prop :=
   let rem := Int.emod q 4
   if rem = 0 then
      let p := Int.ediv q 4
      if nonneg = true ∧ p <= 0 then (0 : Int) ∈ cuts else (p - 1) ∈ cuts ∧ p ∈ cuts
   else if rem = 2 then
      Int.ediv (q - 2) 4 ∈ cuts
   else if rem = 1 then
      let m0 := Int.ediv (q - 1) 4
      if nonneg = true ∧ m0 <= 0 then (0 : Int) ∈ cuts else (m0 - 1) ∈ cuts ∧ m0 ∈ cuts
   else
      let m0 := Int.ediv (q + 1) 4
      if nonneg = true ∧ m0 <= 0 then (0 : Int) ∈ cuts else (m0 - 1) ∈ cuts ∧ m0 ∈ cuts

/-- Half-point market band-invariance. -/
theorem evalHalfDiff_band_invariant
   (cuts : List Int) (lineH x y : Int) (side : Nat) (nonneg : Bool)
   (hsorted : CutsSorted cuts)
   (hband : bandIndex cuts x = bandIndex cuts y)
   (hnn : nonneg = true → 0 <= x ∧ 0 <= y)
   (hcuts : hasHalfCuts cuts (-lineH) nonneg) :
   evalHalfDiff (2 * x + lineH) side = evalHalfDiff (2 * y + lineH) side := by
   unfold hasHalfCuts at hcuts
   have ⟨hdiv2, hmod0, hmod2⟩ := ediv2_spec (-lineH)
   by_cases heven : Int.emod (-lineH) 2 = 0
   · simp only [ne_eq, heven, not_true_eq_false, ↓reduceIte] at hcuts
     by_cases hnp : nonneg = true ∧ Int.ediv (-lineH) 2 <= 0
     · simp only [hnp, and_self, ↓reduceIte] at hcuts
       have ⟨hx0, hy0⟩ := hnn hnp.1
       have h0 := band_same_side_of_cut cuts x y 0 hsorted hband hcuts
       exact evalHalfDiff_eq_of_iff _ _ side (by omega) (by omega)
     · simp only [hnp, ↓reduceIte] at hcuts
       have h1 := band_same_side_of_cut cuts x y (Int.ediv (-lineH) 2 - 1) hsorted hband hcuts.1
       have h2 := band_same_side_of_cut cuts x y (Int.ediv (-lineH) 2) hsorted hband hcuts.2
       exact evalHalfDiff_eq_of_iff _ _ side (by omega) (by omega)
   · simp only [ne_eq, heven, not_false_eq_true, ↓reduceIte] at hcuts
     have ⟨hdiv2b, hmod0b, hmod2b⟩ := ediv2_spec (-lineH - 1)
     have hsame := band_same_side_of_cut cuts x y (Int.ediv (-lineH - 1) 2) hsorted hband hcuts
     exact evalHalfDiff_eq_of_iff _ _ side (by omega) (by omega)

/-- Quarter-ball market band-invariance. -/
theorem evalQuarterDiff_band_invariant
   (cuts : List Int) (q x y : Int) (side : Nat) (nonneg : Bool)
   (hsorted : CutsSorted cuts)
   (hband : bandIndex cuts x = bandIndex cuts y)
   (hnn : nonneg = true → 0 <= x ∧ 0 <= y)
   (hcuts : hasQuarterCuts cuts q nonneg) :
   evalQuarterDiff (4 * x - q) side = evalQuarterDiff (4 * y - q) side := by
   unfold hasQuarterCuts at hcuts
   dsimp only at hcuts
   have ⟨hdiv4, hmod0, hmod4⟩ := ediv4_spec q
   by_cases hr0 : Int.emod q 4 = 0
   · simp only [hr0, ↓reduceIte] at hcuts
     by_cases hnp : nonneg = true ∧ Int.ediv q 4 <= 0
     · simp only [hnp, and_self, ↓reduceIte] at hcuts
       have ⟨hx0, hy0⟩ := hnn hnp.1
       have h0 := band_same_side_of_cut cuts x y 0 hsorted hband hcuts
       exact evalQuarterDiff_eq_of_iff _ _ side (by omega) (by omega) (by omega) (by omega)
     · simp only [hnp, ↓reduceIte] at hcuts
       have h1 := band_same_side_of_cut cuts x y (Int.ediv q 4 - 1) hsorted hband hcuts.1
       have h2 := band_same_side_of_cut cuts x y (Int.ediv q 4) hsorted hband hcuts.2
       exact evalQuarterDiff_eq_of_iff _ _ side (by omega) (by omega) (by omega) (by omega)
   · simp only [hr0, ↓reduceIte] at hcuts
     by_cases hr2 : Int.emod q 4 = 2
     · simp only [hr2, ↓reduceIte] at hcuts
       have ⟨hdiv4b, hmod0b, hmod4b⟩ := ediv4_spec (q - 2)
       have hsame := band_same_side_of_cut cuts x y (Int.ediv (q - 2) 4) hsorted hband hcuts
       exact evalQuarterDiff_eq_of_iff _ _ side (by omega) (by omega) (by omega) (by omega)
     · simp only [hr2, ↓reduceIte] at hcuts
       by_cases hr1 : Int.emod q 4 = 1
       · simp only [hr1, ↓reduceIte] at hcuts
         have ⟨hdiv4b, hmod0b, hmod4b⟩ := ediv4_spec (q - 1)
         by_cases hnp : nonneg = true ∧ Int.ediv (q - 1) 4 <= 0
         · simp only [hnp, and_self, ↓reduceIte] at hcuts
           have ⟨hx0, hy0⟩ := hnn hnp.1
           have h0 := band_same_side_of_cut cuts x y 0 hsorted hband hcuts
           exact evalQuarterDiff_eq_of_iff _ _ side (by omega) (by omega) (by omega) (by omega)
         · simp only [hnp, ↓reduceIte] at hcuts
           have h1 := band_same_side_of_cut cuts x y (Int.ediv (q - 1) 4 - 1) hsorted hband hcuts.1
           have h2 := band_same_side_of_cut cuts x y (Int.ediv (q - 1) 4) hsorted hband hcuts.2
           exact evalQuarterDiff_eq_of_iff _ _ side (by omega) (by omega) (by omega) (by omega)
       · simp only [hr1, ↓reduceIte] at hcuts
         have ⟨hdiv4b, hmod0b, hmod4b⟩ := ediv4_spec (q + 1)
         by_cases hnp : nonneg = true ∧ Int.ediv (q + 1) 4 <= 0
         · simp only [hnp, and_self, ↓reduceIte] at hcuts
           have ⟨hx0, hy0⟩ := hnn hnp.1
           have h0 := band_same_side_of_cut cuts x y 0 hsorted hband hcuts
           exact evalQuarterDiff_eq_of_iff _ _ side (by omega) (by omega) (by omega) (by omega)
         · simp only [hnp, ↓reduceIte] at hcuts
           have h1 := band_same_side_of_cut cuts x y (Int.ediv (q + 1) 4 - 1) hsorted hband hcuts.1
           have h2 := band_same_side_of_cut cuts x y (Int.ediv (q + 1) 4) hsorted hband hcuts.2
           exact evalQuarterDiff_eq_of_iff _ _ side (by omega) (by omega) (by omega) (by omega)

/-- Exact required cuts predicate for `staircase_cuts_for_market`. -/
def staircaseHasMarketCuts (mCuts tCuts : List Int) (mkt : Nat) : Prop :=
   if mkt = 0 ∨ mkt = 1 ∨ mkt = 5 then
      (-1 : Int) ∈ mCuts ∧ (0 : Int) ∈ mCuts
   else if 51 <= mkt ∧ mkt <= 99 then
      hasQuarterCuts tCuts ((mkt : Int) - 50) true
   else if 100 <= mkt ∧ mkt <= 299 then
      hasHalfCuts mCuts (-((mkt : Int) - 200)) false
   else if 300 <= mkt ∧ mkt <= 499 then
      hasQuarterCuts mCuts (-((mkt : Int) - 400)) false
   else if 1000 <= mkt ∧ mkt <= 1999 then
      hasHalfCuts tCuts ((mkt : Int) - 1000) true
   else if 5000 <= mkt ∧ mkt <= 5999 then
      (-1 : Int) ∈ mCuts ∧ (0 : Int) ∈ mCuts ∧ hasHalfCuts tCuts ((mkt : Int) - 5000) true
   else
      False

private theorem margin_1x2_eq (m m' : Int)
   (hNeg : m <= -1 ↔ m' <= -1) (hZero : m <= 0 ↔ m' <= 0) :
   (if m > 0 then 0 else if m < 0 then 1 else 2) =
      (if m' > 0 then 0 else if m' < 0 then 1 else 2) := by
   by_cases g : m > 0
   · simp only [g, show m' > 0 by omega, ↓reduceIte]
   · by_cases l : m < 0
     · simp only [g, l, show ¬ (m' > 0) by omega, show m' < 0 by omega, ↓reduceIte]
     · simp only [g, l, show ¬ (m' > 0) by omega, show ¬ (m' < 0) by omega, ↓reduceIte]

/-- Theorem 2b (Exact Staircase Band-Invariance): For EVERY staircase-eligible market `mkt` whose
required cuts appear in sorted `(mCuts, tCuts)`, any two worlds `(m, t)` and `(m', t')` (`t, t' >= 0`)
landing in the same `(marginBand, totalBand)` cell evaluate `evalMarginTotalMarket` identically. -/
theorem staircaseBand_invariant
   (mCuts tCuts : List Int) (mkt side : Nat) (m t m' t' : Int)
   (hmSorted : CutsSorted mCuts) (htSorted : CutsSorted tCuts)
   (hmBand : bandIndex mCuts m = bandIndex mCuts m')
   (htBand : bandIndex tCuts t = bandIndex tCuts t')
   (htNonneg : 0 <= t ∧ 0 <= t')
   (hcuts : staircaseHasMarketCuts mCuts tCuts mkt) :
   evalMarginTotalMarket mkt side m t = evalMarginTotalMarket mkt side m' t' := by
   unfold staircaseHasMarketCuts at hcuts
   by_cases h015 : mkt = 0 ∨ mkt = 1 ∨ mkt = 5
   · simp only [h015, ↓reduceIte] at hcuts
     have hNeg := band_same_side_of_cut mCuts m m' (-1) hmSorted hmBand hcuts.1
     have hZero := band_same_side_of_cut mCuts m m' 0 hmSorted hmBand hcuts.2
     rcases h015 with rfl | rfl | rfl
     · unfold evalMarginTotalMarket
       simp only [↓reduceIte]
       by_cases hm0 : m = 0
       · simp only [hm0, show m' = 0 by omega, ↓reduceIte]
       · simp only [hm0, show m' ≠ 0 by omega, ↓reduceIte]
         exact ite_prop_congr (by omega) _ _
     · unfold evalMarginTotalMarket
       simp only [show (1 : Nat) ≠ 0 by omega, ↓reduceIte, margin_1x2_eq m m' hNeg hZero]
     · unfold evalMarginTotalMarket
       simp only [show (5 : Nat) ≠ 0 by omega, show (5 : Nat) ≠ 1 by omega, ↓reduceIte]
       by_cases hs0 : side = 0
       · subst hs0; simp only [↓reduceIte]; exact ite_prop_congr (by omega) _ _
       · by_cases hs1 : side = 1
         · subst hs1; simp only [show (1 : Nat) ≠ 0 by omega, ↓reduceIte]; exact ite_prop_congr (by omega) _ _
         · simp only [hs0, hs1, ↓reduceIte]; exact ite_prop_congr (by omega) _ _
   · simp only [h015, ↓reduceIte] at hcuts
     have hne0 : mkt ≠ 0 := fun h => h015 (Or.inl h)
     have hne1 : mkt ≠ 1 := fun h => h015 (Or.inr (Or.inl h))
     have hne5 : mkt ≠ 5 := fun h => h015 (Or.inr (Or.inr h))
     by_cases h51 : 51 <= mkt ∧ mkt <= 99
     · simp only [h51, and_self, ↓reduceIte] at hcuts
       unfold evalMarginTotalMarket
       simp only [hne0, hne1, hne5, h51, and_self, ↓reduceIte]
       exact evalQuarterDiff_band_invariant tCuts ((mkt : Int) - 50) t t' side true htSorted htBand
          (fun _ => htNonneg) hcuts
     · simp only [h51, ↓reduceIte] at hcuts
       by_cases h100 : 100 <= mkt ∧ mkt <= 299
       · simp only [h100, and_self, ↓reduceIte] at hcuts
         unfold evalMarginTotalMarket
         simp only [hne0, hne1, hne5, h51, h100, and_self, ↓reduceIte]
         exact evalHalfDiff_band_invariant mCuts ((mkt : Int) - 200) m m' side false hmSorted hmBand
            (fun h => absurd h (by decide)) hcuts
       · simp only [h100, ↓reduceIte] at hcuts
         by_cases h300 : 300 <= mkt ∧ mkt <= 499
         · simp only [h300, and_self, ↓reduceIte] at hcuts
           unfold evalMarginTotalMarket
           simp only [hne0, hne1, hne5, h51, h100, h300, and_self, ↓reduceIte]
           have hq := evalQuarterDiff_band_invariant mCuts (-((mkt : Int) - 400)) m m' side false hmSorted hmBand
              (fun h => absurd h (by decide)) hcuts
           have e1 : 4 * m + ((mkt : Int) - 400) = 4 * m - -((mkt : Int) - 400) := by omega
           have e2 : 4 * m' + ((mkt : Int) - 400) = 4 * m' - -((mkt : Int) - 400) := by omega
           rw [e1, e2]; exact hq
         · simp only [h300, ↓reduceIte] at hcuts
           by_cases h1000 : 1000 <= mkt ∧ mkt <= 1999
           · simp only [h1000, and_self, ↓reduceIte] at hcuts
             unfold evalMarginTotalMarket
             simp only [hne0, hne1, hne5, h51, h100, h300, h1000, and_self, ↓reduceIte]
             have hNeg : -(-((mkt : Int) - 1000)) = (mkt : Int) - 1000 := by omega
             have hh := evalHalfDiff_band_invariant tCuts (-((mkt : Int) - 1000)) t t' side true htSorted htBand
                (fun _ => htNonneg) (by rw [hNeg]; exact hcuts)
             have e1 : 2 * t - ((mkt : Int) - 1000) = 2 * t + -((mkt : Int) - 1000) := by omega
             have e2 : 2 * t' - ((mkt : Int) - 1000) = 2 * t' + -((mkt : Int) - 1000) := by omega
             rw [e1, e2]; exact hh
           · simp only [h1000, ↓reduceIte] at hcuts
             by_cases h5000 : 5000 <= mkt ∧ mkt <= 5999
             · simp only [h5000, and_self, ↓reduceIte] at hcuts
               unfold evalMarginTotalMarket
               simp only [hne0, hne1, hne5, h51, h100, h300, h1000, h5000, and_self, ↓reduceIte]
               have hNeg := band_same_side_of_cut mCuts m m' (-1) hmSorted hmBand hcuts.1
               have hZero := band_same_side_of_cut mCuts m m' 0 hmSorted hmBand hcuts.2.1
               rw [margin_1x2_eq m m' hNeg hZero]
               by_cases hres : (if m' > 0 then 0 else if m' < 0 then 1 else 2) = side % 3
               · simp only [ne_eq, hres, not_true_eq_false, ↓reduceIte]
                 have hNegL : -(-((mkt : Int) - 5000)) = (mkt : Int) - 5000 := by omega
                 have hh := evalHalfDiff_band_invariant tCuts (-((mkt : Int) - 5000)) t t' 0 true htSorted htBand
                    (fun _ => htNonneg) (by rw [hNegL]; exact hcuts.2.2)
                 have e1 : 2 * t + -((mkt : Int) - 5000) = 2 * t - ((mkt : Int) - 5000) := by omega
                 have e2 : 2 * t' + -((mkt : Int) - 5000) = 2 * t' - ((mkt : Int) - 5000) := by omega
                 rw [e1, e2] at hh
                 have ⟨hzIff, hpIff⟩ := evalHalfDiff_zero_iff _ _ hh
                 by_cases hz : 2 * t - ((mkt : Int) - 5000) = 0
                 · simp only [hz, hzIff.mp hz, ↓reduceIte]
                 · simp only [hz, show ¬ (2 * t' - ((mkt : Int) - 5000) = 0) from fun h => hz (hzIff.mpr h), ↓reduceIte]
                   exact ite_prop_congr (by rw [hpIff]) _ _
               · simp only [ne_eq, hres, not_false_eq_true, ↓reduceIte]
             · simp only [h5000, ↓reduceIte] at hcuts

/-- Exact mirror of `portfolio_verifier::target_margin_bounds`. -/
def targetMarginBounds (mkt winSide : Nat) : Option (Option Int × Option Int) :=
   if mkt = 0 then
      if winSide = 0 then some (some 1, none)
      else if winSide = 1 then some (none, some (-1))
      else none
   else if mkt = 1 then
      if winSide = 0 then some (some 1, none)
      else if winSide = 1 then some (none, some (-1))
      else if winSide = 2 then some (some 0, some 0)
      else none
   else if 100 <= mkt ∧ mkt <= 299 then
      let lineH : Int := (mkt : Int) - 200
      if winSide = 0 then some (some (Int.ediv (2 - lineH) 2), none)
      else if winSide = 1 then some (none, some (Int.ediv (-1 - lineH) 2))
      else none
   else none

/-- Exact mirror of `portfolio_verifier::leg_loses_on_margin_bounds`. -/
def legLosesOnMarginBounds (mkt side : Nat) (mLo mHi : Option Int) : Bool :=
   if mkt = 0 then
      if side = 0 then match mHi with | some h => decide (h <= -1) | none => false
      else if side = 1 then match mLo with | some l => decide (l >= 1) | none => false
      else false
   else if mkt = 1 then
      if side = 0 then match mHi with | some h => decide (h <= 0) | none => false
      else if side = 1 then match mLo with | some l => decide (l >= 0) | none => false
      else if side = 2 then
         (match mLo with | some l => decide (l >= 1) | none => false) ||
         (match mHi with | some h => decide (h <= -1) | none => false)
      else false
   else if mkt = 5 then
      if side = 0 then match mLo with | some l => decide (l >= 1) | none => false
      else if side = 1 then match mHi with | some h => decide (h <= -1) | none => false
      else if side = 2 then decide (mLo = some 0 ∧ mHi = some 0)
      else false
   else if 100 <= mkt ∧ mkt <= 299 then
      let legLh : Int := (mkt : Int) - 200
      if side = 0 then match mHi with | some h => decide (2 * h + legLh < 0) | none => false
      else if side = 1 then match mLo with | some l => decide (2 * l + legLh > 0) | none => false
      else false
   else false

/-- Exact mirror of `portfolio_verifier::target_total_bounds`. -/
def targetTotalBounds (mkt winSide : Nat) : Option (Option Int × Option Int) :=
   if 1000 <= mkt ∧ mkt <= 1999 then
      let lineH : Int := (mkt : Int) - 1000
      if winSide = 0 then some (some (Int.ediv (lineH + 2) 2), none)
      else if winSide = 1 then some (none, some (Int.ediv (lineH - 1) 2))
      else none
   else none

/-- Exact mirror of `portfolio_verifier::leg_loses_on_total_bounds`. -/
def legLosesOnTotalBounds (mkt side : Nat) (tLo tHi : Option Int) : Bool :=
   if 1000 <= mkt ∧ mkt <= 1999 then
      let legLh : Int := (mkt : Int) - 1000
      if side = 0 then match tHi with | some h => decide (2 * h < legLh) | none => false
      else if side = 1 then match tLo with | some l => decide (2 * l > legLh) | none => false
      else false
   else false

private theorem evalHalfDiff_won_side0 (d : Int) (h : evalHalfDiff d 0 = .won) : d > 0 := by
   unfold evalHalfDiff at h
   by_cases hp : d > 0
   · exact hp
   · by_cases hz : d = 0 <;> simp [hp, hz] at h

private theorem evalHalfDiff_won_side1 (d : Int) (h : evalHalfDiff d 1 = .won) : d < 0 := by
   unfold evalHalfDiff at h
   by_cases hp : d > 0
   · simp [hp] at h
   · by_cases hz : d = 0
     · simp [hz] at h
     · omega

/-- Theorem 2c: `targetMarginBounds` is sound against `evalScoreMarket`. -/
theorem targetMarginBounds_sound
   (mkt winSide h a : Nat) (mLo mHi : Option Int)
   (hb : targetMarginBounds mkt winSide = some (mLo, mHi))
   (hwon : evalScoreMarket mkt winSide h a = .won) :
   inBounds ((h : Int) - (a : Int)) mLo mHi := by
   unfold targetMarginBounds at hb
   by_cases h0 : mkt = 0
   · subst h0; simp only [↓reduceIte] at hb
     unfold evalScoreMarket at hwon; simp only [↓reduceIte] at hwon
     by_cases s0 : winSide = 0
     · subst s0; simp only [↓reduceIte, Option.some.injEq, Prod.mk.injEq] at hb
       rcases hb with ⟨rfl, rfl⟩
       unfold inBounds; refine ⟨?_, trivial⟩
       by_cases he : h = a
       · simp [he] at hwon
       · by_cases hg : h > a
         · omega
         · simp [he, hg] at hwon
     · by_cases s1 : winSide = 1
       · subst s1; simp only [show (1 : Nat) ≠ 0 by omega, ↓reduceIte, Option.some.injEq, Prod.mk.injEq] at hb
         rcases hb with ⟨rfl, rfl⟩
         unfold inBounds; refine ⟨trivial, ?_⟩
         by_cases he : h = a
         · simp [he] at hwon
         · by_cases hl : a > h
           · omega
           · simp [he, hl] at hwon
       · simp [s0, s1] at hb
   · simp only [h0, ↓reduceIte] at hb
     by_cases h1 : mkt = 1
     · subst h1; simp only [↓reduceIte] at hb
       unfold evalScoreMarket at hwon; simp only [show (1 : Nat) ≠ 0 by omega, ↓reduceIte] at hwon
       by_cases s0 : winSide = 0
       · subst s0; simp only [↓reduceIte, Option.some.injEq, Prod.mk.injEq] at hb
         rcases hb with ⟨rfl, rfl⟩
         unfold inBounds; refine ⟨?_, trivial⟩
         by_cases hg : h > a
         · omega
         · by_cases hl : a > h <;> simp [hg, hl] at hwon
       · by_cases s1 : winSide = 1
         · subst s1; simp only [show (1 : Nat) ≠ 0 by omega, ↓reduceIte, Option.some.injEq, Prod.mk.injEq] at hb
           rcases hb with ⟨rfl, rfl⟩
           unfold inBounds; refine ⟨trivial, ?_⟩
           by_cases hg : h > a
           · simp [hg] at hwon
           · by_cases hl : a > h
             · omega
             · simp [hg, hl] at hwon
         · by_cases s2 : winSide = 2
           · subst s2; simp only [show (2 : Nat) ≠ 0 by omega, show (2 : Nat) ≠ 1 by omega, ↓reduceIte,
                Option.some.injEq, Prod.mk.injEq] at hb
             rcases hb with ⟨rfl, rfl⟩
             unfold inBounds
             by_cases hg : h > a
             · simp [hg] at hwon
             · by_cases hl : a > h
               · simp [hg, hl] at hwon
               · omega
           · simp [s0, s1, s2] at hb
     · simp only [h1, ↓reduceIte] at hb
       by_cases h100 : 100 <= mkt ∧ mkt <= 299
       · simp only [h100, and_self, ↓reduceIte] at hb
         rw [evalScoreMarket_spread mkt winSide h a h100] at hwon
         by_cases s0 : winSide = 0
         · subst s0; simp only [↓reduceIte, Option.some.injEq, Prod.mk.injEq] at hb
           rcases hb with ⟨rfl, rfl⟩
           have hd := evalHalfDiff_won_side0 _ hwon
           have ⟨hdiv, hmod0, hmod2⟩ := ediv2_spec (2 - ((mkt : Int) - 200))
           unfold inBounds; exact ⟨by omega, trivial⟩
         · by_cases s1 : winSide = 1
           · subst s1; simp only [show (1 : Nat) ≠ 0 by omega, ↓reduceIte, Option.some.injEq, Prod.mk.injEq] at hb
             rcases hb with ⟨rfl, rfl⟩
             have hd := evalHalfDiff_won_side1 _ hwon
             have ⟨hdiv, hmod0, hmod2⟩ := ediv2_spec (-1 - ((mkt : Int) - 200))
             unfold inBounds; exact ⟨trivial, by omega⟩
           · simp [s0, s1] at hb
       · simp [h100] at hb

/-- Theorem 2d: `legLosesOnMarginBounds` is sound against `evalScoreMarket`. -/
theorem legLosesOnMarginBounds_sound
   (mkt side h a : Nat) (mLo mHi : Option Int)
   (hm : inBounds ((h : Int) - (a : Int)) mLo mHi)
   (hloses : legLosesOnMarginBounds mkt side mLo mHi = true) :
   evalScoreMarket mkt side h a = .lost := by
   unfold inBounds at hm; rcases hm with ⟨hmLo, hmHi⟩
   unfold legLosesOnMarginBounds at hloses
   by_cases h0 : mkt = 0
   · subst h0; simp only [↓reduceIte] at hloses
     unfold evalScoreMarket; simp only [↓reduceIte]
     by_cases s0 : side = 0
     · subst s0; simp only [↓reduceIte] at hloses
       cases mHi with
       | none => contradiction
       | some u =>
          simp only [decide_eq_true_eq] at hloses; dsimp only at hmHi
          simp only [show h ≠ a by omega, show ¬ (h > a) by omega, false_and,
             show (0 : Nat) ≠ 1 by omega, and_false, or_self, ↓reduceIte]
     · by_cases s1 : side = 1
       · subst s1; simp only [show (1 : Nat) ≠ 0 by omega, ↓reduceIte] at hloses
         cases mLo with
         | none => contradiction
         | some l =>
            simp only [decide_eq_true_eq] at hloses; dsimp only at hmLo
            simp only [show h ≠ a by omega, show (1 : Nat) ≠ 0 by omega, and_false,
               show ¬ (a > h) by omega, false_and, or_self, ↓reduceIte]
       · simp [s0, s1] at hloses
   · simp only [h0, ↓reduceIte] at hloses
     by_cases h1 : mkt = 1
     · subst h1; simp only [↓reduceIte] at hloses
       unfold evalScoreMarket; simp only [show (1 : Nat) ≠ 0 by omega, ↓reduceIte]
       by_cases s0 : side = 0
       · subst s0; simp only [↓reduceIte] at hloses
         cases mHi with
         | none => contradiction
         | some u =>
            simp only [decide_eq_true_eq] at hloses; dsimp only at hmHi
            by_cases hl : a > h
            · simp only [show ¬ (h > a) by omega, hl, ↓reduceIte]; rfl
            · simp only [show ¬ (h > a) by omega, hl, ↓reduceIte]; rfl
       · by_cases s1 : side = 1
         · subst s1; simp only [show (1 : Nat) ≠ 0 by omega, ↓reduceIte] at hloses
           cases mLo with
           | none => contradiction
           | some l =>
              simp only [decide_eq_true_eq] at hloses; dsimp only at hmLo
              by_cases hg : h > a
              · simp only [hg, ↓reduceIte]; rfl
              · simp only [hg, show ¬ (a > h) by omega, ↓reduceIte]; rfl
         · by_cases s2 : side = 2
           · subst s2; simp only [show (2 : Nat) ≠ 0 by omega, show (2 : Nat) ≠ 1 by omega, ↓reduceIte] at hloses
             rw [Bool.or_eq_true] at hloses
             rcases hloses with hL | hH
             · cases mLo with
               | none => contradiction
               | some l =>
                  simp only [decide_eq_true_eq] at hL; dsimp only at hmLo
                  simp only [show h > a by omega, ↓reduceIte]; rfl
             · cases mHi with
               | none => contradiction
               | some u =>
                  simp only [decide_eq_true_eq] at hH; dsimp only at hmHi
                  simp only [show ¬ (h > a) by omega, show a > h by omega, ↓reduceIte]; rfl
           · simp [s0, s1, s2] at hloses
     · simp only [h1, ↓reduceIte] at hloses
       by_cases h5 : mkt = 5
       · subst h5; simp only [↓reduceIte] at hloses
         unfold evalScoreMarket
         simp only [show (5 : Nat) ≠ 0 by omega, show (5 : Nat) ≠ 1 by omega, show (5 : Nat) ≠ 4 by omega, ↓reduceIte]
         by_cases s0 : side = 0
         · subst s0; simp only [↓reduceIte] at hloses
           cases mLo with
           | none => contradiction
           | some l =>
              simp only [decide_eq_true_eq] at hloses; dsimp only at hmLo
              simp only [show ¬ (a >= h) by omega, ↓reduceIte]
         · by_cases s1 : side = 1
           · subst s1; simp only [show (1 : Nat) ≠ 0 by omega, ↓reduceIte] at hloses
             cases mHi with
             | none => contradiction
             | some u =>
                simp only [decide_eq_true_eq] at hloses; dsimp only at hmHi
                simp only [show (1 : Nat) ≠ 0 by omega, show ¬ (h >= a) by omega, ↓reduceIte]
           · by_cases s2 : side = 2
             · subst s2; simp only [show (2 : Nat) ≠ 0 by omega, show (2 : Nat) ≠ 1 by omega, ↓reduceIte] at hloses
               simp only [decide_eq_true_eq] at hloses
               rcases hloses with ⟨rfl, rfl⟩
               dsimp only at hmLo hmHi
               simp only [show (2 : Nat) ≠ 0 by omega, show (2 : Nat) ≠ 1 by omega,
                  show ¬ (h ≠ a) by omega, ↓reduceIte]
             · simp [s0, s1, s2] at hloses
       · simp only [h5, ↓reduceIte] at hloses
         by_cases h100 : 100 <= mkt ∧ mkt <= 299
         · simp only [h100, and_self, ↓reduceIte] at hloses
           rw [evalScoreMarket_spread mkt side h a h100]
           by_cases s0 : side = 0
           · subst s0; simp only [↓reduceIte] at hloses
             cases mHi with
             | none => contradiction
             | some u =>
                simp only [decide_eq_true_eq] at hloses; dsimp only at hmHi
                rw [evalHalfDiff_neg _ _ (by omega)]; rfl
           · by_cases s1 : side = 1
             · subst s1; simp only [show (1 : Nat) ≠ 0 by omega, ↓reduceIte] at hloses
               cases mLo with
               | none => contradiction
               | some l =>
                  simp only [decide_eq_true_eq] at hloses; dsimp only at hmLo
                  rw [evalHalfDiff_pos _ _ (by omega)]; rfl
             · simp [s0, s1] at hloses
         · simp [h100] at hloses

/-- Theorem 2e: `targetTotalBounds` is sound against `evalScoreMarket`. -/
theorem targetTotalBounds_sound
   (mkt winSide h a : Nat) (tLo tHi : Option Int)
   (hb : targetTotalBounds mkt winSide = some (tLo, tHi))
   (hwon : evalScoreMarket mkt winSide h a = .won) :
   inBounds ((h : Int) + (a : Int)) tLo tHi := by
   unfold targetTotalBounds at hb
   by_cases h1000 : 1000 <= mkt ∧ mkt <= 1999
   · simp only [h1000, and_self, ↓reduceIte] at hb
     rw [evalScoreMarket_total mkt winSide h a h1000] at hwon
     by_cases s0 : winSide = 0
     · subst s0; simp only [↓reduceIte, Option.some.injEq, Prod.mk.injEq] at hb
       rcases hb with ⟨rfl, rfl⟩
       have hd := evalHalfDiff_won_side0 _ hwon
       have ⟨hdiv, hmod0, hmod2⟩ := ediv2_spec (((mkt : Int) - 1000) + 2)
       unfold inBounds; exact ⟨by omega, trivial⟩
     · by_cases s1 : winSide = 1
       · subst s1; simp only [show (1 : Nat) ≠ 0 by omega, ↓reduceIte, Option.some.injEq, Prod.mk.injEq] at hb
         rcases hb with ⟨rfl, rfl⟩
         have hd := evalHalfDiff_won_side1 _ hwon
         have ⟨hdiv, hmod0, hmod2⟩ := ediv2_spec (((mkt : Int) - 1000) - 1)
         unfold inBounds; exact ⟨trivial, by omega⟩
       · simp [s0, s1] at hb
   · simp [h1000] at hb

/-- Theorem 2f: `legLosesOnTotalBounds` is sound against `evalScoreMarket`. -/
theorem legLosesOnTotalBounds_sound
   (mkt side h a : Nat) (tLo tHi : Option Int)
   (ht : inBounds ((h : Int) + (a : Int)) tLo tHi)
   (hloses : legLosesOnTotalBounds mkt side tLo tHi = true) :
   evalScoreMarket mkt side h a = .lost := by
   unfold inBounds at ht; rcases ht with ⟨htLo, htHi⟩
   unfold legLosesOnTotalBounds at hloses
   by_cases h1000 : 1000 <= mkt ∧ mkt <= 1999
   · simp only [h1000, and_self, ↓reduceIte] at hloses
     rw [evalScoreMarket_total mkt side h a h1000]
     by_cases s0 : side = 0
     · subst s0; simp only [↓reduceIte] at hloses
       cases tHi with
       | none => contradiction
       | some u =>
          simp only [decide_eq_true_eq] at hloses; dsimp only at htHi
          rw [evalHalfDiff_neg _ _ (by omega)]; rfl
     · by_cases s1 : side = 1
       · subst s1; simp only [show (1 : Nat) ≠ 0 by omega, ↓reduceIte] at hloses
         cases tLo with
         | none => contradiction
         | some l =>
            simp only [decide_eq_true_eq] at hloses; dsimp only at htLo
            rw [evalHalfDiff_pos _ _ (by omega)]; rfl
       · simp [s0, s1] at hloses
   · simp [h1000] at hloses

/-- Combined `SplitMarket` implication soundness: whenever `(targetMkt, winSide)` wins at `(h, a)`
and `legLosesOnMarginBounds` or `legLosesOnTotalBounds` fires for `(legMkt, legSide)`, the leg
strictly evaluates to `BetOutcome.lost`. -/
theorem legLosesOnSplit_implication_sound
   (targetMkt winSide legMkt legSide h a : Nat)
   (hwon : evalScoreMarket targetMkt winSide h a = .won)
   (himp :
      (match targetMarginBounds targetMkt winSide with
       | some (mLo, mHi) => legLosesOnMarginBounds legMkt legSide mLo mHi
       | none => false) = true ∨
      (match targetTotalBounds targetMkt winSide with
       | some (tLo, tHi) => legLosesOnTotalBounds legMkt legSide tLo tHi
       | none => false) = true) :
   evalScoreMarket legMkt legSide h a = .lost := by
   rcases himp with hM | hT
   · cases hb : targetMarginBounds targetMkt winSide with
     | none => simp [hb] at hM
     | some p =>
        rcases p with ⟨mLo, mHi⟩
        simp [hb] at hM
        exact legLosesOnMarginBounds_sound legMkt legSide h a mLo mHi
           (targetMarginBounds_sound targetMkt winSide h a mLo mHi hb hwon) hM
   · cases hb : targetTotalBounds targetMkt winSide with
     | none => simp [hb] at hT
     | some p =>
        rcases p with ⟨tLo, tHi⟩
        simp [hb] at hT
        exact legLosesOnTotalBounds_sound legMkt legSide h a tLo tHi
           (targetTotalBounds_sound targetMkt winSide h a tLo tHi hb hwon) hT

-- ============================================================================
-- 3. Mode 1 `full_mask` + `mod_mask` + `stake_only_mask` DFS & Island Soundness
-- ============================================================================

/-- Abstract book row inside a Mode 1 portfolio. -/
structure Row (W : Type) where
   stake : Nat
   fullPayout : Nat
   modPayout : Nat
   actualPayout : W → Nat
   actual_le_full : ∀ w, actualPayout w <= fullPayout
   stake_le_full : stake <= fullPayout

/-- Per-row state inside a DFS `StackFrame`. -/
inductive RowMode where
   | dead
   | stakeOnly
   | modOnly
   | full

/-- Frame assignment for a finite list of island rows. -/
def Frame (n : Nat) := Fin n → RowMode

/-- Upper bound paid by row `r` under its `RowMode` in a frame. -/
def rowModeBound {W : Type} (r : Row W) (m : RowMode) : Nat :=
   match m with
   | .dead => 0
   | .stakeOnly => r.stake
   | .modOnly => r.modPayout
   | .full => r.fullPayout

/-- A frame is sound for world `w` if every row's actual payout in `w` is bounded by its mode. -/
def FrameSoundFor {W : Type} {n : Nat} (rows : Fin n → Row W) (f : Frame n) (w : W) : Prop :=
   ∀ i : Fin n, (rows i).actualPayout w <= rowModeBound (rows i) (f i)

/-- Exact mirror of `account_portfolio::leg_is_rollbackable`. -/
def legIsRollbackable (rollbackDeadline sessionTs : Nat) : Bool :=
   decide (rollbackDeadline ≠ 0 ∧ sessionTs <= rollbackDeadline)

/-- Single-leg `SplitMarket` child transition for a losing leg. -/
def splitSingleLosingMode (rollbackDeadline sessionTs : Nat) : RowMode :=
   if legIsRollbackable rollbackDeadline sessionTs then .stakeOnly else .dead

/-- Theorem 3a (Concrete `SplitMarket` transition soundness). -/
theorem splitSingleLosingMode_sound
   {W : Type} (r : Row W) (w : W) (rollbackDeadline sessionTs : Nat) (wasRolledBack : Bool)
   (hAllowed : wasRolledBack = true → legIsRollbackable rollbackDeadline sessionTs = true)
   (hActual : r.actualPayout w = if wasRolledBack then r.stake else 0) :
   r.actualPayout w <= rowModeBound r (splitSingleLosingMode rollbackDeadline sessionTs) := by
   unfold splitSingleLosingMode
   cases hrb : wasRolledBack
   · simp only [hrb, Bool.false_eq_true, ↓reduceIte] at hActual
     rw [hActual]
     exact Nat.zero_le _
   · have hcan := hAllowed hrb
     simp only [hrb, ↓reduceIte] at hActual
     simp only [hcan, ↓reduceIte, rowModeBound]
     omega

/-- A live loser that may still be rolled back pays its stake in the rollback world, so marking
it `dead` (credited as `0`) is unsound whenever the stake is positive. -/
theorem rollbackable_loser_not_dead {W : Type} (r : Row W) (w : W)
   (hrb : r.actualPayout w = r.stake) (hpos : 0 < r.stake) :
   ¬ (r.actualPayout w <= rowModeBound r .dead) := by
   intro h
   simp only [rowModeBound] at h
   omega

/-- Sum of `f i` over `Fin n`. -/
def finSum : {n : Nat} → (Fin n → Nat) → Nat
   | 0, _ => 0
   | _ + 1, g => g 0 + finSum (fun i => g i.succ)

theorem finSum_le_finSum {n : Nat} (f g : Fin n → Nat) (h : ∀ i, f i <= g i) :
   finSum f <= finSum g := by
   induction n with
   | zero => exact Nat.le_refl 0
   | succ m ih =>
      simp only [finSum]
      have h0 : f 0 <= g 0 := h 0
      have hrest : finSum (fun i => f i.succ) <= finSum (fun i => g i.succ) :=
         ih (fun i => f i.succ) (fun i => g i.succ) (fun i => h i.succ)
      omega

/-- Verified DFS proof tree over an island of `n` rows. -/
inductive ProofTree (W : Type) (n : Nat) (rows : Fin n → Row W) (cap : Nat) : Frame n → Prop where
   | leafSum (f : Frame n)
      (hcap : finSum (fun i => rowModeBound (rows i) (f i)) <= cap) :
      ProofTree W n rows cap f
   | leafOracle (f : Frame n)
      (hcap : ∀ w, FrameSoundFor rows f w → finSum (fun i => (rows i).actualPayout w) <= cap) :
      ProofTree W n rows cap f
   | split (f : Frame n) (children : List (Frame n))
      (hcover : ∀ w, FrameSoundFor rows f w → ∃ c ∈ children, FrameSoundFor rows c w)
      (hsub : ∀ c ∈ children, ProofTree W n rows cap c) :
      ProofTree W n rows cap f

/-- Theorem 3b: Mode 1 DFS soundness. -/
theorem dfs_sound
   {W : Type} {n : Nat}
   {rows : Fin n → Row W}
   {cap : Nat}
   {f : Frame n}
   (hproof : ProofTree W n rows cap f) :
   ∀ w, FrameSoundFor rows f w → finSum (fun i => (rows i).actualPayout w) <= cap := by
   induction hproof with
   | leafSum f hcap =>
      intro w hsound
      have hle : finSum (fun i => (rows i).actualPayout w) <=
         finSum (fun i => rowModeBound (rows i) (f i)) :=
         finSum_le_finSum _ _ (fun i => hsound i)
      exact Nat.le_trans hle hcap
   | leafOracle f hcap =>
      exact hcap
   | split f children hcover _ ih =>
      intro w hsound
      rcases hcover w hsound with ⟨c, hcmem, hcsound⟩
      exact ih c hcmem w hcsound

/-- Root frame where every island row starts in `.full` is sound for every world `w`. -/
theorem rootFrame_sound {W : Type} {n : Nat} (rows : Fin n → Row W) (w : W) :
   FrameSoundFor rows (fun _ => RowMode.full) w := by
   intro i
   exact (rows i).actual_le_full w

/-- Sum over a list of natural numbers. -/
def listSum (xs : List Nat) : Nat :=
   xs.foldr (· + ·) 0

/-- Theorem 3c: Island subadditivity. -/
theorem island_cover_sound
   (islandCaps islandActuals : List Nat)
   (hlen : islandCaps.length = islandActuals.length)
   (hbound : ∀ i : Nat, islandActuals.getD i 0 <= islandCaps.getD i 0) :
   listSum islandActuals <= listSum islandCaps := by
   induction islandCaps generalizing islandActuals with
   | nil =>
      cases islandActuals with
      | nil => exact Nat.le_refl 0
      | cons _ _ => simp at hlen
   | cons c cs ih =>
      cases islandActuals with
      | nil => simp at hlen
      | cons a as =>
         simp only [listSum, List.foldr_cons]
         have h0 : a <= c := by
            have := hbound 0
            simpa using this
         have hlen' : cs.length = as.length := by simp at hlen; omega
         have hrest : listSum as <= listSum cs := ih as hlen' (fun i => by
            have := hbound (i + 1)
            simpa using this)
         dsimp only [listSum] at hrest
         omega

/-- Exact ceiling scaling matching `account_portfolio::scale_u64_ceil` with denominator `D`
(on-chain `FRAC_WEIGHT_DENOM = 10_000`). -/
def scaleCeil (denom x w : Nat) : Nat :=
   (x * w + (denom - 1)) / denom

private theorem scaleCeil_mul_ge (denom x w : Nat) (hD : 0 < denom) :
   x * w <= denom * scaleCeil denom x w := by
   unfold scaleCeil
   have hdiv := Nat.div_add_mod (x * w + (denom - 1)) denom
   have hmod := Nat.mod_lt (x * w + (denom - 1)) hD
   omega

private theorem listSum_scaleCeil_mul_ge (denom x : Nat) (ws : List Nat) (hD : 0 < denom) :
   x * listSum ws <= denom * listSum (ws.map (scaleCeil denom x)) := by
   induction ws with
   | nil => simp [listSum]
   | cons w rest ih =>
      simp only [List.map_cons, listSum, List.foldr_cons] at ih ⊢
      have h0 := scaleCeil_mul_ge denom x w hD
      have hmul1 : x * (w + listSum rest) = x * w + x * listSum rest := Nat.mul_add x w (listSum rest)
      have hmul2 : denom * (scaleCeil denom x w + listSum (rest.map (scaleCeil denom x))) =
         denom * scaleCeil denom x w + denom * listSum (rest.map (scaleCeil denom x)) :=
         Nat.mul_add denom _ _
      dsimp only [listSum] at hmul1 hmul2 ih
      omega

/-- Theorem 3d (Fractional row-splitting soundness): Whenever a row's fractional weights `ws`
across islands satisfy `listSum ws >= denom` (on-chain `covered_bps[row] >= 10_000`), the sum of
ceiling-scaled payouts across those islands is at least the row's full unscaled payout `x`. -/
theorem scaleCeil_sum_ge (denom x : Nat) (ws : List Nat) (hD : 0 < denom)
   (hcov : denom <= listSum ws) :
   x <= listSum (ws.map (scaleCeil denom x)) := by
   have h1 : x * denom <= x * listSum ws := Nat.mul_le_mul_left x hcov
   have h2 : x * listSum ws <= denom * listSum (ws.map (scaleCeil denom x)) :=
      listSum_scaleCeil_mul_ge denom x ws hD
   have h3 : denom * x <= denom * listSum (ws.map (scaleCeil denom x)) := by
      rw [Nat.mul_comm denom x]
      exact Nat.le_trans h1 h2
   exact Nat.le_of_mul_le_mul_left h3 hD

/-- Theorem 3e (Fractional island cover solvency): If every live row `r` is covered with total
weight `>= denom` across islands (so `actual_r <= sum_j scaleCeil denom actual_r w_{r,j}`), and
each island's verified cap bounds the sum of its scaled rows, then the sum of island caps bounds
the full portfolio's actual payout. -/
theorem fractional_cover_sound
   (rowActuals islandCaps islandScaledActuals : List Nat)
   (hlen : islandCaps.length = islandScaledActuals.length)
   (hrowCover : listSum rowActuals <= listSum islandScaledActuals)
   (hislandBound : ∀ i : Nat, islandScaledActuals.getD i 0 <= islandCaps.getD i 0) :
   listSum rowActuals <= listSum islandCaps :=
   Nat.le_trans hrowCover (island_cover_sound islandCaps islandScaledActuals hlen hislandBound)

-- ============================================================================
-- 4. Async Catch-Up Soundness
-- ============================================================================

/-- Theorem 4: Async catch-up soundness (`proof_session::process_finalize_session`). -/
theorem async_catchup_sound
   (cSnap addedSince snapPaidMid snapRemaining newPaidMid newRemaining enc : Nat)
   (hSnap : snapPaidMid + snapRemaining <= cSnap)
   (hNew : newPaidMid + newRemaining <= addedSince)
   (hEnc : snapRemaining + newRemaining <= enc) :
   let paidSince := snapPaidMid + newPaidMid
   let candidate := (cSnap + addedSince) - paidSince
   snapRemaining + newRemaining <= Nat.min enc candidate := by
   dsimp only
   have hCand : snapRemaining + newRemaining <= (cSnap + addedSince) - (snapPaidMid + newPaidMid) := by
      omega
   exact Nat.le_min.mpr ⟨hEnc, hCand⟩

-- ============================================================================
-- 5. Settlement-Order Solvency with Stake Pooling & Option 2 Late Rollbacks
-- ============================================================================

/-- Mode 1 vault state for a single `(mm, mint)` vault, all in total-payout units. -/
structure VaultState where
   balance : Nat
   encumbrance : Nat
   openTotalPayout : Nat
   remainingOwed : Nat

/-- Core solvency invariant: remaining actual payouts never exceed either `openTotalPayout` or
`encumbrance`, and the liability ATA always covers `encumbrance`. -/
def VaultSolvent (v : VaultState) : Prop :=
   v.remainingOwed <= v.openTotalPayout ∧
   v.remainingOwed <= v.encumbrance ∧
   v.encumbrance <= v.balance

/-- MM top-up at fill (`compute_liability_shortfall(balance + stake, enc, payout)`). -/
def fillTopUp (v : VaultState) (stake payout : Nat) : Nat :=
   (v.encumbrance + payout) - (v.balance + stake)

/-- Step 5a: Pooled fill. -/
theorem fill_preserves_solvency
   (v : VaultState)
   (stake payout actual : Nat)
   (hinv : VaultSolvent v)
   (hle : actual <= payout) :
   VaultSolvent {
      balance := v.balance + stake + fillTopUp v stake payout,
      encumbrance := v.encumbrance + payout,
      openTotalPayout := v.openTotalPayout + payout,
      remainingOwed := v.remainingOwed + actual
   } := by
   rcases hinv with ⟨hopen, h1, h2⟩
   dsimp only [VaultSolvent, fillTopUp]
   exact ⟨by omega, by omega, by omega⟩

/-- Step 5b: Withdrawal `amount <= balance - encumbrance`. -/
theorem withdraw_preserves_solvency
   (v : VaultState)
   (amount : Nat)
   (hinv : VaultSolvent v)
   (hfree : amount <= v.balance - v.encumbrance) :
   VaultSolvent {
      balance := v.balance - amount,
      encumbrance := v.encumbrance,
      openTotalPayout := v.openTotalPayout,
      remainingOwed := v.remainingOwed
   } := by
   rcases hinv with ⟨hopen, h1, h2⟩
   dsimp only [VaultSolvent]
   exact ⟨hopen, h1, by omega⟩

/-- Step 5c: Settling ANY ticket (winner, refund or loser, in ANY order), matching
`record_mode1_settle` including the empty-book `openTotalPayout == 0` reset. -/
theorem settle_preserves_solvency
   (v : VaultState)
   (reservedPayout paid : Nat)
   (hinv : VaultSolvent v)
   (hpaid : paid <= v.remainingOwed)
   (_hres : reservedPayout <= v.openTotalPayout)
   (hremAfter : v.remainingOwed - paid <= v.openTotalPayout - reservedPayout) :
   paid <= v.balance ∧
   VaultSolvent {
      balance := v.balance - paid,
      encumbrance := if v.openTotalPayout - reservedPayout = 0 then 0 else v.encumbrance - paid,
      openTotalPayout := v.openTotalPayout - reservedPayout,
      remainingOwed := v.remainingOwed - paid
   } := by
   rcases hinv with ⟨hopen, h1, h2⟩
   dsimp only [VaultSolvent]
   by_cases hemp : v.openTotalPayout - reservedPayout = 0
   · simp only [hemp, ↓reduceIte]
     exact ⟨by omega, ⟨by omega, by omega, by omega⟩⟩
   · simp only [hemp, ↓reduceIte]
     exact ⟨by omega, ⟨hremAfter, by omega, by omega⟩⟩

/-- Step 5d: Finalizing a valid proof (`candidate >= remainingOwed`). -/
theorem finalize_preserves_solvency
   (v : VaultState)
   (candidate : Nat)
   (hinv : VaultSolvent v)
   (hvalid : v.remainingOwed <= candidate) :
   VaultSolvent {
      balance := v.balance,
      encumbrance := Nat.min v.encumbrance candidate,
      openTotalPayout := v.openTotalPayout,
      remainingOwed := v.remainingOwed
   } := by
   rcases hinv with ⟨hopen, h1, h2⟩
   exact ⟨hopen, Nat.le_min.mpr ⟨h1, hvalid⟩, Nat.le_trans (Nat.min_le_left _ _) h2⟩

/-- Step 5e (Option 2 late rollback, exact `apply_mode1_late_rollback_state` model). -/
theorem lateRollback_preserves_solvency
   (v : VaultState)
   (bump extra : Nat)
   (hinv : VaultSolvent v)
   (hextra : extra <= bump)
   (hopenAfter : v.remainingOwed + extra <= v.openTotalPayout)
   (hbuf : Nat.min v.openTotalPayout (v.encumbrance + bump) <= v.balance) :
   VaultSolvent {
      balance := v.balance,
      encumbrance := Nat.min v.openTotalPayout (v.encumbrance + bump),
      openTotalPayout := v.openTotalPayout,
      remainingOwed := v.remainingOwed + extra
   } := by
   rcases hinv with ⟨_, h1, _⟩
   dsimp only [VaultSolvent]
   refine ⟨hopenAfter, Nat.le_min.mpr ⟨hopenAfter, by omega⟩, hbuf⟩

/-- Validated transition relation for an arbitrary sequence of Mode 1 vault events. -/
inductive VaultStep : VaultState → VaultState → Prop where
   | fill (v : VaultState) (stake payout actual : Nat) (h : actual <= payout) :
      VaultStep v {
         balance := v.balance + stake + fillTopUp v stake payout,
         encumbrance := v.encumbrance + payout,
         openTotalPayout := v.openTotalPayout + payout,
         remainingOwed := v.remainingOwed + actual
      }
   | withdraw (v : VaultState) (amount : Nat) (h : amount <= v.balance - v.encumbrance) :
      VaultStep v {
         balance := v.balance - amount,
         encumbrance := v.encumbrance,
         openTotalPayout := v.openTotalPayout,
         remainingOwed := v.remainingOwed
      }
   | settle (v : VaultState) (reservedPayout paid : Nat)
      (hpaid : paid <= v.remainingOwed)
      (hres : reservedPayout <= v.openTotalPayout)
      (hremAfter : v.remainingOwed - paid <= v.openTotalPayout - reservedPayout) :
      VaultStep v {
         balance := v.balance - paid,
         encumbrance := if v.openTotalPayout - reservedPayout = 0 then 0 else v.encumbrance - paid,
         openTotalPayout := v.openTotalPayout - reservedPayout,
         remainingOwed := v.remainingOwed - paid
      }
   | finalize (v : VaultState) (candidate : Nat) (h : v.remainingOwed <= candidate) :
      VaultStep v {
         balance := v.balance,
         encumbrance := Nat.min v.encumbrance candidate,
         openTotalPayout := v.openTotalPayout,
         remainingOwed := v.remainingOwed
      }
   | lateRollback (v : VaultState) (bump extra : Nat)
      (hextra : extra <= bump)
      (hopenAfter : v.remainingOwed + extra <= v.openTotalPayout)
      (hbuf : Nat.min v.openTotalPayout (v.encumbrance + bump) <= v.balance) :
      VaultStep v {
         balance := v.balance,
         encumbrance := Nat.min v.openTotalPayout (v.encumbrance + bump),
         openTotalPayout := v.openTotalPayout,
         remainingOwed := v.remainingOwed + extra
      }

inductive VaultTrace : VaultState → VaultState → Prop where
   | refl (v : VaultState) : VaultTrace v v
   | step {v1 v2 v3 : VaultState} : VaultStep v1 v2 → VaultTrace v2 v3 → VaultTrace v1 v3

/-- Theorem 5 (End-to-End Settlement-Order Solvency). -/
theorem trace_preserves_solvency
   {v0 vN : VaultState}
   (h0 : VaultSolvent v0)
   (htrace : VaultTrace v0 vN) :
   VaultSolvent vN := by
   induction htrace with
   | refl _ => exact h0
   | step hstep _ ih =>
      apply ih
      cases hstep with
      | fill stake payout actual h => exact fill_preserves_solvency _ stake payout actual h0 h
      | withdraw amount h => exact withdraw_preserves_solvency _ amount h0 h
      | settle reservedPayout paid hpaid hres hremAfter =>
         exact (settle_preserves_solvency _ reservedPayout paid h0 hpaid hres hremAfter).2
      | finalize candidate h => exact finalize_preserves_solvency _ candidate h0 h
      | lateRollback bump extra hextra hopenAfter hbuf =>
         exact lateRollback_preserves_solvency _ bump extra h0 hextra hopenAfter hbuf

-- ============================================================================
-- 7. Combat (MMA / Boxing) FightGrid Exact Lossless Invariance
-- ============================================================================

structure FightOutcome where
   winner : Nat
   method : Nat
   round : Nat
   half : Nat
deriving DecidableEq

/-- Valid Combat outcome matching `account_result::unpack_fight_outcome`. -/
def ValidFightOutcome (isBoxing : Bool) (o : FightOutcome) : Prop :=
   o.winner <= 2 ∧ o.method <= 3 ∧ o.round >= 1 ∧ o.half <= 1 ∧
   (o.winner = 2 → o.method = 2 ∨ o.method = 3) ∧
   (o.method = 2 → o.half = 0) ∧
   (isBoxing = true → o.method ≠ 1)

def fightMaxRounds (isBoxing : Bool) : Nat :=
   if isBoxing then 12 else 5

def fightStoppageMethods (isBoxing : Bool) : Nat :=
   if isBoxing then 2 else 3

def stoppageMethodFromIdx (isBoxing : Bool) (mIdx : Nat) : Nat :=
   if isBoxing then
      if mIdx = 0 then 0 else 3
   else
      if mIdx = 0 then 0 else if mIdx = 1 then 1 else 3

def stoppageMethodToIdx (isBoxing : Bool) (method : Nat) : Nat :=
   if isBoxing then
      if method = 0 then 0 else 1
   else
      if method = 0 then 0 else if method = 1 then 1 else 2

/-- Exact model of `netting_grids::fight_grid_cell_for_outcome`. -/
def fightGridCell (isBoxing : Bool) (o : FightOutcome) : Nat :=
   let maxR := fightMaxRounds isBoxing
   let nMeth := fightStoppageMethods isBoxing
   let stopExact := 2 * nMeth * maxR * 2
   let stopOvf := 2 * nMeth
   let techDrawCells := maxR * 2 + 1
   if o.method = 2 then
      let rIdx := if o.round <= maxR then o.round - 1 else maxR
      stopExact + stopOvf + techDrawCells + o.winner * (maxR + 1) + rIdx
   else if o.winner = 2 then
      let base := stopExact + stopOvf
      if o.round <= maxR then base + (o.round - 1) * 2 + o.half else base + maxR * 2
   else
      let mIdx := stoppageMethodToIdx isBoxing o.method
      let wm := o.winner * nMeth + mIdx
      if o.round <= maxR then wm * (maxR * 2) + (o.round - 1) * 2 + o.half else stopExact + wm

/-- Exact model of `netting_grids::fight_grid_rep_outcome`. -/
def fightGridRep (isBoxing : Bool) (idx : Nat) : FightOutcome :=
   let maxR := fightMaxRounds isBoxing
   let nMeth := fightStoppageMethods isBoxing
   let stopExact := 2 * nMeth * maxR * 2
   let stopOvf := 2 * nMeth
   let techDrawCells := maxR * 2 + 1
   if idx < stopExact then
      let stride := maxR * 2
      let wm := idx / stride
      let rem := idx % stride
      { winner := wm / nMeth, method := stoppageMethodFromIdx isBoxing (wm % nMeth), round := rem / 2 + 1, half := rem % 2 }
   else
      let i1 := idx - stopExact
      if i1 < stopOvf then
         { winner := i1 / nMeth, method := stoppageMethodFromIdx isBoxing (i1 % nMeth), round := maxR + 1, half := 1 }
      else
         let i2 := i1 - stopOvf
         if i2 < techDrawCells then
            if i2 < maxR * 2 then
               { winner := 2, method := 3, round := i2 / 2 + 1, half := i2 % 2 }
            else
               { winner := 2, method := 3, round := maxR + 1, half := 1 }
         else
            let i3 := i2 - techDrawCells
            let stride := maxR + 1
            { winner := i3 / stride, method := 2, round := i3 % stride + 1, half := 0 }

/-- Exact model of `account_result::evaluate_fight_market`. -/
def evalFightMarket (mkt side : Nat) (o : FightOutcome) : BetOutcome :=
   if mkt = 0 then
      if o.winner = 2 then .push
      else if side = o.winner then .won else .lost
   else if mkt = 1 then
      if side = o.winner then .won else .lost
   else if mkt = 5 then
      let won : Prop :=
         if side = 0 then o.winner ≠ 0
         else if side = 1 then o.winner ≠ 1
         else o.winner ≠ 2
      if won then .won else .lost
   else if mkt = 600 then
      if (side = 0) ↔ (o.method = 2) then .won else .lost
   else if mkt = 601 then
      if side = o.method then .won else .lost
   else if mkt = 602 then
      let winSide := if o.winner = 2 then 8 else o.winner * 4 + o.method
      if side = winSide then .won else .lost
   else if mkt = 603 then
      let won : Prop :=
         if o.method = 2 then side = 12
         else o.round >= 1 ∧ o.round <= 12 ∧ side = o.round - 1
      if won then .won else .lost
   else if mkt = 604 then
      let won : Prop :=
         if o.winner = 2 then side = 26
         else if o.method = 2 then side = 24 + o.winner
         else o.round >= 1 ∧ o.round <= 12 ∧ side = o.winner * 12 + (o.round - 1)
      if won then .won else .lost
   else if 1000 <= mkt ∧ mkt <= 1999 then
      let lineH : Int := (mkt : Int) - 1000
      let elapsedQ : Int :=
         if o.method = 2 then 4 * (o.round : Int)
         else 4 * ((o.round : Int) - 1) + (if o.half = 0 then 1 else 3)
      evalHalfDiff (elapsedQ - 2 * lineH) side
   else
      .lost

/-- Exact eligibility predicate matching `netting_grids::fight_grid_market_eligible`. -/
def fightGridEligible (isBoxing : Bool) (mkt side : Nat) : Prop :=
   let maxR := fightMaxRounds isBoxing
   (mkt = 0 ∧ side < 2) ∨
   (mkt = 1 ∧ side < 3) ∨
   (mkt = 5 ∧ side < 3) ∨
   (mkt = 600 ∧ side < 2) ∨
   (mkt = 601 ∧ side < 4) ∨
   (mkt = 602 ∧ side < 9) ∨
   (mkt = 603 ∧ (side < maxR ∨ side = 12)) ∨
   (mkt = 604 ∧ (side < maxR ∨ (12 <= side ∧ side < 12 + maxR) ∨ (24 <= side ∧ side <= 26))) ∨
   (1000 <= mkt ∧ mkt <= 1000 + 2 * maxR ∧ side < 2)

structure FightGridRepRel (isBoxing : Bool) (o o' : FightOutcome) : Prop where
   winnerEq : o'.winner = o.winner
   methodEq : o'.method = o.method
   roundSmall : o.round <= fightMaxRounds isBoxing → o'.round = o.round ∧ o'.half = o.half
   roundBig : o.round > fightMaxRounds isBoxing → o'.round = fightMaxRounds isBoxing + 1

private theorem fightGridRep_rel_of_eq (isBoxing : Bool) (o o' : FightOutcome)
   (heq : fightGridRep isBoxing (fightGridCell isBoxing o) = o')
   (hw : o'.winner = o.winner)
   (hm : o'.method = o.method)
   (hsm : o.round <= fightMaxRounds isBoxing → o'.round = o.round ∧ o'.half = o.half)
   (hbg : o.round > fightMaxRounds isBoxing → o'.round = fightMaxRounds isBoxing + 1) :
   FightGridRepRel isBoxing o (fightGridRep isBoxing (fightGridCell isBoxing o)) := by
   rw [heq]; exact ⟨hw, hm, hsm, hbg⟩

private theorem fightGridRep_rel_cases (isBoxing : Bool) (o : FightOutcome)
   (hv : ValidFightOutcome isBoxing o) :
   FightGridRepRel isBoxing o (fightGridRep isBoxing (fightGridCell isBoxing o)) := by
   rcases hv with ⟨hw, hm, hr, hh, hdraw, hdec, hbox⟩
   cases isBoxing
   · by_cases hm2 : o.method = 2
     · have hh0 : o.half = 0 := hdec hm2
       by_cases hr5 : o.round <= 5
       · have heq : fightGridRep false (fightGridCell false o) =
            { winner := o.winner, method := 2, round := o.round, half := 0 } := by
            unfold fightGridCell fightGridRep fightMaxRounds fightStoppageMethods
            simp only [Bool.false_eq_true, ↓reduceIte, hm2, hr5]
            simp only [show ¬ (2 * 3 * 5 * 2 + 2 * 3 + (5 * 2 + 1) + o.winner * (5 + 1) + (o.round - 1) < 2 * 3 * 5 * 2) by omega,
               show ¬ (2 * 3 * 5 * 2 + 2 * 3 + (5 * 2 + 1) + o.winner * (5 + 1) + (o.round - 1) - 2 * 3 * 5 * 2 < 2 * 3) by omega,
               show ¬ (2 * 3 * 5 * 2 + 2 * 3 + (5 * 2 + 1) + o.winner * (5 + 1) + (o.round - 1) - 2 * 3 * 5 * 2 - 2 * 3 < 5 * 2 + 1) by omega,
               ↓reduceIte]
            have e1 : (2 * 3 * 5 * 2 + 2 * 3 + (5 * 2 + 1) + o.winner * (5 + 1) + (o.round - 1) - 2 * 3 * 5 * 2 - 2 * 3 - (5 * 2 + 1)) / (5 + 1) = o.winner := by omega
            have e2 : (2 * 3 * 5 * 2 + 2 * 3 + (5 * 2 + 1) + o.winner * (5 + 1) + (o.round - 1) - 2 * 3 * 5 * 2 - 2 * 3 - (5 * 2 + 1)) % (5 + 1) + 1 = o.round := by omega
            rw [e1, e2]
         exact fightGridRep_rel_of_eq false o _ heq rfl hm2.symm
            (fun _ => ⟨rfl, hh0.symm⟩) (fun h => by simp only [fightMaxRounds, Bool.false_eq_true, ↓reduceIte] at h; omega)
       · have heq : fightGridRep false (fightGridCell false o) =
            { winner := o.winner, method := 2, round := 6, half := 0 } := by
            unfold fightGridCell fightGridRep fightMaxRounds fightStoppageMethods
            simp only [Bool.false_eq_true, ↓reduceIte, hm2, hr5]
            simp only [show ¬ (2 * 3 * 5 * 2 + 2 * 3 + (5 * 2 + 1) + o.winner * (5 + 1) + 5 < 2 * 3 * 5 * 2) by omega,
               show ¬ (2 * 3 * 5 * 2 + 2 * 3 + (5 * 2 + 1) + o.winner * (5 + 1) + 5 - 2 * 3 * 5 * 2 < 2 * 3) by omega,
               show ¬ (2 * 3 * 5 * 2 + 2 * 3 + (5 * 2 + 1) + o.winner * (5 + 1) + 5 - 2 * 3 * 5 * 2 - 2 * 3 < 5 * 2 + 1) by omega,
               ↓reduceIte]
            have e1 : (2 * 3 * 5 * 2 + 2 * 3 + (5 * 2 + 1) + o.winner * (5 + 1) + 5 - 2 * 3 * 5 * 2 - 2 * 3 - (5 * 2 + 1)) / (5 + 1) = o.winner := by omega
            have e2 : (2 * 3 * 5 * 2 + 2 * 3 + (5 * 2 + 1) + o.winner * (5 + 1) + 5 - 2 * 3 * 5 * 2 - 2 * 3 - (5 * 2 + 1)) % (5 + 1) + 1 = 6 := by omega
            rw [e1, e2]
         exact fightGridRep_rel_of_eq false o _ heq rfl hm2.symm
            (fun h => by simp only [fightMaxRounds, Bool.false_eq_true, ↓reduceIte] at h; omega) (fun _ => rfl)
     · by_cases hw2 : o.winner = 2
       · have hm3 : o.method = 3 := by cases hdraw hw2 with | inl h => exact absurd h hm2 | inr h => exact h
         by_cases hr5 : o.round <= 5
         · have heq : fightGridRep false (fightGridCell false o) =
              { winner := 2, method := 3, round := o.round, half := o.half } := by
              unfold fightGridCell fightGridRep fightMaxRounds fightStoppageMethods
              simp only [Bool.false_eq_true, ↓reduceIte, hm2, hw2, hr5]
              simp only [show ¬ (2 * 3 * 5 * 2 + 2 * 3 + (o.round - 1) * 2 + o.half < 2 * 3 * 5 * 2) by omega,
                 show ¬ (2 * 3 * 5 * 2 + 2 * 3 + (o.round - 1) * 2 + o.half - 2 * 3 * 5 * 2 < 2 * 3) by omega,
                 show 2 * 3 * 5 * 2 + 2 * 3 + (o.round - 1) * 2 + o.half - 2 * 3 * 5 * 2 - 2 * 3 < 5 * 2 + 1 by omega,
                 show 2 * 3 * 5 * 2 + 2 * 3 + (o.round - 1) * 2 + o.half - 2 * 3 * 5 * 2 - 2 * 3 < 5 * 2 by omega,
                 ↓reduceIte]
              have e1 : (2 * 3 * 5 * 2 + 2 * 3 + (o.round - 1) * 2 + o.half - 2 * 3 * 5 * 2 - 2 * 3) / 2 + 1 = o.round := by omega
              have e2 : (2 * 3 * 5 * 2 + 2 * 3 + (o.round - 1) * 2 + o.half - 2 * 3 * 5 * 2 - 2 * 3) % 2 = o.half := by omega
              rw [e1, e2]
           exact fightGridRep_rel_of_eq false o _ heq hw2.symm hm3.symm
              (fun _ => ⟨rfl, rfl⟩) (fun h => by simp only [fightMaxRounds, Bool.false_eq_true, ↓reduceIte] at h; omega)
         · have heq : fightGridRep false (fightGridCell false o) =
              { winner := 2, method := 3, round := 6, half := 1 } := by
              unfold fightGridCell fightGridRep fightMaxRounds fightStoppageMethods
              simp only [Bool.false_eq_true, ↓reduceIte, hm2, hw2, hr5]
              decide
           exact fightGridRep_rel_of_eq false o _ heq hw2.symm hm3.symm
              (fun h => by simp only [fightMaxRounds, Bool.false_eq_true, ↓reduceIte] at h; omega) (fun _ => rfl)
       · have hmIdx : stoppageMethodFromIdx false (stoppageMethodToIdx false o.method) = o.method := by
            unfold stoppageMethodFromIdx stoppageMethodToIdx
            have : o.method = 0 ∨ o.method = 1 ∨ o.method = 3 := by omega
            rcases this with h | h | h <;> simp [h]
         have hmIdxLt : stoppageMethodToIdx false o.method < 3 := by
            unfold stoppageMethodToIdx
            have : o.method = 0 ∨ o.method = 1 ∨ o.method = 3 := by omega
            rcases this with h | h | h <;> simp [h]
         by_cases hr5 : o.round <= 5
         · have heq : fightGridRep false (fightGridCell false o) =
              { winner := o.winner, method := o.method, round := o.round, half := o.half } := by
              unfold fightGridCell fightGridRep fightMaxRounds fightStoppageMethods
              simp only [Bool.false_eq_true, ↓reduceIte, hm2, hw2, hr5]
              simp only [show (o.winner * 3 + stoppageMethodToIdx false o.method) * (5 * 2) + (o.round - 1) * 2 + o.half < 2 * 3 * 5 * 2 by omega, ↓reduceIte]
              have hwq : ((o.winner * 3 + stoppageMethodToIdx false o.method) * (5 * 2) + (o.round - 1) * 2 + o.half) / (5 * 2) =
                 o.winner * 3 + stoppageMethodToIdx false o.method := by omega
              have hwr : ((o.winner * 3 + stoppageMethodToIdx false o.method) * (5 * 2) + (o.round - 1) * 2 + o.half) % (5 * 2) =
                 (o.round - 1) * 2 + o.half := by omega
              rw [hwq, hwr]
              have h1 : (o.winner * 3 + stoppageMethodToIdx false o.method) / 3 = o.winner := by omega
              have h2 : (o.winner * 3 + stoppageMethodToIdx false o.method) % 3 = stoppageMethodToIdx false o.method := by omega
              have h3 : ((o.round - 1) * 2 + o.half) / 2 + 1 = o.round := by omega
              have h4 : ((o.round - 1) * 2 + o.half) % 2 = o.half := by omega
              rw [h1, h2, h3, h4, hmIdx]
           exact fightGridRep_rel_of_eq false o _ heq rfl rfl
              (fun _ => ⟨rfl, rfl⟩) (fun h => by simp only [fightMaxRounds, Bool.false_eq_true, ↓reduceIte] at h; omega)
         · have heq : fightGridRep false (fightGridCell false o) =
              { winner := o.winner, method := o.method, round := 6, half := 1 } := by
              unfold fightGridCell fightGridRep fightMaxRounds fightStoppageMethods
              simp only [Bool.false_eq_true, ↓reduceIte, hm2, hw2, hr5]
              simp only [show ¬ (2 * 3 * 5 * 2 + (o.winner * 3 + stoppageMethodToIdx false o.method) < 2 * 3 * 5 * 2) by omega,
                 show 2 * 3 * 5 * 2 + (o.winner * 3 + stoppageMethodToIdx false o.method) - 2 * 3 * 5 * 2 < 2 * 3 by omega, ↓reduceIte]
              have hs : 2 * 3 * 5 * 2 + (o.winner * 3 + stoppageMethodToIdx false o.method) - 2 * 3 * 5 * 2 =
                 o.winner * 3 + stoppageMethodToIdx false o.method := by omega
              rw [hs]
              have h1 : (o.winner * 3 + stoppageMethodToIdx false o.method) / 3 = o.winner := by omega
              have h2 : (o.winner * 3 + stoppageMethodToIdx false o.method) % 3 = stoppageMethodToIdx false o.method := by omega
              rw [h1, h2, hmIdx]
           exact fightGridRep_rel_of_eq false o _ heq rfl rfl
              (fun h => by simp only [fightMaxRounds, Bool.false_eq_true, ↓reduceIte] at h; omega) (fun _ => rfl)
   · have hnoSub : o.method ≠ 1 := hbox rfl
     by_cases hm2 : o.method = 2
     · have hh0 : o.half = 0 := hdec hm2
       by_cases hr12 : o.round <= 12
       · have heq : fightGridRep true (fightGridCell true o) =
            { winner := o.winner, method := 2, round := o.round, half := 0 } := by
            unfold fightGridCell fightGridRep fightMaxRounds fightStoppageMethods
            simp only [↓reduceIte, hm2, hr12]
            simp only [show ¬ (2 * 2 * 12 * 2 + 2 * 2 + (12 * 2 + 1) + o.winner * (12 + 1) + (o.round - 1) < 2 * 2 * 12 * 2) by omega,
               show ¬ (2 * 2 * 12 * 2 + 2 * 2 + (12 * 2 + 1) + o.winner * (12 + 1) + (o.round - 1) - 2 * 2 * 12 * 2 < 2 * 2) by omega,
               show ¬ (2 * 2 * 12 * 2 + 2 * 2 + (12 * 2 + 1) + o.winner * (12 + 1) + (o.round - 1) - 2 * 2 * 12 * 2 - 2 * 2 < 12 * 2 + 1) by omega,
               ↓reduceIte]
            have e1 : (2 * 2 * 12 * 2 + 2 * 2 + (12 * 2 + 1) + o.winner * (12 + 1) + (o.round - 1) - 2 * 2 * 12 * 2 - 2 * 2 - (12 * 2 + 1)) / (12 + 1) = o.winner := by omega
            have e2 : (2 * 2 * 12 * 2 + 2 * 2 + (12 * 2 + 1) + o.winner * (12 + 1) + (o.round - 1) - 2 * 2 * 12 * 2 - 2 * 2 - (12 * 2 + 1)) % (12 + 1) + 1 = o.round := by omega
            rw [e1, e2]
         exact fightGridRep_rel_of_eq true o _ heq rfl hm2.symm
            (fun _ => ⟨rfl, hh0.symm⟩) (fun h => by simp only [fightMaxRounds, ↓reduceIte] at h; omega)
       · have heq : fightGridRep true (fightGridCell true o) =
            { winner := o.winner, method := 2, round := 13, half := 0 } := by
            unfold fightGridCell fightGridRep fightMaxRounds fightStoppageMethods
            simp only [↓reduceIte, hm2, hr12]
            simp only [show ¬ (2 * 2 * 12 * 2 + 2 * 2 + (12 * 2 + 1) + o.winner * (12 + 1) + 12 < 2 * 2 * 12 * 2) by omega,
               show ¬ (2 * 2 * 12 * 2 + 2 * 2 + (12 * 2 + 1) + o.winner * (12 + 1) + 12 - 2 * 2 * 12 * 2 < 2 * 2) by omega,
               show ¬ (2 * 2 * 12 * 2 + 2 * 2 + (12 * 2 + 1) + o.winner * (12 + 1) + 12 - 2 * 2 * 12 * 2 - 2 * 2 < 12 * 2 + 1) by omega,
               ↓reduceIte]
            have e1 : (2 * 2 * 12 * 2 + 2 * 2 + (12 * 2 + 1) + o.winner * (12 + 1) + 12 - 2 * 2 * 12 * 2 - 2 * 2 - (12 * 2 + 1)) / (12 + 1) = o.winner := by omega
            have e2 : (2 * 2 * 12 * 2 + 2 * 2 + (12 * 2 + 1) + o.winner * (12 + 1) + 12 - 2 * 2 * 12 * 2 - 2 * 2 - (12 * 2 + 1)) % (12 + 1) + 1 = 13 := by omega
            rw [e1, e2]
         exact fightGridRep_rel_of_eq true o _ heq rfl hm2.symm
            (fun h => by simp only [fightMaxRounds, ↓reduceIte] at h; omega) (fun _ => rfl)
     · by_cases hw2 : o.winner = 2
       · have hm3 : o.method = 3 := by cases hdraw hw2 with | inl h => exact absurd h hm2 | inr h => exact h
         by_cases hr12 : o.round <= 12
         · have heq : fightGridRep true (fightGridCell true o) =
              { winner := 2, method := 3, round := o.round, half := o.half } := by
              unfold fightGridCell fightGridRep fightMaxRounds fightStoppageMethods
              simp only [↓reduceIte, hm2, hw2, hr12]
              simp only [show ¬ (2 * 2 * 12 * 2 + 2 * 2 + (o.round - 1) * 2 + o.half < 2 * 2 * 12 * 2) by omega,
                 show ¬ (2 * 2 * 12 * 2 + 2 * 2 + (o.round - 1) * 2 + o.half - 2 * 2 * 12 * 2 < 2 * 2) by omega,
                 show 2 * 2 * 12 * 2 + 2 * 2 + (o.round - 1) * 2 + o.half - 2 * 2 * 12 * 2 - 2 * 2 < 12 * 2 + 1 by omega,
                 show 2 * 2 * 12 * 2 + 2 * 2 + (o.round - 1) * 2 + o.half - 2 * 2 * 12 * 2 - 2 * 2 < 12 * 2 by omega,
                 ↓reduceIte]
              have e1 : (2 * 2 * 12 * 2 + 2 * 2 + (o.round - 1) * 2 + o.half - 2 * 2 * 12 * 2 - 2 * 2) / 2 + 1 = o.round := by omega
              have e2 : (2 * 2 * 12 * 2 + 2 * 2 + (o.round - 1) * 2 + o.half - 2 * 2 * 12 * 2 - 2 * 2) % 2 = o.half := by omega
              rw [e1, e2]
           exact fightGridRep_rel_of_eq true o _ heq hw2.symm hm3.symm
              (fun _ => ⟨rfl, rfl⟩) (fun h => by simp only [fightMaxRounds, ↓reduceIte] at h; omega)
         · have heq : fightGridRep true (fightGridCell true o) =
              { winner := 2, method := 3, round := 13, half := 1 } := by
              unfold fightGridCell fightGridRep fightMaxRounds fightStoppageMethods
              simp only [↓reduceIte, hm2, hw2, hr12]
              decide
           exact fightGridRep_rel_of_eq true o _ heq hw2.symm hm3.symm
              (fun h => by simp only [fightMaxRounds, ↓reduceIte] at h; omega) (fun _ => rfl)
       · have hmIdx : stoppageMethodFromIdx true (stoppageMethodToIdx true o.method) = o.method := by
            unfold stoppageMethodFromIdx stoppageMethodToIdx
            have : o.method = 0 ∨ o.method = 3 := by omega
            rcases this with h | h <;> simp [h]
         have hmIdxLt : stoppageMethodToIdx true o.method < 2 := by
            unfold stoppageMethodToIdx
            have : o.method = 0 ∨ o.method = 3 := by omega
            rcases this with h | h <;> simp [h]
         by_cases hr12 : o.round <= 12
         · have heq : fightGridRep true (fightGridCell true o) =
              { winner := o.winner, method := o.method, round := o.round, half := o.half } := by
              unfold fightGridCell fightGridRep fightMaxRounds fightStoppageMethods
              simp only [↓reduceIte, hm2, hw2, hr12]
              simp only [show (o.winner * 2 + stoppageMethodToIdx true o.method) * (12 * 2) + (o.round - 1) * 2 + o.half < 2 * 2 * 12 * 2 by omega, ↓reduceIte]
              have hwq : ((o.winner * 2 + stoppageMethodToIdx true o.method) * (12 * 2) + (o.round - 1) * 2 + o.half) / (12 * 2) =
                 o.winner * 2 + stoppageMethodToIdx true o.method := by omega
              have hwr : ((o.winner * 2 + stoppageMethodToIdx true o.method) * (12 * 2) + (o.round - 1) * 2 + o.half) % (12 * 2) =
                 (o.round - 1) * 2 + o.half := by omega
              rw [hwq, hwr]
              have h1 : (o.winner * 2 + stoppageMethodToIdx true o.method) / 2 = o.winner := by omega
              have h2 : (o.winner * 2 + stoppageMethodToIdx true o.method) % 2 = stoppageMethodToIdx true o.method := by omega
              have h3 : ((o.round - 1) * 2 + o.half) / 2 + 1 = o.round := by omega
              have h4 : ((o.round - 1) * 2 + o.half) % 2 = o.half := by omega
              rw [h1, h2, h3, h4, hmIdx]
           exact fightGridRep_rel_of_eq true o _ heq rfl rfl
              (fun _ => ⟨rfl, rfl⟩) (fun h => by simp only [fightMaxRounds, ↓reduceIte] at h; omega)
         · have heq : fightGridRep true (fightGridCell true o) =
              { winner := o.winner, method := o.method, round := 13, half := 1 } := by
              unfold fightGridCell fightGridRep fightMaxRounds fightStoppageMethods
              simp only [↓reduceIte, hm2, hw2, hr12]
              simp only [show ¬ (2 * 2 * 12 * 2 + (o.winner * 2 + stoppageMethodToIdx true o.method) < 2 * 2 * 12 * 2) by omega,
                 show 2 * 2 * 12 * 2 + (o.winner * 2 + stoppageMethodToIdx true o.method) - 2 * 2 * 12 * 2 < 2 * 2 by omega, ↓reduceIte]
              have hs : 2 * 2 * 12 * 2 + (o.winner * 2 + stoppageMethodToIdx true o.method) - 2 * 2 * 12 * 2 =
                 o.winner * 2 + stoppageMethodToIdx true o.method := by omega
              rw [hs]
              have h1 : (o.winner * 2 + stoppageMethodToIdx true o.method) / 2 = o.winner := by omega
              have h2 : (o.winner * 2 + stoppageMethodToIdx true o.method) % 2 = stoppageMethodToIdx true o.method := by omega
              rw [h1, h2, hmIdx]
           exact fightGridRep_rel_of_eq true o _ heq rfl rfl
              (fun h => by simp only [fightMaxRounds, ↓reduceIte] at h; omega) (fun _ => rfl)

/-- Theorem 6 (Exact Combat FightGrid Lossless Invariance): For BOTH MMA (95 cells, 5 rounds)
and Boxing (164 cells, 12 rounds), EVERY valid fight outcome `o` (including overflow rounds `> maxR`)
and EVERY eligible market `(mkt, side)` evaluates identically on `o` and on `fightGridRep (fightGridCell o)`. -/
theorem fightGridRep_invariant
   (isBoxing : Bool) (mkt side : Nat) (o : FightOutcome)
   (hv : ValidFightOutcome isBoxing o)
   (helig : fightGridEligible isBoxing mkt side) :
   evalFightMarket mkt side o = evalFightMarket mkt side (fightGridRep isBoxing (fightGridCell isBoxing o)) := by
   have rel := fightGridRep_rel_cases isBoxing o hv
   generalize fightGridRep isBoxing (fightGridCell isBoxing o) = o' at rel ⊢
   have hw : o'.winner = o.winner := rel.winnerEq
   have hm : o'.method = o.method := rel.methodEq
   have hrPos : o.round >= 1 := hv.2.2.1
   have hmaxPos : fightMaxRounds isBoxing >= 5 := by cases isBoxing <;> decide
   unfold fightGridEligible at helig
   rcases helig with ⟨rfl, _⟩ | ⟨rfl, _⟩ | ⟨rfl, _⟩ | ⟨rfl, _⟩ | ⟨rfl, _⟩ | ⟨rfl, _⟩ | ⟨rfl, hs⟩ | ⟨rfl, hs⟩ | h1000
   · unfold evalFightMarket; simp only [↓reduceIte, hw]
   · unfold evalFightMarket; simp only [show (1 : Nat) ≠ 0 by omega, ↓reduceIte, hw]
   · unfold evalFightMarket; simp only [show (5 : Nat) ≠ 0 by omega, show (5 : Nat) ≠ 1 by omega, ↓reduceIte, hw]
   · unfold evalFightMarket
     simp only [show (600 : Nat) ≠ 0 by omega, show (600 : Nat) ≠ 1 by omega, show (600 : Nat) ≠ 5 by omega,
        ↓reduceIte, hm]
   · unfold evalFightMarket
     simp only [show (601 : Nat) ≠ 0 by omega, show (601 : Nat) ≠ 1 by omega, show (601 : Nat) ≠ 5 by omega,
        show (601 : Nat) ≠ 600 by omega, ↓reduceIte, hm]
   · unfold evalFightMarket
     simp only [show (602 : Nat) ≠ 0 by omega, show (602 : Nat) ≠ 1 by omega, show (602 : Nat) ≠ 5 by omega,
        show (602 : Nat) ≠ 600 by omega, show (602 : Nat) ≠ 601 by omega, ↓reduceIte, hw, hm]
   · unfold evalFightMarket
     simp only [show (603 : Nat) ≠ 0 by omega, show (603 : Nat) ≠ 1 by omega, show (603 : Nat) ≠ 5 by omega,
        show (603 : Nat) ≠ 600 by omega, show (603 : Nat) ≠ 601 by omega, show (603 : Nat) ≠ 602 by omega,
        ↓reduceIte, hm]
     by_cases hm2 : o.method = 2
     · simp only [hm2, ↓reduceIte]
     · simp only [hm2, ↓reduceIte]
       by_cases hsm : o.round <= fightMaxRounds isBoxing
       · have ⟨hr', _⟩ := rel.roundSmall hsm
         rw [hr']
       · have hr' := rel.roundBig (by omega)
         have hL1 : ¬ (o.round >= 1 ∧ o.round <= 12 ∧ side = o.round - 1) := by rcases hs with hs | rfl <;> omega
         have hL2 : ¬ (o'.round >= 1 ∧ o'.round <= 12 ∧ side = o'.round - 1) := by rcases hs with hs | rfl <;> omega
         simp only [hL1, hL2, ↓reduceIte]
   · unfold evalFightMarket
     simp only [show (604 : Nat) ≠ 0 by omega, show (604 : Nat) ≠ 1 by omega, show (604 : Nat) ≠ 5 by omega,
        show (604 : Nat) ≠ 600 by omega, show (604 : Nat) ≠ 601 by omega, show (604 : Nat) ≠ 602 by omega,
        show (604 : Nat) ≠ 603 by omega, ↓reduceIte, hw, hm]
     by_cases hw2 : o.winner = 2
     · simp only [hw2, ↓reduceIte]
     · simp only [hw2, ↓reduceIte]
       by_cases hm2 : o.method = 2
       · simp only [hm2, ↓reduceIte]
       · simp only [hm2, ↓reduceIte]
         by_cases hsm : o.round <= fightMaxRounds isBoxing
         · have ⟨hr', _⟩ := rel.roundSmall hsm
           rw [hr']
         · have hr' := rel.roundBig (by omega)
           have hL1 : ¬ (o.round >= 1 ∧ o.round <= 12 ∧ side = o.winner * 12 + (o.round - 1)) := by
              have hw1 : o.winner <= 1 := by have := hv.1; omega
              rcases hs with hs | ⟨_, _⟩ | ⟨_, _⟩ <;> omega
           have hL2 : ¬ (o'.round >= 1 ∧ o'.round <= 12 ∧ side = o.winner * 12 + (o'.round - 1)) := by
              have hw1 : o.winner <= 1 := by have := hv.1; omega
              rcases hs with hs | ⟨_, _⟩ | ⟨_, _⟩ <;> omega
           simp only [hL1, hL2, ↓reduceIte]
   · have hmaxLe12 : fightMaxRounds isBoxing <= 12 := by cases isBoxing <;> decide
     unfold evalFightMarket
     simp only [show mkt ≠ 0 by omega, show mkt ≠ 1 by omega, show mkt ≠ 5 by omega,
        show mkt ≠ 600 by omega, show mkt ≠ 601 by omega, show mkt ≠ 602 by omega,
        show mkt ≠ 603 by omega, show mkt ≠ 604 by omega,
        show 1000 <= mkt ∧ mkt <= 1999 by omega, and_self, ↓reduceIte, hm]
     by_cases hsm : o.round <= fightMaxRounds isBoxing
     · have ⟨hr', hh'⟩ := rel.roundSmall hsm
       rw [hr', hh']
     · have hr' := rel.roundBig (by omega)
       by_cases hm2 : o.method = 2
       · simp only [hm2, ↓reduceIte]
         rw [evalHalfDiff_pos _ _ (by omega), evalHalfDiff_pos _ _ (by omega)]
       · simp only [hm2, ↓reduceIte]
         have hp1 : 4 * ((o.round : Int) - 1) + (if o.half = 0 then 1 else 3) - 2 * ((mkt : Int) - 1000) > 0 := by
            split <;> omega
         have hp2 : 4 * ((o'.round : Int) - 1) + (if o'.half = 0 then 1 else 3) - 2 * ((mkt : Int) - 1000) > 0 := by
            split <;> omega
         rw [evalHalfDiff_pos _ _ hp1, evalHalfDiff_pos _ _ hp2]

end SpammSolvency
