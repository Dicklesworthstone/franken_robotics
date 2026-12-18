+++
[[row]]
id = "KA-469"
carrier = "BD-099, BD-187"
tests = ["frob-conformance::registry_ka_sens::sens_rows_complete", "frob-sense::imu_turntable"]
+++

# KA-469: IMU on a turntable

- **Section:** §20.20
- **Owner gate:** `GATE-SENS-01`
- **Tier / sites:** `G1` · `host, referee, strict, lockstep, cuda, metal`
- **Label / due:** `DESIGN` · `M3`
- **Carrying bead(s):** BD-099, BD-187
- **Stated truth:** Reads the table rate
- **Negative control:** none stated

## Derivation

An IMU mounted on a rigid turntable spinning at constant rate `omega_table` reports angular rate `R_WS^T * omega_table`. Tolerance remains `to-set` (`GATE-SENS-01`); `BD-099` proposes `10^-9` relative in `f64` with noise off (TARGET). Control remains `none stated` (open obligation for `N38b-32`).
