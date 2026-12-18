+++
[[row]]
id = "KA-487"
carrier = "BD-120, BD-239"
tests = ["frob-conformance::registry_ka_sens::sens_rows_complete", "frob-sense::corridor_observability_gramian"]
+++

# KA-487: Corridor Gramian: walls at y = +/-a, one beam measuring a - y with variance s^2, N samples at rest

- **Section:** §20.11, §20.20
- **Owner gate:** `GATE-SENS-08`
- **Tier / sites:** `G1` · `host, referee, strict, lockstep, cuda, metal`
- **Label / due:** `DESIGN` · `M3`
- **Carrying bead(s):** BD-120, BD-239
- **Stated truth:** H = (0, -1); W = (N/s^2)*diag(0, 1); null vector (1, 0). A second beam at 45 deg reads (a - y)*sqrt(2) and adds nothing along x; a beam reaching an end wall at x = b reads b - x and makes W full rank
- **Negative control:** none stated

## Derivation

For measurement `z = a - y`, Jacobian `H = (0, -1)` yields `W = (N/s^2) * H^T H = (N/s^2) * diag(0, 1)` with null vector `(1, 0)`. A 45-deg side-wall beam reads `(a - y)*sqrt(2)` with `H = (0, -sqrt(2))`, keeping `(1, 0)` unobservable; an end-wall beam `b - x` contributes `H = (-1, 0)` and restores rank 2. Tolerance: linearized and empirical forms agree within 5% in non-zero eigenvalues (`GATE-SENS-08`). Control remains `none stated` (open obligation for `N38b-32`).
