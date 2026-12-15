+++
[[row]]
id = "KA-769"
tests = [
  "frob_fsim::stats::ranking_flip_and_multilevel_ex2 (N33b-13)",
  "frob_arena::study::ranking_flip_closed_form (BD-124)",
]
carrier = "N33b-12, N33b-13, N33b-21, BD-124"
+++

# KA-769 — Gaussian Ranking-Flip Probability and Multilevel $E[x^2]$

- **Section:** §33.9 (Appendix M.32)
- **Owner gate:** `INT-FSIM-14`
- **Tier / site:** `G1 · host`
- **Label:** `DESIGN`
- **Due:** `M3`
- **Control kind:** `planted-input`
- **Expected control observation:** Importance weights from a proposal that misses the failure region trip the effective-sample-size floor and the estimate is refused (checked by removing the effective-sample-size floor check).

## Derivation

For independent normal design estimates $X_1 \sim \mathcal{N}(\mu_1, s_1^2)$ and $X_2 \sim \mathcal{N}(\mu_2, s_2^2)$ with mean gap $\Delta = \mu_1 - \mu_2 > 0$, their difference $D = X_1 - X_2 \sim \mathcal{N}(\Delta, s_1^2 + s_2^2)$ flips sign with probability
$$P(D < 0) = \Phi\!\left(\frac{-\Delta}{\sqrt{s_1^2 + s_2^2}}\right) = \frac{1}{2}\operatorname{erfc}\!\left(\frac{\Delta}{\sqrt{2(s_1^2 + s_2^2)}}\right).$$
At $\Delta = 1$, $s_1 = s_2 = 1$, $\frac{\Delta}{\sqrt{2(s_1^2 + s_2^2)}} = \frac{1}{2}$, so
$$\Phi(-1/\sqrt{2}) = \frac{1}{2}\operatorname{erfc}(1/2) = 0.2397500610934767311\ldots$$
which rounds to `0.23975006109347673` at 17 digits. For $x \sim \mathcal{N}(0, 1)$, $E[x^2] = \operatorname{Var}(x) + (E[x])^2 = 1$.

```python
import math

delta, s1, s2 = 1.0, 1.0, 1.0
arg = delta / math.sqrt(2.0 * (s1 * s1 + s2 * s2))
phi_flip = 0.5 * math.erfc(arg)
expected = 0.23975006109347673
assert abs(phi_flip - expected) < 1e-15
print(f"KA-769 phi_flip={phi_flip:.17f} ex2=1")
```
