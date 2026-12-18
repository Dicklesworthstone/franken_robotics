+++
[[row]]
id = "KA-473"
carrier = "N20a-05, BD-078"
tests = ["frob-conformance::registry_ka_sens::sens_arithmetic", "frob-sense::clock_drift_50ppm"]
+++

# KA-473: Drifting clock

- **Section:** §20.4.1, §20.20
- **Owner gate:** `GATE-SENS-04`
- **Tier / sites:** `G1` · `host, referee, strict, lockstep, cuda, metal`
- **Label / due:** `DESIGN` · `M3`
- **Carrying bead(s):** N20a-05, BD-078
- **Stated truth:** A rate error of 50 parts per million is the rational 1/20,000; two sensors 50 parts per million apart separate by 1 ms after 20 s, exactly
- **Negative control:** A floating-point accumulator drifts from this

## Derivation

Exact rational rate error `50 / 1_000_000 = 1 / 20_000`. Over `T = 20 s`, separation is `20 * (1 / 20_000) = 1 / 1_000 s = 1 ms` exactly. Control: floating-point accumulator drifts from exact 1 ms.
