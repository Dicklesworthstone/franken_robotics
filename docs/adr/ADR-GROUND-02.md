# ADR-GROUND-02: The Unit of Calibration Is the Cell; One Band Per Cell

- **ID:** `ADR-GROUND-02`
- **Status:** `accepted`
- **Governing bead:** `N30a-01`
- **First milestone:** `M1`
- **Plan references:** §30.3, `INV-GROUND-03`
- **Enforced-by:** `N30a-07, N30a-36, N30b-23`

## Decision

The unit of calibration is the cell (`frob_ground::cell`). Every conformal reality band belongs to exactly one calibrated cell and is never pooled or extrapolated across cells.

## Reason

Conformal coverage guarantees hold for exchangeable draws only; pooling across regimes hides a failing regime inside an average.

## Alternative excluded

One shared reality band per robot class.

## Enforced by

- `N30a-07` (cell scope key definition and equality rules).
- `N30a-36` (per-cell conformal band construction and cross-cell refusal).
- `N30b-23` (`INV-GROUND-03` invariant battery).
