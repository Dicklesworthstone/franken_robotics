+++
[[row]]
id = "KA-840"
tests = [
  "adopted_rows_host::ka_840_wheel_lip (N38-KA)",
]
carrier = "N38b-40"
+++

# KA-840 — A Single Wheel at a Sharp Lip (`wheel-sharp-lip`)

- **Section:** §38.17 (owner gate `GATE-FID-09`, subsystem §18.10)
- **Tier / sites:** `G1 · host, referee`
- **Tolerance:** `to the printed digits (4)` (exact admissions; torques and ratios to four significant figures)
- **Label:** `DESIGN`
- **Due:** `M1`
- **Negative control:** A check of torque alone admits both wheels in the first condition ($\mu = 0.70$, $M_{\text{cap}} = 1.2\,\text{N}\cdot\text{m}$). Plant `N38b-40:cx-389` (`NC-0574`).

## Model and Derivation

Axle load $W = 25\,\text{N}$, sharp lip height $h = 12\,\text{mm} = 0.012\,\text{m}$, wheel radius $r$, horizontal contact offset $a = \sqrt{2 r h - h^2}$, vertical offset $b = r - h$.

For a pure drive couple $M$ (forward axle push $P = 0$):
- Lift-off condition: $M = W a$.
- No-slip friction demand at the lip corner: $\mu \ge a / b$.

With general forward axle push $P$ and couple $M$:
- Lift-off: $b P + M = W a$;
- Corner normal reaction: $a P + b W \ge 0$;
- Coulomb friction cone: $|M| \le \mu (a P + b W)$ (reduces to $M / (b W) = a / b \le \mu$ when $P = 0$).

| Wheel $r$ | $a = \sqrt{2rh-h^2}$ | $b = r - h$ | $M = W a$ | $\mu_{\min} = a/b$ |
|---:|---:|---:|---:|---:|
| 60 mm | 36.000 mm | 48.0 mm | 0.9000 N·m | 0.7500 |
| 75 mm | 40.694 mm | 63.0 mm | 1.0173 N·m | 0.6459 |

### Admission Tables

1. $\mu = 0.70$, $M_{\text{cap}} = 1.2\,\text{N}\cdot\text{m}$:
   - $60\,\text{mm}$: $M = 0.900 \le 1.2$ (OK), $\mu_{\min} = 0.7500 > 0.70$ (**refused**).
   - $75\,\text{mm}$: $M = 1.017 \le 1.2$ (OK), $\mu_{\min} = 0.6459 \le 0.70$ (**admitted**).
   - Torque-only control admits **both** wheels (false positive on $60\,\text{mm}$).
2. $\mu = 0.80$, $M_{\text{cap}} = 0.95\,\text{N}\cdot\text{m}$:
   - $60\,\text{mm}$: $M = 0.900 \le 0.95$, $\mu_{\min} = 0.7500 \le 0.80$ (**admitted**).
   - $75\,\text{mm}$: $M = 1.017 > 0.95$ (**refused**).

```python
import math
W, h = 25.0, 0.012
def wheel(r):
    a = math.sqrt(2*r*h - h*h)
    b = r - h
    return a, b, W*a, a/b
a60, b60, M60, mu60 = wheel(0.060)
a75, b75, M75, mu75 = wheel(0.075)
assert abs(M60 - 0.900) < 5e-4 and abs(mu60 - 0.7500) < 5e-5
assert abs(M75 - 1.017) < 5e-4 and abs(mu75 - 0.6459) < 5e-5
admit = lambda M, mu, mcap, mucap: (M <= mcap) and (mu <= mucap)
assert (admit(M60, mu60, 1.2, 0.70), admit(M75, mu75, 1.2, 0.70)) == (False, True)
assert (admit(M60, mu60, 0.95, 0.80), admit(M75, mu75, 0.95, 0.80)) == (True, False)
print("KA-840 OK M60=0.900 mu60=0.7500 M75=1.017 mu75=0.6459")
```
