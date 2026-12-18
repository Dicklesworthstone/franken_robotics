+++
[[row]]
id = "KA-400"
carrier = "BD-154"
pending = "BD-154"
tests = ["traction_known_answers::ka_traction_registry_complete (N18-KA; carriers: BD-154)", "traction_known_answers::ka_traction_truths_recompute (N18-KA)"]
+++

# Thin Ring Coupled Slide-Spin Stopping Time (KA-400)

- **Section:** `§18.16` | **Owner gate:** `GATE-TRAC-04` | **Due:** `M2`
- **Tier / sites:** `G1` · `strict, lockstep`
- **Carriers:** `BD-154`

## Derivation

With $r_{\text{eff}} = a$ and $I = m a^2$, $\dot{v} = -\mu g \frac{v}{\sqrt{v^2 + (a\omega)^2}}$ and $a\dot{\omega} = -\mu g \frac{a\omega}{\sqrt{v^2 + (a\omega)^2}}$, so $v/(a\omega)$ is invariant and $s = \sqrt{v^2 + (a\omega)^2}$ decreases at constant rate $\mu g$.
For $v_0 = a\omega_0 = 1\,\mathrm{m/s}$, $\mu = 0.5$, $g = 9.81\,\mathrm{m/s^2}$: $t_{\text{stop}} = \frac{\sqrt{2}}{4.905} = 0.288321\,\mathrm{s} \approx 0.288\,\mathrm{s}$.
Tolerance: 1% (`GATE-TRAC-04`).
Negative control: independent slide/spin rows decelerate at $\mu g$ each and stop at $1/4.905 = 0.203874\,\mathrm{s} \approx 0.204\,\mathrm{s}$.
