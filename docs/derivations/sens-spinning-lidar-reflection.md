+++
[[row]]
id = "KA-494"
carrier = "BD-241, N20b-01"
tests = ["frob-conformance::registry_ka_sens::owner_set_cells", "frob-sense::spinning_lidar_reflection_symmetry"]
+++

# KA-494: Spinning lidar on the plane of symmetry under reflection

- **Section:** §20.13, §20.20
- **Owner gate:** `GATE-SENS-10`
- **Tier / sites:** `G1` · `host`
- **Label / due:** `DESIGN` · `M3`
- **Carrying bead(s):** BD-241, N20b-01
- **Stated truth:** Broken with per-beam instants, at first order in the product of body rate and scan time; restored only if the scan is treated as instantaneous, and the report says which was assumed
- **Negative control:** (set: N20b-01) the timing clause removed, which admits the spinning lidar's reflection (plan-time: none stated)

## Derivation

A clockwise/counterclockwise spin direction reverses handedness under planar reflection, breaking symmetry at `O(omega * T_scan)` whenever per-beam firing instants are modeled (`GATE-SENS-10`). Control (set: `N20b-01`): removing the timing clause falsely admits reflection symmetry.
