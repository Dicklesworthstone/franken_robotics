+++
[[row]]
id = "KA-465"
carrier = "BD-187"
tests = ["frob-conformance::registry_ka_sens::sens_rows_complete", "frob-sense::depth_analytic_ray_distance"]
+++

# KA-465: Depth camera against analytic scenes

- **Section:** §20.20
- **Owner gate:** `GATE-SENS-01`
- **Tier / sites:** `G1` · `host, referee, strict, lockstep, cuda, metal`
- **Label / due:** `DESIGN` · `M3`
- **Carrying bead(s):** BD-187
- **Stated truth:** Reported range equals the analytic ray distance
- **Negative control:** Ray distance swapped for optical depth

## Derivation

For a ray `(o, d)` hitting an analytic surface at parameter `t`, the Euclidean ray distance is `t` (distinct from optical depth `z = t * cos(theta)`). Tolerance: within 1 mm plus the brick bound (`GATE-SENS-01`). Control: swapping Euclidean ray distance for optical depth fails off-axis pixels.
