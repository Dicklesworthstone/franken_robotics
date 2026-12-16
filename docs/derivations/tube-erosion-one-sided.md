+++
[[row]]
id = "KA-846"
tests = [
  "adopted_rows_host::ka_846_erosion (N38-KA)",
]
carrier = "N38b-45"
+++

# KA-846 — Tube Erosion With a One-Sided Error (`tube-erosion-one-sided`)

- **Section:** §38.18 (owner gate `GATE-GAUNT-11`, subsystem §22.12.5)
- **Tier / sites:** `G1 · host`
- **Tolerance:** `exact` (rationals)
- **Label:** `DESIGN`
- **Due:** `M8`
- **Negative control:** Erosion by $+E$ gives $[0, 9/10]$: it admits $0.05$, whose measurement can be $-0.05 \notin [0, 1]$, and rejects $0.95$, whose measurements lie in $[0.85, 0.95] \subseteq [0, 1]$. Plant `N38b-45:cx-395` (`NC-0571`).

## Model and Derivation

In 1D, measured states must lie in the safe cell $A = [0, 1]$, and $x_{\text{true}} = x_{\text{meas}} + e$ with $e \in E = [0, 1/10]$. Hence a true state $x$ produces measurements $x_{\text{meas}} = x - e \in x + (-E)$.

Requiring every possible measurement of $x$ to lie inside $A$ means
$$x + (-E) \subseteq A \iff x \in A \ominus (-E).$$
For $A = [a, b]$ and $B = [l, u]$, the Pontryagin difference is $A \ominus B = [a - l, b - u]$.
With $-E = [-1/10, 0]$:
$$A \ominus (-E) = \bigl[0 - (-1/10),\; 1 - 0\bigr] = \left[\frac{1}{10}, 1\right].$$

By contrast, eroding by $+E = [0, 1/10]$ yields $A \ominus E = [0, 9/10]$, which:
- wrongly admits $x = 1/20 = 0.05$ (possible measurement $x - 1/10 = -1/20 = -0.05 \notin [0, 1]$), and
- wrongly rejects $x = 19/20 = 0.95$ (all measurements lie in $[17/20, 19/20] \subseteq [0, 1]$).

```python
from fractions import Fraction
def erode(A, B): return (A[0] - B[0], A[1] - B[1])
A = (Fraction(0), Fraction(1))
E = (Fraction(0), Fraction(1, 10))
negE = (-E[1], -E[0])
truth = erode(A, negE)
ctrl = erode(A, E)
assert truth == (Fraction(1, 10), Fraction(1))
assert ctrl == (Fraction(0), Fraction(9, 10))
assert Fraction(1, 20) - E[1] < A[0]
assert Fraction(19, 20) - E[1] >= A[0] and Fraction(19, 20) - E[0] <= A[1]
print("KA-846 OK truth=[1/10,1] ctrl=[0,9/10]")
```
