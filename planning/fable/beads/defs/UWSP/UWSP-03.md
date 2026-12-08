---
key: "UWSP-03"
title: "frob-weights surgical operators & analytical physics compilers: 5 typed operators, cosmetic-twin invariance filter, weights.patch verb, Ackermann surgery E2E"
type: "feature"
priority: 0
milestone: "M0"
labels: ["m0", "wsp", "frob-weights", "ackermann", "frontier"]
parent: "WP-82"
deps: ["N40-03", "UWSP-02", "VERBS-weights", "STD-E2E", "UWM-11"]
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
   - `friction-circle`: exact Euclidean projection of $(a_x, a_y)$ onto the 16-gon inscribed in the friction circle $\sqrt{a_x^2 + a_y^2} \le \mu g$ (a conservative inner polytope).
   - `ackermann-steer-rate`: exact steering-angle and rate limiter consistent with `ZOO-ackermann` (`KA-266`: $L = 0.50\text{ m}, w = 0.40\text{ m}, \delta_{\max} = 35^\circ, R_{\min} = 0.714074\text{ m}$).
   - `torque-thermal-barrier`: exact linear derating ramp clamping actuator torque linearly from $100\%$ at $T_{\text{warn}}$ down to $0\%$ at $T_{\max}$.

Crucially, every trigger-based operator (`DormantNeuronInject`, `SafeResidualSlot`) passes a **Cosmetic-Twin Trigger Invariance Filter (`FROB-REF-508`)**: triggers MUST fire consistently across appearance/lighting/weather twins of the same physical failure AND MUST remain strictly silent on paired physical-safe twins — preventing pixel-memorization overfitting!

## Scope

In:
- `frob_weights::operators`: strongly typed `PatchSpec` (`frob.patchspec/1`) and pure-Rust executors for all five operators (`DormantNeuronInject`, `SafeResidualSlot`, `RankKCausalEdit`, `NeuronSteerClamp`, `AnalyticalWeightCompile` with all 4 analytical physics micro-modules).
- `frob_weights::cosmetic_filter`: Cosmetic-Twin Trigger Invariance Gate verifying `min_cosmetic_twin_margin > 0` and `max_safe_twin_activation <= 0`, raising `FROB-REF-508` on spurious appearance triggers.
- `KILL-WSP-BRICK` enforcement guard reading the decision in force on the kill row (`registries/gates.toml`, `N40-03`'s record; the row is registered at M0 by `UWM-11`) and refusing direct backbone tensor edits with `FROB-REF-510` while allowing `SafeResidualSlot` and `AnalyticalWeightCompile`.
- Wired `weights.patch` verb handler in `frob-verbs` producing immutable `.fwpatch` + patched SafeTensors checkpoint + `ClaimProduct` (`Tested`, `reality: no-claim`, all three authorization flags `false`).
- Standalone M0 Ackermann Closed-Loop Surgery Benchmark & E2E script (`scripts/e2e/wsp_ackermann_surgery.sh`): a deterministic `f64` kinematic+friction-circle Ackermann bicycle/4-wheel simulator (`KA-266`, `C₂` symmetric!) driven by a pretrained `MlpHead` driving head (the crate's own, `frob-core` only, `UWSP-02`) with two planted physical failure modes (wet-patch emergency brake overshoot & split-$\mu$ left-skid steering oscillation), repaired via `weights.xray` → `weights.dormant` → `weights.patch` with an edit of **at most `1%` of the head's parameters in degrees of freedom** (`UWSP-01`'s `edit_dof` over `params_total`; `params_modified` reported beside it) and appending at most 2,048 new ones (`params_appended`, capped and reported separately) while achieving **0.0% nominal regression** AND passing mirrored right-skid tests by symmetry!

Out: M1 5-stage anti-bricking gauntlet (`eval.compare` e-process, blinded qualification) and std-only `frob-cert` offline auditor (`UWSP-04`); live integration of the partner's visual backbone (reported at 1B parameters, HYPOTHESIS; `UWM-02`/`UWM-03`).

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
   - Every `weights.patch` invocation runs an ordered **8-check safety pipeline** before writing a single byte:
     1. Parent checkpoint `WeightId` & `frob.authorization/1` verification (`FROB-REF-503` for a digest mismatch, `FROB-REF-816` for the flags, `UWSP-01`).
     2. `KILL-WSP-BRICK` target-scope check (`FROB-REF-510` for a direct backbone edit while the decision in force on the kill row, `N40-03`, is `fired`).
     3. Stratified `DormancyReceipt` verification for `DormantNeuronInject` (`FROB-REF-507`).
     4. Cosmetic-Twin Trigger Invariance Filter when trigger twins are supplied (`FROB-REF-508`).
     5. Tikhonov Soft Null-Space Projection $P_\lambda$ of the candidate delta.
     6. Dual Symmetry Projection (`ExactGroup`, `EmpiricalProcrustes` with `FROB-REF-509`, or `OutputReynolds`, the Reynolds projection of the outputs), preceded by `UWSP-02`'s admissibility check on the head's channel declarations carried in the patch spec (`FROB-REF-509`, `reason` `chiral-channel` or `undeclared-channel`; the Ackermann benchmark head's inputs are proprioceptive and declared `free`).
     7. Empirical nominal-anchor leakage check (`FROB-REF-505`) on the final delta, after symmetrization: the group average $\frac{1}{|G|}\sum_g \rho_{\text{out}}(g)^{-1} \Delta W P_\lambda \rho_{\text{in}}(g)$ leaks on an anchor $z_j$ unless the bank also holds its mirror $\rho_{\text{in}}(g) z_j$, so the check reads the delta that is written.
     8. Dtype-Aware ULP Underflow Guard (`FROB-REF-504`), followed by canonical `.fwpatch` + patched SafeTensors emission through the crate's SafeTensors writer (`UWSP-01`).

2. **Exact Analytical Physics Compilation (`AnalyticalWeightCompile`):**
   - For `torque-thermal-barrier(T_warn, T_max, tau_max)`: exact 2-ReLU piecewise-linear identity:
     $$\tau_{\text{lim}}(T) = \tau_{\max} \left(1 - \frac{\operatorname{ReLU}(T - T_{\text{warn}}) - \operatorname{ReLU}(T - T_{\max})}{T_{\max} - T_{\text{warn}}}\right)$$
     Compiled into a 2-neuron hidden layer with **exact zero approximation error** (`< 1e-12` across all $T \in \mathbb{R}$)!
   - For `friction-circle(mu, g, n_facets=16)`: compiles the exact Euclidean projection $\Pi_K$ onto the inscribed 16-gon $K = \{a : n_k \cdot a \le h,\ k = 0..15\}$, $n_k = (\cos(k\pi/8), \sin(k\pi/8))$, $h = \mu g \cos(\pi/16)$ (vertices at radius $\mu g$): $\Pi_K(a) = a - \sum_k \lambda_k n_k$ with $\lambda_k = \operatorname{ReLU}\big(\min(s_k,\ (s_k - c\,s_{k+1})/(1 - c^2),\ (s_k - c\,s_{k-1})/(1 - c^2))\big)$, $s_k = n_k \cdot a - h$, $c = \cos(\pi/8)$, indices mod 16. It has 33 linear pieces: the identity on $K$, the projection onto facet $k$ on that facet's strip, and the vertex on its normal cone. With $\min(x, y, z) = x - \operatorname{ReLU}(x - y + \operatorname{ReLU}(y - z))$ it is a ReLU network of three hidden layers of 20 units (16 multiplier units and a pass-through of $(a_x, a_y)$ as $\operatorname{ReLU}(\pm a_x), \operatorname{ReLU}(\pm a_y)$): $60 + 420 + 420 + 42 = 942$ appended parameters, exact up to rounding, so $\sqrt{a_x'^2 + a_y'^2} \le \mu g$ everywhere. A single hidden layer that sums the facet corrections $\operatorname{ReLU}(n_k \cdot a - h)\,n_k$ is not a projection: the corrections of the active facets add (at $a = 3\mu g\, n_0$ it returns $a_x \approx -4.07\,\mu g$), and far out its output grows like $3|a|$.
   - For `stopping-distance(a_max, v_knots, d_knots)`: compiles a certified piecewise-linear upper-envelope braking barrier over $(v, d_{\text{clear}})$ with explicit max approximation error recorded in `.fwpatch` metadata.
   - For `ackermann-steer-rate(L, w, delta_max, rate_max)`: compiles exact steering-angle saturation $[-\delta_{\max}, +\delta_{\max}]$ and per-tick rate clamp $|\delta_t - \delta_{t-1}| \le \dot{\delta}_{\max} \Delta t$ using 4 exact ReLU neurons (`< 1e-12` error!).

3. **M0 Standalone Ackermann Surgery Benchmark (`synthetic`):**
   - Deterministic `f64` Ackermann plant (`L = 0.50 m, w = 0.40 m, delta_max = 35 deg`, matching `KA-266` / `KA-270` `C₂` sagittal symmetry) with 20 nominal dry-asphalt scenarios ($\mu = 0.85$) and 4 physical failure scenarios (wet-patch braking overshoot at $\mu = 0.25$, left-skid split-$\mu$, mirrored right-skid split-$\mu$, and cosmetic-shifted wet patch).
   - Baseline `MlpHead` driving head (DESIGN: 24 → 256 → 224 → 3 with biases, 6,400 + 57,568 + 675 = 64,643 parameters) passes 20/20 nominal episodes (`100%`) and fails 4/4 edge cases (`0%`).
   - Two caps, counted separately (`UWSP-01`'s manifest fields). `edit_dof`, the degrees of freedom of the change to existing parameters, is at most `1%` of `params_total`: 646 of this head. A rank-1 edit of the first layer (256 × 24) has 280 (0.43%), of the second (224 × 256) 480 (0.74%), of the output layer (3 × 224) 227 (0.35%); a rank-2 edit of the first layer has 560. `params_modified`, the elements changed, is reported and not capped: a rank-1 edit of the second layer changes 57,344 elements (89% of the head) with 480 degrees of freedom. `params_appended`, the parameters of residual slots and compiled modules, is at most `max_params_appended` = 2,048 (DESIGN: twice the `friction-circle` module's 942 = 60 + 420 + 420 + 42, rounded up to a power of two, 2 × 942 = 1,884 ≤ 2,048). The `friction-circle` module takes 942 and leaves 2,048 − 942 = 1,106 for the `stopping-distance` module and the residual slots, whose sizes the patch spec declares (a `SafeResidualSlot` of `hidden_dim` $h$ reading a $d$-wide layer with 3 outputs appends $h d + h + 3h = h(d + 4)$; it has no output bias, so its inactive output is exactly `0.0`). The appended count is also reported as a share of the head (2,048 of 64,643 is about 3.2%), never folded into the edit ratio.
   - Applying `AnalyticalWeightCompile` (`friction-circle` + `stopping-distance`) + a $C_2$-symmetrized `SafeResidualSlot` (or a rank-1 `RankKCausalEdit` of one layer) edits **at most 1% of the head in degrees of freedom**, appends at most 2,048, lifts edge-case pass rate from **0/4 → 4/4 (including mirrored right-skid!)**, and keeps nominal dry-asphalt action deviation `< 1e-4` (20/20 nominal preserved)!

## Acceptance criteria

- [ ] All 5 surgical operators compile and execute in pure safe Rust via `weights.patch`, emitting valid `.fwpatch` (`frob.weightpatch/1`) and patched SafeTensors checkpoints with constant-`false` authorization flags.
- [ ] All 4 `AnalyticalWeightCompile` micro-modules match their hand-derived closed forms within declared exact/PWL tolerances (`< 1e-12` for `torque-thermal-barrier` and `ackermann-steer-rate`; for `friction-circle`, equality with the closed-form projection onto the inscribed 16-gon to `1e-12` relative to $\max(1, |a|/\mu g)$, hence output norm $\le \mu g$ everywhere; certified PWL error bound for `stopping-distance`).
- [ ] Cosmetic-Twin Trigger Filter rejects a planted pixel-memorizing trigger (`FROB-REF-508`) while admitting a physically invariant trigger across 4 cosmetic twins and 4 physical-safe twins.
- [ ] `KILL-WSP-BRICK` guard refuses a direct backbone `RankKCausalEdit` with `FROB-REF-510` while admitting `SafeResidualSlot` and `AnalyticalWeightCompile`.
- [ ] `weights.patch` checks leakage (`FROB-REF-505`) on the final, symmetrized delta: a delta that passes after $P_\lambda$ alone and leaks after $C_2$ symmetrization on an anchor bank that is not mirror-closed is refused.
- [ ] The M0 Ackermann synthetic surgery E2E (`scripts/e2e/wsp_ackermann_surgery.sh`) repairs wet-patch braking and both left/right split-$\mu$ skids with `edit_dof` at most 1% of the head's parameters and at most 2,048 appended (`params_modified` reported beside them) with `20/20` nominal preservation (`max_action_dev < 1e-4`) and exact $C_2$ left/right mirror symmetry, and leaves the tier-run receipt that `GATE-WSP-02` is recorded from (convention 18).

## Test plan

### Unit tests
`cargo test -p frob-weights`:
- `analytical_thermal_barrier_exact_across_all_regimes`: tests $T < T_{\text{warn}}$, midpoint $(T_{\text{warn}}+T_{\text{max}})/2$ (exact $0.5 \tau_{\max}$), and $T > T_{\text{max}}$ (exact `0.0`) within `1e-12`.
- `analytical_ackermann_steer_rate_exact_ka266`: verifies $\delta_{\max} = 35^\circ$ ($R_{\min} = 0.714074\text{ m}$) and rate clamp within `1e-12`.
- `analytical_friction_circle_is_exact_projection_onto_16gon`: sweeps 1,000 $(a_x, a_y)$ pairs up to $3\mu g$ and asserts that every output lies in $K$ ($\max_k n_k \cdot a' - h \le 10^{-12}\mu g$, hence $|a'| \le \mu g$), equals the closed-form 33-piece projection to `1e-12`, is the identity on $K$, and that the module appends 942 parameters; the planted single-layer facet sum fails it ($a_x \approx -4.07\,\mu g$ at $a = 3\mu g\,n_0$).
- `analytical_friction_circle_far_field_bounded`: inputs at $|a| = 10^3\mu g$ and $10^6\mu g$ in 64 directions map onto the boundary of $K$ (output norm in $[h, \mu g]$ and equal to the closed form, both to `1e-12` relative to $|a|/\mu g$).
- `analytical_stopping_distance_pwl_bound_holds`: verifies error against $v^2/(2d)$ stays within declared $\epsilon_{\text{pwl}}$ across grid.
- `dormant_neuron_inject_requires_receipt_507_and_preserves_nominal`: fails without receipt (`507`), succeeds with receipt and leaves nominal outputs identical to `0.0`.
- `safe_residual_slot_zero_baseline_and_bf16_immune`: verifies exact `0.0` delta on nominal inputs and full `f32` precision even when base checkpoint is `bf16`.
- `rank_k_causal_edit_and_neuron_steer_clamp_roundtrip`: verifies Tikhonov $P_\lambda$ + $C_2$ symmetry projection + SafeTensors round-trip.
- `leakage_checked_after_symmetrization_505`: a delta that passes the leakage check after $P_\lambda$ alone and leaks after $C_2$ symmetrization on an anchor bank that is not mirror-closed is refused with `FROB-REF-505`; with the mirrored anchors added to the bank the same request passes, and the written delta's leakage on every anchor equals the checked value.
- `edit_counts_split_modified_and_appended`: a `SafeResidualSlot` patch of `hidden_dim` $h$ on a $d$-wide layer reports `params_modified = 0` and `params_appended = h(d + 4)`; an `AnalyticalWeightCompile` `friction-circle` patch reports `params_modified = 0` and `params_appended = 942`; a rank-$k$ `RankKCausalEdit` on an $m \times d$ tensor reports `params_modified = m d`, `edit_dof = k(m + d)` and `params_appended = 0` (rank 1 on the 224 × 256 layer: 57,344 and 480); the edit ratio is `edit_dof / params_total` and never includes appended parameters.
- `cosmetic_twin_filter_refuses_spurious_trigger_508`: planted trigger firing only on 1 texture twin fails with `FROB-REF-508`; physical trigger passes all twins.
- `kill_wsp_brick_guard_refuses_backbone_510_allows_residual_slot`: a synthetic `fired` decision entry on a scratch copy of the kill row refuses a backbone edit (`510`) and admits `SafeResidualSlot` + `AnalyticalWeightCompile`; with no decision entry the backbone edit is admitted.

### End-to-end script and logging
`scripts/e2e/wsp_ackermann_surgery.sh`: generates the deterministic synthetic Ackermann MLP baseline checkpoint, runs the full offline agent workflow:
```bash
frob weights xray "$BASE_CKPT" --fail-trace "$WET_FAIL" --pass-trace "$DRY_PASS" --format agent-brief --key wsp03-xr-1 --json
frob weights dormant "$BASE_CKPT" --strata "$STRATA" --eps 1e-4 --key wsp03-dorm-1 --json
frob weights patch "$BASE_CKPT" --spec "$PATCH_SPEC" --anchor-bank "$ANCHORS" --symmetry c2 --key wsp03-patch-1 --json
frob weights diff "$BASE_CKPT" "$PATCHED_CKPT" --json
```
runs the deterministic Ackermann benchmark before and after patching, verifies `edit_dof / params_total <= 1%` and `params_appended <= 2,048` (each module's appended count logged), `nominal_pass == 20/20`, `edge_pass == 4/4` (including mirrored right-skid), and tests planted `FROB-REF-508` and `FROB-REF-510` negative controls, plus a patch spec that declares a camera-sourced input channel under `--symmetry c2` (`e2e_expect_refusal FROB-REF-509 3`, `reason` `chiral-channel`). A final stage runs `e2e_tier g1_known_answers GATE-WSP-02 --mutations`: the gate's entries in `g1_known_answers` (the symmetry identities of `UWSP-02` and this bead's analytical compilers and benchmark, each an entry naming `GATE-WSP-02` that this bead registers as the gate's recorder) with their controls, emitting the tier-run receipt that `GATE-WSP-02` is recorded from (convention 18; the gate row is `UWM-11`'s). Logs NDJSON per `STD-E2E` to `target/e2e-logs/wsp_ackermann_surgery/<utc>.ndjson`: one `step` line per stage, each `cmd` line with the exact command, exit, `wall_ms` and the BLAKE3 digest of every input file (checkpoints, patch spec, anchor bank, strata), `refusal` lines with code, `observed` and pointer, the benchmark counts (`% params modified`, `params_appended`, `nominal_pass`, `edge_pass`, `max_action_dev`), and the `summary`.

### Known answers and negative controls
Known answers: `torque-thermal-barrier` midpoint = `0.5 * tau_max` exact; `KA-266` minimum turning radius at `35 deg` = `0.714074 m`; `friction-circle` equals the projection onto the inscribed 16-gon (output norm $\le \mu g$ everywhere, 942 appended parameters); `SafeResidualSlot` nominal output delta = `0.0` exact. Negative controls: cosmetic-overfitting trigger (`508`); backbone edit under active `KILL-WSP-BRICK` (`510`); unverified dormant neuron (`507`); unprojected patch breaking nominal dry-asphalt episodes (`505`); symmetrized delta on an anchor bank that is not mirror-closed (`505`). Determinism: D2 across repeated runs, debug/release.

## Considerations

- The edit-size cap counts degrees of freedom (`edit_dof`), not changed elements: element counts misstate low-rank edits (a rank-1 edit of the head's 224 × 256 layer changes 57,344 elements, 89% of the head, with 480 degrees of freedom), and a cap of 0.1% of a ~65,000-parameter head (65) admitted no rank-1 edit of any of its layers, which excluded the bet's own `RankKCausalEdit`. `1%` is DESIGN; `BET-WSP-01` freezes its own value in the pilot row before data.

- Keep the M0 Ackermann benchmark explicitly labelled `synthetic` in all outputs and logs (`EPIC-PROGRAM` Rule 5); live closed-loop visual rollouts belong to the world-model unit (`WP-83`).
- The `KILL-WSP-BRICK` guard reads `N40-03`'s decision in force on the kill row that `UWM-11` registers (both M0, dependencies); until `BET-WSP-01` decides at M3 the row has no decision entry and the guard admits backbone edits.
- The benchmark's thresholds (`edit_dof` at most `1%` of the head, at most 2,048 appended, `20/20` nominal, `4/4` edge cases, `max_action_dev < 1e-4`) are this plan's TARGETs for a synthetic plant; none is derived from the reported external edit ratios above, which stay HYPOTHESIS.
- Every `AnalyticalWeightCompile` micro-module is a self-contained ReLU sub-network whose weights can be inspected and audited by `frob-verify` without trusting any ML training run!

## References

`UWSP-01`, `UWSP-02`, `NWSP-REF`, `VERBS-weights`, `N40-03`, `UWM-11`, `ZOO-ackermann` (`KA-266`, `KA-270`), `STD-E2E`.
