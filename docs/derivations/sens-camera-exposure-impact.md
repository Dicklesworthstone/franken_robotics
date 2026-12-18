+++
[[row]]
id = "KA-481"
carrier = "N20a-07, BD-188"
tests = ["frob-conformance::registry_ka_sens::owner_set_cells", "frob-sense::camera_exposure_segmented_impact"]
+++

# KA-481: Camera exposure across an impact

- **Section:** §20.4.4, §20.20
- **Owner gate:** `GATE-SENS-06`
- **Tier / sites:** `G1` · `host, referee, strict, lockstep, cuda, metal`
- **Label / due:** `DESIGN` · `M3`
- **Carrying bead(s):** N20a-07, BD-188
- **Stated truth:** No blur beyond the segmented pose history; interpolation never crosses a boundary at which an impact reset a velocity
- **Negative control:** A linear pose blend across the reset

## Derivation

Pose interpolation splits at every impulse/velocity-reset instant so exposure integration never blends across a discontinuity. Tolerance (set: `BD-188`, Round-4 Note #1): each row's column offset on the impact fixture within 0.01 pixel of the segmented-history value, no row beyond the true excursion (`GATE-SENS-06`). Control: a linear pose blend across the velocity reset produces fabricated blur.
