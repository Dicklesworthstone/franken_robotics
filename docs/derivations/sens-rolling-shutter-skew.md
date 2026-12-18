+++
[[row]]
id = "KA-479"
carrier = "BD-188"
tests = ["frob-conformance::registry_ka_sens::sens_arithmetic", "frob-sense::rolling_shutter_skew"]
+++

# KA-479: Rolling shutter: focal length 600 pixels, 16 ms readout, yaw 2 rad/s, vertical edge near the optical axis

- **Section:** §20.7, §20.20
- **Owner gate:** `GATE-SENS-06`
- **Tier / sites:** `G1` · `host, referee, strict, lockstep, cuda, metal`
- **Label / due:** `DESIGN` · `M3`
- **Carrying bead(s):** BD-188
- **Stated truth:** Skew 600 * 2 * 0.016 = 19.2 pixels from the first row to the last
- **Negative control:** A global-shutter build shows none

## Derivation

Small-angle horizontal pixel displacement near the optical axis is `f * omega_yaw * T_readout = 600 * 2 * (16 / 1000) = 19200 / 1000 = 96 / 5 = 19.2 pixels`. Tolerance: within 0.5 pixel (`GATE-SENS-06`). Control: a global-shutter build produces 0 pixel skew.
