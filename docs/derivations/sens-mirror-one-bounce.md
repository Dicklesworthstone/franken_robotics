+++
[[row]]
id = "KA-482"
carrier = "N20a-21"
tests = ["frob-conformance::registry_ka_sens::sens_arithmetic", "frob-sense::mirror_one_bounce_phantom"]
+++

# KA-482: One-bounce mirror return

- **Section:** §20.6, §20.20
- **Owner gate:** `GATE-SENS-07`
- **Tier / sites:** `G1` · `host, referee, strict, lockstep, cuda, metal`
- **Label / due:** `DESIGN` · `M3`
- **Carrying bead(s):** N20a-21
- **Stated truth:** The reported point is the reflection of the true hit point through the mirror plane (PO-SENS-04): a target at (1, 2, 0) and a mirror plane x = 3 give a phantom at (5, 2, 0)
- **Negative control:** (set: N20a-21) a mirror that reports the first-hit range d1, 3.2311 m (plan-time: none stated)

## Derivation

Reflecting `(1, 2, 0)` across plane `x = 3` gives `(2*3 - 1, 2, 0) = (5, 2, 0)`. From origin `(0, 0, 0)` toward `(5, 2, 0)`, total reflected path length is `sqrt(5^2 + 2^2) = sqrt(29) = 5.3851648... m` (printed `5.3852 m`), while first-hit intersection with `x = 3` is at `(3, 6/5, 0)` with distance `d1 = (3/5) * sqrt(29) = 3.2310989... m` (printed `3.2311 m`). Tolerance (set: `N20a-21`): 1 mm plus the ray kernel's bound (`GATE-SENS-07`). Control (set: `N20a-21`): reporting first-hit range `d1 = 3.2311 m` instead of phantom range `5.3852 m`.
