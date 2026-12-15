+++
[[row]]
id = "KA-760"
tests = [
  "known_answers_tether::ka_760_telescoping_exact (N32-KA)",
  "frob_conformance::blinded::ka_760_alpha_schedule (BD-313, BD-373, N37-16)",
]
carrier = "BD-313, BD-373, N37-16"
+++

# KA-760 — Telescoping Alpha-Spending Budget of the Blinded Lane

- **Section:** §32.20 (Appendix M.31)
- **Owner gate:** `GATE-TETHER-13` (also cited by `BD-313` / `GATE-TETHER-01` and `N37-16`)
- **Tier / site:** `G0 · host`
- **Tolerance:** `exact`
- **Label:** `DESIGN`
- **Due:** `M0`
- **Negative control:** `none stated`

## Derivation

By partial fractions, for every integer $i \ge 1$,
$$\frac{\alpha}{i(i + 1)} = \alpha\left(\frac{1}{i} - \frac{1}{i + 1}\right).$$
Summing from $i = 1$ to $n$ telescopes identically:
$$\sum_{i=1}^{n} \frac{\alpha}{i(i + 1)} = \alpha\left(1 - \frac{1}{n + 1}\right) = \frac{\alpha n}{n + 1} < \alpha \qquad \forall n \ge 1.$$
With $\alpha = \frac{1}{20} = 0.05$:
- $\alpha_1 = \frac{\alpha}{2} = \frac{1}{40} = 0.025$
- $\alpha_2 = \frac{\alpha}{6} = \frac{1}{120} = 0.008333\ldots$
- First ten levels sum to $\frac{10}{11}\alpha = \frac{1}{22} = 0.045454\ldots < 0.05$.

```python
from fractions import Fraction

alpha = Fraction(1, 20)
acc = Fraction(0, 1)
for n in range(1, 1001):
    acc += alpha / (n * (n + 1))
    expected = alpha * n / (n + 1)
    assert acc == expected and acc < alpha

a1 = alpha / (1 * 2)
a2 = alpha / (2 * 3)
s10 = alpha * 10 / 11
assert a1 == Fraction(1, 40)
assert a2 == Fraction(1, 120)
assert s10 == Fraction(1, 22)
print(f"KA-760 a1={a1} a2={a2} sum10={s10} verified_n=1000")
```
