+++
[[row]]
id = "KA-762"
tests = [
  "known_answers_tether::ka_762_binomial_bounds (N32-KA)",
  "known_answers_tether::ka_762_zero_failures_closed_form (N32-KA)",
  "frob_conformance::blinded::ka_762_clopper_pearson (BD-313, BD-373)",
]
carrier = "BD-313, BD-373"
+++

# KA-762 — Exact One-Sided Clopper–Pearson Binomial Upper Bounds (`n = 200`, `α = 0.025`)

- **Section:** §32.20 (Appendix M.31)
- **Owner gate:** `GATE-TETHER-13` (also cited by `BD-313` / `GATE-TETHER-01`)
- **Tier / site:** `G0 · host`
- **Tolerance:** `printed-digits(4)` (to the four printed decimals)
- **Label:** `DESIGN`
- **Due:** `M0`
- **Negative control:** `none stated`

## Derivation

For $k$ failures in $n$ independent Bernoulli trials, the exact one-sided $(1 - \alpha)$ Clopper–Pearson upper bound $p_U(n, k, \alpha)$ is the unique root $p \in (0, 1)$ of the strictly decreasing lower-tail cumulative binomial probability:
$$F(p; n, k) = \sum_{j=0}^{k} \binom{n}{j} p^j (1 - p)^{n - j} = \alpha.$$

For $k = 0$: $(1 - p)^n = \alpha \implies p_U = 1 - \alpha^{1/n}$. At $n = 200, \alpha = 0.025$:
$$p_U(200, 0, 0.025) = 1 - 0.025^{1/200} = 0.0182765\ldots \approx 0.01828 \text{ (printed } 0.0183\text{)}.$$

Solving $F(p; 200, k) = \alpha$ by bisection in exact/high-precision arithmetic:
- First submission ($\alpha_1 = 0.05/2 = 0.025$): for $k = 0, 1, 2, 3, 4$, $p_U = 0.0183, 0.0275, 0.0357, 0.0432, 0.0504$ (so $p_U \le 0.05$ admits at most $3$ failures).
- Second submission ($\alpha_2 = 0.05/6 = 1/120 = 0.008333\ldots$): $p_U = 0.0425$ at $k = 2$ and $0.0505$ at $k = 3$ (admits at most $2$ failures).
- Recomputed check (disambiguating `0.05 / 6` vs `0.025 / 6`): using $\alpha = 0.025 / 6$ would yield $0.0466$ at $k = 2$ and $0.0550$ at $k = 3$, distinct from $\alpha_2 = 0.05 / 6$.

```python
import math

def binom_cdf(n: int, k: int, p: float) -> float:
    return sum(math.comb(n, j) * (p ** j) * ((1.0 - p) ** (n - j)) for j in range(k + 1))

def upper_bound(n: int, k: int, alpha: float) -> float:
    lo, hi = 0.0, 1.0
    for _ in range(100):
        mid = 0.5 * (lo + hi)
        if binom_cdf(n, k, mid) > alpha:
            lo = mid
        else:
            hi = mid
    return 0.5 * (lo + hi)

p0_closed = 1.0 - (0.025 ** (1.0 / 200.0))
assert f"{p0_closed:.5f}" == "0.01828"

u_a1 = [upper_bound(200, k, 0.025) for k in range(5)]
assert [f"{x:.4f}" for x in u_a1] == ["0.0183", "0.0275", "0.0357", "0.0432", "0.0504"]

u_a2_2 = upper_bound(200, 2, 0.05 / 6.0)
u_a2_3 = upper_bound(200, 3, 0.05 / 6.0)
assert f"{u_a2_2:.4f}" == "0.0425" and f"{u_a2_3:.4f}" == "0.0505"

u_wrong_2 = upper_bound(200, 2, 0.025 / 6.0)
u_wrong_3 = upper_bound(200, 3, 0.025 / 6.0)
assert f"{u_wrong_2:.4f}" == "0.0466" and f"{u_wrong_3:.4f}" == "0.0550"

print("KA-762 a1=" + ",".join(f"{x:.4f}" for x in u_a1) + f" a2_2={u_a2_2:.4f} a2_3={u_a2_3:.4f} p0={p0_closed:.5f}")
```
