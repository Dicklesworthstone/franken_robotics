+++
[[row]]
id = "KA-516"
carrier = "N20a-16"
tests = ["frob-conformance::registry_ka_sens::owner_set_cells", "frob-sense::ft_coadjoint_action"]
+++

# KA-516: Force-torque sensor: dead weight and a known offset torque

- **Section:** §20.5
- **Owner gate:** `GATE-SENS-14`
- **Tier / sites:** `G1` · `host, referee, strict, lockstep, cuda, metal`
- **Label / due:** `DESIGN` · `M3`
- **Carrying bead(s):** N20a-16
- **Stated truth:** The reading is the wrench moved to the sensor frame and reference point by the coadjoint action of §11
- **Negative control:** (set: N20a-16) the end-of-window transport mutant and a sign-flipped moment arm (plan-time: none stated)

## Derivation

Wrench transport under `Ad*_g` preserves spatial force-torque pairing with lever-arm sign `tau_S = R^T (tau_W + r x f_W)`. Tolerance (set: `N20a-16`): `10^-9` relative on referee, `10^-4` on single-precision tiers (`GATE-SENS-14`). Control (set: `N20a-16`): end-of-window transport mutant and sign-flipped moment arm.
