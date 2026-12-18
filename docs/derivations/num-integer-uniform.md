+++
[[row]]
id = "KA-794"
tests = ["frob-core::streams::ka_794_u32_to_unit_f32_exhaustive (N35-22)", "frob-kernels::philox::ka_794_uniform_conversion_device (BD-180)"]
carrier = "N35-22, BD-180"
pending = "N35-22"
+++

# Exact Integer-to-Uniform Conversion (`num-integer-uniform`, KA-794)

- **Authority:** §35.9, §35.13, Appendix M.34, `N35-KA`, `PO-NUM-03`.
- **Owner:** `PO-NUM-03` (M2; host form developer-level at M1 via `N35-22`).
- **Classification:** `DESIGN`.

## Derivation

Every integer `k = x >> 8` in `0..=2^24 - 1` (`2^24 = 16,777,216` distinct values) is exactly representable in IEEE-754 binary32 (`24` bits of significand precision). Scaling by the exact power of two `2^-24` shifts only the exponent without rounding, placing every output strictly in `[0, 1)`. The largest output is `(2^24 - 1) * 2^-24 = 0.9999999403953552` (`0.99999994`, bit pattern `0x3F7FFFFF`).

## Negative control

None stated at plan time; remains `obligation: control` until `N35-22` registers its control: converting the full 32-bit integer `x as f32 * 2^-32` rounds `0xFFFFFFFF` (`2^32 - 1`) up to `2^32`, yielding `1.0` (`0x3F800000`) outside `[0, 1)`.
