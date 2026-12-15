+++
[[row]]
id = "KA-761"
tests = [
  "known_answers_tether::ka_761_share (N32-KA)",
  "frobd::dispatch::ka_761_slot_share (BD-295, N32a-15)",
]
carrier = "BD-295, N32a-15"
+++

# KA-761 — Slot Share of a 96-Pair Comparison in 8,192 Worlds

- **Section:** §32.20 (Appendix M.31)
- **Owner gate:** `GATE-TETHER-09`
- **Tier / site:** `G1 · host`
- **Tolerance:** `exact`
- **Label:** `DESIGN`
- **Due:** `M0`
- **Negative control:** `none stated`

## Derivation

A 96-pair comparison uses $96 \times 2 = 192$ worlds. Out of $8{,}192 = 2^{13}$ concurrent worlds:
$$\frac{192}{8{,}192} = \frac{3 \times 64}{128 \times 64} = \frac{3}{128} = 0.0234375 = 2.34375\% \approx 2.34\%.$$

```python
from fractions import Fraction

share = Fraction(96 * 2, 8192)
assert share == Fraction(3, 128)
assert float(share) == 0.0234375
assert f"{float(share) * 100.0:.2f}%" == "2.34%"
print(f"KA-761 share={share} decimal={float(share):.7f} pct={float(share)*100:.2f}%")
```
