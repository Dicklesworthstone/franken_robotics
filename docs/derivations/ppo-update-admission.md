+++
[[row]]
id = "KA-004"
tests = ["ppo_update_concatenated_episode_ratio (BD-034)", "ka_controls_part0_8::tolerances_set_for_001_003_004_006 (N00-33)"]
carrier = "BD-034"

[[row]]
id = "KA-005"
tests = ["ppo_update_negative_advantage_clip_side (BD-034)"]
carrier = "BD-034"

[[row]]
id = "KA-006"
tests = ["ppo_update_critic_shared_bias_gradient (BD-034)", "ka_controls_part0_8::tolerances_set_for_001_003_004_006 (N00-33)"]
carrier = "BD-034"
+++

# FrankenSim `fs_g1_train::ppo_update` Admission Defects (`ppo-update-admission`, KA-004 to KA-006)

- **Authority:** §1.7, §33.11, §33.17, Appendix M.2, `N00-KA`.
- **Classification:** `FACT` — three reported sibling defects, not yet reproduced in this repository;
  each row remains `obligation: rerun` until `BD-034` runs against the pinned sibling and records a receipt.
- **Tolerances (`2026-12-19`, `N00-33`):** `KA-004` is `exact` (`1.0` bitwise in the tensor's precision);
  `KA-006` is `rel = "1e-12"` in double precision against a central finite difference with step `10⁻²`
  (the squared-error loss is quadratic in the shared bias, so central difference has zero truncation
  error at any step and `h = 10⁻²` avoids `f64` cancellation roundoff, achieving `~6.9 × 10⁻¹⁶`), and
  strictly non-zero.

## Defect report and pinned sibling commit

- **Sibling repository:** `frankensim` (`FD-FSIM` in `franken-stack.lock`).
- **Source file named in defect report:** `frankensim/crates/fs-g1-train/src/ppo.rs`.
- **Inspection commit cited in §1.7 (2026-11-21):** `483d09c682f2`.
- **Pinned sibling commit in `franken-stack.lock`:** `08e9195c6faea3363377b7fdfb6d6b07f5b552f3`.

## Three reported defects covered here

1. **`KA-004` (concatenated episodes under frozen policy):** Two independently reset one-step episodes
   concatenated under a frozen policy must leave the second importance-sampling ratio equal to `1`;
   the reported defect shifts the second ratio from `1` to `1.582459`.
2. **`KA-005` (negative advantage clipping side):** With a negative advantage `A < 0`, the PPO clipped
   surrogate `min(r·A, clip(r, 1−ε, 1+ε)·A)` must bound `r` on the `1 − ε` side; the reported defect
   applies the clip on the wrong side of the ratio.
3. **`KA-006` (critic gradient into shared bias):** The critic squared-error objective
   `L_V = ½·(V(b) − R)²` must propagate a non-zero gradient `∂L_V / ∂b = V − R` into the shared bias
   parameter; the reported defect produces a zero gradient.

`KA-774` (§33.11) states defects 1 and 3 again on one packed fixture (`V = 2`, `R = 0`, gradient `2`) with the wider
tolerance `1e-6` of a single-precision run. Where both rows apply, the narrower tolerance of `KA-004` and `KA-006` holds.
