+++
[[row]]
id = "KA-468"
carrier = "BD-099, BD-187"
tests = ["frob-conformance::registry_ka_sens::sens_arithmetic", "frob-sense::imu_spinning_lever_arm"]
+++

# KA-468: IMU in free fall spinning at 5 rad/s with a 0.10 m perpendicular mount offset

- **Section:** §20.5, §20.20
- **Owner gate:** `GATE-SENS-01`
- **Tier / sites:** `G1` · `host, referee, strict, lockstep, cuda, metal`
- **Label / due:** `DESIGN` · `M3`
- **Carrying bead(s):** BD-099, BD-187
- **Stated truth:** a_P = a_O + alpha x r + omega x (omega x r) gives 5^2 * 0.10 = 2.5 m/s^2 toward the axis
- **Negative control:** Gravity applied twice (the one control stated for the three IMU cases); second control (set: BD-099): the lever-arm term omitted, which passes KA-466 and KA-467 and fails KA-468

## Derivation

With `a_O = g`, `alpha = 0`, `|omega| = 5 rad/s`, `|r| = 1/10 m` perpendicular to `omega`: centripetal acceleration `|omega x (omega x r)| = 5^2 * (1/10) = 25/10 = 5/2 = 2.5 m/s^2` directed toward the spin axis. Tolerance remains `to-set` (`GATE-SENS-01`); `BD-099` proposes `10^-9` relative in `f64` with noise off (TARGET). Second control (`BD-099`): omitting the lever-arm term reads 0 on KA-468 while still passing KA-466 and KA-467.
