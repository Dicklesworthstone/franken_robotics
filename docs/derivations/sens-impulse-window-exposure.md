+++
[[row]]
id = "KA-475"
carrier = "N20a-06, N20a-16"
tests = ["frob-conformance::registry_ka_sens::sens_arithmetic", "frob-conformance::registry_ka_sens::boundary_and_rerun_flags", "frob-sense::force_impulse_window_opens_at"]
+++

# KA-475: Impulse inside one exposure of a force sensor

- **Section:** §20.4.3, §20.20
- **Owner gate:** `GATE-SENS-04`
- **Tier / sites:** `G1` · `host, referee, strict, lockstep, cuda, metal`
- **Label / due:** `DESIGN` · `M3`
- **Carrying bead(s):** N20a-06, N20a-16
- **Stated truth:** An impact of 0.2 N*s inside one 10 ms half-open window reads 20 N in that window's average and 0 in the adjacent one; an impulse exactly at t belongs to the window that opens at t
- **Negative control:** A closed-closed window counts it twice
- **Unreconciled note:** boundary t in [open, close) vs KA-204 (a, b]; pending N20a-49

## Derivation

Average force over a `10 ms = 1/100 s` window for an impulse of `J = 0.2 N*s = 1/5 N*s` is `(1/5) / (1/100) = 20 N` in that window and `0 N` in adjacent windows. Half-open convention `[open, close)` (`OpensAt`) assigns a boundary impulse at `t` to the opening window; this disagrees with `KA-204`'s `(a, b]` and both rows carry `flagged: unreconciled` (`printed` non-empty) until `N20a-49` issues a dated ruling. Control: a closed-closed window `[a, b]` double-counts the boundary impulse.
