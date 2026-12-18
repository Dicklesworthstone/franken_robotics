+++
[[row]]
id = "KA-467"
carrier = "BD-099, BD-187"
tests = ["frob-conformance::registry_ka_sens::sens_rows_complete", "frob-sense::imu_free_fall"]
+++

# KA-467: IMU in free fall without rotation

- **Section:** §20.5, §20.20
- **Owner gate:** `GATE-SENS-01`
- **Tier / sites:** `G1` · `host, referee, strict, lockstep, cuda, metal`
- **Label / due:** `DESIGN` · `M3`
- **Carrying bead(s):** BD-099, BD-187
- **Stated truth:** Specific force zero
- **Negative control:** Gravity applied twice

## Derivation

In free fall without rotation `a_P = g`, so `f = R_WS^T * (a_P - g) = (0, 0, 0)`. Tolerance remains `to-set` (`GATE-SENS-01`); `BD-099` proposes `10^-9` relative in `f64` with noise off (TARGET). Control: applying gravity twice yields non-zero specific force.
