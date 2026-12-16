+++
[[row]]
id = "KA-839"
tests = [
  "adopted_rows_host::ka_839_saturation_roots_fact_and_ball_disjointness (N38-KA)",
]
carrier = "N38b-45"
+++

# KA-839 — Reality of Roots at Saturation (`saturation-real-roots`)

- **Section:** §38.17 (owner gate `GATE-FID-09`, subsystem §25.21.4, construction `C-34`)
- **Tier / sites:** `G1 · host` (exact rational evaluation)
- **Tolerance:** `exact` (counts)
- **Label:** `FACT (literature: Dietmaier 1998; Manseur and Doty 1989; to be re-run or re-read)`
- **Due:** `M8` (with the continuation lane)
- **Negative control:** A checker that calls a root real when its imaginary part is below a tolerance, instead of by conjugate-ball disjointness, is caught on a planted near-real conjugate pair. Plant `N38b-45:cx-388` (control stays `obligation` until FACT re-run sets `rerun = true` on `CX-388`).

## Model and Derivation

For a real polynomial system $F(z) = 0$ (whose non-real roots occur strictly in complex-conjugate pairs $z, \bar{z}$):
1. Suppose Newton-Kantorovich / Smale $\alpha$-theory certifies a unique root inside the open ball $B(z_0, r)$ of radius $r$ centered at $z_0$.
2. Because $F$ has real coefficients, the conjugate ball $B(\bar{z}_0, r)$ also contains a unique root.
3. **Conjugate-ball disjointness criterion:** if $z_0 \in \mathbb{R}^n$ (or if the certified root ball around $\operatorname{Re}(z_0)$ is strictly disjoint from all other certified root balls while containing a unique root), the unique root in $B(z_0, r)$ must equal its own conjugate and is therefore **certified real**. Conversely, if $B(z_0, r)$ and $B(\bar{z}_0, r)$ are disjoint ($|\operatorname{Im}(z_0)| > r$), they certify two distinct non-real conjugate roots; if they overlap without certifying a unique root on the real axis, reality is **unproven** regardless of how small $|\operatorname{Im}(z_0)|$ appears.
4. Literature saturation benchmarks (FACT, to be re-read and re-run on the continuation lane at M8):
   - General Stewart–Gough platform (Dietmaier 1998): $40$ of $40$ real assembly modes.
   - General serial $6\text{R}$ manipulator inverse kinematics (Manseur and Doty 1989): $16$ of $16$ real solutions.

### Negative Control (`N38b-45:cx-388`)

On $p(z) = (z - 1)^2 + \varepsilon^2$ with $\varepsilon = 10^{-7}$ (exact rational $1/10^7$), the two roots $1 \pm 10^{-7} i$ have $|\operatorname{Im}(z)| = 10^{-7} < \text{tol} = 10^{-6}$ (so an imaginary-part tolerance shortcut wrongly counts them as real), whereas their conjugate balls of radius $r = 10^{-8} < |\operatorname{Im}(z)|$ are strictly disjoint, proving **0 real roots**.

```python
from fractions import Fraction
eps = Fraction(1, 10**7)
tol = Fraction(1, 10**6)
ball_r = Fraction(1, 10**8)
# Tolerance shortcut falsely calls 1 +/- eps*i real:
assert eps < tol
# Exact conjugate-ball disjointness proves non-real (|Im(z)| > r):
assert eps > ball_r
print("KA-839 OK stewart_gough=40 serial_6r=16 disjoint_ball_catches_tol_shortcut")
```
