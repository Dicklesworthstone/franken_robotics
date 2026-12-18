+++
[[row]]
id = "KA-520"
carrier = "N20a-20"
tests = ["frob-conformance::registry_ka_sens::sens_arithmetic", "frob-sense::lidar_quantization_sphere"]
+++

# KA-520: Lidar range quantization and blind zone against an analytic sphere

- **Section:** §20.8
- **Owner gate:** `GATE-SENS-14`
- **Tier / sites:** `G1` · `host, referee, strict, lockstep, cuda, metal`
- **Label / due:** `DESIGN` · `M3`
- **Carrying bead(s):** N20a-20
- **Stated truth:** Ranges equal the analytic sphere distances quantized by the card fields
- **Negative control:** (set: N20a-20) quantization by truncation, which reads 4.10 m at 0.1 rad against 4.11 m (plan-time: none stated)

## Derivation

Sphere of radius `R = 1 m` centered at `(5, 0, 0)` intersected by a ray from the origin at angle `theta = 0.1 rad`: `d = 5 cos(0.1) - sqrt(1 - (5 sin(0.1))^2) = 4.97502083 - 0.86650933 = 4.1085115... m` (printed `4.10851 m`). At `range_lsb = 0.01 m`, nearest-multiple rounding yields `4.11 m` while truncation yields `4.10 m`. Tolerance (set: `N20a-20`): half a quantization step plus the ray kernel's own bound (`GATE-SENS-14`). Control (set: `N20a-20`): truncation reports `4.10 m` against `4.11 m`.
