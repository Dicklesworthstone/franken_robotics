# ADR-GROUND-09: Drift Is Tested on Ranks and Misses, Not Raw Kernel Discrepancy or Optimal Transport

- **ID:** `ADR-GROUND-09`
- **Status:** `accepted`
- **Governing bead:** `N30a-01`
- **First milestone:** `M1`
- **Plan references:** §30.3
- **Enforced-by:** `N30a-40, N30a-41, N30a-42, N30a-43`

## Decision

Calibration drift is detected using rank statistics and conformal miss-rate tests on residuals rather than raw-distribution kernel discrepancy (MMD) or optimal-transport (Wasserstein) tests.

## Reason

Kernel discrepancy and optimal-transport tests lack statistical power at typical calibration sample sizes of roughly twenty scalar residuals.

## Alternative excluded

Raw-distribution MMD or Wasserstein two-sample drift detectors.

## Enforced by

- `N30a-40`..`N30a-43` (rank and miss-rate drift detector implementation and power tests).
