+++
[[row]]
id = "KA-501"
carrier = "BD-190, N20b-13"
tests = ["frob-conformance::registry_ka_sens::sens_arithmetic", "frob-conformance::docking_grid_561"]
+++

# KA-501: Docking grid, U = 1/2 + i/32 for i = 0..16 and eps = j/64 for j = 0..32

- **Section:** §20.16, §20.20
- **Owner gate:** `GATE-SENS-13`
- **Tier / sites:** `G1` · `host, referee, strict, lockstep, cuda, metal`
- **Label / due:** `DESIGN` · `M3`
- **Carrying bead(s):** BD-190, N20b-13
- **Stated truth:** A cell is admitted exactly when 2j < 32 + i: 344 of 561 admitted, 217 excluded, nine exactly on the boundary (the even i)
- **Negative control:** Unguarded single precision misclassifies near the boundary

## Derivation

Substituting `U = (16 + i)/32` and `eps = j/64` into `eps < (U + 1/2)/4 = (32 + i)/128` yields exact integer predicate `2j < 32 + i`. Over `17 * 33 = 561` grid cells: 344 satisfy `2j < 32 + i`, 9 satisfy `2j == 32 + i` (even `i in {0, 2, ..., 16}`), and `561 - 344 = 217` are excluded (`GATE-SENS-13`). Control: unguarded `f32` misclassifies boundary cells.
