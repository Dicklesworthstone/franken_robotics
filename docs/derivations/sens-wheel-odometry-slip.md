+++
[[row]]
id = "KA-518"
carrier = "N20a-17"
tests = ["frob-conformance::registry_ka_sens::owner_set_cells", "frob-sense::wheel_odometry_slip_patch"]
+++

# KA-518: Wheel odometry with a deliberate slip on a film patch

- **Section:** §20.5, §20.8
- **Owner gate:** `GATE-SENS-14`
- **Tier / sites:** `G1` · `host, referee, strict, lockstep, cuda, metal`
- **Label / due:** `DESIGN` · `M3`
- **Carrying bead(s):** N20a-17
- **Stated truth:** The odometry error equals the slip distance in the contact telemetry
- **Negative control:** (set: N20a-17) an odometry source that reads true base velocity, which shows zero error on the patch (plan-time: none stated)

## Derivation

Honest wheel odometry integrates wheel encoder rotation rather than privileged base velocity, so accumulated position error across a film slip patch equals integrated contact slip distance. Tolerance (set: `N20a-17`): larger of 1 mm and 0.5% of slip (`GATE-SENS-14`). Control (set: `N20a-17`): reading true base velocity yields zero error on the slip patch.
