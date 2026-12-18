+++
[[row]]
id = "KA-522"
carrier = "N20a-31"
tests = ["frob-conformance::registry_ka_sens::owner_set_cells", "frob-sense::fault_dead_sensor_mask"]
+++

# KA-522: Stuck value or dead sensor injected as a fault

- **Section:** §20.8
- **Owner gate:** `GATE-SENS-14`
- **Tier / sites:** `G4` · `host, referee, strict, lockstep, cuda, metal`
- **Label / due:** `DESIGN` · `M3`
- **Carrying bead(s):** N20a-31
- **Stated truth:** The causal-policy harness sees the mask
- **Negative control:** (set: N20a-31) a dead sensor implemented by writing zeros, numbers in place of masks (plan-time: none stated)

## Derivation

Dead-sensor fault injection emits explicit masked samples seen by the causal-policy harness (`GATE-SENS-14`). Control (set: `N20a-31`): substituting numeric zeros instead of masks violates `INV-SENS-05`.
