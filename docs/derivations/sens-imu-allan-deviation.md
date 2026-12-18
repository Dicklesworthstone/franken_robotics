+++
[[row]]
id = "KA-512"
carrier = "N20a-14"
tests = ["frob-conformance::registry_ka_sens::sens_arithmetic", "frob-sense::imu_allan_deviation_slopes"]
+++

# KA-512: IMU bias random walk

- **Section:** §20.8
- **Owner gate:** `GATE-SENS-14`
- **Tier / sites:** `G1` · `host, referee, strict, lockstep, cuda, metal`
- **Label / due:** `DESIGN` · `M3`
- **Carrying bead(s):** N20a-14
- **Stated truth:** The Allan-deviation slope of the simulated stream matches the declared correlated-noise process
- **Negative control:** (set: N20a-14) a bias drawn afresh each sample instead of accumulated, which shows no +1/2 branch (plan-time: none stated)

## Derivation

For white noise density `N` and bias random walk `K`, `sigma_A^2(tau) = N^2 / tau + K^2 * tau / 3`, minimized at `tau_min = sqrt(3) * N / K` (for `N/K = 50 s`, `tau_min = 50 * sqrt(3) = 86.6025... s`, printed `86.6 s`). Tolerance (set: `N20a-14`): slope `-1/2 +- 0.02` on white-only, `+1/2 +- 0.05` on walk-only over `tau in [0.01, 100] s`; `sigma_A(1 s) = N` within 2% and `K/sqrt(3)` within 5%; two-term fit `N` within 2%, `K` within 10%, minimum within 15% of 86.6 s (`GATE-SENS-14`). Control (set: `N20a-14`): drawing bias i.i.d. per sample eliminates the `+1/2` branch.
