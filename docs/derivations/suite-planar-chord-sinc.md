+++
[[row]]
id = "KA-776"
tests = [
  "frob_conformance::planar::independent_chord_half_turn (BD-033)",
]
carrier = "BD-033"
+++

# KA-776 — Independent Planar Chord Formula Through a Half Turn

- **Section:** §33.11 row 2 (Appendix M.32)
- **Owner gate:** `INT-FSIM-05`
- **Tier / site:** `G1 · host`
- **Label:** `DESIGN`
- **Due:** `M0`
- **Control kind:** `mutation` (control text set by `N33-KA`; `N38b-34` registers the same mutation)
- **Expected control observation:** Replacing $\operatorname{sinc}(\delta/2)$ by $1$ (the straight-line step) returns `(0, 1) m` instead of `(0, 2/π) m` and fails by $1 - 2/\pi \approx 0.36338\text{ m} \gg 10^{-12}$.

## Derivation

A planar unicycle moving at constant linear speed $v$ and angular rate $\omega$ over step $\Delta t$ sweeps arc length $s = v\Delta t$ and turn angle $\delta = \omega\Delta t$ from initial heading $\theta$. Its exact chord displacement is
$$\Delta p = v\,\Delta t\,\operatorname{sinc}(\delta/2)\,\big(\cos(\theta + \delta/2),\;\sin(\theta + \delta/2)\big), \qquad \operatorname{sinc}(x) = \begin{cases}1 & x = 0, \\ \frac{\sin x}{x} & x \neq 0.\end{cases}$$
For $v\Delta t = 1\text{ m}$, $\theta = 0$, and half turn $\delta = \pi$ (a semicircle of radius $R = 1/\pi\text{ m}$):
- $\operatorname{sinc}(\pi/2) = \frac{\sin(\pi/2)}{\pi/2} = \frac{2}{\pi} = 0.6366197723675814\ldots$
- Direction: $(\cos(\pi/2), \sin(\pi/2)) = (0, 1)$.
- Chord: $(0, 2/\pi)\text{ m} = (0, 0.6366197723675814)\text{ m}$ (matching the diameter $2R = 2/\pi$).

```python
import math

s, theta, delta = 1.0, 0.0, math.pi
half = 0.5 * delta
sinc_half = math.sin(half) / half
dx = s * sinc_half * math.cos(theta + half)
dy = s * sinc_half * math.sin(theta + half)
two_over_pi = 2.0 / math.pi
assert abs(dx) < 1e-15
assert abs(dy - two_over_pi) < 1e-15
assert abs(two_over_pi - 0.6366197723675814) < 1e-15
# Negative control: replacing sinc(delta/2) by 1 yields (0, 1).
dy_mutant = s * 1.0 * math.sin(theta + half)
assert abs(dy_mutant - 1.0) < 1e-15 and abs(dy_mutant - dy) > 0.36
print(f"KA-776 chord=({dx:.16f}, {dy:.16f}) two_over_pi={two_over_pi:.16f} mutant_dy={dy_mutant:.1f}")
```
