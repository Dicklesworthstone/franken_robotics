---
key: "UWM-07"
title: "frob-worldmodel Moonshot: deformable cloth-manipulation action head over frozen Nexar and FrankenTextiles (FD-FTX-01)"
type: "feature"
priority: 2
milestone: "M6"
labels: ["m6", "worldmodel", "frob-worldmodel", "nexar", "textiles", "moonshot"]
parent: "WP-83"
deps: ["FD-FTX-01", "N20a-28", "UWM-04", "STD-E2E"]
needs: []
related: ["BET-36", "BET-WM-01", "BD-420", "FD-FSIM-22", "N19bp2-01", "NWSP-REF", "UWSP-02", "UWSP-03", "UWM-03", "UWM-09", "UWM-10"]
gates: []
plan_refs: ["§19", "§23", "Appendix F (FD-FTX-01)", "BET-36"]
---
## Background

A headline strategic ambition discussed with the partner is testing whether Nexar's video world model (partner-reported as about 1B parameters and pretrained on millions of miles of driving video: HYPOTHESIS until the `wm.load` manifest states size and lineage) transfers its spatiotemporal physical understanding beyond wheeled vehicles into **general embodied manipulation**, specifically **deformable cloth manipulation (laundry folding)**, one of the hardest open benchmarks in robotics.

FrankenRobotics already owns the sibling deformable cloth engine **`FrankenTextiles`** (`ftx-drape`, tracked under upstream work item `FD-FTX-01` and Moonshot cloth physics `BET-36` / `FD-FSIM-22`). Under `EPIC-PROGRAM` Rule 3, Moonshot (`[M]`) items are explicitly **off the critical path**, require a paper-scale pilot with a falsifier before full investment, obey the active Moonshot concurrency cap (at most 4 active per milestone), and carry a clean lower-tier fallback (`rigid hinged-plate cloth proxy` per `FD-FSIM-22` + `ftx-drape` worker-process interim posture per `FD-FTX-01`).

This Moonshot bead builds a lightweight **Cloth-Manipulation Action Head** (dual-arm pick-place-fold end-effector waypoint head) over the **frozen Nexar visual backbone** coupled with `FrankenTextiles` cloth physics, and tests whether `frob-weights` Algebraic WSP (`UWSP-03`) can repair concrete cloth-folding failure modes (missed corner grasp, snag/over-stretch) without retraining the 1B backbone!

## Scope

In:
- `frob_worldmodel::cloth_head`: dual-arm cloth-manipulation action head (`[left_pose_se3, left_grip, right_pose_se3, right_grip]`) in pure-Rust `FrankenTorch` (`ft-nn`, given its own admission record; otherwise `frob-core` `f64` code) over frozen Nexar visual latents `z_t^vis` + optional gripper tactile/force residual (`UWM-04` fusion interface).
- Deterministic cloth-folding benchmark scene (single rectangular towel flat-to-half-fold & quarter-fold) driven by `FrankenTextiles` (`ftx-drape` worker process interim posture per `BD-037`, switching to direct `ftx-drape` link after `FD-FTX-01` relaxes `serde_json`), with frames from the RGB policy camera `N20a-28` (`Sensorium`) feeding the backbone. That camera is ADR-SENS-06's one declared exception, and observations never come from any other renderer (ADR-SENS-01). Its declared flat field serves plumbing only: a pilot measurement needs the rasterizer that the epic `BD-420` builds after a `fund` decision.
- Paper-scale pilot protocol (`frob.gauntlet.pilot/1`) measuring (a) fold-completion IoU score (`>= 0.85` target), (b) cloth-stretch/snag force bound violation rate, and (c) zero-backbone-retrain transfer efficiency vs. tabula-rasa visual baseline, plus testing one WSP surgical repair (`SafeResidualSlot` + `AnalyticalWeightCompile` tension clamp) on a planted corner-slip failure mode!
- E2E script `scripts/e2e/wm_cloth_manipulation.sh`.

Out: modifying `../franken_textiles` inside this bead (`FD-FTX-01` handles `serde_json` pin relaxation upstream); blocking any M0–M5 milestone (strictly M6 Moonshot).

## Technical approach

1. **Interim Posture & Switch-Over (`FD-FTX-01`, `BD-037`):**
   - Interim posture (matching `BD-037` row `FD-FTX-01`): invoke `ftx-drape` in an isolated worker subprocess (never adding conflicting `serde_json` pins into core `Cargo.toml`) or fall back to hinged-plate rigid proxy (`FD-FSIM-22`) for fast deterministic unit testing.
   - Switch-over: once `FD-FTX-01` lands, run `INT-FTX-01` and link `ftx-drape` cleanly in dev/conformance tests.

2. **Frozen-Backbone Cloth Action Head + Analytical Tension Barrier:**
   - Freeze 100% of Nexar backbone parameters; train/fit only a compact (`< 2M` param) dual-arm waypoint head mapping `[z_t^vis ; gripper_force_resid]` to dual-arm `SE(3)` deltas.
   - `C₂` left/right mirror symmetry is not applied to the head as a whole. Its visual latent inputs are camera-sourced and chiral: a mirrored camera image is outside $\Gamma_{\text{obs}}$ (INV-SENS-08) and no declared $\rho$ relabels it. A `UWSP-02` symmetrization of any layer that reads them is therefore refused with `FROB-REF-509` (`symmetrization-unsupported`, `reason = "chiral-channel"`, `NWSP-REF`). Symmetry is enforced, with `UWSP-02`'s `ExactGroup` mode, only on the proprioceptive sub-head (gripper force residuals in, per-arm corrections out), whose declared $\rho$ swaps the two arms and reflects poses across the sagittal plane.
   - Attach an `AnalyticalWeightCompile` (`UWSP-03`) tension-limit barrier clamping gripper pull force below cloth tear/snag limit $F_{\text{tear}}$ with zero training data!

3. **Falsifier & Pilot Verdict (`frob.gauntlet.pilot/1`):**
   - Falsifier: if frozen Nexar visual latents cannot achieve `>= 0.70` fold IoU (or perform worse than a simple color-thresholding corner heuristic at equal head budget), record `Falsified` in the pilot ledger and retire the driving-backbone-to-cloth transfer claim honestly (confirming whether cloth manipulation requires domain-specific visual pretraining rather than driving-world latents!).

## Acceptance criteria

- [ ] Dual-arm cloth action head compiles in pure safe Rust (`ft-nn` only with its own admission record for `frob-worldmodel`, otherwise `frob-core` `f64` code; see Considerations) over frozen Nexar latent dimensions, with $C_2$ symmetry of the proprioceptive sub-head verified under the condition its test states, a symmetrization request over the visual latent channels refused with `FROB-REF-509` (`chiral-channel`), and analytical tension barrier enforced (`F <= F_tear`).
- [ ] Paper-scale towel-folding pilot executes deterministically over `FrankenTextiles` (worker or post-`FD-FTX-01` link; hinged-plate synthetic fallback for fast unit tests), emitting fold IoU, tension violation rate, and a `frob.gauntlet.pilot/1` record with constant-`false` authorization flags.
- [ ] Planting a cloth-snag over-tension input is clamped strictly to `<= F_tear` by the compiled analytical barrier; removing the barrier causes the negative control to exceed `F_tear`.
- [ ] `scripts/e2e/wm_cloth_manipulation.sh` exits `0` once the pilot measurement and record are written (logging falsifier values with `e2e_metric ... --observe`).

## Test plan

### Unit tests
`cargo test -p frob-worldmodel cloth_head`:
- `cloth_head_c2_proprio_subhead_symmetry_exact`: on the proprioceptive sub-head, mirroring the gripper inputs swaps the left/right corrections bit for bit. This holds under three conditions: the sub-head is `frob-core` `f64` code; $\rho$ is a signed permutation whose signs fall only where the activation is odd (an unsigned permutation on ReLU layers; `FROB-REF-509` `signed-representation-on-relu-layer` otherwise); and every dot product adds each channel's term to its image's term first, the pairs in a fixed order. Floating-point addition is commutative, so the mirrored input then gives exactly the swapped output, and the test asserts equality. Under any other summation order (an `ft-nn` kernel, for example) equality is not guaranteed; the test is not run, and the measured maximum difference is logged instead.
- `cloth_head_symmetrize_visual_channels_refused_509`: a symmetrization request over a layer that reads the visual latent is refused with `FROB-REF-509`, `reason = "chiral-channel"`.
- `cloth_tension_barrier_clamps_snag_force`: commanded pull `2.5 * F_tear` clamped to `<= F_tear`; negative control without barrier exceeds `F_tear`.
- `cloth_fold_iou_known_answer_exact`: flat towel folded identically in half yields exact IoU `1.0`; unfolded towel yields exact IoU `0.50` against half-fold target.

### End-to-end script and logging
`scripts/e2e/wm_cloth_manipulation.sh`: runs the towel-folding pilot (`synthetic` hinged-plate / `ftx-drape` worker fixture by default; live Nexar when `FROB_NEXAR_MODEL_DIR` is set), tests the snag-tension negative control, logs fold IoU, tension violations, and pilot verdict via `e2e_metric ... --observe` (exiting 0 once measurement is recorded), and writes `STD-E2E` NDJSON to `target/e2e-logs/wm_cloth_manipulation/<utc>.ndjson`.

### Known answers and negative controls
Known answers: exact half-fold IoU = `1.0`, unfolded IoU = `0.50`; snag clamp `<= F_tear`. Negative controls: removing the analytical tension barrier exceeds `F_tear`; breaking left/right symmetry fails `cloth_head_c2_proprio_subhead_symmetry_exact`; symmetrizing over the visual latent is refused with `FROB-REF-509` (`chiral-channel`). Determinism: D2 on repeated runs.

## Considerations

- Labelled `moonshot` (`[M]`): complies with `BD-037` rule (c) for depending on `FD-FTX-01`, never blocks any critical-path milestone, and yields valuable scientific evidence either way (confirming or falsifying driving-to-cloth visual latent transfer!).
- Pixels: the camera `N20a-28` (M6) is a dependency. If `N19bp2-01` records `drop`, `N20a-28` closes `withdrawn` and so does this bead (`N41-17`); on `defer` it stays blocked.
- The head's `ft-nn` link needs its own admission record for `frob-worldmodel` (`N33a-07`: an admission is never inherited; `N33a-22` admits the FrankenTorch CPU crates at M2 for `frob-learn` only); without one the head is `frob-core` `f64` code, as in `UWM-03`.

## References

`FD-FTX-01`, `FD-FSIM-22`, `BET-36`, `BD-037`, `BD-420`, `N19bp2-01`, `N20a-28`, `N41-17`, `UWSP-02`, `UWSP-03`, `NWSP-REF` (`FROB-REF-509`), `UWM-04`, ADR-SENS-01, ADR-SENS-06, INV-SENS-08, `STD-E2E`.
