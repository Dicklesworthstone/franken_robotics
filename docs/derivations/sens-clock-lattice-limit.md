+++
[[row]]
id = "KA-474"
carrier = "BD-078"
tests = ["frob-conformance::registry_ka_sens::sens_arithmetic", "frob-sense::clock_lattice_q_limit"]
+++

# KA-474: Admission of the clock lattice

- **Section:** §20.4.1
- **Owner gate:** `GATE-SENS-04`
- **Tier / sites:** `G1` · `host`
- **Label / due:** `DESIGN` · `M3`
- **Carrying bead(s):** BD-078
- **Stated truth:** A lattice with common denominator Q above 2^40 is refused (FROB-REF-440); at the limit a run of 10^6 s stays below 2^60 quanta
- **Negative control:** (set: N20b-24) no limit: a lattice with Q above 2^40 is admitted (plan-time: none stated)

## Derivation

At `Q = 2^40` and `T = 10^6 s`, total quanta is `10^6 * 2^40 = 1_099_511_627_776_000_000 < 2^60 = 1_152_921_504_606_846_976` (since `10^6 < 2^20 = 1_048_576`). Any lattice with `Q > 2^40` is refused with `FROB-REF-440`. Control (`set: N20b-24`): removing the `2^40` admission cap admits oversized lattices.
