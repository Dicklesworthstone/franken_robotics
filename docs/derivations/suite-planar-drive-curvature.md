+++
[[row]]
id = "KA-775"
tests = [
  "frob-conformance::g1_known_answers ka:KA-775@host, ka:KA-775@referee (BD-033)",
]
carrier = "BD-033"
+++

# KA-775 — Planar Drive Near Zero Curvature (IEEE-754 Cancellation Trap)

- **Section:** §33.11 row 2 (Appendix M.32)
- **Owner gate:** `INT-FSIM-05`
- **Tier / site:** `G1 · host, referee`
- **Label:** `DESIGN`
- **Due:** `M0`
- **Control kind:** `mutation`
- **Expected control observation (FACT to recheck at pinned sibling commit):** The reported sibling branch computes $\Delta x = (v/\omega)(\sin(\theta + \omega\Delta t) - \sin\theta)$ and $\Delta y = -(v/\omega)(\cos(\theta + \omega\Delta t) - \cos\theta)$; because $\theta + \omega\Delta t$ rounds to $\theta$ in `f64`, both trigonometric differences vanish and the step returns **exactly zero translation** `(0, 0)`.

## Derivation

With track $W = 0.5\text{ m}$, wheel speeds $v_L = 1\text{ m/s}$ and $v_R = 1 + 6\cdot 10^{-13}\text{ m/s}$, step size $\Delta t = 1/400\text{ s}$, and heading $\theta = 32\text{ rad}$:
- Angular rate: $\omega = (v_R - v_L)/W = 6\cdot 10^{-13} / 0.5 = 1.2\cdot 10^{-12}\text{ rad/s}$.
- Per-step angle increment: $\delta = \omega\Delta t = 1.2\cdot 10^{-12} / 400 = 3\cdot 10^{-15}\text{ rad}$.
- Spacing (1 ULP) of IEEE-754 `f64` at $\theta = 32 = 2^5$ is $2^{5 - 52} = 2^{-47} \approx 7.1054\cdot 10^{-15}$, so half an ULP is $2^{-48} \approx 3.5527\cdot 10^{-15} > 3\cdot 10^{-15}$. Hence `32.0 + 3e-15 == 32.0` in `f64`.
- Over 400 steps ($1\text{ s}$ total), linear displacement is $1\text{ m}$ along heading $\theta = 32\text{ rad}$ (arc deflection $\frac{1}{2}\omega \cdot 1^2 = 6\cdot 10^{-13}\text{ m}$, inside $10^{-12}$):
$$(\cos 32, \sin 32) \approx (0.8342233605065102,\; 0.5514266812416906)\text{ m}.$$

```python
import math

theta = 32.0
v_l = 1.0
dv = 6e-13
v_r = v_l + dv
track = 0.5
dt = 1.0 / 400.0
omega = dv / track
omega_dt = omega * dt
half_ulp_32 = 2.0 ** -48

assert abs(omega - 1.2e-12) < 1e-24
assert abs(omega_dt - 3e-15) < 1e-27
assert half_ulp_32 > omega_dt
assert (theta + omega_dt) == theta

# Exact chord integration over 400 steps using sinc(delta/2).
x, y, th = 0.0, 0.0, theta
v = 0.5 * (v_l + v_r)
for _ in range(400):
    half = 0.5 * omega_dt
    sinc_half = 1.0 if abs(half) < 1e-8 else math.sin(half) / half
    step = v * dt * sinc_half
    x += step * math.cos(th + half)
    y += step * math.sin(th + half)
    th += omega_dt

cx, cy = math.cos(32.0), math.sin(32.0)
assert abs(x - cx) < 1e-12 and abs(y - cy) < 1e-12
assert f"{cx:.8f}" == "0.83422336" and f"{cy:.8f}" == "0.55142668"
print(
    f"KA-775 omega={omega:.1e} omega_dt={omega_dt:.1e} half_ulp={half_ulp_32:.6e} "
    f"rounds_same={(theta + omega_dt) == theta} cos32={cx:.8f} sin32={cy:.8f}"
)
```
