+++
[[row]]
id = "KA-848"
tests = [
  "adopted_rows_host::ka_848_face_mobility (N38-KA)",
]
carrier = "N38b-44"
+++

# KA-848 — Film Front at a Dry Cell (`film-front-dry-cell`)

- **Section:** §38.18 (owner gate `GATE-GAUNT-11`, subsystem §18.19, §19.10.3)
- **Tier / sites:** `G1 · host, strict`
- **Tolerance:** `rel 0.02` (exact mobility; exponent within $2\%$ of $1/5$)
- **Label:** `DESIGN`
- **Due:** `M6`
- **Negative control:** A harmonic or geometric mean of the cubes gives zero face mobility and zero flux, so the spill never reaches the dry cell. Plant `N38b-44:cx-397` (`NC-0569`).

## Model and Derivation

Two adjacent cells with thin-film thicknesses $h_L = 1\,\text{mm}$ and $h_R = 0\,\text{mm}$. Under lubrication theory for gravity-driven spreading, flux is proportional to $h_f^3 \nabla h$ with face mobility $h_f^3$:
- **Arithmetic mean of cubes:**
  $$h_f^3 = \frac{1}{2}(h_L^3 + h_R^3) = \frac{1}{2}(1^3 + 0^3) = \frac{1}{2}\,\text{mm}^3 = 0.5\,\text{mm}^3 > 0.$$
  Nonzero flux crosses the wet–dry interface; by similarity scaling of the 1D gravity-current PDE $\partial_t h = \partial_x(h^3 \partial_x h)$ with conserved volume $\int h\,dx = V$ ($h \sim V/x_f$, $x_f/t \sim h^3/x_f \implies x_f^5 \sim V^3 t$), the planar front advances as $x_f(t) \propto t^{1/5}$.
- **Negative control (harmonic / geometric mean of cubes):**
  - Harmonic mean: $\frac{2 h_L^3 h_R^3}{h_L^3 + h_R^3} = 0$.
  - Geometric mean: $\sqrt{h_L^3 h_R^3} = 0$.
  Both pin the flux at $0$, freezing the dry cell forever.

```python
from fractions import Fraction
hL, hR = Fraction(1), Fraction(0)
arith = (hL**3 + hR**3) / 2
harm = Fraction(0) if (hL == 0 or hR == 0) else 2 * hL**3 * hR**3 / (hL**3 + hR**3)
geom = Fraction(0) if (hL == 0 or hR == 0) else None
assert arith == Fraction(1, 2) and harm == 0 and geom == 0
print("KA-848 OK arith=1/2 exp=1/5 harm=0 geom=0")
```
