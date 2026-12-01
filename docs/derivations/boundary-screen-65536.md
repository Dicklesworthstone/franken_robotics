+++
[[row]]
id = "KA-018"
tests = ["boundary_screen_65536_host (BD-030)", "boundary_screen_65536_devices (BD-182)", "boundary_screen_guard_bet08 (BET-08)"]
carrier = "BET-08, BD-030, BD-182"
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
