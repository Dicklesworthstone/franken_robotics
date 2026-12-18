+++
[[row]]
id = "KA-466"
carrier = "BD-099, BD-187"
tests = ["frob-conformance::registry_ka_sens::sens_rows_complete", "frob-sense::imu_at_rest"]
+++

# KA-466: IMU at rest

- **Section:** §20.5, §20.20
- **Owner gate:** `GATE-SENS-01`
- **Tier / sites:** `G1` · `host, referee, strict, lockstep, cuda, metal`
- **Label / due:** `DESIGN` · `M3`
- **Carrying bead(s):** BD-099, BD-187
- **Stated truth:** f = R_WS^T*(a_P - g) reads (0, 0, +g) with zero rate; gravity enters exactly once for prescribed and for floating bases
- **Negative control:** Gravity applied twice

## Derivation

At rest `a_P = 0` and `g = (0, 0, -g)` in world Z-up, so specific force `f = R_WS^T * (0 - g) = (0, 0, +g)` with angular velocity `omega = 0`. Tolerance remains `to-set` (`GATE-SENS-01`); `BD-099` proposes `10^-9` relative in `f64` with noise off (TARGET), to be fixed at the gate. Control: applying gravity twice reads `(0, 0, +2g)`.
