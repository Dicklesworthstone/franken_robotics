+++
[[row]]
id = "KA-756"
tests = [
  "known_answers_tether::ka_756_double_rounding (N32-KA)",
  "frob_verbs::int_types::ka_756_int53_boundary (N32a-07, BD-211)",
]
carrier = "N32a-07, BD-211"
+++

# KA-756 — IEEE-754 Binary64 `int53` Boundary (`2^53 + 1`)

- **Section:** §32.8.2, §32.20 (Appendix M.31)
- **Owner gate:** `GATE-TETHER-07`
- **Tier / site:** `G1 · host`
- **Tolerance:** `exact`
- **Label:** `DESIGN`
- **Due:** `M1`
- **Negative control:** A schema with a bare integer type fails the schema lint (`CX-348`).

## Derivation

An IEEE-754 binary64 (`double`) has a 53-bit significand (52 explicit fraction bits plus 1 implicit leading bit). Consecutive integers are representable exactly up to magnitude $2^{53} - 1 = 9{,}007{,}199{,}254{,}740{,}991$, and $2^{53} = 9{,}007{,}199{,}254{,}740{,}992$ has ULP spacing $2$.

The odd integer $2^{53} + 1 = 9{,}007{,}199{,}254{,}740{,}993$ sits exactly halfway between the two representable even doubles $2^{53}$ and $2^{53} + 2$. Under IEEE-754 round-to-nearest-even, it rounds down to $2^{53} = 9{,}007{,}199{,}254{,}740{,}992$. Therefore:
- As `int53`, $9{,}007{,}199{,}254{,}740{,}993$ exceeds $2^{53} - 1$ and is refused (`FROB-REF-808`).
- As `u64str` (`"9007199254740993"`), it passes through a double-decoding client byte-for-byte unchanged.
- As a bare JSON number, a binary64 decoder corrupts it to `9007199254740992`.

```python
max_int53 = (1 << 53) - 1
val = (1 << 53) + 1
rounded = int(float(val))
assert max_int53 == 9007199254740991
assert val == 9007199254740993
assert rounded == 9007199254740992
assert str(val) == "9007199254740993"
print(f"KA-756 val={val} double_decoded={rounded} max_int53={max_int53}")
```
