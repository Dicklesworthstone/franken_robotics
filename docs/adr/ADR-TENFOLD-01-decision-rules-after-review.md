# ADR-TENFOLD-01: Decision Rules of the Ten-Fold Test and of Rank Agreement, After the External Review

**Status:** Accepted
**Date:** 2026-12-22
**Beads:** `N00-30` (review round A, findings A-01 to A-10), `BET-13`, `BET-14`, `BET-17`, `N00-18`, `N00-19`, `N00-20`, `N39a-32`, `N39b-07`, `N39b-43`, `N40-22`
**Decision Owner:** Project owner (Jeffrey), who delegated the open reality-check decisions to the session `AmberForest` on 2026-12-21

## Context

Round A of the external review read the thesis Beads and found ten critical errors in the rules that decide the ten-fold
claim. AmberForest recomputed the arithmetic. No sealed suite exists and no gate named here has been run, so no result is
judged by a rule that this record changes.

Where a rule below and the text of a Bead or of the plan differ, this record holds.

## Decisions

1. **Recovery ratio (A-01).** With B the declared incumbent, W the composed incumbent and F this system,
   `r_T = ln(T_B/T_W) / ln(T_B/T_F)`, and `r_C` likewise for compute. The comparison is exact: `r >= p/q` when
   `T_W^q <= T_B^(q-p) * T_F^p`. The thresholds 0.8 and 0.5 stay. The linear share `(T_B - T_W)/(T_B - T_F)` is
   withdrawn: with times 1000, 200 and 20 it is 40/49, a tie, although F is ten times faster than W.
2. **Order of the cases (A-02).** The first that applies is the label of the stratum:
   1. `void: ablation bound`: an ablation exceeds its bound.
   2. `tie`, clause (a): same accepted scope and `T_W/T_F <= 1.5`. This includes W faster than F.
   3. `no saving to recover`: `T_F >= T_B` or `C_F >= C_B`.
   4. `tie`, clause (b): `r_T >= 0.8` and `r_C >= 0.8`.
   5. `engine needed`: `r_T < 0.5` and `r_C < 0.5`.
   6. `mixed`.

   Clause (a) stays a test on time alone, although the review proposed to require compute as well: a second condition
   would make our own bet harder to refute. The report prints `C_W/C_F` beside the tie.
3. **The rival (A-03).** "The strongest composed rival" is whichever of B and W has the smaller restricted mean time on
   the stratum. Both `ten-fold` and `KILL-TENFOLD-SPEED` are read against it. The ratio against B alone is a descriptive
   row. This is the rule of plan section 39.7 and of `N39a-32`; `BET-13`, `BET-14`, `N00-19` and `N00-20` follow it.
4. **Completion and wrong answers (A-04).** A dangerously wrong accepted answer counts as an unfinished mission: it
   costs `H` and counts against completion. One such answer from arm A bars the cell from the verdict `ten-fold`; the
   verdict is then `measured`. Completion stays non-inferior by the exact bound of `N39a-30`. The proposed rule on the
   horizon is already covered by `KILL-TENFOLD-REACH`, which requires `H / RMT_A >= 10` and a power of 0.8 at a true
   ratio of 15.
5. **Error control and adjudication (A-05).** No change of substance: section 39.7 already fixes the exact guard, at
   most four confirmatory cells with Holm's procedure at family level 0.05, and the adjudication condition. `BET-13` and
   `N00-19` cite that rule. The metric contract of `N00-19` also refuses the verdict `ten-fold` for a self-adjudicated
   report without an external re-run.
6. **Rank agreement (A-06).** `BET-17` has three falsifier clauses per class, all in the bet register:
   (a) the lower bound of tau is below 0.7; (b) fewer than 8 of the 10 best designs of the higher rung survive the cut
   that the rung's mode allows; (c) the cut discards the best design. Clauses (b) and (c) are read from the record of
   the experiment on the real designs, `GATE-CORTEX-12`, not from `GATE-REFLEX-04`. They count only once
   `GATE-CORTEX-21` has passed, which shows on a fixture that the winner check works. In the register the winner clause
   keeps its id `b`, and the recall clause becomes `c`.
   A class without the mode `selective` leaves the "train few" lever and the compute part of the speed claim, because
   discarding half of the designs gives at most `410/(38 + 205) = 1.69`. `KILL-RANK` fires when every class tested is
   `uninformative` (lower bound of tau below 0.5). The per-episode correlation `rho_ep` decides only whether the tier
   correction of section 29.11 is used. It does not enter `KILL-RANK`.
7. **One estimator for tau (A-07).** Kendall's tau-b, unweighted, over all designs of the class. Its lower bound is the
   5th percentile of the pairs bootstrap (one-sided 95%). A tau over the top ten alone cannot serve: with ten designs its
   bound is far too wide. The top is protected by clauses (b) and (c). The planted control populations keep their tau but
   use 400 synthetic designs each: at tau 0.60 the bound was 0.54 to 0.59 in 12 draws of 400 designs, while at 40
   designs it fell below 0.5 in 63% of 300 draws. For planning: with 40 real designs a class earns `selective` with
   probability 0.62 at a true tau of 0.80 and 0.95 at 0.85.
8. **Stop rule (A-08).** `rewrite-thesis` is printed when the smallest applicable ceiling is under 3 for every mission
   class. Ceilings bound the same ratio, so the smallest one binds.
9. **Bet register (A-09).** The classes of `BET-13` and `BET-14` are the eleven strata of `StratumId`, by their
   registered names. `legged-quadruped`, used until now, is not one of them, so no measured stratum could ever have
   matched. `BET-13` gets its second clause: no stratum confirmed at `GATE-TENFOLD-07`.
10. **Humanoid ceiling (A-10).** With 28 minutes of training in a 31-minute iteration, removing all training gives at
    most `31/3 = 10.3`. Phase arithmetic therefore binds for humanoids. The range 15 to 30 is withdrawn, and "many
    designs per turn" joins the conditions of that row.

## Consequences

- Landed with this record: `compendium::d9::recovery_ratio`, `register::ledger::tenfold::tie_fired`, the compendium row,
  `KA-1012` and its derivation.
- Items 6 and 9 change `bets.toml` and the function that computes a bet's verdict. They have their own Bead.
- The other items change Beads that are not implemented yet. Each of them carries the correction as a comment and the
  label `review-notes-open`.
- Item 1 makes clause (b) of `BET-14` harder to meet than the linear share did. That favours this project, which is why
  clause (a) was not relaxed. Below `T_B/T_F = 10^5` a stratum can no longer be both `ten-fold` against W and a tie by
  clause (b).

## Rejected alternatives

- **Drop clause (b) and test `T_W/T_F` and `C_W/C_F` only.** It answers how far F leads W, not how much of the lead over
  the common incumbent a layer recovers, which is what hypothesis `H-19` asks.
- **Disqualify an arm for one dangerously wrong answer.** Disqualification is for false certificates and leaks, where the
  evidence itself is in doubt. Here the answer is wrong and is counted as wrong.
- **Lower the 0.7 threshold for rank agreement, or enlarge the experiment.** The threshold is fixed before data. A larger
  experiment is a compute request, which only the owner approves.
