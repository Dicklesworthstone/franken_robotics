+++
[[row]]
id = "KA-472"
carrier = "BD-078"
tests = ["frob-conformance::registry_ka_sens::sens_rows_complete", "frob-sense::clock_lattice_zero_drift"]
+++

# KA-472: Integer event schedule against exact rational arithmetic

- **Section:** §20.4.1, §20.19
- **Owner gate:** `GATE-SENS-04`
- **Tier / sites:** `G0` · `host`
- **Label / due:** `DESIGN` · `M3`
- **Carrying bead(s):** BD-078
- **Stated truth:** The k-th nominal event of every clock is at phase + k*period exactly (INV-SENS-04, PO-SENS-01); lateness is zero under split and less than h under hold
- **Negative control:** A floating-point accumulator drifts

## Derivation

On common denominator `Q`, nominal event `k` is exact integer `phase_q + k * period_q`, giving zero drift over `10^9` ticks (`INV-SENS-04`, `PO-SENS-01`). Under `split`, lateness is 0; under `hold`, `0 <= realized - nominal < h`. Control: an `f32`/`f64` repeated-addition accumulator drifts.
