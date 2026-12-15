+++
[[row]]
id = "KA-772"
tests = [
  "frob_fsim::multiphysics::poiseuille_parabola_and_mass (N33b-16)",
  "frob_hab::film::mass_conservation_10k (BD-413)",
]
carrier = "N33b-16, BD-413"
+++

# KA-772 — Poiseuille Flow Parabola and Film Mass Conservation

- **Section:** §33.9 (Appendix M.32)
- **Owner gate:** `INT-FSIM-17`
- **Tier / site:** `G1 · referee` (evaluation tier)
- **Label:** `DESIGN`
- **Due:** `M6`
- **Control kind:** `planted-input`
- **Expected control observation:** The bridge refuses when the `multiphysics` feature is off (`FROB-REF-790`) and refuses a throughput-tier request (checked by removing the multiphysics feature and evaluation-tier gate).

## Derivation

Steady laminar incompressible flow between parallel no-slip plates at $y = 0$ and $y = H$ driven by constant pressure gradient $G = -\frac{\partial p}{\partial x}$ with dynamic viscosity $\mu$ satisfies
$$\mu \frac{d^2 u}{dy^2} = -G, \qquad u(0) = u(H) = 0.$$
Integrating twice yields the parabolic velocity profile
$$u(y) = \frac{G}{2\mu}\,y\,(H - y),$$
with maximum $u(H/2) = \frac{G H^2}{8\mu}$ and exact mean velocity $\bar{u} = \frac{G H^2}{12\mu}$. In a closed periodic or no-flux domain, total film mass $\sum_i m_i$ is conserved across $10^4$ steps to $10^{-12}$ relative.

```python
from fractions import Fraction

G, mu, H = Fraction(12), Fraction(3, 2), Fraction(2)
def u(y):
    return (G / (2 * mu)) * y * (H - y)

assert u(Fraction(0)) == 0
assert u(H) == 0
assert u(H / 2) == G * H * H / (8 * mu)
print(f"KA-772 u_mid={float(u(H / 2)):.6f} u_0={float(u(Fraction(0))):.1f} u_H={float(u(H)):.1f}")
```
