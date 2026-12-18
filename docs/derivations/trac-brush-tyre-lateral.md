+++
[[row]]
id = "KA-417"
carrier = "N18b-04, BD-365"
pending = "N18b-04"
tests = ["traction_known_answers::ka_traction_registry_complete (N18-KA; carriers: N18b-04, BD-365)"]
+++

# Lateral Brush Tyre Saturation Law (KA-417)

- **Section:** `§18.9, §18.16` | **Owner gate:** `GATE-TRAC-08` | **Due:** `M4`
- **Tier / sites:** `G1` · `host`
- **Carriers:** `N18b-04, BD-365`

## Derivation

For the cubic brush tyre law $\|F_y\| = \mu N(3\zeta - 3\zeta^2 + \zeta^3)$ with $\zeta = \min(1, C_\alpha|\tan\alpha|/(3\mu N))$:
- Zero-slip slope: $\left.\frac{d\|F_y\|}{d|\tan\alpha|}\right|_0 = 3\mu N \frac{C_\alpha}{3\mu N} = C_\alpha$.
- Saturation at $\zeta = 1$ ($|\tan\alpha| = 3\mu N / C_\alpha$): $\|F_y\| = \mu N(3 - 3 + 1) = \mu N$, constant beyond.
Tolerance: $10^{-6}$ in `f64` (`GATE-TRAC-08`). Owner-set negative control (N18b-32): unsaturated linear cornering stiffness.
