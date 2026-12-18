+++
[[row]]
id = "KA-398"
carrier = "N18a-27"
pending = "N18a-27"
tests = ["traction_known_answers::ka_traction_registry_complete (N18-KA; carriers: N18a-27)", "traction_known_answers::ka_traction_truths_recompute (N18-KA)"]
+++

# Effective Spin Patch Radius Derivation (KA-398)

- **Section:** `§18.6 (PO-TRAC-04)` | **Owner gate:** `GATE-TRAC-04` | **Due:** `M2`
- **Tier / sites:** `G0` · `host`
- **Carriers:** `N18a-27`

## Derivation

Integrating $\tau = \mu p(r) r$ over a circular patch of radius $a$:
- Uniform pressure $p = N/(\pi a^2)$: $T = \int_0^a 2\pi r^2 \mu \frac{N}{\pi a^2}\,dr = \frac{2}{3}\mu N a$, so $r_{\text{eff}} = \frac{2}{3}a$.
- Hertzian pressure $p(r) = \frac{3N}{2\pi a^2}\sqrt{1 - r^2/a^2}$: $T = \frac{3\pi}{16}\mu N a$, so $r_{\text{eff}} = \frac{3\pi}{16}a \approx 0.58905\,a \approx 0.59\,a$.
Control remains `none stated` (`obligation: control`, owed by N18a-27).
