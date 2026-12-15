+++
pilot = "PILOT-PT-15"

[[row]]
id = "KA-018"
tests = ["boundary_screen_65536_host (BD-030)", "boundary_screen_65536_devices (BD-182)", "boundary_screen_guard_bet08 (BET-08)"]
carrier = "BET-08, BD-030, BD-182"

[[row]]
id = "KA-034"
tests = ["ka_doctrine::ka034_counts_recorded (N09-KA)", "boundary_screen_65536_host (BD-030)", "boundary_screen_65536_devices (BD-182)"]
carrier = "N09-KA, BD-030, BD-182"
+++

# Single-Precision Strict-Predicate Boundary Screen (`boundary-screen-65536`, KA-018)

- **Authority:** §4 `BET-08`, D-18, Appendix M.4, `N00-KA`.
- **Classification:** `FACT` — quotes the recorded D-18 / BET-08 boundary-screen pilot (`65,536` cases:
  `452` false admissions and `23,438` false exclusions unguarded; `0` errors under the exact fallback
  guard); remains `obligation: rerun` until `BD-030` (M0 host) and `BD-182` (devices) re-run the
  screen across all six sites (`host`, `referee`, `strict`, `lockstep`, `cuda`, `metal`).

## Fixture specification

Across `65,536` boundary cases for strict predicates evaluated in IEEE-754 `f32`:
- Unguarded single-precision comparison produces `452` false admissions and `23,438` false exclusions
  (negative control: removing the guard must reproduce these errors).
- Under the interval/error-bound guard with exact rational fallback, the screen ends with `0` false
  admissions and `0` false exclusions on every execution site.

## Reproducing KA-034 on the host

For each integer `0 ≤ n < 65536`, put `h = 2^27`, `a = h + (65537n mod (h+1))`,
and `b = floor((a+h)/4) + (n mod 9) − 4`. These are the dense docking grid coordinates
in units of `2^-28`. At `U = a·2^-28`, the reading error `ε = b·2^-28` must satisfy
`ε < (U+1/2)/4`. Compare `4b < a+h` exactly. The 1,820 ties must all fail.

Round the inputs to binary32, then form `s = U + 0.5` and `r = s − 4ε` in that order.
The bare decision `r > 0` gives the two error counts above. The guarded version falls back
to integers for `|r| ≤ 2^-21`. Near zero, subtraction is exact by Sterbenz's lemma and
conversion and addition contribute at most `2^-25 + 2^-24 + 2^-24 = 5·2^-25`.
All dense rows fall inside the guard. The wide grid multiplies the last offset by 2048
and exercises both branches. Both integer and guarded counts require zero errors.
N09-KA checks the host arithmetic. BD-030 owns the kernel rerun and BD-182 the device evidence.
