+++
[[row]]
id = "KA-845"
tests = [
  "adopted_rows_host::ka_845_cayley_se3 (N38-KA)",
]
carrier = "N38b-39"
+++

# KA-845 — The Cayley Map on the Rigid-Motion Group $\mathrm{SE}(3)$ (`cayley-se3`)

- **Section:** §38.18 (owner gate `GATE-GAUNT-11`, subsystem §13.4, construction `C-36`)
- **Tier / sites:** `G1 · host`
- **Tolerance:** `exact` (rationals)
- **Label:** `DESIGN`
- **Due:** `M0`
- **Negative control:** Pairing $\operatorname{cay}(\hat{\omega})$ with $v$ unchanged returns $(1, 0, 0)$ instead of $(1/2, 1/2, 0)$ and fails the differential test against finite differences of the group action. Plant `N38b-39:cx-394` (`NC-0563`).

## Model and Derivation

For $\xi = (\omega, v) \in \mathfrak{se}(3)$ with $\omega = (0, 0, 2)$ and $v = (1, 0, 0)$, the $\mathrm{SE}(3)$ Cayley map is
$$\operatorname{cay}(\hat{\xi}) = \bigl(I - \tfrac{1}{2}\hat{\xi}\bigr)^{-1}\bigl(I + \tfrac{1}{2}\hat{\xi}\bigr) = \begin{pmatrix} R & p \\ 0 & 1 \end{pmatrix}.$$

With $\hat{\omega}/2 = \begin{pmatrix}0 & -1 & 0\\ 1 & 0 & 0\\ 0 & 0 & 0\end{pmatrix}$, we have
$$I - \frac{\hat{\omega}}{2} = \begin{pmatrix}1 & 1 & 0\\ -1 & 1 & 0\\ 0 & 0 & 1\end{pmatrix}, \qquad \left(I - \frac{\hat{\omega}}{2}\right)^{-1} = \begin{pmatrix}1/2 & -1/2 & 0\\ 1/2 & 1/2 & 0\\ 0 & 0 & 1\end{pmatrix}.$$

Therefore:
1. Rotation $R = (I - \hat{\omega}/2)^{-1}(I + \hat{\omega}/2) = \begin{pmatrix}0 & -1 & 0\\ 1 & 0 & 0\\ 0 & 0 & 1\end{pmatrix}$ (exact quarter turn about $z$).
2. Translation $p = (I - \hat{\omega}/2)^{-1} v = \bigl(\tfrac{1}{2}, \tfrac{1}{2}, 0\bigr)^\top$.

```python
from fractions import Fraction
# (I - w_hat/2)^{-1} for w = (0, 0, 2)
inv = [
    [Fraction(1, 2), Fraction(-1, 2), Fraction(0)],
    [Fraction(1, 2), Fraction(1, 2), Fraction(0)],
    [Fraction(0), Fraction(0), Fraction(1)],
]
plus = [
    [Fraction(1), Fraction(-1), Fraction(0)],
    [Fraction(1), Fraction(1), Fraction(0)],
    [Fraction(0), Fraction(0), Fraction(1)],
]
R = [[sum(inv[i][k]*plus[k][j] for k in range(3)) for j in range(3)] for i in range(3)]
v = [Fraction(1), Fraction(0), Fraction(0)]
p = [sum(inv[i][k]*v[k] for k in range(3)) for i in range(3)]
assert R == [[0, -1, 0], [1, 0, 0], [0, 0, 1]]
assert p == [Fraction(1, 2), Fraction(1, 2), Fraction(0)]
print("KA-845 OK R=[[0,-1,0],[1,0,0],[0,0,1]] p=(1/2,1/2,0)")
```
