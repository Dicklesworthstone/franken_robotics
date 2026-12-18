+++
rows = ["KA-268"]
carrier = "BD-106, BD-110, BD-245"
+++

# Skeleton Known Answer `KA-268` (`skel-ka-268-mecanum-parallel-rollers`)

- **Section:** §14.10
- **Owner gate:** GATE-SKEL-04
- **Tier / sites:** `G1` · host
- **Due:** `M1`
- **Carrying beads:** BD-106, BD-110, BD-245

## Case and Truth

- **Case:** Mecanum base with all four roller axes parallel
- **Truth:** Twist-to-wheel map rank 2 instead of 3; growth vector (2, 3) != (3); stage 4 refuses FROB-REF-118 while curvature test passes
- **Negative control:** Curvature test used in place of rank/growth-vector wheel-layout test fails to refuse FROB-REF-118 (BD-106, BD-110, BD-245)

## Derivation

Exact specification check for `KA-268` (§14.10, `GATE-SKEL-04`): Twist-to-wheel map rank 2 instead of 3; growth vector (2, 3) != (3); stage 4 refuses FROB-REF-118 while curvature test passes. Negative control: Curvature test used in place of rank/growth-vector wheel-layout test fails to refuse FROB-REF-118 (BD-106, BD-110, BD-245).
