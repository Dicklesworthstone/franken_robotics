+++
[[row]]
id = "KA-499"
carrier = "BD-190, N20b-13"
tests = ["frob-conformance::registry_ka_sens::sens_arithmetic", "frob-conformance::docking_worked_commands"]
+++

# KA-499: Docking, worked commands at U = 3/4

- **Section:** §20.16
- **Owner gate:** `GATE-SENS-13`
- **Tier / sites:** `G1` · `host`
- **Label / due:** `DESIGN` · `M3`
- **Carrying bead(s):** BD-190, N20b-13
- **Stated truth:** With p = 1/4 the commands are (1/4, 1/2, -3/4) for g = 1 and (1/4, 0, -1/4) for g = 2, both reaching (1, 0), tolerable error below 1/8; with p = 5/8 it is below 5/16
- **Negative control:** (set: N20b-13) the a/2 term omitted from the position update, which fails the worked commands (plan-time: none stated)

## Derivation

At `U = 3/4` and `p = 1/4`: for `g = 1`, `u = (1/4, 1 - 1/2, 1/4 - 1) = (1/4, 1/2, -3/4)`; for `g = 2`, `u = (1/4, 1/2 - 1/2, 1/4 - 1/2) = (1/4, 0, -1/4)`, both reaching `(x3, v3) = (1, 0)` with `eps < p/2 = 1/8`. At maximal `p = (3/4 + 1/2)/2 = 5/8`, `eps < 5/16`. Control (set: `N20b-13`): omitting the `a/2` term from the discrete position update fails `(x3, v3) = (1, 0)`.
