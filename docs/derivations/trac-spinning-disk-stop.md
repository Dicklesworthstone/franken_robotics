+++
[[row]]
id = "KA-397"
carrier = "BD-154"
pending = "BD-154"
tests = ["traction_known_answers::ka_traction_registry_complete (N18-KA; carriers: BD-154)", "traction_known_answers::ka_traction_truths_recompute (N18-KA)"]
+++

# Spinning Uniform-Pressure Disk Stop Time (KA-397)

- **Section:** `§18.16` | **Owner gate:** `GATE-TRAC-04` | **Due:** `M2`
- **Tier / sites:** `G1` · `strict, lockstep`
- **Carriers:** `BD-154`

## Derivation

Uniform pressure on a disk of radius $a$ gives torsional friction capacity $T = \frac{2}{3}\mu N a$ ($r_{\text{eff}} = \frac{2}{3}a$). With $I = \frac{1}{2}ma^2$ and $N = mg$, angular deceleration is $\dot{\omega} = -\frac{4\mu g}{3a}$, so stopping time is
$t_{\text{stop}} = \frac{3a\omega_0}{4\mu g} = \frac{3(0.05)(20)}{4(0.5)(9.81)} = \frac{3}{19.62} = 0.152905\,\mathrm{s} \approx 0.153\,\mathrm{s}$.
Tolerance: 1% (`GATE-TRAC-04`).
Owner-set negative control (N18a-27, N18b-32): $r_{\text{eff}} = a$ gives $t = \frac{a\omega_0}{2\mu g} = \frac{1}{9.81} = 0.101937\,\mathrm{s} \approx 0.102\,\mathrm{s}$.
