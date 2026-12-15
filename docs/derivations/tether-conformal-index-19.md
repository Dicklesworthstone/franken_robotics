+++
[[row]]
id = "KA-759"
tests = [
  "known_answers_tether::ka_759_index (N32-KA)",
  "frob_verbs::estimator::ka_759_conformal_index (BD-297)",
]
carrier = "BD-297"
+++

# KA-759 — Split-Conformal Order-Statistic Index at `n = 19`, `α = 0.05`

- **Section:** §32.20 (Appendix M.31)
- **Owner gate:** `GATE-TETHER-11`
- **Tier / site:** `G0 · host`
- **Tolerance:** `exact`
- **Label:** `DESIGN`
- **Due:** `M0`
- **Negative control:** `none stated` (reports `obligation`, never `pass`, until a claiming bead registers a planted control)

## Derivation

For split-conformal prediction with $n$ exchangeable calibration residuals and miscoverage level $\alpha$, the finite-sample order-statistic index is
$$k = \lceil (n + 1)(1 - \alpha) \rceil.$$
The finite-sample quantile exists only when $k \le n$, equivalently $(n + 1)(1 - \alpha) \le n \iff n \ge \frac{1}{\alpha} - 1$.
- At $\alpha = \frac{1}{20} = 0.05$: $n \ge 19$; for $n = 19$, $k = \lceil 20 \times \frac{19}{20} \rceil = 19$ (the 19th smallest residual, i.e. the maximum). For $n = 18$, $k = \lceil 19 \times \frac{19}{20} \rceil = \lceil 18.05 \rceil = 19 > 18$, so no finite index exists (`uncalibrated`).
- At $\alpha = \frac{1}{10} = 0.10$: $n \ge 9$; for $n = 9$, $k = \lceil 10 \times \frac{9}{10} \rceil = 9$.

```python
import math
from fractions import Fraction

def conformal_index(n: int, alpha: Fraction) -> int | None:
    k = math.ceil((n + 1) * (1 - alpha))
    return k if k <= n else None

assert conformal_index(19, Fraction(1, 20)) == 19
assert conformal_index(18, Fraction(1, 20)) is None
assert conformal_index(9, Fraction(1, 10)) == 9
assert conformal_index(8, Fraction(1, 10)) is None
print("KA-759 k_19_0.05=19 k_18_0.05=None k_9_0.10=9")
```
