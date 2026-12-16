+++
[[row]]
id = "KA-841"
tests = [
  "adopted_rows_host::ka_841_moment_merge_f32 (N38-KA)",
]
carrier = "N38b-41"
+++

# KA-841 — Moment Merge in Single Precision (`moment-merge-f32`)

- **Section:** §38.18 (owner gate `GATE-GAUNT-11`, subsystem §21.9)
- **Tier / sites:** `G1 · strict, cuda, metal`
- **Tolerance:** `exact` (bit-exact in IEEE-754 binary32 on every backend)
- **Label:** `FACT (recorded planning pilot; to be re-run or re-read)`
- **Due:** `M2`
- **Negative control:** Raw second moment minus squared mean returns $0$ for $(4095, 4097)$ and $(8191, 8193)$ because $4096^2 + 1 = 16\,777\,217$ and $8192^2 + 1 = 67\,108\,865$ are not representable in binary32, and $1$ for $(-1, +1)$. Plant `N38b-41:cx-390` (control stays `obligation` until FACT re-run sets `rerun = true` on `CX-390`).

## Model and Derivation

Two equal-size constant shards $A = \{x_a\}^{n_a}$ and $B = \{x_b\}^{n_b}$ ($n_a = n_b$, $S_a = S_b = 0$) with $(x_a, x_b) \in \{(4095, 4097), (-1, +1), (8191, 8193)\}$.

Chan's parallel centered merge over $(n, \mu, S)$:
$$n = n_a + n_b, \qquad d = \mu_b - \mu_a = 2, \qquad \mu = \mu_a + d \frac{n_b}{n}, \qquad S = S_a + S_b + d^2 \frac{n_a n_b}{n}.$$
Because $d = 2$ is exact in `f32`, $S / n = (2^2 / 4) = 1.0\text{f32}$ (`0x3F800000`) bit-exactly in all three pairs.

By contrast, the naive raw-moment formula $\frac{1}{2}(x_a^2 + x_b^2) - \mu^2$ rounds $4096^2 + 1 = 2^{24} + 1$ to $2^{24}$ and $8192^2 + 1 = 2^{26} + 1$ to $2^{26}$ in binary32 (24-bit significand), producing exact `0.0f32` (`0x00000000`) for pairs 1 and 3 and `1.0f32` for pair 2.

```python
import struct
def f32(x): return struct.unpack('f', struct.pack('f', x))[0]
for (a, b), exp_raw in [((4095.0, 4097.0), 0.0), ((-1.0, 1.0), 1.0), ((8191.0, 8193.0), 0.0)]:
    fa, fb = f32(a), f32(b)
    d = f32(fb - fa)
    var_c = f32(f32(f32(d * d) * f32(0.5)) / f32(2.0))
    m2 = f32(f32(f32(fa * fa) + f32(fb * fb)) / f32(2.0))
    mu = f32(f32(fa + fb) / f32(2.0))
    var_r = f32(m2 - f32(mu * mu))
    assert var_c == f32(1.0) and var_r == f32(exp_raw)
print("KA-841 OK centered=[1,1,1] raw=[0,1,0]")
```
