+++
[[row]]
id = "KA-847"
tests = [
  "adopted_rows_host::ka_847_residual_bound_f32 (N38-KA)",
]
carrier = "N38b-43"
+++

# KA-847 — Residual Bound in Single Precision (`residual-bound-f32`)

- **Section:** §38.18 (owner gate `GATE-GAUNT-11`, subsystem §21.9)
- **Tier / sites:** `G1 · strict, cuda, metal`
- **Tolerance:** `to the printed digits (2)` (bit-exact for $\hat{x}$ and the residual; bound to two significant figures)
- **Label:** `DESIGN`
- **Due:** `M4`
- **Negative control:** The bound without $\rho$ claims zero error while the true error is $9.934 \times 10^{-9}$. Plant `N38b-43:cx-396` (`NC-0568`).

## Model and Derivation

Linear system $H x = b$ with $n = 1$, $H = 3$, $b = 1$, exact solution $x^* = 1/3$, IEEE-754 binary32 unit roundoff $u = 2^{-24}$:
- Computed solution $\hat{x} = \operatorname{fl}_{32}(1 / 3) = 0.3333333432674408$ (`0x3EAAAAAB`).
- Computed residual $\hat{r} = \operatorname{fl}_{32}(1 - \operatorname{fl}_{32}(3 \cdot \hat{x})) = 0.0$ (`0x00000000`), because $3 \cdot \hat{x}$ rounds back to exact $1.0$ in binary32.
- True error: $|\hat{x} - 1/3| = 9.9341 \times 10^{-9}$.
- Higham residual rounding margin with $n = 1$:
  $$\gamma_2 = \frac{(n + 1) u}{1 - (n + 1) u} = \frac{2 u}{1 - 2 u}, \qquad \rho = \gamma_2 (|H||\hat{x}| + |b|) = 2.3842 \times 10^{-7}.$$
- Rigorous error bound with $\lambda_{\text{lo}} = 3$:
  $$\frac{\|\hat{r}\| + \rho}{\lambda_{\text{lo}}} = 7.9473 \times 10^{-8} > 9.9341 \times 10^{-9}.$$
Omitting $\rho$ yields $\|\hat{r}\| / \lambda_{\text{lo}} = 0$, which violates containment of the true error.

```python
import struct
def f32(x): return struct.unpack('f', struct.pack('f', x))[0]
H, b = f32(3.0), f32(1.0)
xhat = f32(b / H)
bits = struct.unpack('I', struct.pack('f', xhat))[0]
rhat = f32(b - f32(H * xhat))
err = abs(xhat - 1.0/3.0)
u = 2.0 ** -24
gam = 2.0 * u / (1.0 - 2.0 * u)
rho = gam * (abs(H) * abs(xhat) + abs(b))
bnd = (abs(rhat) + rho) / 3.0
assert bits == 0x3EAAAAAB and rhat == 0.0
assert bnd > err and abs(err - 9.934e-9) < 1e-11
assert abs(rho - 2.384e-7) < 1e-9 and abs(bnd - 7.947e-8) < 1e-10
print(f"KA-847 OK bits=0x{bits:08X} err={err:.4e} bnd={bnd:.4e}")
```
