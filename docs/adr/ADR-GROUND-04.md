# ADR-GROUND-04: Identifiability Is Analysed Before Any Fit; Never Silently Regularized

- **ID:** `ADR-GROUND-04`
- **Status:** `accepted`
- **Governing bead:** `N30a-01`
- **First milestone:** `M1`
- **Plan references:** §30.3, `INV-GROUND-04`
- **Enforced-by:** `BD-390, N30a-15, N30a-20, N30b-23`

## Decision

Identifiability analysis runs before any parameter fit. A fit requested on an unidentifiable parameter combination is refused explicitly and is never quietly regularized.

## Reason

A silently regularized fit returns the prior and mislabels it as a physical measurement.

## Alternative excluded

Silent Tikhonov / ridge regularization fallback on rank-deficient or unexcited directions.

## Enforced by

- `BD-390` and `N30a-15`..`N30a-18` (identifiability analysis and excitation design).
- `N30a-20`..`N30a-25` (refusal on unidentifiable parameter combinations).
- `N30b-23` (`INV-GROUND-04` invariant battery).
