+++
[[row]]
id = "KA-496"
carrier = "BD-242, N20b-05, N20b-06"
tests = ["frob-conformance::registry_ka_sens::boundary_and_rerun_flags", "frob-sense::pose_graph_bumped_lidar"]
+++

# KA-496: Pose graph, bumped sensor: four-sensor rig with all six pairwise measurements, planted lidar bump of 2 deg and 15 mm

- **Section:** §20.14, §20.20
- **Owner gate:** `GATE-SENS-11`
- **Tier / sites:** `G1` · `referee`
- **Label / due:** `DESIGN` · `M3`
- **Carrying bead(s):** BD-242, N20b-05, N20b-06
- **Stated truth:** Recovered and attributed to the lidar node with r_perp at noise level; on a tree r_perp is identically zero (PO-SENS-08)
- **Negative control:** A tree refuses localization (FROB-REF-446)

## Derivation

On `K_4` (6 pairwise measurements, cycle space dimension `6 - 3 = 3`), a single-node bump of 2 deg and 15 mm is uniquely localized to the lidar node within 0.1 deg and 1 mm in 100/100 seeds (`GATE-SENS-11`); on a spanning tree (cycle space dim 0), `r_perp = 0` identically (`PO-SENS-08`). Stated control text is a boundary behavior (`boundary-only` flag until `N38b-28`'s mutation `NC-0619` is seeded onto the row).
