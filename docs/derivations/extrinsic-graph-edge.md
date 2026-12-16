+++
[[row]]
id = "KA-849"
tests = [
  "adopted_rows_host::ka_849_edge_residual (N38-KA)",
]
carrier = "N38b-42"
+++

# KA-849 — One Edge of the Extrinsic Calibration Graph (`extrinsic-graph-edge`)

- **Section:** §38.18 (owner gate `GATE-GAUNT-11`, subsystem §20.14)
- **Tier / sites:** `G1 · host, referee`
- **Tolerance:** `exact` (exact to first order in rationals)
- **Label:** `DESIGN`
- **Due:** `M3`
- **Negative control:** Using $\operatorname{Ad}(\hat{T}_{12})$ on the tail gives linear part $(0, +0.01, 0)\,\text{m}$ instead of $(0, -0.01, 0)\,\text{m}$. Plant `N38b-42:cx-398` (`NC-0567`).

## Model and Derivation

Predicted pose of sensor 2 in sensor 1: $\hat{T}_{12} = (I, p_{12})$ with $p_{12} = (1, 0, 0)\,\text{m}$; its inverse is $\hat{T}_{21} = (I, p_{21})$ with $p_{21} = (-1, 0, 0)\,\text{m}$.
Mount errors: sensor 1 is rotated by $\delta_1 = (\omega_1, v_1)$ with $\omega_1 = (0, 0, 1/100)\,\text{rad}$ and $v_1 = (0, 0, 0)\,\text{m}$; sensor 2 is exact ($\delta_2 = 0$).

For a twist $(\omega, v)$, the $\mathrm{SE}(3)$ adjoint action is
$$\operatorname{Ad}(R, p)(\omega, v) = (R\omega,\; p \times (R\omega) + R v).$$

First-order edge residual $r_{12} \approx \delta_2 - \operatorname{Ad}(\hat{T}_{21}) \delta_1$:
- Angular part: $-I \cdot (0, 0, 1/100) = (0, 0, -1/100)\,\text{rad}$.
- Linear part: $-\bigl(p_{21} \times \omega_1\bigr) = -\bigl((-1, 0, 0) \times (0, 0, 1/100)\bigr) = -(0, +1/100, 0) = (0, -1/100, 0)\,\text{m}$, matching sensor 2 appearing at $(1, -0.01, 0)\,\text{m}$ when sensor 1's frame is rotated by $+0.01\,\text{rad}$ about $+z$.

### Negative Control (`N38b-42:cx-398`)

Using $\operatorname{Ad}(\hat{T}_{12})$ instead of $\operatorname{Ad}(\hat{T}_{21})$ flips $p_{21} \to p_{12} = (+1, 0, 0)$, giving linear part $-((1, 0, 0) \times (0, 0, 1/100)) = (0, +1/100, 0)\,\text{m}$ (wrong sign!).

```python
from fractions import Fraction
def cross(a, b):
    return (a[1]*b[2] - a[2]*b[1], a[2]*b[0] - a[0]*b[2], a[0]*b[1] - a[1]*b[0])
def ad_trans(p, w, v):
    c = cross(p, w)
    return (w, (c[0] + v[0], c[1] + v[1], c[2] + v[2]))
w1 = (Fraction(0), Fraction(0), Fraction(1, 100))
v1 = (Fraction(0), Fraction(0), Fraction(0))
p21 = (Fraction(-1), Fraction(0), Fraction(0))
p12 = (Fraction(1), Fraction(0), Fraction(0))
aw, av = ad_trans(p21, w1, v1)
r12 = (tuple(-x for x in aw), tuple(-x for x in av))
cw, cv = ad_trans(p12, w1, v1)
r12_bad = (tuple(-x for x in cw), tuple(-x for x in cv))
assert r12 == ((0, 0, Fraction(-1, 100)), (0, Fraction(-1, 100), 0))
assert r12_bad[1] == (0, Fraction(1, 100), 0)
print("KA-849 OK r12=((0,0,-0.01),(0,-0.01,0)) bad_lin=(0,+0.01,0)")
```
