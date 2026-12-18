+++
[[row]]
id = "KA-789"
tests = ["frob-conformance::decision_equivalence::ka_789_clopper_pearson_bounds (N35-10)", "frob-conformance::decision_equivalence::ka_789_gate_spark_16_ensemble_threshold (BD-177)"]
carrier = "N35-10, BD-177, N35-11, N35-12"
pending = "N35-10"
+++

# Clopper–Pearson Decision-Equivalence Bound (`num-decision-equivalence-bound`, KA-789)

- **Authority:** §35.4, Appendix M.34, `N35-KA`, `OPEN-NUM-2`.
- **Owner:** `GATE-SPARK-16` (M2).
- **Classification:** `DESIGN` (`TARGET`, frozen once at M2 by `N35-11`).

## Derivation

The one-sided 95% exact binomial (Clopper–Pearson) upper bound `p_hi(k, n; alpha = 0.05)` solves `sum_{i=0}^{k} C(n, i) p^i (1 - p)^(n - i) = 0.05`:

- For `k = 0`, `p_hi(0, n) = 1 - 0.05^(1/n)`:
  - `n = 298`: `1 - 0.05^(1/298) = 0.01000215...` (`1.0002% > 1%`, rejected).
  - `n = 299`: `1 - 0.05^(1/299) = 0.00996886...` (`0.9969% <= 1%`, smallest admissible `n`).
  - Plan text states the round figure `300` (`0.9936%`); carrying exact `min_admissible_n = 299` alongside `stated_round_n = 300` is a clarification, not a disagreement.
- For `n = 4,096`:
  - `k = 30`: `p_hi(30, 4096) = 0.009921...` (`0.9921% <= 1%`, admitted).
  - `k = 31`: `p_hi(31, 4096) = 0.010201...` (`1.0201% > 1%`, rejected).
  - Hence at most `30` discordant worlds are admitted out of `4,096`.
- Net one-sided rate bound is at most `0.5%`.

## Negative control

A planted one-in-fifty bias yields `k = 82` one-sided discordant outcomes out of `n = 4,096`, giving exact 95% upper bound `0.024007...` (`2.40%`), exceeding both the `1%` total and `0.5%` net bounds and failing `GATE-SPARK-16`.
