+++
[[row]]
id = "KA-837"
tests = [
  "adopted_rows_host::ka_837_sinkage (N38-KA)",
  "adopted_rows_host::ka_837_exponent_control (N38-KA)",
  "adopted_rows_host::ka_837_printed_kept (N38-KA)",
]
carrier = "N38b-43"
+++

# KA-837 — Plate Sinkage Power Law (`plate-sinkage`)

- **Section:** §38.17 (owner gate `GATE-FID-09`, subsystem §18.10)
- **Tier / sites:** `G1 · host, strict`
- **Tolerance:** `abs 1e-5` ($10^{-5}\,\text{m}$ in double precision)
- **Label:** `DESIGN`
- **Due:** `M4`
- **Printed discrepancy kept:** `"9.17, 19.01 and 11.71 cm"` (§38.17's table rounded $p$ to $5.017\,\text{kPa}$ before applying $1/n$; unrounded $p = 5.016477\ldots\,\text{kPa}$ yields $0.0916466\,\text{m} = 9.16\,\text{cm}$, whereas $5.017\,\text{kPa}$ gives $0.091660\,\text{m}$). Row reads `flagged: unreconciled` until settled in the reconciliation register (`N38b-50`).
- **Negative control:** Same constants with $n = 0.7$ give $0.091646$, $0.190127$, and $0.117076\,\text{m}$ ($9.16$, $19.01$, and $11.71\,\text{cm}$) from unrounded $p$. Plant `N38b-43:cx-386` (`NC-0575`).

## Model and Derivation

Bekker pressure-sinkage law $p = (k_c/b + k_\phi) z^n$ with $k_c = 0.41\,\text{kN/m}^{1.5}$, $k_\phi = 21.6\,\text{kN/m}^{2.5}$, $n = 0.5$, two tracks of length $L = 0.55\,\text{m}$ and width $b$, $g = 9.81\,\text{m/s}^2$:
$$p = \frac{m g}{2 L b}, \qquad z = \left(\frac{p}{k_c/b + k_\phi}\right)^{1/n}.$$

| Mass $m$ | Width $b$ | $p$ (Pa) | $p$ (kPa) | $k_c/b + k_\phi$ | $z(n=0.5)$ (m) | $z(n=0.7)$ unrounded $p$ (m) |
|---:|---:|---:|---:|---:|---:|---:|
| 45 kg | 0.08 m | 5,016.48 | 5.0165 | 26.725 | 0.035234 (3.52 cm) | 0.091647 (9.16 cm) |
| 75 kg | 0.08 m | 8,360.80 | 8.3608 | 26.725 | 0.097872 (9.79 cm) | 0.190127 (19.01 cm) |
| 75 kg | 0.12 m | 5,573.86 | 5.5739 | 25.017 | 0.049643 (4.96 cm) | 0.117076 (11.71 cm) |

With $p$ rounded to $5.017\,\text{kPa}$ before taking $1/0.7$, $(5.017 / 26.725)^{1/0.7} = 0.091660\,\text{m}$, differing from $0.091647\,\text{m}$ by $1.36 \times 10^{-5}\,\text{m} > 10^{-5}\,\text{m}$.

```python
kc, kphi, L, g = 0.41, 21.6, 0.55, 9.81
exp05 = [0.035234, 0.097872, 0.049643]
exp07 = [0.091646, 0.190127, 0.117076]
for (m, b), z5, z7 in zip([(45.0, 0.08), (75.0, 0.08), (75.0, 0.12)], exp05, exp07):
    p_kpa = (m * g / (2.0 * L * b)) / 1000.0
    mod = kc / b + kphi
    assert abs((p_kpa / mod) ** 2.0 - z5) < 1e-5
    assert abs((p_kpa / mod) ** (1.0 / 0.7) - z7) < 1e-5
z_rounded = (5.017 / (kc / 0.08 + kphi)) ** (1.0 / 0.7)
assert abs(z_rounded - 0.091660) < 1e-6
print(f"KA-837 OK z_rounded={z_rounded:.6f}")
```
