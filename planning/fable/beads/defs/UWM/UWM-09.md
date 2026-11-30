---
key: "UWM-09"
title: "frob-worldmodel latent domain-gap and sim-to-real predictivity gate: equivalence test against real-vs-real reference shifts, task-level transfer on matched pairs, render-to-real ranking predictivity (wm.probe-latent mode domain-gap)"
type: "feature"
priority: 1
milestone: "M6"
labels: ["m6", "worldmodel", "frob-worldmodel", "nexar", "frontier", "sensorium", "test"]
parent: "WP-83"
deps: ["UWM-02", "N38a-08", "N38a-09", "N20a-28", "STD-E2E", "STD-TEST"]
needs: []
related: ["BD-420", "BET-WM-01", "N19b-23", "N19b-24", "N19bp2-01", "UWM-03", "UWM-06", "UWM-08", "UWM-10"]
gates: []
plan_refs: ["§6.3", "§20.7", "§20.9", "§38.5"]
---
## Background

Every closed-loop experiment with the partner's video world model inside FrankenRobotics feeds it rendered pixels: the RGB policy camera (`N20a-28`, rasterized textured meshes with a radiometric model of shot and read noise, glare and lens distortion) is the plan's only pixel source for a policy, and it is a declared exception to the rule that sensors never read the visual mesh (ADR-SENS-06). The backbone was trained on dashcam video. A result on renders says something about the model on real roads only to the extent that what its heads do on renders predicts what they do on real clips. This bead measures that, and its verdict is the gate for every closed-loop claim on rendered pixels (`UWM-10`) and for `BET-WM-01`.

Why the obvious test is the wrong one (DESIGN). A classifier two-sample test (Lopez-Paz & Oquab 2017) or a kernel MMD test (Gretton et al. 2012) asks whether real and rendered latents come from the same distribution. They do not, and at any useful sample size the test rejects: a texture statistic separates renders from video. A rejected null says nothing about whether the gap matters. The useful question is whether the real-to-render shift is small *compared with shifts the model already meets in real data* (city to city, day to night, dry to rain), so the gate is an **equivalence test of effect size against a real-vs-real reference shift**, with the margin frozen in advance. Feature-level shift is still not the decisive quantity, so the gate adds **task-level transfer** on matched pairs (risk-head calibration, time-to-collision, agreement of head outputs) and, decisively, **sim-to-real predictivity** (Kadian et al. 2020): do the rankings of K heads or policies on renders correlate with their rankings on real held-out clips? A gate that passes on features and fails on predictivity fails.

Two details matter for honesty. Pooled features can hide a local difference (a road-texture patch), so shifts are measured on spatial tokens as well as pooled features, and the layer is chosen on validation data. And the gate can only speak for the states real clips cover: closed-loop states visited off any real clip (after a policy error leaves the lane, say) are outside its scope, and every consumer must state that.

Evidence tags: that renders are separable from dashcam video is expected (HYPOTHESIS, and the reason for the equivalence form); the size of the gap for this model is unknown (the HYPOTHESIS this gate tests); the cited methods are published (FACT as citations).

Milestone M6, because its pixel source is `N20a-28` (M6, behind epic `BD-420`, the plan and kill gate `N19b-23`, the census pilot `N19b-24` and the owner's fund/defer/drop decision `N19bp2-01`). It moves earlier only with that decision; until then the fail-closed default holds: no closed-loop claim on rendered pixels.

## Scope

In:
- `frob_worldmodel::domain_gap`: shift effect sizes (classifier effect size, unbiased MMD², probe-transfer drop) on pooled features and spatial tokens; real-vs-real reference shifts over strata; the equivalence ratio with its interval; kinematic matching of real clips to renders; task-level transfer metrics; the predictivity of render rankings for real rankings; the support model that defines the gate's scope; the verdict.
- The handler of `wm.probe-latent` mode `domain-gap` (no new verb row).
- The render sets: frames from `N20a-28`'s camera with the dashcam-matched lens, at the manifest's window, stride and resolution, produced by `sim.run` and exported by `telemetry.query`, then cached through `wm.infer`.
- The pilot row `PILOT-WMGAP-01` and its protocol `docs/pilots/PILOT-WMGAP-01.md` (`N38a-09`), frozen before the first render is scored.
- Fixture latent sets for CI (`fixtures/wm/domain_gap/`), unit tests, and `scripts/e2e/wm_domain_gap.sh`.

Out: the camera itself (`N20a-28`); funding RGB (`N19bp2-01`); the closed loop (`UWM-10`) and the bet (`BET-WM-01`), which read this verdict; the arena as a third domain (`UWM-06`, a later reading); Gaussian-splat re-simulation of recorded drives (an option weighed in `N19b-24`; if ever admitted, this gate runs on it unchanged with its own render set); any photorealistic renderer (NONGOAL-01).

## Technical approach

1. **Data (DESIGN).** $\mathcal R$: real held-out clips (the test side of `UWM-02`'s group split, grouped by drive), each with strata labels from the clip set's metadata (city, day/night, weather) and kinematic labels. $\mathcal S$: renders of the scene set the protocol names (the world-model task family `UWM-03` registers, or any scene that binds the RGB camera), produced at the manifest's `input.num_frames`, `input.fps_num/fps_den`, `input.frame_stride`, `input.width`, `input.height` through `N20a-28`'s camera with its dashcam-matched lens model, with ground truth from the referee. Both sets go through `wm.infer` with the same model and taps; a render set at another window or stride is refused with `FROB-REF-515`, at another resolution with `FROB-REF-512`.

2. **Shift effect sizes, per layer, pooled and spatial.**
   - *Classifier effect size:* held-out accuracy $\text{acc}$ of an L2-regularized logistic classifier separating the two sets (group split, $\alpha$ by validation); effect $e_{\text{c2st}} = 2\,\text{acc} - 1 \in [0, 1]$, 0 when indistinguishable. Reported as an effect size, never as a test.
   - *Unbiased MMD²* with a Gaussian kernel $k(x, y) = \exp(-\lVert x - y\rVert^2 / 2h^2)$, the bandwidth $h$ fixed once by the median heuristic on the reference pairs and reused for every comparison, so all values are on one scale. Known answer (population): for $P = N(0, \sigma^2 I_d)$, $Q = N(\Delta, \sigma^2 I_d)$, $\text{MMD}^2 = 2\,(h^2/(h^2 + 2\sigma^2))^{d/2}\,(1 - \exp(-\lVert\Delta\rVert^2 / 2(h^2 + 2\sigma^2)))$; with $d = 2$, $\sigma = h = 1$, $\Delta = (1, 0)$: $\tfrac23(1 - e^{-1/6}) = 0.1023455167$.
   - *Probe-transfer drop:* for $v$ and $\dot\psi$ (labels on real clips, referee truth on renders), $\delta_{\text{tr}} = R^2_{\mathcal R\text{-probe}}(\text{real held-out}) - R^2_{\mathcal R\text{-probe}}(\text{renders})$, the probe trained on real train groups (`UWM-02`).
   - *Spatial tokens:* the same three measures on token grids (tokens × $d$, reduced to 256 principal directions fitted on real train tokens), MMD² averaged over token positions, so a shift confined to some positions is not averaged away by pooling.
   - *Layer:* the gate's layer $l^\dagger$ is the one at which the real-trained probe's validation $R^2$ is highest (the one consumers use); all layers are reported with simultaneous 95% intervals.

3. **Equivalence against the real-vs-real reference.** For each measure $m$, the reference shift $D_{\text{ref}}(m)$ is the median of $m$ over the reference pairs of real strata (each pair of cities with enough clips, day against night, dry against rain; the list frozen in the protocol), and $D_{\text{sim}}(m)$ is $m$ between real held-out clips and their matched renders (step 4). The ratio $R_m = D_{\text{sim}}(m)/D_{\text{ref}}(m)$ is bootstrapped by groups (B = 2,000, seeded; groups resampled within each set, numerator and denominator on the same resample). The equivalence holds for $m$ when the upper 95% bound of $R_m$ is below $1 + \delta$ (one-sided, the non-inferiority form of two one-sided tests; $\delta$ frozen in the protocol, DESIGN proposal 0.5). The maximum over reference pairs is reported beside the median.
   - *A/A arm (`N38a-08`):* two random halves of one real stratum give $R_m$ near 0, and their upper bound must stay below $1 + \delta$ by a wide margin; otherwise the measure reports shift where none exists and the run stops.
   - *Potency arm (`N38a-08`):* a planted render-like offset of known size added to real latents in a known subspace (once at the reference size, once at three times it) must read about 1 and about 3.

4. **Matched pairs and task-level transfer.** Each real held-out clip has a kinematic descriptor $\phi$ (mean $v$, $\dot\psi$, $\kappa$, $a_x$, and, with a lead vehicle, gap, closing speed and TTC) from labels; each render from the referee. Pairs are nearest neighbours in standardized $\phi$ within a caliper frozen in the protocol, without replacement; unmatched clips are counted and reported (coverage). On the pairs, for every head the manifest declares: normalized output difference $|h(\text{real}) - h(\text{render})|/s_h$; for path heads, the average displacement between the pair's predicted trajectories in the ego frame; for a speed head, its error against each domain's truth; for a collision-risk head, expected calibration error (10 equal-mass bins) and Brier score against TTC events (TTC below 1.5 s inside the horizon: labels on real clips, referee on renders) in each domain; for TTC, the error of the TTC implied by the heads against each domain's truth. Each transfer metric has its real-vs-real reference (the same metric between kinematically matched real clips of different strata) and the same equivalence form as step 3.

5. **Sim-to-real predictivity (the decisive test).** A set of $K \ge 8$ heads, frozen in the protocol, spanning a range of quality: the released heads whose outputs can be scored, ridge heads trained on real train groups at several layers and $\alpha$, heads trained on 10%, 30% and 100% of the train groups, and deliberately degraded heads (an early layer, input noise). For each head and each open-loop metric the protocol names (trajectory displacement error at 2 s against the true future; risk AUROC on TTC events; speed RMSE), the metric on renders (against referee truth) and on real held-out clips (against labels). The sim-vs-real correlation coefficient of Kadian et al. (Pearson over heads, SRCC) and Spearman's $\rho$ over heads, with group-bootstrap intervals that resample clips within each domain. Predictivity holds for a metric when the lower 95% bound of $\rho$ is at least $\rho_{\min}$ (frozen; DESIGN proposal 0.6). The median of $m_{\text{render}} - m_{\text{real}}$ (renders easier or harder) is reported as sim optimism. Worked known answer: $K = 8$ with one adjacent swap gives $\rho = 1 - 6\cdot 2/(8 \cdot 63) = 0.976190\ldots$.

6. **The gate's scope: the support model.** `support.json` holds the standardized $\phi$ of the real held-out clips and their pooled latents at $l^\dagger$. A state is in support when its $\phi$ has a 5-nearest-neighbour distance below the 95th percentile of real-to-real 5-NN distances and its latent's Mahalanobis distance is below the 99th percentile of real held-out values. Consumers (`UWM-10`, `BET-WM-01`) load it, report the off-support share of the states their closed loops visit, and make claims only for in-support states; their outputs carry `gate_scope = "in-support-only"`. States visited off any real clip are outside the gate.

7. **Verdict and record.** The pilot row `PILOT-WMGAP-01` (`crates/frob-conformance/registry/pilots.toml`, schema `frob.gauntlet.pilot/1`; DESIGN identifier in `N38a-09`'s grammar): `mechanism` "rendered-pixel evaluation of world-model heads as a predictor of their real-clip behaviour", `tier = "F"`, `bead = "UWM-09"`, `work_package = "WP-83"`, `gated_beads = ["UWM-10"]`, `falsifier` "the upper 95% bound of R for the probe-transfer drop at the gate's layer is at least 1 + δ, or the lower 95% bound of ρ on the frozen predictivity metric is below ρ_min", `ceiling` "none on speed; ρ ≤ 1 bounds how much of the real ranking the render ranking can explain", `fallback.ships` "open-loop results on real clips only, in the partner audit bundle (`wm.export-audit`, tier S); no closed-loop claim on renders", `fallback.kill_gate = "to-register"`. The protocol freezes the strata pairs, $\delta$, $\rho_{\min}$, the caliper, the $K$ heads, the metrics, the seeds and B before the first render is scored. `BET-WM-01` reads the record and does not wait on its verdict (convention 10).
   - **The gate receipt.** Each measurement writes one receipt (schema `frob.wm.domain-gap.receipt/1`; the pilot result's receipt, committed under `receipts/pilots/`) naming the key it holds for: `model_weight_id`, the layer $l^\dagger$, the camera identity of `N20a-28`'s camera (its lens and radiometric parameters' digest) and the scene family; beside them the protocol digest, the value and interval of every measure, the verdict (`pass` when both the equivalence of the probe-transfer drop and the predictivity hold, else `fail`) and the digest of `support.json`. A consumer (`UWM-10`, `BET-WM-01`) counts a receipt as passing only for that same key and verdict `pass`; a receipt for another model weight id, layer, camera identity or scene family, or under a protocol whose file no longer hashes to its registered digest, counts as none.

8. **Verb surface.** Renders: `frob sim run <scene> --tier batch-cpu --seconds <T> --seed <s> --key <key> --json` with the RGB camera bound, then `frob telemetry query <run> --stream sensing --json` to export frames, then `frob wm infer` per clip. The gate: `frob wm probe-latent <model> --mode domain-gap --real <real-cache-index> --render <render-cache-index> --targets <targets.toml> --strata <strata.toml> --heads <heads.toml> --protocol <file> --key <key> --json`. Options of `wm.probe-latent` mode `domain-gap` that this handler takes (the form its row in `VERBS-wm` carries): `--mode domain-gap`, `--real`, `--render`, `--strata`, `--heads`, `--protocol`. Refusals, on the row's list: `FROB-REF-512` (a release fact absent; a render set at another resolution; a head in `--heads` not declared), `FROB-REF-513`, `FROB-REF-515` (another window or stride). Every output derived from real private clips carries their mark; only scalar summaries leave, through `wm.export-audit`.

## Acceptance criteria

- [ ] The unbiased MMD² reproduces the Gaussian-shift known answer $0.1023455$ within ±0.005 at $N = 20{,}000$ per set (seed 1), and is centred on 0 for two samples of one distribution; the classifier effect size is about 0 for one distribution and 1 for separable sets.
- [ ] The equivalence ratio reads about 1 and passes at $\delta = 0.5$ on the potency arm planted at the reference size, and fails when planted at three times it; the A/A arm stays far below $1 + \delta$.
- [ ] A shift confined to one token position is visible in the spatial-token measures and not in the pooled ones; the layer is chosen on validation, and all layers are printed with simultaneous intervals.
- [ ] Matching respects the caliper and draws without replacement, and coverage is reported; ECE, Brier and Spearman reproduce their known answers ($\rho = 0.976190$ for one adjacent swap of eight).
- [ ] On fixture latent sets whose render ranking inverts the real ranking, predictivity fails; on sets whose rankings agree, it passes.
- [ ] `support.json` classifies its in-support and out-of-support known points correctly, and the verdict output carries `gate_scope = "in-support-only"`.
- [ ] Each measurement writes one `frob.wm.domain-gap.receipt/1` receipt naming its model weight id, layer, camera identity and scene family; a receipt read for any other value of those four, or under a voided protocol, counts as none.
- [ ] A render set at another window or stride is refused with `FROB-REF-515`, at another resolution with `FROB-REF-512`.
- [ ] `PILOT-WMGAP-01` is registered with its protocol digest before the first render is scored; the script exits zero whatever verdict the record carries.
- [ ] Every output derived from private real clips carries their mark; the exported bundle holds only scalar summaries.
- [ ] `scripts/e2e/wm_domain_gap.sh` runs its fixture lane on every build and its render lane once RGB is funded, logging NDJSON with each step's inputs by digest and its outcome; a skipped render lane is logged as a skip, never as a pass.

## Test plan

### Unit tests
`cargo test -p frob-worldmodel`:
- `mmd_unbiased_gaussian_shift_known_answer`: $N = 20{,}000$, seed 1, within ±0.005 of $\tfrac23(1 - e^{-1/6})$; two samples of $N(0, I)$ give a value whose 95% interval contains 0.
- `c2st_effect_size_known_answers`: one distribution gives $e_{\text{c2st}}$ within its binomial interval of 0; two sets 10 standard deviations apart give 1.0.
- `probe_transfer_drop_known_answer`: a probe exact on real latents and a render set whose latents are the real ones plus independent noise of known variance gives the analytic $R^2$ drop within `1e-3`.
- `spatial_token_shift_detects_local_patch`: a render set differing from real only at one of 64 token positions: token MMD² ≥ 10 × pooled MMD².
- `reference_shift_median_over_strata`: three reference pairs with known effects give their median; the maximum is reported.
- `equivalence_ratio_aa_and_potency_arms`: A/A upper bound below 0.2; planted 1× reads within [0.8, 1.2] and passes at $\delta = 0.5$; planted 3× fails.
- `matched_pairs_caliper_without_replacement`: no real clip and no render used twice; a clip with no render inside the caliper is unmatched and counted.
- `risk_calibration_ece_brier_known_answer`: a perfectly calibrated fixture gives ECE 0 and the analytic Brier score; a fixture predicting 0.9 for events of frequency 0.5 gives ECE 0.4.
- `srcc_and_spearman_known_answers`: identical rankings give 1, reversed −1, one adjacent swap of eight 0.976190 (within `1e-6`).
- `predictivity_inverted_ranking_fails`: fixture heads ranked in reverse on renders fail at $\rho_{\min} = 0.6$; agreeing rankings pass.
- `predictivity_bootstrap_interval_deterministic`: the same seed gives the same interval twice.
- `support_model_in_and_out_known_answers`: a real clip's own $\phi$ is in support; a state 5 standard deviations outside every real clip is out.
- `gate_receipt_key_and_stale_rule`: a `pass` receipt counts as passing for its own (model weight id, layer, camera identity, scene family) and as none when any one of the four differs or the protocol file no longer hashes to its registered digest.
- `gate_layer_chosen_on_validation`: a planted profile whose test-best layer differs from its validation-best uses the validation-best.
- `domain_gap_refuses_window_515_and_resolution_512`: renders at stride $2s$ give `515`; at another width give `512`.
- `domain_gap_outputs_carry_private_mark`: outputs built from a `private:fixture` real set carry `private:fixture`.

### End-to-end script and logging
`scripts/e2e/wm_domain_gap.sh` (header `# e2e: bead=UWM-09 milestone=M6 labels=worldmodel,nexar,sensorium,frontier seed=11 needs=cpu plants=inverted-ranking,triple-shift,stride-mismatch`; sources `scripts/e2e/lib.sh` of `STD-E2E`). Two lanes. The *fixture lane* runs on every build on the latent sets of `fixtures/wm/domain_gap/` (synthetic "real-like" and "render-like" sets with known shifts and rankings). The *render lane* needs the RGB camera, so it is built with `--features frontier-rgb` and, until the RGB epic is funded, each of its steps is logged with `e2e_skip` naming `N19bp2-01`'s outcome (a skip is not a pass: this bead's acceptance needs the render lane).
```bash
frob sim run "$SCENE" --tier batch-cpu --seconds 4 --seed 11 --key wm09-ren-1 --json
frob telemetry query "$RUN_ID" --stream sensing --json
frob wm infer "$MODEL_ID" --clip "$RENDER_CLIP" --seed 11 --key wm09-inf-1 --json
frob wm probe-latent "$MODEL_ID" --mode domain-gap --real "$REAL_INDEX" --render "$RENDER_INDEX" --targets "$TARGETS" --strata "$STRATA" --heads "$HEADS" --protocol "$PROTOCOL" --key wm09-gap-1 --json
frob wm export-audit "$MODEL_ID" --audit "$AUDIT_JSON" --probe "$GAP_REPORT" --out "$BUNDLE_DIR" --redact-private --key wm09-exp-1 --json
```
Steps (`e2e_step`), each logging its inputs by BLAKE3 digest (manifest, protocol, scene, render frames, cache indexes, `support.json`) and its outcome: `pilot` (render lane: `PILOT-WMGAP-01` registered and its protocol hashing to the registered digest, else the step could not run and the script exits non-zero before any render is scored); `render`, `export-frames`, `infer-real`, `infer-render` (render lane); `shift` (per measure and layer $D_{\text{sim}}$, $D_{\text{ref}}$ and the upper bound of $R_m$ with `e2e_metric … --observe` against $1 + \delta$); `arms` (A/A and potency with `e2e_assert_num`: sanity assertions); `transfer` (coverage, per-head agreement, ECE, Brier, TTC error, `--observe`); `predictivity` (SRCC and $\rho$ with intervals, `--observe` against $\rho_{\min}$); `support` (writes `support.json`, logs its digest); `controls`: an inverted-ranking render set reads predictivity failed (plant `inverted-ranking`), a 3× planted shift reads equivalence failed (plant `triple-shift`), a render set at twice the stride is refused (`e2e_expect_refusal FROB-REF-515`, plant `stride-mismatch`); `export` (only scalar summaries in the bundle). The script exits zero whatever verdict the record carries (convention 15). Logs NDJSON per `STD-E2E` to `target/e2e-logs/wm_domain_gap/<utc>.ndjson`.

### Known answers and negative controls
Known answers: Gaussian-shift MMD² $0.1023455$; Spearman $0.976190$ for one adjacent swap of eight; ECE 0.4 on the miscalibrated fixture; the A/A and potency arms at 0, 1 and 3. Negative controls (planted inputs and planted sets): inverted ranking; triple shift; a shift hidden in one token position; stride mismatch (`515`); resolution mismatch (`512`). A planted defect in the code itself, if one is registered (for example a bandwidth refitted per comparison, which puts the ratio's numerator and denominator on different scales), goes in `crates/frob-conformance/registry/controls.toml` with the number the registry's seeding tool allocates (`N38b-05`) and is built under its own `nc-<nnnn>` feature, one control per build. Determinism: D0 for every statistic given the cached latents (seeded bootstrap and classifier), the physics' class for render bytes (`N20a-28`), D2 for worker inference.

## Considerations

- Two-sample tests are reported as effect sizes only; a rejected null of "same distribution" is expected and decides nothing.
- The margin $\delta$ and the threshold $\rho_{\min}$ are frozen before the first render is scored, from the real-vs-real reference and the protocol; they are never tuned to the result.
- Predictivity is about rankings, not absolute values: renders can be uniformly easier (sim optimism) and still rank heads correctly, which is what a closed-loop comparison of heads needs. The sim-optimism number is reported so nobody reads absolute render scores as real ones.
- Matching is kinematic, not pixel-level: there is no photorealistic renderer (NONGOAL-01) and observations never come from a hero renderer (ADR-SENS-01), so a "same scene" pair does not exist; the matched pairs compare like situations, which is what transfer of head behaviour needs.
- The gate covers only states real clips cover. Closed-loop states off every real clip are outside it; each consumer reports its off-support share and states the limit.
- `UWM-02`'s synthetic-only targets ($\mu$, mass, TTC) say nothing about real roads unless this gate passes, and even then only in support.
- The gate moves earlier only with the owner's RGB decision (`N19bp2-01`); if the owner drops RGB, this bead and `UWM-10` go with it, and a different pixel source (a splat re-simulation, weighed in `N19b-24`) would be gated by this same procedure on its own render set.
- The arena (`UWM-06`) is a third domain: when its telemetry exists, the same predictivity test between renders and arena runs is a second reading of this gate, not a new gate.

## References

Kadian A. et al. (2020), "Sim2Real predictivity: does evaluation in simulation predict real-world performance?", IEEE Robotics and Automation Letters 5(4): 6670–6677; Lopez-Paz D. & Oquab M. (2017), "Revisiting classifier two-sample tests", ICLR 2017; Gretton A. et al. (2012), "A kernel two-sample test", JMLR 13: 723–773; Schuirmann D. J. (1987), two one-sided tests for equivalence, J. Pharmacokinetics and Biopharmaceutics 15: 657–680. `UWM-02`, `UWM-03`, `UWM-06`, `UWM-08`, `UWM-10`, `BET-WM-01`, `N20a-28`, `BD-420`, `N19b-23`, `N19b-24`, `N19bp2-01`, `N38a-08`, `N38a-09`, `N38b-05`, ADR-SENS-01, ADR-SENS-06, NONGOAL-01, `STD-E2E`, `STD-TEST`.
