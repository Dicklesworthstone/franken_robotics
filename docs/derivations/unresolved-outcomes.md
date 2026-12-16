+++
[[row]]
id = "KA-842"
tests = [
  "adopted_rows_host::ka_842_unresolved_bounds (N38-KA)",
]
carrier = "N38b-40"
+++

# KA-842 — Unresolved Outcomes in a Comparison (`unresolved-outcomes`)

- **Section:** §38.18 (owner gate `GATE-GAUNT-11`, subsystem §24.10)
- **Tier / sites:** `G1 · host`
- **Tolerance:** `exact`
- **Label:** `DESIGN`
- **Due:** `M1`
- **Negative control:** A ranking on complete cases alone prefers the candidate ($2/2 = 100\% > 60/100 = 60\%$). Plant `N38b-40:cx-391` (`NC-0564`).

## Model and Derivation

- Baseline arm: $s_0 = 60$ successes in $v_0 = 100$ valid trials, $u_0 = 0$ unresolved ($N_0 = 100$) $\implies$ exact success interval $[60/100, 60/100] = [0.60, 0.60]$.
- Candidate arm: $s_1 = 2$ successes in $v_1 = 2$ valid trials, $u_1 = 98$ unresolved ($N_1 = 100$).
  - Complete-case rate: $s_1 / v_1 = 2/2 = 1 = 100\%$.
  - Manski worst/best-case bounds over all $N_1 = 100$ trials:
    $$\left[\frac{s_1}{N_1}, \frac{s_1 + u_1}{N_1}\right] = \left[\frac{2}{100}, \frac{100}{100}\right] = [2\%, 100\%].$$
- Because $2/100 \le 60/100 \le 100/100$, the intervals overlap and the verdict is **no preference**; unresolved counts are reported per arm, and unresolved worlds must be re-run on the referee before any ranking that depends on them is promoted.

```python
from fractions import Fraction
base = (Fraction(60, 100), Fraction(60, 100))
cand = (Fraction(2, 100), Fraction(2 + 98, 100))
complete_case = Fraction(2, 2)
assert cand == (Fraction(1, 50), Fraction(1, 1))
assert cand[0] <= base[1] and base[0] <= cand[1]
assert complete_case > base[1]
print("KA-842 OK bounds=[0.02,1.00] verdict=no-preference")
```
