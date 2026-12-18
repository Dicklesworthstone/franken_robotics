+++
[[row]]
id = "KA-489"
carrier = "N20a-37, N20a-39"
tests = ["frob-conformance::registry_ka_sens::sens_arithmetic", "frob-conformance::registry_ka_sens::boundary_and_rerun_flags"]
+++

# KA-489: T-junction alias: charging plate at the end of the left branch in world L and of the right branch in world R, branches 10 m, plate detected only by contact or within 0.5 m, battery 12 m of travel

- **Section:** §20.12, §20.20
- **Owner gate:** `GATE-SENS-09`
- **Tier / sites:** `G1` · `referee`
- **Label / due:** `DESIGN` · `M3`
- **Carrying bead(s):** N20a-37, N20a-39
- **Stated truth:** Transcripts are identical up to the turn; a wrong turn is discovered after 9.5 m and costs 9.5 + 9.5 + 10 = 29 m; the witness is accepted; no causal policy succeeds in both worlds and with equal priors success is at most 1/2
- **Negative control:** With a 29 m budget the witness is rejected

## Derivation

Discovery distance on a wrong 10 m branch with 0.5 m detection radius is `10 - 0.5 = 9.5 m = 19/2 m`. Recovery requires returning `9.5 m` and traversing the other `10 m` branch: `9.5 + 9.5 + 10 = 29 m > 12 m` battery budget, so success sets are disjoint and equal-prior success is at most `1/2`. Stated control text is a boundary behavior (`boundary-only` flag until `N38b-28`'s mutation `NC-0618` is seeded onto the row).
