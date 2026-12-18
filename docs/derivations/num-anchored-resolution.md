+++
[[row]]
id = "KA-792"
tests = ["frob-conformance::num_known_answers::ka_792_anchored_position_spacing (N35-30)", "frob-kernels::anchor::ka_792_resolution_table (N21b-37)"]
carrier = "N35-30, N21b-37, BD-179"
pending = "N35-30"
+++

# Resolution of Anchored Positions (`num-anchored-resolution`, KA-792)

- **Authority:** §35.8, Appendix M.34, `N35-KA`.
- **Owner:** `GATE-SPARK-05` (M2).
- **Classification:** `DESIGN`.

## Derivation

In IEEE-754 binary32 (`23` explicit significand bits), adjacent floats in binade `[2^e, 2^(e+1))` are spaced by `2^(e - 23)`:

- `100 m` lies in `[64, 128) = [2^6, 2^7)`: spacing `2^(6 - 23) = 2^-17 m = 7.6293945... um` (`7.63 um`).
- `1 km = 1000 m` lies in `[512, 1024) = [2^9, 2^10)`: spacing `2^(9 - 23) = 2^-14 m = 61.03515625 um` (`61.0 um`).
- Centred offset `[-4, 4) m` has largest binade `[2, 4) = [2^1, 2^2)`: worst spacing `2^(1 - 23) = 2^-22 m = 0.23841857... um` (`0.238 um`).
- Uncentred offset `[0, 8) m` has largest binade `[4, 8) = [2^2, 2^3)`: worst spacing `2^(2 - 23) = 2^-21 m = 0.47683715... um` (`0.477 um`).

## Negative control

None stated at plan time; remains `obligation: control` until `N38b-34` registers its M2 proposal.
