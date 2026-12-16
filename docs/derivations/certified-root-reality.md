+++
[[row]]
id = "KA-844"
tests = [
  "adopted_rows_host::ka_844_alpha_values (N38-KA)",
]
carrier = "N38b-45"
+++

# KA-844 — Reality of a Certified Root (`certified-root-reality`)

- **Section:** §38.18 (owner gate `GATE-GAUNT-11`, subsystem §25.21.4, construction `C-34`)
- **Tier / sites:** `G1 · host, auditor`
- **Tolerance:** `to the printed digits (4)` (four significant figures in exact rational evaluation of $\alpha$ and $\gamma$)
- **Label:** `DESIGN`
- **Due:** `M8`
- **Negative control:** A test that infers reality from $\alpha(f, \operatorname{Re} z)$ alone calls $+i$ real. Plant `N38b-45:cx-393` (`NC-0570`).

## Model and Derivation

Polynomial $f(z) = z^3 + z$ with roots $0, +i, -i$, derivatives $f'(z) = 3z^2 + 1$, $f''(z)/2! = 3z$, $f'''(z)/3! = 1$, evaluated in exact rational complex arithmetic at $z = \frac{1}{1000} + \frac{1001}{1000} i$:
- $\beta(f, z) = |f(z)/f'(z)| = 0.001412\ldots$,
- $\gamma(f, z) = \max\bigl(|f''(z)/(2 f'(z))|,\, |f'''(z)/(6 f'(z))|^{1/2}\bigr) = 1.4970\ldots$,
- $\alpha(f, z) = \beta \cdot \gamma = 0.002114\ldots < \alpha_0 = (13 - 3\sqrt{17})/4 \approx 0.1577$, certifying a unique root near $z$: it is $+i$.
- Evaluating at $\operatorname{Re}(z) = \frac{1}{1000}$: $\beta = 0.001000\ldots$, $\gamma = 0.999999\ldots$, $\alpha(f, \operatorname{Re} z) = 0.0010000$, which certifies the **different** real root $0$.
- The robust reality test requires BOTH $\alpha(f, z) < 0.03$ AND $\|z - \operatorname{Re} z\| < 1/(20 \gamma(f, z))$: here $1/(20 \gamma) = 0.03340$, while $\|z - \operatorname{Re} z\| = 1.001 \gg 0.03340$, so $+i$ is **not** called real.

```python
import math
from fractions import Fraction
def cmul(a, b): return (a[0]*b[0] - a[1]*b[1], a[0]*b[1] + a[1]*b[0])
def cdiv(a, b):
    d = b[0]*b[0] + b[1]*b[1]
    return ((a[0]*b[0] + a[1]*b[1])/d, (a[1]*b[0] - a[0]*b[1])/d)
def cabsq(a): return a[0]*a[0] + a[1]*a[1]
def alpha_stats(z):
    z2 = cmul(z, z); z3 = cmul(z2, z)
    fz = (z3[0] + z[0], z3[1] + z[1])
    fp = (3*z2[0] + 1, 3*z2[1])
    beta = math.sqrt(float(cabsq(cdiv(fz, fp))))
    g2 = math.sqrt(float(cabsq(cdiv((3*z[0], 3*z[1]), fp))))
    g3 = math.sqrt(float(cabsq(cdiv((Fraction(1), Fraction(0)), fp)))) ** 0.5
    gamma = max(g2, g3)
    return beta, gamma, beta * gamma
b, g, a = alpha_stats((Fraction(1, 1000), Fraction(1001, 1000)))
_, _, ar = alpha_stats((Fraction(1, 1000), Fraction(0)))
assert abs(a - 0.002114) < 5e-6 and abs(g - 1.4970) < 5e-4
assert abs(1/(20*g) - 0.03340) < 5e-5 and abs(ar - 0.0010000) < 5e-7
print(f"KA-844 OK alpha={a:.6f} gamma={g:.4f} thresh={1/(20*g):.5f} alpha_re={ar:.7f}")
```
