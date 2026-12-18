+++
[[row]]
id = "KA-493"
carrier = "BD-241"
tests = ["frob-conformance::registry_ka_sens::sens_rows_complete", "frob-sense::quadruped_symmetry_order_two"]
+++

# KA-493: Quadruped symmetric fore-aft and left-right with a forward depth camera on the sagittal plane

- **Section:** §20.13, §20.20
- **Owner gate:** `GATE-SENS-10`
- **Tier / sites:** `G1` · `host`
- **Label / due:** `DESIGN` · `M3`
- **Carrying bead(s):** BD-241
- **Stated truth:** Gamma_mech = C2 x C2 of order four; Gamma_obs has order two (the left-right reflection survives if rows are read out top to bottom; the fore-aft reflection and the half-turn do not); augmentation doubles the data
- **Negative control:** The fore-aft reflection fails the equivariance test

## Derivation

Mechanical symmetry group `C2 x C2` has order 4 (`e, R_LR, R_FA, R_180`). Adding a forward sagittal depth camera breaks `R_FA` and `R_180`, leaving `{e, R_LR}` of order 2 (`GATE-SENS-10`). Control: testing fore-aft reflection fails the observation equivariance check.
