+++
[[row]]
id = "KA-500"
carrier = "BD-190, N20b-13"
tests = ["frob-conformance::registry_ka_sens::sens_arithmetic", "frob-conformance::docking_equality_excluded"]
+++

# KA-500: Docking at equality, U = 3/4 and eps = 5/16

- **Section:** §20.16
- **Owner gate:** `GATE-SENS-13`
- **Tier / sites:** `G1` · `host`
- **Label / due:** `DESIGN` · `M3`
- **Carrying bead(s):** BD-190, N20b-13
- **Stated truth:** Both worlds can report 15/16 while requiring u1 = -1/4 and u1 = -3/4; the strict predicate fails
- **Negative control:** (set: BD-190, N20b-13) the non-strict comparator, which admits the equality case (353 cells on the grid) (plan-time: none stated in §20.16)

## Derivation

At `U = 3/4`, `p = 5/8`, `eps = 5/16`: `p + eps = 5/8 + 5/16 = 15/16` and `2p - eps = 5/4 - 5/16 = 15/16`, so reading `15/16` is compatible with both `g = 1` (requiring `u1 = 1 - 5/4 = -1/4`) and `g = 2` (requiring `u1 = 1/2 - 5/4 = -3/4`). Strict `<` rejects equality; non-strict `<=` falsely admits the 9 boundary cells (`344 + 9 = 353`). Control (set: `BD-190, N20b-13`): non-strict comparator `<=`.
