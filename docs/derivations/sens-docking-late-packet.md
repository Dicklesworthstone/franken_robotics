+++
[[row]]
id = "KA-502"
carrier = "BD-134, BD-190, N20b-13"
tests = ["frob-conformance::registry_ka_sens::sens_arithmetic", "frob-conformance::docking_late_packet"]
+++

# KA-502: Docking, packet arrives after the third command is committed

- **Section:** §20.16, §20.20
- **Owner gate:** `GATE-SENS-13`
- **Tier / sites:** `G1` · `host, referee, strict, lockstep, cuda, metal`
- **Label / due:** `DESIGN` · `M3`
- **Carrying bead(s):** BD-134, BD-190, N20b-13
- **Stated truth:** A causal controller issues one command vector in both worlds; the final position g*(2p + u1) cannot equal 1 for both gains; all 561 cells are excluded
- **Negative control:** (set: N20b-13) a late packet treated as on time (plan-time: none stated)

## Derivation

If no reading arrives before `u2` is committed, any causal controller outputs one `(p, u1, u2)` independent of `g`, giving `x3(g=2) = 2 * x3(g=1)`, which cannot both equal `1`. Thus 0 of 561 cells are admitted (`561` excluded). Control (set: `N20b-13`): treating a late packet as on time falsely admits 344 cells.
