+++
[[row]]
id = "KA-517"
carrier = "N20a-17"
tests = ["frob-conformance::registry_ka_sens::sens_arithmetic", "frob-sense::wheel_odometry_quarter_circle"]
+++

# KA-517: Wheel odometry on a circular arc on a dry floor

- **Section:** §20.5
- **Owner gate:** `GATE-SENS-14`
- **Tier / sites:** `G1` · `host, referee, strict, lockstep, cuda, metal`
- **Label / due:** `DESIGN` · `M3`
- **Carrying bead(s):** N20a-17
- **Stated truth:** Encoder displacement equals travel while the wheel rolls
- **Negative control:** (set: N20a-17) the Euler-step mutant (old heading, 50 ms odometry period) (plan-time: none stated)

## Derivation

On a quarter-circle arc (`Delta theta = pi/2`) of outer/inner radii `1.25 m` and `0.75 m` (track `0.5 m`, centerline `R = 1.0 m`), wheel arc lengths are `(pi/2)*1.25 = 1.963495... m` (printed `1.9635 m`) and `(pi/2)*0.75 = 1.178097... m` (printed `1.1781 m`). Exact arc integration recovers endpoint `(1, 1)` and heading `pi/2`. Tolerance (set: `N20a-17`): 1 mm and 1 mrad after a quarter circle (`GATE-SENS-14`). Control (set: `N20a-17`): Euler-step integration with old heading at 50 ms period misses by >1 mm.
