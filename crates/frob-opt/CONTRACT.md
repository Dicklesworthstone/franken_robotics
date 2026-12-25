# Crate Contract: `frob-opt`

Layer 4, Rank 7 — Decision plane — Tier Solid+Frontier (§28, `N28b`/`N28c`/`N23b`/`N24c`; scope cap 14,000 lines of Rust including tests).

## Purpose

`frob-opt` provides design-space optimization and evaluation-rung integrity guards: first-change lineage bisection with mandatory prefix verification (`N28b-02`), selecting-rung winner-containment and regret retention cuts (`N23b-35:cx-511`), defensive-mixture (`eps > 0`) item-bank estimation with realized variance reporting and tier-correction weight-product refusal (`N24c-31:arena-i1/i2`), and controller-budget curve-fit goodness-of-fit refusal (`N28c-35`).

## Inputs

- Lineage pass/fail edit histories, predicted vs true design rankings with retention cutoff `k` and optional finalist count `m`, item-bank sampling distributions with defensive mixture weight `eps`, tier-correction importance weight bounds, and `(budget, objective)` curves.

## Outputs

- `BisectOutcome`, `RungSelectionVerdict`, `ItemBankEstimate`, and `CurveFitOutcome`, each carrying `frob_core::auth::NoAuthorization::VALUE` (`INV-SAFE-05`) and explicit failure/refusal variants.
- `FinalistCut` includes the winner verdict, containment rank, recall, and admissibility of the requested cut.

## Invariants

- **Prefix-verified first-change (`N28b-02`):** Non-monotone edit histories such as `(pass, fail, pass, pass, pass, fail)` report the true earliest failing edit (`index 1`) rather than a binary-search bracket around the last transition.
- **Winner-containment & regret cut (`N23b-35:cx-511`):** High Kendall tau never overrides a retention cutoff `k` that discards the true #1 design or breaches the regret threshold. Both checks return `None` if the loss at this cut exceeds the finite binary64 range.
- **Finalist containment.** `winner_check` accepts any tied winner at the winner gate. `finalist_check` also requires every design tied with or above the m-th true score. Recall uses the size of this expanded set. Predicted ties place non-finalists first to measure the worst cut.
- **Defensive mixture & weight-product guard (`N24c-31`):** Zero or negative defensive mixture `eps <= 0` is refused; realized sample variance is reported alongside forecast variance; composing item-bank weights with tier-correction weights is refused fail-closed (`refuse_with_tier_correction`).
- **Curve-unfit refusal (`N28c-35`).** The inverse-budget fit measures near-constant columns against 10⁻¹⁸ times each column's squared peak magnitude. Coefficients and the absolute residual bound use the original units. A degenerate budget grid, an unrepresentable slope, or failure of either threshold returns `CurveFitOutcome::CurveUnfit`.
- **Workspace hygiene (L-1, L-6, L-7, L-11):** Layer 4, rank 7, decision plane; `#![forbid(unsafe_code)]`; zero stdout/stderr printing; zero cyclic edge to `frob-arena` (rank 6).

## Refusals

No crate-local refusal codes (`refusals = []`); domain errors return typed `Result` / verdict enums.

## Determinism class

`D1` (Replay-exact floating-point statistics and deterministic prefix scans).

## Evidence class of outputs

`Tested` (verified against `N28b-02`, `N23b-35:cx-511`, `N24c-31:arena-i1/i2`, and `N28c-35` counterexamples; carries `reality: no-claim`).

## Validity domain

- Non-empty lineage slices, matching-length finite score vectors with `n >= 2`, `1 <= k <= n` and `1 <= m <= n`, finite positive weights and `0 < eps <= 1`, and at least 3 finite positive budget observations for curve fitting.

## Oracles

- `crates/frob-opt/tests/conformance.rs`: verifies `(pass, fail, pass, pass, pass, fail)` first-change index 1, 40-design `cx-511` rejection at `k = 2` vs acceptance at `k = 3`, `eps = 0` refusal and `10 * 20 = 200` tier-correction composition refusal, and `curve-unfit` rejection on high-residual curves.

## Known gaps

- Multi-fidelity Bayesian optimization loops and adjoint-backed shape parameterization belong to downstream §28 beads.
