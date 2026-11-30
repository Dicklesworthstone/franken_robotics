---
key: "UWSP-03"
title: "frob-weights surgical operators & analytical physics compilers: 5 typed operators, cosmetic-twin invariance filter, weights.patch verb, Ackermann surgery E2E"
type: "feature"
priority: 0
milestone: "M0"
labels: ["m0", "wsp", "frob-weights", "ackermann", "frontier"]
parent: "WP-82"
deps: ["UWSP-02", "VERBS-weights", "STD-E2E"]
needs: []
related: ["BET-WSP-01", "NWSP-REF", "UWSP-04", "UWM-02", "UWM-03", "ZOO-ackermann"]
gates: ["GATE-WSP-02"]
plan_refs: ["§6.3", "§14.10", "C-07", "KA-266", "KA-270"]
---
## Background

With content-addressed SafeTensors storage (`UWSP-01`) and causal X-Ray + Tikhonov $P_\lambda$ + Dual Symmetry projectors (`UWSP-02`) in place, this bead builds the actual **Weight-Space Programming surgery engine** (`weights.patch`) and proves it end-to-end on a standalone, deterministic Ackermann vehicle braking/steering controller **before** the partner's open-weights release, expected in early December (date not confirmed).

Five mathematically distinct surgical operators cover the full spectrum from empirical neuron repair to zero-data analytical physics compilation:
1. **`DormantNeuronInject`:** Reprograms verified multi-regime dormant neurons (requiring a valid `DormancyReceipt` from `UWSP-02`; `FROB-REF-507` otherwise) into sharp conditional ReLU/SiLU gates $\alpha \cdot \operatorname{ReLU}(v^T z_t - \tau)$ firing ONLY on the causal failure direction $v$, leaving nominal activations untouched (motivated by reported dormant-neuron edits of about 0.0002% of $\pi_{0.5}$ action-expert weights; HYPOTHESIS: reported, not verified by us).
2. **`SafeResidualSlot`:** Appends a compact zero-initialized gated residual bank (strictly `f32`, guaranteed exact `0.0` baseline output when inactive!) so surgical fixes NEVER risk overwriting an unknown rare-regime backbone neuron AND remain immune to `bf16` ULP underflow (`FROB-REF-504`) AND remain legal even if `KILL-WSP-BRICK` bans direct backbone edits (`FROB-REF-510`)!
3. **`RankKCausalEdit`:** Applies a low-rank projected matrix delta $\Delta W_{\text{safe}} = \operatorname{Sym}\!\left(\left(\sum_{i=1}^k \sigma_i u_i v_i^T\right) P_\lambda\right)$ directly to a target linear/projection weight tensor.
4. **`NeuronSteerClamp`:** Scales, re-biases, rotates, or clamps specific pathological oscillation/loop neurons (motivated by reported edits of 0.016% of Qwen3.5-0.8B parameters that removed reasoning loops, and by latent neuron steering on the partner's model; both HYPOTHESIS: reported, not verified by us).
5. **`AnalyticalWeightCompile`:** Compiles exact closed-form physics & control barriers **directly into deterministic piecewise-linear ReLU/MLP weight matrices** appended as a gated residual head — requiring **zero training data and zero gradient steps**! Four built-in physics micro-modules ship out of the box with exact hand-verifiable known answers:
   - `stopping-distance`: exact brake demand saturation $a_{\text{req}} = \min(a_{\max}, v^2 / (2 d_{\text{clear}}))$ approximated to declared piecewise-linear tolerance $\epsilon_{\text{pwl}}$ over $[0, v_{\max}] \times [d_{\min}, d_{\max}]$.
   - `friction-circle`: exact traction-cone barrier projecting $(a_x, a_y)$ onto the polygonalized friction circle $\sqrt{a_x^2 + a_y^2} \le \mu g$ (16-gon conservative inner polytope).
   - `ackermann-steer-rate`: exact steering-angle and rate limiter consistent with `ZOO-ackermann` (`KA-266`: $L = 0.50\text{ m}, w = 0.40\text{ m}, \delta_{\max} = 35^\circ, R_{\min} = 0.714074\text{ m}$).
   - `torque-thermal-barrier`: exact linear derating ramp clamping actuator torque linearly from $100\%$ at $T_{\text{warn}}$ down to $0\%$ at $T_{\max}$.

Crucially, every trigger-based operator (`DormantNeuronInject`, `SafeResidualSlot`) passes a **Cosmetic-Twin Trigger Invariance Filter (`FROB-REF-508`)**: triggers MUST fire consistently across appearance/lighting/weather twins of the same physical failure AND MUST remain strictly silent on paired physical-safe twins — preventing pixel-memorization overfitting!

## Scope

In:
- `frob_weights::operators`: strongly typed `PatchSpec` (`frob.patchspec/1`) and pure-Rust executors for all five operators (`DormantNeuronInject`, `SafeResidualSlot`, `RankKCausalEdit`, `NeuronSteerClamp`, `AnalyticalWeightCompile` with all 4 analytical physics micro-modules).
- `frob_weights::cosmetic_filter`: Cosmetic-Twin Trigger Invariance Gate verifying `min_cosmetic_twin_margin > 0` and `max_safe_twin_activation <= 0`, raising `FROB-REF-508` on spurious appearance triggers.
- `KILL-WSP-BRICK` enforcement guard reading the active kill-gate state and refusing direct backbone tensor edits with `FROB-REF-510` while allowing `SafeResidualSlot` and `AnalyticalWeightCompile`.
- Wired `weights.patch` verb handler in `frob-verbs` producing immutable `.fwpatch` + patched SafeTensors checkpoint + `ClaimProduct` (`Tested`, `reality: no-claim`, all three authorization flags `false`).
- Standalone M0 Ackermann Closed-Loop Surgery Benchmark & E2E script (`scripts/e2e/wsp_ackermann_surgery.sh`): a deterministic `f64` kinematic+friction-circle Ackermann bicycle/4-wheel simulator (`KA-266`, `C₂` symmetric!) driven by a pretrained `MlpHead` driving head (the crate's own, `frob-core` only, `UWSP-02`) with two planted physical failure modes (wet-patch emergency brake overshoot & split-$\mu$ left-skid steering oscillation), repaired via `weights.xray` → `weights.dormant` → `weights.patch` editing **`< 0.1%` of parameters** while achieving **0.0% nominal regression** AND passing mirrored right-skid tests by symmetry!

Out: M1 5-stage anti-bricking gauntlet (`eval.compare` e-process, blinded qualification) and std-only `frob-cert` offline auditor (`UWSP-04`); live Nexar 1B visual backbone integration (`UWM-02`/`UWM-03`).

## Technical approach

1. **Typed Surgical Patch Spec (`frob.patchspec/1`):**
   ```rust
   pub enum SurgicalOperator {
       DormantNeuronInject {
           layer: String,
           dormancy_receipt_digest: [u8; 32],
           neuron_indices: Vec<usize>,
           trigger_weights: Vec<Vec<f64>>, // rows v_i
           trigger_biases: Vec<f64>,       // -tau_i
           action_deltas: Vec<Vec<f64>>,   // output column weights
       },
       SafeResidualSlot {
           slot_name: String,
           hidden_dim: usize,
           trigger_weights: Vec<Vec<f64>>,
           trigger_biases: Vec<f64>,
           action_deltas: Vec<Vec<f64>>,   // strictly f32 residual bank; zero output when inactive
       },
       RankKCausalEdit {
           tensor: String,
           rank: usize,
           u: Vec<f64>,                    // m x k
           sigma: Vec<f64>,                // k
           v: Vec<f64>,                    // d x k
       },
       NeuronSteerClamp {
           layer: String,
           neuron_indices: Vec<usize>,
           scale: Vec<f64>,
           bias_delta: Vec<f64>,
           clamp_min: Option<f64>,
           clamp_max: Option<f64>,
       },
       AnalyticalWeightCompile {
           module_kind: AnalyticalModuleKind, // StoppingDistance | FrictionCircle | AckermannSteerRate | TorqueThermalBarrier
           params: AnalyticalModuleParams,
           slot_name: String,
       },
   }
   ```
   - Every `weights.patch` invocation runs an ordered **7-check safety pipeline** before writing a single byte:
     1. Parent checkpoint `WeightId` & `frob.authorization/1` verification (`FROB-REF-503`).
     2. `KILL-WSP-BRICK` target-scope check (`FROB-REF-510` if direct backbone edit while kill active).
     3. Stratified `DormancyReceipt` verification for `DormantNeuronInject` (`FROB-REF-507`).
     4. Cosmetic-Twin Trigger Invariance Filter when trigger twins are supplied (`FROB-REF-508`).
     5. Tikhonov Soft Null-Space Projection $P_\lambda$ + empirical nominal-anchor leakage check (`FROB-REF-505`).
     6. Dual Symmetry Projection (`ExactGroup`, `EmpiricalProcrustes` with `FROB-REF-509`, or `OutputReynolds`, the Reynolds projection of the outputs), preceded by `UWSP-02`'s admissibility check on the head's channel declarations carried in the patch spec (`FROB-REF-443` for a chiral or undeclared channel; the Ackermann benchmark head's inputs are proprioceptive and declared `free`).
     7. Dtype-Aware ULP Underflow Guard (`FROB-REF-504`), followed by canonical `.fwpatch` + patched SafeTensors emission through the crate's SafeTensors writer (`UWSP-01`).

2. **Exact Analytical Physics Compilation (`AnalyticalWeightCompile`):**
   - For `torque-thermal-barrier(T_warn, T_max, tau_max)`: exact 2-ReLU piecewise-linear identity:
     $$\tau_{\text{lim}}(T) = \tau_{\max} \left(1 - \frac{\operatorname{ReLU}(T - T_{\text{warn}}) - \operatorname{ReLU}(T - T_{\max})}{T_{\max} - T_{\text{warn}}}\right)$$
     Compiled into a 2-neuron hidden layer with **exact zero approximation error** (`< 1e-12` across all $T \in \mathbb{R}$)!
   - For `friction-circle(mu, g, n_facets=16)`: compiles the 16 inward-facing linear half-space violations $\operatorname{ReLU}(c_k a_x + s_k a_y - \mu g \cos(\pi/16))$ into exact ReLU weights computing the conservative inner friction-cone clamp (guaranteed $\sqrt{a_x'^2 + a_y'^2} \le \mu g$ everywhere!).
   - For `stopping-distance(a_max, v_knots, d_knots)`: compiles a certified piecewise-linear upper-envelope braking barrier over $(v, d_{\text{clear}})$ with explicit max approximation error recorded in `.fwpatch` metadata.
   - For `ackermann-steer-rate(L, w, delta_max, rate_max)`: compiles exact steering-angle saturation $[-\delta_{\max}, +\delta_{\max}]$ and per-tick rate clamp $|\delta_t - \delta_{t-1}| \le \dot{\delta}_{\max} \Delta t$ using 4 exact ReLU neurons (`< 1e-12` error!).

3. **M0 Standalone Ackermann Surgery Benchmark (`synthetic`):**
   - Deterministic `f64` Ackermann plant (`L = 0.50 m, w = 0.40 m, delta_max = 35 deg`, matching `KA-266` / `KA-270` `C₂` sagittal symmetry) with 20 nominal dry-asphalt scenarios ($\mu = 0.85$) and 4 physical failure scenarios (wet-patch braking overshoot at $\mu = 0.25$, left-skid split-$\mu$, mirrored right-skid split-$\mu$, and cosmetic-shifted wet patch).
   - Baseline `MlpHead` driving head (~65,000 params) passes 20/20 nominal episodes (`100%`) and fails 4/4 edge cases (`0%`).
   - Applying `AnalyticalWeightCompile` (`friction-circle` + `stopping-distance`) + $C_2$-symmetrized `SafeResidualSlot` / `RankKCausalEdit` edits **< 0.1% of parameters**, lifts edge-case pass rate from **0/4 → 4/4 (including mirrored right-skid!)**, and keeps nominal dry-asphalt action deviation `< 1e-4` (20/20 nominal preserved)!

## Acceptance criteria

- [ ] All 5 surgical operators compile and execute in pure safe Rust via `weights.patch`, emitting valid `.fwpatch` (`frob.weightpatch/1`) and patched SafeTensors checkpoints with constant-`false` authorization flags.
- [ ] All 4 `AnalyticalWeightCompile` micro-modules match their hand-derived closed forms within declared exact/PWL tolerances (`< 1e-12` for `torque-thermal-barrier` and `ackermann-steer-rate`; conservative inner polytope $\le \mu g$ for `friction-circle`; certified PWL error bound for `stopping-distance`).
- [ ] Cosmetic-Twin Trigger Filter rejects a planted pixel-memorizing trigger (`FROB-REF-508`) while admitting a physically invariant trigger across 4 cosmetic twins and 4 physical-safe twins.
- [ ] `KILL-WSP-BRICK` guard refuses a direct backbone `RankKCausalEdit` with `FROB-REF-510` while admitting `SafeResidualSlot` and `AnalyticalWeightCompile`.
- [ ] The M0 Ackermann synthetic surgery E2E (`scripts/e2e/wsp_ackermann_surgery.sh`) repairs wet-patch braking and both left/right split-$\mu$ skids editing `< 0.1%` of parameters with `20/20` nominal preservation (`max_action_dev < 1e-4`) and exact $C_2$ left/right mirror symmetry.

## Test plan

### Unit tests
`cargo test -p frob-weights`:
- `analytical_thermal_barrier_exact_across_all_regimes`: tests $T < T_{\text{warn}}$, midpoint $(T_{\text{warn}}+T_{\text{max}})/2$ (exact $0.5 \tau_{\max}$), and $T > T_{\text{max}}$ (exact `0.0`) within `1e-12`.
- `analytical_ackermann_steer_rate_exact_ka266`: verifies $\delta_{\max} = 35^\circ$ ($R_{\min} = 0.714074\text{ m}$) and rate clamp within `1e-12`.
- `analytical_friction_circle_never_exceeds_mu_g`: sweeps 1,000 $(a_x, a_y)$ pairs up to $3\mu g$ and asserts output norm $\le \mu g$ on 100% of samples and identity inside $\mu g \cos(\pi/16)$.
- `analytical_stopping_distance_pwl_bound_holds`: verifies error against $v^2/(2d)$ stays within declared $\epsilon_{\text{pwl}}$ across grid.
- `dormant_neuron_inject_requires_receipt_507_and_preserves_nominal`: fails without receipt (`507`), succeeds with receipt and leaves nominal outputs identical to `0.0`.
- `safe_residual_slot_zero_baseline_and_bf16_immune`: verifies exact `0.0` delta on nominal inputs and full `f32` precision even when base checkpoint is `bf16`.
- `rank_k_causal_edit_and_neuron_steer_clamp_roundtrip`: verifies Tikhonov $P_\lambda$ + $C_2$ symmetry projection + SafeTensors round-trip.
- `cosmetic_twin_filter_refuses_spurious_trigger_508`: planted trigger firing only on 1 texture twin fails with `FROB-REF-508`; physical trigger passes all twins.
- `kill_wsp_brick_guard_refuses_backbone_510_allows_residual_slot`: synthetic kill-active flag refuses backbone edit (`510`) and admits `SafeResidualSlot` + `AnalyticalWeightCompile`.

### End-to-end script and logging
`scripts/e2e/wsp_ackermann_surgery.sh`: generates the deterministic synthetic Ackermann MLP baseline checkpoint, runs the full offline agent workflow:
```bash
frob weights xray "$BASE_CKPT" --fail-trace "$WET_FAIL" --pass-trace "$DRY_PASS" --format agent-brief --key wsp03-xr-1 --json
frob weights dormant "$BASE_CKPT" --strata "$STRATA" --eps 1e-4 --key wsp03-dorm-1 --json
frob weights patch "$BASE_CKPT" --spec "$PATCH_SPEC" --anchor-bank "$ANCHORS" --symmetry c2 --key wsp03-patch-1 --json
frob weights diff "$BASE_CKPT" "$PATCHED_CKPT" --json
```
runs the deterministic Ackermann benchmark before and after patching, verifies `% params modified < 0.1%`, `nominal_pass == 20/20`, `edge_pass == 4/4` (including mirrored right-skid), and tests planted `FROB-REF-508` and `FROB-REF-510` negative controls, plus a patch spec that declares a camera-sourced input channel under `--symmetry c2` (`e2e_expect_refusal FROB-REF-443 3`). Logs NDJSON per `STD-E2E` to `target/e2e-logs/wsp_ackermann_surgery/<utc>.ndjson`: one `step` line per stage, each `cmd` line with the exact command, exit, `wall_ms` and the BLAKE3 digest of every input file (checkpoints, patch spec, anchor bank, strata), `refusal` lines with code, `observed` and pointer, the benchmark counts (`% params modified`, `nominal_pass`, `edge_pass`, `max_action_dev`), and the `summary`.

### Known answers and negative controls
Known answers: `torque-thermal-barrier` midpoint = `0.5 * tau_max` exact; `KA-266` minimum turning radius at `35 deg` = `0.714074 m`; `friction-circle` output $\le \mu g$ everywhere; `SafeResidualSlot` nominal output delta = `0.0` exact. Negative controls: cosmetic-overfitting trigger (`508`); backbone edit under active `KILL-WSP-BRICK` (`510`); unverified dormant neuron (`507`); unprojected patch breaking nominal dry-asphalt episodes (`505`). Determinism: D2 across repeated runs, debug/release.

## Considerations

- Keep the M0 Ackermann benchmark explicitly labelled `synthetic` in all outputs and logs (`EPIC-PROGRAM` Rule 5); live closed-loop visual rollouts belong to the world-model unit (`WP-83`).
- The benchmark's thresholds (`< 0.1%` of parameters edited, `20/20` nominal, `4/4` edge cases, `max_action_dev < 1e-4`) are this plan's TARGETs for a synthetic plant; none is derived from the reported external edit ratios above, which stay HYPOTHESIS.
- Every `AnalyticalWeightCompile` micro-module is a self-contained ReLU sub-network whose weights can be inspected and audited by `frob-verify` without trusting any ML training run!

## References

`UWSP-01`, `UWSP-02`, `NWSP-REF`, `VERBS-weights`, `ZOO-ackermann` (`KA-266`, `KA-270`), `STD-E2E`.
