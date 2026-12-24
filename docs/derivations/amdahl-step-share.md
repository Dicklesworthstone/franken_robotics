+++
[[row]]
id = "KA-010"
tests = ["ka_part0_8::thesis_rows_recompute (N00-KA)", "ka_part0_8::corrected_values_pinned (N00-KA)", "ka_controls_part0_8::control_ka010_reciprocal_share_is_caught (N00-33)", "amdahl_step_share_ceiling (N00-17)"]
carrier = "N00-17"
+++

# Engine-Speed Ceiling at Fixed Sample Count (`amdahl-step-share`, KA-010)

- **Authority:** §2.3, Appendix M.3, `N00-KA`, reconciliation record `REC-02` (`N38b-51`).
- **Shared fixture note:** `KA-818` (`N36-KA`) shares this fixture with `same_as = "KA-010"` and
  appends its row and extra clauses here without writing a second file.

## Derivation (DESIGN arithmetic)

At fixed sample count, if the environment step accounts for fraction `s` of training wall time and
the remaining `1 − s` is untouched, an infinitely fast engine (`step_time → 0`) achieves at most
the Amdahl ceiling `1 / (1 − s)`:

| Case | Step share `s` | Exact rational `1 / (1 − s)` | Decimal | Printed (1 decimal place) |
|---|---:|---:|---:|---:|
| Rough-terrain humanoid | `87/100` | `100/13` | `7.692307…` | `about 7.7×` |
| Dexterous hand | `85/100` | `20/3` | `6.666666…` | `6.7×` |
| Cart-pole | `46/100` | `50/27` | `1.851851…` | `1.9×` |
| Physics kernel as a share of one environment step (another stack) | `29/100` | `100/71` | `1.408450…` | `about 1.4×` |

The first three shares are shares of training wall time, all from one stack. The fourth is not: physics is
`29%` of the environment step on another stack, so `100/71` bounds the speedup of that step. The gain in
training time is smaller, because the step is itself only part of training; its share on that stack is not known.

A step 1.5 times slower lengthens training by `1 + s/2`. For the measured training shares `0.46` to `0.87` that is
`1.23` to about `1.44`. A lower end of `1.15` comes from reading the physics share `0.29` as a training share.

## Reconciliation (`REC-02`, `N38b-51`)

An earlier draft printed `7.8` for `s = 0.87` from the unrounded share `82/94` (`94/12 = 7.833…`).
Under the one-decimal-digit tolerance (`±0.05`):
- `|7.7 − 100/13| = |77/10 − 100/13| = 1/130 ≈ 0.00769 ≤ 0.05` (passes).
- `|7.8 − 100/13| = |78/10 − 100/13| = 7/65 ≈ 0.10769 > 0.05` (fails, pinning the correction).

## Obligation status

- **2026-12-19 (`N00-33`):** Negative control registered as `NC-0666` (`feature = "nc-0666"` in `frob-conformance::thesis::calc::step_share_ceiling`, returning `1/s` -> `1.149` at `s = 0.87`, registered against `GATE-TENFOLD-09` and `GATE-GAUNT-02`).
