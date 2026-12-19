+++
[[row]]
id = "KA-003"
tests = ["planar_drive_near_straight_admission (BD-033)", "ka_controls_part0_8::tolerances_set_for_001_003_004_006 (N00-33)"]
carrier = "BD-033"
+++

# FrankenSim `fs-mbd::planar_drive` Near-Straight Admission (`planar-drive-admission`, KA-003)

- **Authority:** §1.7, §33.11, §33.17, `BET-04`, Appendix M.2, `N00-KA`.
- **Classification:** `FACT` — reported sibling defect, not yet reproduced in this repository;
  stays `obligation: rerun` until `BD-033` reproduces and records a live receipt.
- **Tolerance (`2026-12-19`, `N00-33`):** Absolute `1 × 10⁻⁹ m` per component (`abs = "1e-9"`) against
  the independent `SE(2)` exponential evaluated in double precision at the same inputs; the printed
  three-digit pair `(0.834, 0.551) m` is a sanity bound of `±5 × 10⁻⁴ m`.

## Defect report and pinned sibling commit

- **Sibling repository:** `frankensim` (`FD-FSIM` in `franken-stack.lock`).
- **Source file named in defect report:** `frankensim/crates/fs-mbd/src/planar_drive.rs`.
- **Inspection commit cited in §1.7 (2026-11-21):** `483d09c682f2`.
- **Pinned sibling commit in `franken-stack.lock`:** `08e9195c6faea3363377b7fdfb6d6b07f5b552f3`.
- **Reported defect:** At heading `θ = 32 rad` with wheel speeds differing by `6 × 10⁻¹³ m/s` over
  `Δt = 1 s` of unit-speed travel, the near-straight branch returns zero translation instead of
  the SE(2) exponential displacement `(cos 32, sin 32) ≈ (0.834223, 0.551427) ≈ (0.834, 0.551) m`.
- **Admission requirement (`BD-033`):** The admission test must fail against a commit exhibiting the
  zero-translation bug and pass against an independent SE(2) exponential after the upstream fix.
