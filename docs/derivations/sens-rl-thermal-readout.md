+++
[[row]]
id = "KA-514"
carrier = "N20a-15"
tests = ["frob-conformance::registry_ka_sens::sens_arithmetic", "frob-sense::scalar_readout_rl_thermal"]
+++

# KA-514: Current, temperature and voltage readout

- **Section:** §20.5, §20.8
- **Owner gate:** `GATE-SENS-14`
- **Tier / sites:** `G1` · `host, referee, strict, lockstep, cuda, metal`
- **Label / due:** `DESIGN` · `M3`
- **Carrying bead(s):** N20a-15
- **Stated truth:** The step response of a resistor-inductor circuit and a thermal cool-down (§15), through a first-order readout with limits
- **Negative control:** (set: N20a-15) a readout with zero lag, which reads 15.17 A at 2 ms (plan-time: none stated)

## Derivation

RL step with steady current `V/R = 24 A` at one time constant `t = tau = 2 ms`: `I(tau) = 24 * (1 - e^-1) = 15.17089... A` (printed `15.17 A`); thermal cool-down from `90 deg C` to `25 deg C` at `t = tau`: `25 + 65 * e^-1 = 48.9121... deg C` (printed `48.9 deg C`). Passing through a first-order readout filter lags the raw step. Tolerance (set: `N20a-15`): 1% of `V/R` for circuit step; 0.5 K for cool-down (`GATE-SENS-14`). Control (set: `N20a-15`): zero-lag readout directly reports `15.17 A` at `2 ms`.
