+++
conditional_on = "BD-031: escape-hatch"

[[row]]
id = "KA-779"
tests = [
  "frob_units::compat::alias_differential_and_bit_roundtrip (N33c-05)",
  "frob_units::compat::torque_energy_compile_fail (N33c-06)",
]
carrier = "BD-031, N33c-03, N33c-05, N33c-06"
+++

# KA-779 — `frob-units` Aliases Against `fs-qty` (Conditional Escape Hatch)

- **Section:** §33.12 (Appendix M.32)
- **Owner gate:** `INT-TOOLCHAIN-01`
- **Tier / site:** `G0 · host`
- **Label:** `DESIGN`
- **Due:** `M0` (conditional on `BD-031: escape-hatch`)
- **Control kind:** `planted-input`
- **Expected control observation:** Adding a torque (`N·m`) to an energy (`J`) must fail to compile even though both share the SI base dimension vector `(kg 1, m 2, s -2)`.

## Conditional Status

`KA-779` is **conditional** on `BD-031: escape-hatch`. While the `frob-units` escape hatch remains closed, `N33c-05` and `N33c-06` are not built and the runner (`N38a-13`) reports this row as `not-run: conditional (BD-031: escape-hatch)` — never `pass`, and never blocking a milestone exit. If `BD-031` records the escape hatch as open, that commit removes `conditional_on` from this front matter and `KA-779` becomes an ordinary due row (`unbound` until `N33c-05` and `N33c-06` bind it).

## Derivation

Every alias product in `frob-units` must agree with `fs-qty` in a differential check over dimension exponent vectors `(kg, m, s, A, K, mol, cd)` and preserve IEEE-754 value bits identically across round-trip conversion. Nominal unit tags distinguish Torque and Energy despite identical base exponent vectors `(1, 2, -2, 0, 0, 0, 0)`, so adding them fails typechecking.

```python
import struct

dims = {
    "pressure": (1, -1, -2),
    "time": (0, 0, 1),
    "torque": (1, 2, -2),
    "energy": (1, 2, -2),
}
assert dims["pressure"] != dims["time"]
assert dims["torque"] == dims["energy"] == (1, 2, -2)
# Nominal tag check prevents adding torque + energy even when SI base dimensions match.
def can_add(tag_a, tag_b):
    return tag_a == tag_b and dims[tag_a] == dims[tag_b]

assert not can_add("pressure", "time")
assert not can_add("torque", "energy")
val = 12.345678901234567
bits = struct.unpack("<Q", struct.pack("<d", val))[0]
roundtrip = struct.unpack("<d", struct.pack("<Q", bits))[0]
assert roundtrip == val
print("KA-779 torque_vs_energy_rejected=True bit_roundtrip=True conditional=BD-031:escape-hatch")
```
