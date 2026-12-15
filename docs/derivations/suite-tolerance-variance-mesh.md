+++
[[row]]
id = "KA-770"
tests = [
  "frob_fsim::structure::tolerance_variance_split (N33b-14)",
  "frob_fsim::mesh::mesh_exchange_content_hash (N33a-30)",
  "frob_foundry::size::variance_allocation (BD-401)",
]
carrier = "N33a-30, N33b-14, BD-401"
+++

# KA-770 — Two-Term Tolerance Variance Split and `fs-io` Mesh Content Hash

- **Section:** §33.9 (Appendix M.32)
- **Owner gate:** `INT-FSIM-15`
- **Tier / site:** `G1 · host`
- **Label:** `DESIGN`
- **Due:** `M5`
- **Tolerance:** `rel 1e-12` for the variance split (set by `N33-KA`; the plan left it `to set`), `exact` for the mesh content hash.
- **Control kind:** `planted-input`
- **Expected control observation:** A STEP file above the stated size bound is quarantined with a receipt and is not parsed.

## Derivation

For independent inputs $x_1, x_2$ with standard deviations $\sigma_1, \sigma_2$ and linear stack $y = a_1 x_1 + a_2 x_2$, the first-order variance split is
$$\sigma_y^2 = a_1^2 \sigma_1^2 + a_2^2 \sigma_2^2.$$
With the fixture set by `N33-KA`, $a = (1, 2)$ and $\sigma = (0.03, 0.02)\text{ mm}$:
- Term 1 contribution: $1^2 \cdot (0.03)^2 = 0.0009\text{ mm}^2$ ($9/25 = 36\%$).
- Term 2 contribution: $2^2 \cdot (0.02)^2 = 0.0016\text{ mm}^2$ ($16/25 = 64\%$).
- Total variance: $\sigma_y^2 = 0.0009 + 0.0016 = 0.0025\text{ mm}^2$.
- Combined standard deviation: $\sigma_y = \sqrt{0.0025} = 0.05\text{ mm}$.

```python
from fractions import Fraction
import math

a1, a2 = Fraction(1), Fraction(2)
s1, s2 = Fraction(3, 100), Fraction(2, 100)
c1 = a1 * a1 * s1 * s1
c2 = a2 * a2 * s2 * s2
var_y = c1 + c2
sigma_y = math.sqrt(float(var_y))
share1 = c1 / var_y
share2 = c2 / var_y
assert c1 == Fraction(9, 10000) and c2 == Fraction(16, 10000)
assert var_y == Fraction(25, 10000) and abs(sigma_y - 0.05) < 1e-15
assert share1 == Fraction(36, 100) and share2 == Fraction(64, 100)
print(
    f"KA-770 c1={float(c1):.4f} c2={float(c2):.4f} var={float(var_y):.4f} "
    f"sigma={sigma_y:.2f} shares={int(share1*100)}%,{int(share2*100)}%"
)
```
