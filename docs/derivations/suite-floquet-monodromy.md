+++
[[row]]
id = "KA-768"
tests = [
  "frob_fsim::spectral::floquet_harmonic_oscillator (N33b-11)",
  "frob_gait::orbit::floquet_multipliers_unit (BD-333)",
]
carrier = "N33b-11, BD-333"
+++

# KA-768 — Floquet Multipliers of the Unit Harmonic Oscillator

- **Section:** §33.9 (Appendix M.32)
- **Owner gate:** `INT-FSIM-13`
- **Tier / site:** `G1 · host`
- **Label:** `DESIGN`
- **Due:** `M3`
- **Control kind:** `planted-input`
- **Expected control observation:** A monodromy matrix with a multiplier of modulus `1.01` is reported unstable.

## Derivation

Write the scalar harmonic oscillator $\ddot{x} + x = 0$ as the first-order system
$$\frac{d}{dt}\begin{pmatrix}x \\ \dot{x}\end{pmatrix} = \begin{pmatrix}0 & 1 \\ -1 & 0\end{pmatrix}\begin{pmatrix}x \\ \dot{x}\end{pmatrix}.$$
Its fundamental matrix is
$$\Phi(t) = \begin{pmatrix}\cos t & \sin t \\ -\sin t & \cos t\end{pmatrix}.$$
Over one period $T = 2\pi$, $\Phi(2\pi) = I_2$, whose characteristic polynomial is $(\lambda - 1)^2 = 0$, giving repeated Floquet multipliers $\lambda_1 = \lambda_2 = 1$ (modulus $1$). A planted monodromy with spectral radius $1.01 > 1$ has $|\lambda|_{\max} = 1.01$ and is classified unstable.

```python
import math

T = 2.0 * math.pi
m00, m01 = math.cos(T), math.sin(T)
m10, m11 = -math.sin(T), math.cos(T)
tr = m00 + m11
det = m00 * m11 - m01 * m10
disc = max(0.0, tr * tr - 4.0 * det)
lam1 = 0.5 * (tr + math.sqrt(disc))
lam2 = 0.5 * (tr - math.sqrt(disc))
assert abs(lam1 - 1.0) < 1e-12 and abs(lam2 - 1.0) < 1e-12
unstable_mod = 1.01
assert unstable_mod > 1.0
print(f"KA-768 lam1={lam1:.12f} lam2={lam2:.12f} unstable_mod={unstable_mod:.2f}")
```
