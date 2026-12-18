+++
[[row]]
id = "KA-488"
carrier = "BD-120, BD-239"
tests = ["frob-conformance::registry_ka_sens::sens_rows_complete", "frob-sense::gauge_subspace_dim_four"]
+++

# KA-488: Gauge of IMU, encoders, contact switches and gravity

- **Section:** §20.11, §20.20
- **Owner gate:** `GATE-SENS-08`
- **Tier / sites:** `G1` · `host, referee, strict, lockstep, cuda, metal`
- **Label / due:** `DESIGN` · `M3`
- **Carrying bead(s):** BD-120, BD-239
- **Stated truth:** The unobservable subspace has dimension four: global position and yaw (PO-SENS-09), found analytically and by finite perturbation
- **Negative control:** none stated (a smaller null space is a defect in a sensor model)

## Derivation

Invariance under 3D translation `(dx, dy, dz)` and yaw rotation about gravity gives a 4D gauge subspace (`PO-SENS-09`). Tolerance: exact dimension 4; 5% agreement of linearized and finite-perturbation forms (`GATE-SENS-08`). Control remains `none stated` (open obligation for `N38b-32`).
