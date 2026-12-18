+++
[[row]]
id = "KA-480"
carrier = "BD-188"
tests = ["frob-conformance::registry_ka_sens::sens_arithmetic", "frob-sense::lidar_motion_distortion"]
+++

# KA-480: Lidar motion distortion: 10 Hz spin on a robot yawing at 1 rad/s, wall at 5 m

- **Section:** §20.7, §20.20
- **Owner gate:** `GATE-SENS-06`
- **Tier / sites:** `G1` · `host, referee, strict, lockstep, cuda, metal`
- **Label / due:** `DESIGN` · `M3`
- **Carrying bead(s):** BD-188
- **Stated truth:** The robot turns 0.1 rad during a scan; the wall is displaced by 0.5 m across the scan seam
- **Negative control:** none stated

## Derivation

A 10 Hz spin takes `T_scan = 1/10 s`. At yaw rate `1 rad/s`, the robot turns `Delta theta = 1 * (1/10) = 1/10 = 0.1 rad`. At wall range `R = 5 m`, the seam displacement is `R * Delta theta = 5 * (1/10) = 1/2 = 0.5 m`. Tolerance: within 1 cm (`GATE-SENS-06`). Control remains `none stated` (open obligation for `N38b-32`).
