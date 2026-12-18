+++
[[row]]
id = "KA-470"
carrier = "BD-187, BD-188"
tests = ["frob-conformance::registry_ka_sens::sens_rows_complete", "frob-sense::lidar_pattern_geometry"]
+++

# KA-470: Lidar pattern

- **Section:** §20.20
- **Owner gate:** `GATE-SENS-01`
- **Tier / sites:** `G1` · `host, referee, strict, lockstep, cuda, metal`
- **Label / due:** `DESIGN` · `M3`
- **Carrying bead(s):** BD-187, BD-188
- **Stated truth:** Beam geometry and per-beam instants match the pattern definition
- **Negative control:** none stated

## Derivation

Per-beam azimuth/elevation directions and firing instants match the lidar pattern card exactly (`GATE-SENS-01`). Control remains `none stated` (open obligation for `N38b-32`).
