---
key: "UWM-10"
title: "frob-worldmodel visual closed loop: wm.rollout on RGB policy-camera pixels, the world-model head as a bounded residual on the baseline controller behind the shield, gated by the latent domain-gap gate"
type: "feature"
priority: 1
milestone: "M6"
labels: ["m6", "worldmodel", "frob-worldmodel", "nexar", "reflex", "sensorium", "frontier"]
parent: "WP-83"
deps: ["BD-116", "BD-338", "N14b-07", "N20a-28", "N22a-16", "N22b-25", "N38a-08", "N38a-09", "UWM-03", "UWM-06", "UWM-09", "UWM-11", "STD-E2E", "STD-TEST"]
needs: []
related: ["BD-330", "BD-398", "BD-420", "BD-421", "BET-WM-01", "N19b-23", "N19b-24", "N19bp2-01", "N22c-52", "N38a-33", "NAB-21", "NWM-REF", "UWM-04", "UWM-07", "UWM-12", "VERBS-wm"]
gates: ["GATE-WM-02"]
plan_refs: ["§20", "§20.7", "§19.5.3", "§22.1", "§22.2", "§22.7", "§22.12", "§34.3 (L-10)", "KA-266"]
---
## Background

Closed-loop control is where a world-model head earns its place or loses it: every steering, throttle, brake or joint command changes the next camera frame, which changes the next latent $z_{t+1}$, and compounding error, oscillation, latency-induced overshoot and horizon drift appear only in that loop. This bead is the visual closed loop, split from `UWM-03`. `UWM-03` (M1) keeps everything that runs without a pixel source: `WorldModelController`, the manifest-sized frame ring buffer, save/load replay identity, `ControllerId`, the `L-10` inversion row, the causal-policy receipt (`BD-119`), the 12-scenario task list and `wm.dream-vs-referee` open loop on real clips, all on fixture frames. This bead adds the pixel source, the bounded authority, the shield and the gate that make a closed-loop result mean something about the model.

**Pixels.** Three plan rules bind them. ADR-SENS-01: observations never come from a renderer or a viewer. NONGOAL-01: no photorealistic renderer. ADR-SENS-06: sensors read the collision field and never the visual mesh, with the RGB policy camera `N20a-28` as the one declared exception. The only pixel source this bead builds on is therefore `N20a-28`, an M6 Frontier sensor behind epic `BD-420`, its plan and kill gate `N19b-23`, its pilot `N19b-24` (the census of tasks needing pixels) and the owner's decision `N19bp2-01`. Its dependency floor is about M4 (`N19a-23` M3, `N22c-29` M4, `BD-227` M3, `N19b-38` M4; `BD-398` M5 for splats), so this bead moves earlier only with an earlier `fund` decision in `N19bp2-01`. Until the epic's rasterizer exists, `N20a-28` produces a declared flat field; a flat-field camera serves plumbing only and is never scored.

**Bounded authority (DESIGN).** ADR-REFLEX-01: every design gets an inspectable, hand-specified baseline, and a learned residual may be added but never replaces it silently. A world-model head driving the actuators alone would make a failure unassignable among the body, the baseline and the head. Here the head is the residual $\Delta$ of `N22a-16`'s wrapper $u = \text{limit}(u_{\text{base}} + \Delta)$ with $|\Delta_j| \le \rho_j R_j$, on the steered baseline `N14b-07` (Ackermann) and the legged baseline `BD-116`, and the command then passes the runtime shield `BD-338` with its assumption monitors `N22b-25`. Rejected: the head as the whole controller (the inspectable part becomes decoration, and no saturation statistic can say when the baseline stopped being the controller).

**Domain gap.** A backbone trained on dashcam video may see rendered frames as out of distribution, and a closed-loop result on renders then says little about the model. Every closed-loop claim of this bead is gated on `UWM-09`'s latent domain-gap and sim-to-real predictivity gate, run by this bead on `N20a-28` frames as a new render source (`UWM-09`'s first source is `UWM-12`'s offline render sets, whose verdict does not transfer to these frames), and states that closed-loop states off any real clip lie outside what that gate validated.

Release facts the loop reads (window length, frame rate, stride, input resolution, head shapes, training lineage) are HYPOTHESIS until the `wm.load` manifest states them; the loop reads them from the manifest through `UWM-03`'s ring buffer and refuses with `FROB-REF-512` when one is absent. Tier: Frontier.

## Scope

In:
- The `wm.rollout` handler (row in `VERBS-wm`; this bead owns its handler): the closed loop on the referee with `N20a-28` camera packets delivered through the observation service into `UWM-03`'s ring buffer (new frame-source kind `rendered`, bound to the camera's sensor identity), the backbone (Track A worker or Track B), the head as a bounded residual through `N22a-16`, the shield `BD-338` with the monitors `N22b-25`, the actuator limiter and the referee step.
- Three arms on paired worlds: `baseline` (the baseline alone, same shield, same limiter, same camera), `residual` (baseline plus the head's residual) and `oracle-baseline` (the baseline given the scenario's hidden parameters as declared parameters: its information ceiling); the share of the gap the residual closes, with paired bounds.
- Saturation statistics per channel and per episode, as `N22a-16` defines them, on every rollout.
- The friction rule: any friction clamp uses the alias set's $\mu_{\min}$ or a slip-estimated $\mu$, never the scene card's nominal $\mu$.
- The domain-gap gate on this bead's frames: `UWM-09`'s procedure and verb run on `N20a-28` frames as a new render source, under `PILOT-WMGAP-01`'s registered protocol, and a pass is required for every closed-loop claim. Every rollout cites that receipt or carries `no-claim`; the off-support share of every rollout.
- The flat-field rule: a rollout on a camera whose identity carries a declared flat field is never scored.
- As the recorder of `GATE-WM-02`'s one part (M6, row registered by `UWM-11`): the script's `gate-wm-02` stage (Technical approach step 10), whose tier-run receipt the part is recorded from; `BET-WM-01` reads the recorded part.
- The eight static scenarios of `UWM-03`'s task list `wm-driving-12` in closed loop; the four moving-actor scenarios reported unrunnable before `BD-421`.
- Arena twin rollouts: `wm.rollout` on `UWM-06`'s arena twin scene, with the predicted metrics frozen through `ground.predict` before the trial's sealed data is read.
- The closed-loop tests moved from `UWM-03` (Ackermann and legged scenarios, baseline and `.fwpatch`-edited heads, the closed-loop braking margin, 200-tick replay with the camera in the loop), the unit tests below and `scripts/e2e/wm_closed_loop_rollout.sh` (its ownership moves here from `UWM-03`).

Out: the camera itself (`N20a-28`); the rasterizer and textured or splat scene assets (work packages that `BD-420` writes after a `fund` decision); Gaussian-splat re-simulation (Moonshot; `BD-398` and a slot under `NAB-21`); moving actors (`BD-421`, `N38a-33`); the gate's procedure (`UWM-09`); the residual rung's kill gate (`BD-330`); training the head (the learning subsystem; `BET-WM-01`'s arms); the controller, ring buffer and causal receipt (`UWM-03`); the fork-pair x-ray (`UWM-04`).

## Technical approach

1. **The loop, per control tick on the referee.**
   - `N20a-28` produces an RGB packet on its own clock (`BD-078` lattice), delivered through the observation service like any sensor, so the causal-policy test of `BD-119` covers it and the camera's keyed noise streams are part of the saved state. Its identity, which includes the visual assets' digests (`N20a-28` guard rail (a)), is part of the `ControllerId` as the `rendered` frame source.
   - A camera whose identity carries a declared flat field (`N20a-28` marks it, with the `synthetic` label) serves plumbing only. Such a rollout carries `claim: no-claim (flat-field-camera)` and is never scored: the share of the gap, the domain-gap gate run, the `gate-wm-02` stage and `BET-WM-01`'s arms refuse it as input, and it counts as no rollout. Live rollouts need the rasterized image of the epic's rasterizer (a `BD-420` work package written after `fund`).
   - On each vision tick the backbone infers the window and the head returns a raw vector $a$; the wrapper computes $\Delta_j = \rho_j R_j \,\text{clip}(a_j, -1, 1)$ (a non-finite $a_j$ is mapped to zero and counted `residual-invalid`) and $u_j = \text{select}(\Delta_j = 0, u_{\text{base},j}, u_{\text{base},j} + \Delta_j)$, then `limit`. $\rho$ comes from the controller record, default 0.3 per channel (`N22c-52` owns the number).
   - $u$ passes `BD-338`'s shield (an `ActionFilter`); a failed row, a failed optimality check or an `N22b-25` alarm hands over to the backup controller. Each tick's layer (`baseline+residual`, `shield-filtered`, `fallback:<reason>`, `backup`) is recorded.
   - Inputs of `frob.wm.rollout.in/1`: the model (positional), `--head`, `--design`, `--task`, `--arm baseline|residual|oracle-baseline`, `--ticks`, `--seed`, `--key`; the frame source is always the design's registered RGB policy camera, and the schema has no field for any other source.

2. **Arms and the share of the gap.**
   - Paired by world address and seed, at least 10 seeds, on the same shield, limiter and camera. $J$ is the task's requirement robustness from `wm-driving-12`'s task files.
   - Share $s = \bar d / \bar g$, with $d_i = J_{\text{res},i} - J_{\text{base},i}$ and $g_i = J_{\text{oracle},i} - J_{\text{base},i}$ for each (world, seed) pair $i$. Its interval is Fieller's for a ratio of paired means: the set of $s$ with $(\bar d - s \bar g)^2 \le t^2 (S_{dd} - 2 s S_{dg} + s^2 S_{gg})/n$, where $t$ is the two-sided 95% Student quantile on $n - 1$ degrees of freedom and $S$ are the sample (co)variances over pairs. The set is a bounded interval exactly when $\bar g^2 > t^2 S_{gg}/n$, that is, when the gap is established; otherwise the result is `no-gap` and no share is printed. Separate bounds on numerator and denominator are never combined into a ratio interval.
   - A share above 1 (the residual beats the oracle baseline) or below 0 (the residual is worse than the baseline alone) is printed as measured, labelled `beyond-oracle` or `below-baseline`, and never clipped.
   - The heads themselves are inputs (`--head` names a weight id); which encoder they sit on and how they were trained is `BET-WM-01`'s business.

3. **Saturation statistics.** Per channel an exact integer counter of ticks with $|a_j| \ge 1$; an episode whose pinned fraction on any channel exceeds $\varphi_{\text{sat}}$ (default 0.10, `N22c-52`) carries `residual-saturated` with the channel and the fraction, and its result states that the baseline is not the controller. `residual_use` (mean $|\Delta_j| / (\rho_j R_j)$) is reported per channel, scenario and arm.

4. **Friction rule.** Every friction clamp in the loop (the shield's friction rows, a `UWSP-03` `AnalyticalWeightCompile` friction-circle sub-head, any clamp inside the residual path) carries its $\mu$ and its source in the controller record, and the source is one of two values: `alias-mu-min` (the lower end of the scenario's alias set, from its `N20a-37` witness or the task's declared $\mu$ range) or `slip-estimate` (the friction estimate that `N22b-25`'s friction monitor reads from delivered slip). Nominal $\mu$ cannot be expressed. Black ice under a dry-looking road is exactly the case in which a nominal-$\mu$ clamp lets the head over-brake into a slide.

5. **The domain-gap gate (`UWM-09`).**
   - The gate run on this source. The camera's frames from the `baseline` arm's rollouts on the protocol's scenes are exported, cached through `wm.infer`, and measured with `frob wm probe-latent <model> --mode domain-gap --real <real-cache-index> --render <camera-cache-index> --targets <targets.toml> --strata <strata.toml> --heads <heads.toml> --protocol <file> --key <key> --json` under `PILOT-WMGAP-01`'s registered protocol. The source identity is route `n20a-28`, FrankenThreeD revision `none` (or the revision, if it is the rasterizer behind the camera), the camera identity as camera spec and its radiometric model as degradation chain. A pass is required.
   - Every rollout output records the `UWM-09` gate receipt for its model weight id, a layer set containing its head's layers, the `n20a-28` source identity and its scene family. With no passing receipt the output carries `claim: no-claim (domain-gap-gate)` and cannot be cited by `BET-WM-01`, a pilot record or a partner export; a receipt for another model weight id, or for another source (any of `UWM-12`'s render sets), counts as none.
   - The off-support share: the fraction of vision ticks whose state is out of support under the gate's support model (`support.json`, its digest read from the receipt: the kinematic 5-nearest-neighbour distance and the latent Mahalanobis distance at the receipt's layers against their frozen percentiles, `UWM-09` step 6); outputs carry `gate_scope = "in-support-only"`. The gate validates renders that resemble real clips; the closed loop can drive into states no real clip visits, and this number says how often it did.

6. **Scenarios.** The eight static scenarios of `wm-driving-12` run in closed loop. The four moving-actor scenarios (AEB pedestrian cut-in, occluded oncoming left turn, lead-car phantom brake, highway merge cut-in) wait for `BD-421` and are reported `unrunnable: needs BD-421`, never run with stand-in actors.

7. **Arena twin rollouts (`UWM-06`).** `wm.rollout` runs on `UWM-06`'s arena twin scene with the miniature Ackermann car; the cell's controller identity is this rollout's `ControllerId`. Assumption (stated, not verified): the partner runs this same controller, the `ControllerId` with its head and baseline weights, on its own cars for the trial; a trial under any other controller belongs to a different cell (ADR-GROUND-02) and is never scored against this prediction; the predicted metrics enter `ground.predict` (`BD-392`, kind `mutate`, with its key) before the trial's sealed data is read (`N30a-31`, INV-GROUND-03), so a sealed read without a frozen prediction is refused with `FROB-REF-883` (`BD-387`). The trials themselves are run by the partner on its own cars: `frob-ground` is file-in, file-out and never actuates (ADR-GROUND-01). On the synthetic rehearsal path the reality line reads `synthetic` (INV-GROUND-06).

8. **Pixel sources.** The decision lives in `N19b-23`, `N19b-24` and `N19bp2-01` (one decision record, convention 4); this bead records only what each source means for it. The owner's options, as `UWM-12` states them, are listed under Considerations.
   - *Policy camera:* the RGB policy camera `N20a-28` with the radiometric model and a dashcam-matched lens (distortion coefficients and field of view fitted to the partner's dashcam, resolution from the manifest). The only option this bead builds on.
   - *Splats:* Gaussian-splat re-simulation of recorded drives: Moonshot, needs `BD-398` (M5) and a Moonshot slot under `NAB-21`'s cap of four. Dashcam-only data lacks the LiDAR and multi-camera rigs that the published closed-loop splat simulators rely on (NeuRAD, OmniRe, HUGSIM); novel views degrade beyond about 1–2 m of lateral offset or a few degrees of yaw (both as reported in published work, not checked by us: HYPOTHESIS); actors do not react; there is no collision geometry and no $\mu$; lighting is baked. If ever used it is called small-perturbation evaluation and reports the envelope-exit rate (the fraction of rollouts whose pose leaves the recorded drive's declared lateral and yaw envelope), because the failures of interest are exactly the trajectories that leave it. Not built here.
   - *Fail-closed default:* no closed loop before the RGB decision. Until `N20a-28` exists this bead is blocked, and the open-loop work of `UWM-02` and `UWM-03` is the world-model evidence.

9. **Determinism.** D2 on the referee. `save` → `load` mid-episode restores the ring buffer, the camera's keyed noise counters and the wrapper's counters, and reproduces the command stream bit for bit.

10. **Gate stage (`GATE-WM-02`, M6 part; row registered by `UWM-11`).**
   - The stage `gate-wm-02` (selected with `--stage gate-wm-02`) runs `e2e_tier g1_known_answers GATE-WM-02 --mutations` over the part's entries: the verdict computation of `BET-WM-01`'s registered clauses A to D on the arms' closed-loop rollouts, with the heads its pre-registration row names, each rollout through `wm.rollout`.
   - Its controls are this bead's four plants (nominal-$\mu$ clamp, residual after the limiter, unsaved camera-stream counter, stale gate receipt). This bead registers them in `crates/frob-conformance/registry/controls.toml` before the part runs (`gate = ["GATE-WM-02"]`, `due = "M6"`); each is built alone with `--features gauntlet-mutations,frob-worldmodel/nc-<nnnn>` (convention 17), and the stage asserts each caught.
   - At this bead's own close the stage runs on the synthetic fixture heads, which checks the machinery and the controls. The part's receipt is the stage's run on `BET-WM-01`'s trained arms: `BET-WM-01`'s script invokes this script's stage (convention 11), and the part is recorded from that tier-run receipt with `record_gate`, by a session that did not implement the arms or the loop (conventions 9 and 18).

## Acceptance criteria

- [ ] `wm.rollout` runs the closed loop end-to-end on `N20a-28` camera packets for an Ackermann scenario (baseline `N14b-07`) and a legged archetype scenario (baseline `BD-116`), in the `baseline`, `residual` and `oracle-baseline` arms, with both baseline and `.fwpatch`-edited heads (moved from `UWM-03`).
- [ ] Bounded authority holds on every tick: $|\Delta_j| \le \rho_j R_j$, a non-finite head output gives $\Delta_j = 0$ and one `residual-invalid` event, and a residual of exactly zero reproduces the `baseline` arm's state digests and command values bit for bit in D2 with the camera in the loop (PO-REFLEX-02 through `N22a-16`).
- [ ] Every rollout reports the per-channel pinned fraction, `residual_use` and `residual-saturated` episodes; the share of the gap is reported with its Fieller interval over at least 10 seeds, or `no-gap`, and a share outside [0, 1] is printed as measured with its label; the seeds, $\varphi_{\text{sat}}$, $\rho$ and the reporting thresholds are frozen in a pilot record in `crates/frob-conformance/registry/pilots.toml` (`N38a-09`, `frob.gauntlet.pilot/1`) before the first live run.
- [ ] The shield `BD-338` and the monitors `N22b-25` are in the path on every tick (layer tags recorded); every friction clamp's $\mu$ source is `alias-mu-min` or `slip-estimate`; the planted nominal-$\mu$ clamp is caught.
- [ ] This bead's run of `UWM-09`'s gate on `N20a-28` frames writes a receipt for the `n20a-28` source; a rollout with no passing receipt for its model, layers, source and scene family carries `no-claim (domain-gap-gate)`, a stale receipt or a render-set receipt counts as none, and the off-support share is reported for every rollout.
- [ ] A rollout on a flat-field camera carries `no-claim (flat-field-camera)` and is refused by every scorer.
- [ ] The `gate-wm-02` stage runs `e2e_tier g1_known_answers GATE-WM-02 --mutations` on the fixture heads with its four controls caught, and leaves the tier-run receipt that `record_gate` cites for `GATE-WM-02`'s M6 part when run on `BET-WM-01`'s arms.
- [ ] `save` → `load` at tick 80 reproduces bit-identical commands over 200 closed-loop ticks with the camera's noise state included; a planted unsaved camera-stream counter is caught (moved from `UWM-03` and extended to the camera).
- [ ] On the synthetic head with a planted under-braking defect, its `UWSP-03` `.fwpatch` increases the closed-loop braking margin on `wet-brake` without any shield or limiter violation (a constructed known answer); on a live head the margin change is measured and logged with `e2e_metric … --observe` (moved from `UWM-03`).
- [ ] The four moving-actor scenarios are reported unrunnable before `BD-421` and never run with stand-in actors.
- [ ] On `UWM-06`'s arena twin a `residual` rollout's predicted metrics are frozen through `ground.predict` before the trial's sealed data is read; on the rehearsal path the reality line reads `synthetic`.
- [ ] `scripts/e2e/wm_closed_loop_rollout.sh` passes end-to-end and logs `STD-E2E` NDJSON.

## Test plan

### Unit tests
`cargo test -p frob-worldmodel --test rollout`:
- `rollout_zero_residual_reproduces_baseline_with_camera_in_loop`: an untrained (zero-output) head and a constant-zero stub both give the `baseline` arm's state digests and command values bit for bit over 200 ticks (D2).
- `rollout_residual_authority_bound_every_tick`: $\rho = 0.3$, steering half-range $R = 0.6$ rad gives $|\Delta| \le 0.18$ rad; head output $a = 7.0$ gives $\Delta = 0.18$ exactly; $a = $ NaN gives $\Delta = 0$ and one `residual-invalid`.
- `rollout_saturation_flag_known_answer`: the brake channel pinned on 30 of 100 ticks with $\varphi_{\text{sat}} = 0.10$ gives `residual-saturated (brake, 0.30)`; pinned on exactly 10 of 100 is not flagged (the rule is "exceeds").
- `rollout_share_of_gap_known_answer`: $J_{\text{base}} = 0.40$, $J_{\text{res}} = 0.55$, $J_{\text{oracle}} = 0.70$ gives $s = 0.5$ exactly; $J_{\text{oracle}} = J_{\text{base}}$ gives `no-gap`. Fieller: four pairs with $d = (0.10, 0.20, 0.15, 0.15)$ and $g = 0.30$ in each give $s = 0.5$ with interval $[0.283462, 0.716538]$ ($t = 3.182446$ on 3 degrees of freedom); $g = (0.3, -0.3, 0.3, -0.3)$ gives `no-gap`; $J_{\text{res}} = 0.80$ against the same baseline and oracle in every pair gives $s = 4/3$, labelled `beyond-oracle`.
- `rollout_friction_clamp_source_alias_mu_min_or_slip`: alias set $\{0.85, 0.15\}$ gives a clamp at 0.15; a slip estimate of 0.21 gives 0.21; the record type has no nominal source.
- `rollout_save_load_closed_loop_camera_state_200_ticks`: saves at tick 80, restores, runs to 200, asserts byte-identical command digests with the camera's keyed noise in the loop.
- `rollout_fwpatch_increases_braking_margin_on_planted_head` (moved from `UWM-03`'s `controller_applies_uwsp03_fwpatch_in_closed_loop`): on `wet-brake` the patched head stops with a larger margin than the planted under-braking head, and no tick is `shield-filtered` by a violated row or clipped by the limiter beyond its range.
- `rollout_legged_archetype_closed_loop_runs` (moved from `UWM-03`): a legged archetype completes 200 ticks in the `residual` arm on `BD-116` with every layer tag recorded.
- `rollout_without_passing_domain_gap_receipt_is_no_claim`: no receipt, a failing receipt, a receipt for another model weight id and a passing receipt for a `UWM-12` render set each give `no-claim (domain-gap-gate)`.
- `rollout_flat_field_camera_never_scored`: a rollout whose camera identity carries a flat field reads `no-claim (flat-field-camera)`, and the share scorer and the `gate-wm-02` stage refuse it as input.
- `rollout_off_support_share_known_answer`: synthetic states with 3 of 10 vision ticks out of support under the receipt's `support.json` give an off-support share of 0.3.
- `rollout_moving_actor_tasks_reported_unrunnable`: each of the four moving-actor scenarios returns `unrunnable: needs BD-421`.
- `rollout_arena_prediction_frozen_before_sealed_read`: on the rehearsal fixture, a sealed read before `ground.predict` is refused with `FROB-REF-883`, and the frozen prediction's ledger sequence precedes the first read of the trial's sealed chunk.

### End-to-end script and logging
`scripts/e2e/wm_closed_loop_rollout.sh` (header: `bead=UWM-10 milestone=M6 labels=worldmodel,reflex,sensorium gates=GATE-WM-02 seed=1 needs=cpu plants=nominal-mu-clamp,residual-after-limit,unsaved-camera-counter,stale-gate-receipt`), on `SyntheticMockWorldModel` with the camera's flat-field irradiance source by default (labelled `synthetic`; plumbing only, every output `no-claim (flat-field-camera)`), and live when `FROB_NEXAR_MODEL_DIR` is set and the epic's rasterizer exists. For each seed in the pilot record's seed list:
```bash
frob wm rollout "$MODEL_ID" --head "$HEAD_CKPT" --design ackermann --task wet-brake --arm baseline --ticks 200 --seed "$SEED" --key "wm10-base-$SEED" --json
frob wm rollout "$MODEL_ID" --head "$HEAD_CKPT" --design ackermann --task wet-brake --arm residual --ticks 200 --seed "$SEED" --key "wm10-res-$SEED" --json
frob wm rollout "$MODEL_ID" --head "$HEAD_CKPT" --design ackermann --task wet-brake --arm oracle-baseline --ticks 200 --seed "$SEED" --key "wm10-orc-$SEED" --json
```
then once each:
```bash
frob wm rollout "$MODEL_ID" --head "$HEAD_CKPT" --design ackermann --task wet-brake --arm residual --ticks 200 --seed 1 --key wm10-res-repeat --json
frob wm rollout "$MODEL_ID" --head "$HEAD_PATCHED" --design ackermann --task wet-brake --arm residual --ticks 200 --seed 1 --key wm10-patch-1 --json
frob wm rollout "$MODEL_ID" --head "$HEAD_LEGGED" --design "$LEGGED_DESIGN" --task "$LEGGED_TASK" --arm residual --ticks 200 --seed 1 --key wm10-leg-1 --json
```
Steps: `pilot` (reads the frozen pilot record and logs its digest); `arms` (the loop above); `replay` (the repeat call carries its own key, so its digests are compared with seed 1's as two computations, convention 16); `fwpatch` and `legged`; `flat-field` (asserts `no-claim (flat-field-camera)` on every flat-field output and the scorer's refusal); `gate-run` (live: `UWM-09`'s gate on the camera's frames with its own `--key`, writing the `n20a-28` receipt); `gate` (reads that receipt; with none passing, asserts `no-claim` on every output instead of failing); `static-scenarios` (the eight static tasks of `wm-driving-12` in the `residual` arm); `moving-actors` (one `e2e_skip "needs BD-421"` per moving-actor scenario); `arena` (the `residual` rollout on `UWM-06`'s twin, then `ground.predict` with its key before the rehearsal bundle's sealed read, asserting the reality line `synthetic`); `controls` (`e2e_expect_caught` for the four plants, each built alone under the `nc-<nnnn>` feature its control record registers directly in `crates/frob-conformance/registry/controls.toml`, convention 17); `gate-wm-02` (last; step 10).

Every step logs `start` and `end`; every command logs its inputs by digest (`model_weight_id`, head weight digest, camera identity, task `TaskId`, scene digest, pilot-record digest, gate-receipt hash) and its outcome. The share of the gap, the pinned fractions, `residual_use`, the off-support share and the braking-margin change on a live head are logged with `e2e_metric … --observe` against the pilot record's thresholds (they are data, convention 15); the known-answer checks on synthetic heads are ordinary assertions. NDJSON per `STD-E2E` to `target/e2e-logs/wm_closed_loop_rollout/<utc>.ndjson`. The script exits zero once the measurements are made and logged; it exits non-zero only when a step could not run, a sanity assertion failed or a negative control was not caught.

### Known answers and negative controls
Known answers: authority bound $0.3 \times 0.6 = 0.18$ rad; saturation flag at 0.30 and not at 0.10; share $0.5$ with Fieller interval $[0.283462, 0.716538]$, `no-gap` and `beyond-oracle` at $4/3$; off-support share $0.3$; zero residual equals the baseline bit for bit. Negative controls: a clamp built from nominal $\mu$ (the ice-world stop overshoots the $\mu_{\min}$ bound and is caught); a residual added after the limiter (caught by the authority and layer checks); an unsaved camera-stream counter (caught by replay); a stale gate receipt (caught as `no-claim`). Determinism: D2 on repeated runs and checkpoint restore.

## Considerations

- KILL-RESIDUAL (`BD-330`, decided at M4): if it has fired, the residual rung is removed from the control ladder. The `residual` arm here is then a bounded-authority diagnostic of the head, labelled so in its output, and this bead changes nothing in the ladder registry.
- If `N19bp2-01` records `drop`, `N20a-28` closes `withdrawn` citing that ADR, and this bead closes `withdrawn` the same way (`N41-17`'s typed close for a bead on the branch a decision did not take); the open-loop results of `UWM-02` and `UWM-03` remain the world-model evidence. On `defer`, this bead stays blocked with `N20a-28`.
- This bead moves earlier only with an earlier `fund` decision in `N19bp2-01`; no other pixel source may stand in for the camera (ADR-SENS-01, ADR-SENS-06, NONGOAL-01).
- Closed-loop states visited off any real clip are outside the scope of `UWM-09`'s gate; the off-support share is how much of a rollout lies there, and a rollout with a high share is a statement about renders, not about the model on real roads.
- Never let the head read the `truth` observation namespace (`N22a-01` rule 6); the `oracle-baseline` arm's privileged parameters go to the baseline as declared parameters, never to the head.
- **The owner's closed-loop pixel options**, as `UWM-12`'s Considerations states them, for `N19b-23` and `N19bp2-01`:
  - (a) the plan's `N20a-28` at M6;
  - (b) FrankenThreeD as the rasterizer behind `N20a-28`'s declared exception. This holds only if it meets that bead's byte-determinism contract, and `UWM-12`'s reproducibility record (its step 7) is the first measurement of that.
  - (c) an external-camera lane whose frames are recorded by digest in the transcript. This needs an amendment of ADR-SENS-01 and is not assumed anywhere.

  Each option has a floor of about M3–M4: no car-like design exists before M3, and `N20a-28` needs M4 work. This bead builds on (a), and on (b) only as the rasterizer behind `N20a-28`; whichever frames the owner chooses are a new render source for `UWM-09`'s gate.
- Every rollout's per-tick latents enter the content-addressed latent cache, so `UWM-04`'s fork-pair x-ray can read rendered-pixel rollouts, where an observable intervention changes the pixels; running that analysis is not part of this bead.

## References

`ADR-REFLEX-01`, `ADR-SENS-01`, `ADR-SENS-06`, `ADR-GROUND-01`, `NONGOAL-01`, `BD-078`, `BD-116`, `BD-119`, `BD-330`, `BD-338`, `BD-387`, `BD-392`, `BD-398`, `BD-420`, `BD-421`, `N14b-07`, `N19b-23`, `N19b-24`, `N19bp2-01`, `N20a-28`, `N20a-37`, `N22a-16`, `N22b-25`, `N22c-52`, `N38a-08`, `N38a-09`, `N41-17`, `NAB-21`, `UWM-03`, `UWM-04`, `UWM-06`, `UWM-09`, `UWM-11` (`GATE-WM-02`), `UWM-12`, `UWSP-03`, `BET-WM-01`, `NWM-REF`, `VERBS-wm`, `STD-E2E`, `STD-TEST`; Fieller E. C. (1954), "Some problems in interval estimation", J. Royal Statistical Society B 16(2): 175–185.
