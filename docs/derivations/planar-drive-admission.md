+++
[[row]]
id = "KA-003"
tests = ["frob-fsim::admission int_fsim_05::sibling_planar_drive_four_families (BD-033)", "ka_controls_part0_8::tolerances_set_for_001_003_004_006 (N00-33)"]
carrier = "BD-033"
+++

# FrankenSim `fs-mbd::planar_drive` Near-Straight Admission (`planar-drive-admission`, KA-003)

- **Authority:** §1.7, §33.11, §33.17, `BET-04`, Appendix M.2, `N00-KA`.
- **Classification:** `FACT` — reported sibling defect. `BD-033` measured it on 2026-12-23 in both states
  (table below). The row stays `obligation: rerun` until an `INT-FSIM-05` admission record exists.
- **Tolerance (`2026-12-19`, `N00-33`):** Absolute `1 × 10⁻⁹ m` per component (`abs = "1e-9"`) against
  the independent `SE(2)` exponential evaluated in double precision at the same inputs; the printed
  three-digit pair `(0.834, 0.551) m` is a sanity bound of `±5 × 10⁻⁴ m`.

## Defect report and sibling commits

- **Sibling repository:** `frankensim` (`FD-FSIM` in `franken-stack.lock`).
- **Source file named in defect report:** `frankensim/crates/fs-mbd/src/planar_drive.rs`.
- **Inspection commit cited in §1.7 (2026-11-21):** `483d09c682f2`.
- **Upstream fix:** `bc855ffcb0` (2026-12-07) replaced the curved branch by a chord formula.
- **Pinned sibling commit in `franken-stack.lock`:** `a6633996dbf760bef8ff164f0538180fd8b51eb8`, which contains
  the fix. The earlier pin
  `08e9195c6faea3363377b7fdfb6d6b07f5b552f3` did not.
- **Reported defect:** At heading `θ = 32 rad`, wheel speeds `1` and `1 + 6 × 10⁻¹³ m/s` on a `0.5 m` track and
  400 steps of `Δt = 1/400 s`, the curved branch returns zero translation instead of the SE(2) exponential
  displacement `(cos 32, sin 32) ≈ (0.834223, 0.551427) ≈ (0.834, 0.551) m`. The yaw rate `1.2 × 10⁻¹² rad/s`
  is just above that branch's threshold of `10⁻¹²`, and each step turns by `3 × 10⁻¹⁵ rad`, less than half a
  unit in the last place of `32`, so the heading and both trigonometric differences do not change.
- **Step size:** The defect needs the short steps. One step of `1 s` turns by `1.2 × 10⁻¹² rad`, which `f64`
  resolves, and returns about `(0.8348, 0.5518) m`: wrong in the third digit, but not zero.
- **Admission requirement (`BD-033`):** The admission test must fail against a commit exhibiting the
  zero-translation bug and pass against an independent SE(2) exponential after the upstream fix.

## Measured on 2026-12-23

`cargo test -p frob-fsim --test admission int_fsim_05` drives FrankenSim's `step_differential_drive` and compares
it with the independent chord formula in `crates/frob-conformance/src/oracles/planar_chord.rs`. That formula keeps the
heading as a unit vector, so adding a small turn to a large heading loses nothing. The threshold is `10⁻¹² m`.

| Family | Largest error at the pin `a6633996` | The same test with the routine of `d02ad9c1` (2026-11-24) |
|---|---|---|
| Exact straight travel, headings `0`, `π/2`, `32` and `10⁶` rad | `1.0e-14 m` | `1.0e-14 m` |
| Near-straight at `32 rad` | `6.1e-13 m` | `1.0 m`: the routine returned exactly `(0, 0)` |
| The same run at `32 rad` against `32 − 10π rad` | `6.0e-13 m` | `1.0 m` |
| Many steps against one, on an arc and a half turn | `1.1e-14 m` | `3.2e-14 m` |

One limit remains. FrankenSim keeps the heading as a plain angle, so an increment below half its rounding unit is lost.
At a heading of `10⁶ rad`, turning at `10⁻⁸ rad/s`, the position is `5.0 mm` off after `1 km`. That case is outside the
four families and is recorded with every run as a re-read fact.
