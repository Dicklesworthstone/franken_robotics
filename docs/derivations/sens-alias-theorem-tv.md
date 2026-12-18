+++
[[row]]
id = "KA-490"
carrier = "N20a-37"
tests = ["frob-conformance::registry_ka_sens::sens_rows_complete", "frob-sense::alias_theorem_le_cam"]
+++

# KA-490: Alias theorem (PO-SENS-07)

- **Section:** §20.12, §20.19
- **Owner gate:** `GATE-SENS-09`
- **Tier / sites:** `G0` · `host`
- **Label / due:** `DESIGN` · `M3`
- **Carrying bead(s):** N20a-37
- **Stated truth:** Identical delivered transcripts and disjoint success sets exclude every causal policy; with equal priors and observation laws P and Q the probability of choosing correctly is at most (1 + TV(P, Q))/2
- **Negative control:** none stated

## Derivation

By Le Cam's two-point bound, for equal priors on hypotheses `P` and `Q` with disjoint success sets, any measurable decision rule achieves success probability at most `(1 + TV(P, Q)) / 2`, which reduces to `1/2` when `TV(P, Q) = 0` (`PO-SENS-07`). Control remains `none stated` (open obligation for `N38b-32`).
