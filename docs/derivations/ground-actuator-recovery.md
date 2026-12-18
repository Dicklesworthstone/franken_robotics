+++
[[row]]
id = "KA-724"
carrier = "N30a-21, N30a-22, N30a-23, N30a-26"
pending = "N30a-26"
tests = ["ground_ka_registry::ground_ka_rows_are_sixteen (N30-KA; binding bead: N30a-26)"]
+++

# ground-actuator-recovery (KA-724)

- **Section:** `§30.9, §30.21` | **Owner gate:** `GATE-GROUND-04` | **Due:** `M5`
- **Tier / sites:** `G1` · `referee`
- **Carriers:** `N30a-21, N30a-22, N30a-23, N30a-26`

## Derivation

Staged linear and output-error identification on a synthetic single-joint rig (`origin = "synthetic"`) recovers planted $(J_a, b, \tau_c, \tau_s, v_s)$ within 10% relative error and delay $d$ within one sampling step (`GATE-GROUND-04`). Unidirectional excitation confounds $\tau_c$ with constant bias torque and must be refused.
