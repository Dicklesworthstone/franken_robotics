+++
[[row]]
id = "KA-003"
tests = ["planar_drive_near_straight_admission (BD-033)"]
carrier = "BD-033"
owing = "N00-33"
+++

# FrankenSim `fs-mbd::planar_drive` Near-Straight Admission (`planar-drive-admission`, KA-003)

- **Authority:** §1.7, §33.11, §33.17, `BET-04`, Appendix M.2, `N00-KA`.
- **Classification:** `FACT` — reported sibling defect, not yet reproduced in this repository;
  stays `obligation: rerun` (and `obligation: tolerance` until `N00-33`) until `BD-033` reproduces
  and records a live receipt.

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
