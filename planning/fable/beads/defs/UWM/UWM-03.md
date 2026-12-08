---
key: "UWM-03"
title: "frob-worldmodel controller: WorldModelController (L-10 ADR-WS-09), manifest-sized frame ring buffer with save/load replay identity, causal-policy receipt, 12-scenario task list, open-loop wm.dream-vs-referee trust horizon on real clips"
type: "feature"
priority: 0
milestone: "M1"
labels: ["m1", "worldmodel", "frob-worldmodel", "nexar", "reflex", "sensorium", "frontier"]
parent: "WP-83"
deps: ["BD-119", "N20a-01", "N22a-01", "N24a-02", "UWM-01", "UWM-02", "UWM-11", "UWSP-03", "STD-E2E", "STD-TEST"]
needs: []
related: ["BD-267", "BD-421", "BET-WM-01", "N14-KA", "N14b-03", "N14b-07", "N19b-24", "N20a-28", "N24a-23", "N20b-12", "N33a-07", "N33a-22", "N38a-33", "NWM-REF", "UWM-04", "UWM-06", "UWM-09", "UWM-10", "UWSP-04", "VERBS-wm", "ZOO-ackermann"]
gates: ["GATE-WM-01"]
plan_refs: ["§20", "§22.1", "§22.2", "§34.3 (L-10)", "KA-266"]
---
## Background

Scoring open-loop trajectories on recorded driving clips (`UWM-01`, `UWM-02`) is only half the story: robot control is **closed-loop**, where every steering, throttle, brake or joint-torque command changes the next camera frame, which changes the next latent state $z_{t+1}$. Closed-loop instabilities (compounding error, oscillation, latency-induced overshoot, horizon drift) are invisible in open-loop evaluation.

Closed loop on pixels needs a pixel source, and the plan has none at M1. No `frob-sense` sensor produces images before the RGB policy camera `N20a-28` (M6, Frontier, behind epic `BD-420`, plan and kill gate `N19b-23`, pilot `N19b-24` and the owner decision `N19bp2-01`); ADR-SENS-01 says observations never come from a renderer, and ADR-SENS-06 keeps every other sensor on the collision field. This bead therefore builds every part of the world-model controller that runs without a pixel source, and the visual closed loop (`wm.rollout` on rendered pixels, with the head as a bounded residual behind the shield) is `UWM-10` (M6), split from this bead. Nothing this bead produces is described as visual closed-loop control.

What this bead delivers at M1:
- `WorldModelController`, an implementation of `frob_dyn::loop_traits::Controller` (`N22a-01`) registered in the `L-10` inversion register (`crates/xtask/src/inversions.rs`) under `ADR-WS-09`, so that a world-model backbone with a modular action head (including a `.fwpatch` edit from `frob-weights`) plugs into the stage pipeline `StateSource::update` → `WorldModelController::act` (`Proposed<Command>`) → `ActionFilter::filter` (`Checked<Command>`) → drivers.
- It obeys the `N22a-01` rules: complete state visibility through `save(&mut StateBlob)` and `load(&StateBlob)` (the frame ring buffer, the cadence clock and the last head output), so that `Chronicle` checkpoints, deterministic replay and `Autopsy` forks reproduce bit-identical commands (D2); and a distinct `Proposed<Command>` type, so that a neural command can never bypass the action filter.
- Its frames come from a declared **fixture frame source**: recorded or synthetic clips addressed by digest and prescribed in time (a command never changes the next frame). That is enough to prove replay identity, causality of the controller's own state and the head plumbing.
- The causal-policy receipt of `BD-119`, with the ring buffer's state in scope.
- The twelve stress scenarios of `UWM-02` as this bead's own task list `wm-driving-12` (task files in `N24a-02`'s format; not an `N24a-23` family).
- The known-answer rows of `GATE-WM-01`'s M1 part, recorded from this bead's own tier run.
- `wm.dream-vs-referee` in its **open-loop form on real clips**: the model's own predicted multi-horizon trajectory against the observed future and against the exact `f64` referee's feasibility at $h \in \{0.5, 1, 2, 4, 6.4\}$ s, giving a horizon-dependent physical divergence $\epsilon_{\text{phys}}(h)$ and a trust horizon per scenario regime. No renderer is needed.

Release facts this bead reads are HYPOTHESIS until the `wm.load` manifest (`UWM-01`) states them: a 16-frame window at about 8 frames per second, a trajectory head with six candidates over about 6.4 s, the backbone's size and training lineage. The controller and the profiler read `num_frames`, `fps`, the frame stride, the input resolution and the heads with their output shapes from the manifest and refuse with `FROB-REF-512` when a field they need is absent; no number from the release is a constant in code.

## Scope

In:
- Add `"frob-worldmodel"` to the `allowed_implementors` of the `controller` row in `crates/xtask/src/inversions.rs` (citing `docs/adr/ADR-WS-09-worldmodel-and-weights-crates.md`), passing `cargo xtask check-layers` (`L-10`).
- `frob_worldmodel::controller::WorldModelController`: implements `frob_dyn::loop_traits::Controller` with:
  - a deterministic rolling RGB ring buffer (`FrameRingBuffer`) sized from the manifest (`input.num_frames`, `input.fps_num`/`fps_den`, `input.frame_stride`) with exact rational clock decimation (`BD-078` clock contract); it refuses a short buffer without an explicit pad policy (`FROB-REF-515`) and a manifest that lacks a window field (`FROB-REF-512`);
  - a frame-source abstraction with one kind at M1, `fixture` (clip digest, frame timestamps, dataset scope `synthetic` | `public` | `private:<name>`), whose identity is part of the `ControllerId`; the `rendered` kind (RGB policy-camera packets) is added by `UWM-10`;
  - action-head adapters (Ackermann `[steer_rad, throttle, brake]` head; planar velocity head `[v_x, ω_z]`, the command of the M1 `diff-drive` archetype; legged velocity/joint-target head) written as `frob-core` `f64` code: dense layers and activations evaluated in double precision, loading weights through `frob-weights`' reader, and supporting `.fwpatch` patched weights and the `SafeResidualSlot` / `AnalyticalWeightCompile` sub-heads of `UWSP-03`;
  - deterministic `save`/`load` serialization of the full ring buffer and internal counters (exact replay digest identity across checkpoint restore);
  - layer tag `"policy"` (consistent with `N22a-01`'s five-form `LayerTag` enum) and `ControllerId` binding `(model_weight_id, head_weight_id, frame_source_id, pad_policy, clock_ratio)`.
- The causal-policy receipt: `BD-119`'s `sense.causal-test` with `WorldModelController` as the actor on the referee, on the M1 `diff-drive` archetype, twins from `N20b-09`'s constructors, ring-buffer state included (episode reset, history). It is the receipt that `BD-267`'s `leak-sensitive` detector (M3) reads (identical delivered observations give identical commands) and that `N20b-12` (M2) requires before any evaluation is recorded.
- The task list `wm-driving-12`, this bead's own and not an `N24a-23` family: `N24a-23`'s registry holds exactly its thirteen families (its test `thirteen_families_listed` checks the ids against its table) and has no rule for rows owned by another bead, so this bead adds no row to `registries/task-families.toml`. The list is `assets/tasks/wm-driving-12/list.toml` with twelve task files `frob.task/1` (`N24a-02`) under `assets/tasks/wm-driving-12/`, each with its `UWM-02` `f64` envelope as the requirement. The four moving-actor scenarios (AEB pedestrian cut-in, occluded oncoming left turn, lead-car phantom brake, highway merge cut-in) need moving actors (`BD-421` / `N38a-33`, M6) and are marked unrunnable before `BD-421`.
- `frob_worldmodel::dream_referee` (`wm.dream-vs-referee`), open loop on real clips: per-horizon ADE, FDE (best-of-K and probability-weighted), friction-circle excess, referee feasibility gap and trust horizon at $h \in \{0.5, 1.0, 2.0, 4.0, 6.4\}$ s.
- As the recorder of `GATE-WM-01`'s M1 part (row registered by `UWM-11`): the entries of `g1_known_answers` naming `GATE-WM-01` for that part (this bead's known answers, listed under Test plan) and the part's two controls (the plants of the script's `controls` step), which this bead registers in `crates/frob-conformance/registry/controls.toml` before the part runs (`gate = ["GATE-WM-01"]`, `due = "M1"`).
- The wired `wm.dream-vs-referee` verb handler in `frob-verbs`, unit and integration tests, and `scripts/e2e/wm_controller_trust_horizon.sh`.

Out: visual closed-loop `wm.rollout` on rendered pixels, the head as a bounded residual on the steered baseline, the shield in the loop, the closed-loop `.fwpatch` braking test and the legged closed-loop scenario (`UWM-10`, M6); the latent domain-gap gate (`UWM-09`); latent-to-video decoder neuron manipulation (`UWM-04`); Track-B native `FrankenTorch` inference (`UWM-05`); the arena twin (`UWM-06`).

## Technical approach

1. **L-10 Inversion Compliance (`crates/xtask/src/inversions.rs`):**
   - Append `"frob-worldmodel"` beside `"frob-control"` and `"frob-learn"` on the `controller` inversion row citing `ADR-WS-09`. Verify `cargo xtask check-layers` passes and a planted unlisted `impl Controller` in `frob-arena` still fails with `L-10.unlisted-implementor`.

2. **Manifest-sized ring buffer, frame source and checkpoint replay (`save`/`load`):**
   - `FrameRingBuffer` stores exact `(frame_index, ControlInstant, BLAKE3_frame_digest, canonical_rgb_bytes)` up to the manifest's `num_frames`; `fps` and the frame stride fix which source frames enter (stride 2 takes every second source frame). The vision period is an exact rational ($1/\text{fps} \cdot \text{stride}$), recorded in `ControllerId` with the decimation onto the control clock.
   - `Controller::save` writes canonical length-prefixed ring-buffer state + `last_inference_tick` + head state into `StateBlob`; `Controller::load` restores them identically.
   - Zero hidden mutable state: a negative-control test plants an unsaved frame counter and asserts that the replay-digest check detects the divergence.
   - The fixture frame source hands out frames at the source's own timestamps on each vision tick; because the frames are prescribed, `act` never influences the next frame, and every result of this bead carries `frame_source: fixture` in its `ClaimProduct` conditions.

3. **Action head and the stage pipeline at M1:**
   - At each vision tick (the manifest's `fps`; about 8 Hz is the partner-reported HYPOTHESIS), held on the 100 Hz control ticks by the explicit rational decimation in `ControllerId`, `WorldModelController::act` runs `WorldModelBackend::infer_window` (hitting `LatentCache` on identical windows), evaluates the `f64` action head (plus any `SafeResidualSlot` / `AnalyticalWeightCompile` residual from `UWSP-03`) and returns `Proposed<Command>`.
   - `Proposed<Command>` passes through `ActionFilter::filter`, enforcing `N22a-01`'s compile-time boundary. At M1 the action filter is `frob-control`'s actuator limiter; the runtime shield (`BD-338`) and its assumption monitors (`N22b-25`) are M4 and enter the loop with `UWM-10`. This bead claims no shield.
   - Heads are `frob-core` `f64` code because `crates/frob-worldmodel/Cargo.toml` depends on `frob-core` and the in-tree `frob-weights` only. A link to `ft-nn` (or any `ft-*` / `fnp-*` crate) needs its own admission record (`N33a-07`: an admission is never inherited; `N33a-22` admits the FrankenTorch CPU crates at M2 for `frob-learn` only).
   - A `.fwpatch` edit on fixture frames: the patched head changes the command stream while the backbone weight digest and the `LatentCache` keys stay equal, which shows that the edit lives in the head and never touches the frozen backbone.

4. **Causal-policy receipt (`BD-119`):**
   - `sense.causal-test` runs with `WorldModelController` (planar velocity head) as the actor on the referee for the `diff-drive` archetype, with every twin kind `N20b-09` can construct, at least 4 seeds per pair and the default `min_compared` of 100. Both twins of a pair carry the same fixture frame source, so the frame stream is identical by construction; the delivered proprioceptive packets, the past commands and the draws make up the information digest $I[k]$.
   - The ring buffer is controller state: it restarts at an episode reset, so that frames of episode $e$ never reach a command of episode $e+1$. A planted buffer that survives the reset is localized by `BD-119`'s comparison rule as a `policy-state` failure at the first decision of the next episode.
   - At M1 the controller has no command-line verb of its own (`wm.rollout` is `UWM-10`'s), so the test is the integration test `crates/frob-worldmodel/tests/causal.rs`, built on `BD-119`'s recorder and comparison rule (`crates/frob-sense/src/causal/`); its receipt is keyed by actor identity, actor-schema digest, task and interface digest, as `BD-119` writes it.
   - Why `diff-drive`: `N20b-09`'s M1 fixtures cover `quad-mammal`, `humanoid`, `diff-drive` and `mecanum`, and no car-like design exists before M3 (`ZOO-ackermann`, `N14b-03`). Switch-over (`related`): from M3 the same test runs with the Ackermann head on `ZOO-ackermann`, test `controller_causal_test_switchover_ackermann`.

5. **Task list (`N24a-02`; not an `N24a-23` family):**
   - `assets/tasks/wm-driving-12/list.toml` holds `id = "wm-driving-12"`, `robot_classes = ["wheeled"]`, `first_milestone = "M1"`, its scene classes and requirement shape (hard limits: friction circle $\sqrt{a_x^2+a_y^2} \le \mu g$, Ackermann curvature bound `KA-266`, stopping envelope; goal: a past-time dwell at rest or on the lane), and the eight static scenarios as `tasks` (content-addressed `TaskId`s).
   - The four moving-actor scenarios are not listed in `tasks`; the list's `README` under `assets/tasks/wm-driving-12/` names each with the reason "needs moving actors (`BD-421`, M6)".
   - Its status is computed by this bead's loader: `partial`, with the missing items named: the four moving-actor tasks; the steered reference-robot baseline scorecard (its controller is `N14b-07`, M3); the RGB observation interface (`N20a-28`, M6). The list is never reported `available` by this bead, and `N24a-23`'s loader, completeness check and catalog never read it.

6. **Open-loop horizon trust profiler (`wm.dream-vs-referee`):**
   - Inputs: a clip set with its dataset scope, the model, the horizon set and $\epsilon_{\text{tol}}$. For each clip and window end $t_0$: the trajectory head's $K$ candidates with their probabilities (shapes from the manifest); the observed future ego trajectory from the clip's labels (GPS, IMU); the state at $t_0$ (speed, yaw rate, curvature) estimated from those labels.
   - For each horizon bucket $h_k$:
     - $\text{ADE}(h_k)$ and $\text{FDE}(h_k)$ against the observed future, as best-of-$K$ minFDE and as the probability-weighted expected FDE;
     - the heading error $|\text{wrap}(\psi^{\text{cand}}(h_k) - \psi^{\text{obs}}(h_k))|$, wrapped to $(-\pi, \pi]$, and the speed error $|v^{\text{cand}}(h_k) - v^{\text{obs}}(h_k)|$, best-of-$K$ (on the minFDE candidate) and probability-weighted; the candidate's heading and speed come from differences of its positions at the head's `dt_s` (central, one-sided at the ends), the observed ones from the clip's labels;
     - the referee feasibility gap. The referee is an in-crate `f64` kinematic bicycle model (turning radius $L/\tan\delta$, `KA-266`'s formula; wheelbase $L$ and steering limit $\delta_{\max}$ declared with the clip set) with the friction circle. No simulated car-like design exists before M3 (`ZOO-ackermann`, `N14b-03`), so no simulator run is involved. A candidate's implied controls at step $k$ are its curvature $\kappa_k$ (heading change over arc length) and longitudinal acceleration $a_{x,k}$ (speed change), from the same differences. A step is feasible when $|\kappa_k| \le \tan\delta_{\max}/L$ and $\sqrt{a_{x,k}^2 + (v_k^2\kappa_k)^2} \le \mu g$, with $g = 9.80665$ m/s² (`UWM-01`'s constant) and the clip set's declared $\mu$ bound. The referee projection $p^{\text{ref}}$ is the candidate itself up to its first infeasible step $m$; from $m$ on, the bicycle model integrates the clamped controls from the candidate's state at step $m - 1$ (curvature clipped to $\pm\tan\delta_{\max}/L$, then $(a_x, v^2\kappa)$ scaled radially onto the friction circle). $\epsilon_{\text{phys}}(h_k) = \lVert p^{\text{cand}}(h_k) - p^{\text{ref}}(h_k) \rVert_2$, so a candidate feasible at every step gives $\epsilon_{\text{phys}} = 0$ exactly: the projection copies it and does no arithmetic. The friction-circle excess is $\max(0, \sqrt{a_x^2+a_y^2} - \mu g)$ along the candidate;
     - the trust horizon $h^*(\epsilon_{\text{tol}})$ in seconds: the last bucket before the first violation, $h^* = h_{j-1}$ with $j$ the first bucket where $\epsilon_{\text{phys}}(h_j) > \epsilon_{\text{tol}}$ (the last bucket when none violates; `none` when the first does), so a later bucket back within tolerance never extends it; beside it $h^*_{\text{obs}}$ by the same rule on the FDE against the observed future.
   - Label timing: GPS fixes at about 1 Hz against the video frame rate. The observed future at $h$ is the position at $h$ (not a window mean), interpolated between fixes with the interpolation declared in the output; a horizon shorter than the fix interval is flagged `label-limited`.
   - A horizon beyond the trajectory head's own horizon (from the manifest) is reported `not-predicted`, never extrapolated.
   - Clip provenance: when the manifest says the clips were in the model's training data, results are labelled `in-training`; when it does not say, `training-membership-unknown`; only a clip known to be outside training is labelled `held-out` (a clip set this repository generates is `held-out` by construction). Unknown counts as not held out (`UWM-01`'s fail-closed rule): only `held-out` clips are scored, the others are counted and named, and a run with no `held-out` clip reports `not-run: no-held-out-clips` and is never scored.
   - Emits `ClaimProduct` (`Tested`, `D2`, `reality: no-claim`, authorization flags `false`). Results derived from `private:*` clips keep their source's private scope (`UWM-02`).

## Acceptance criteria

- [ ] `WorldModelController` implements `frob_dyn::loop_traits::Controller`, is registered in `crates/xtask/src/inversions.rs` citing `ADR-WS-09`, and passes `cargo xtask check-layers`.
- [ ] `save` → `load` mid-episode checkpoint restore on a fixture frame source reproduces bit-identical `Proposed<Command>` streams across 200 ticks (D2); a planted unsaved ring-buffer counter is caught by the replay test.
- [ ] The ring buffer is sized from the manifest (`input.num_frames`, `input.fps_num`/`fps_den`, `input.frame_stride`); a manifest missing one of them is refused with `FROB-REF-512`, a short window without a pad policy with `FROB-REF-515`, and no window length is a constant in code.
- [ ] The Ackermann, planar velocity and legged heads run as `frob-core` `f64` code (no `ft-*` or `fnp-*` crate in `crates/frob-worldmodel/Cargo.toml` without its own admission record), with both baseline and `.fwpatch`-edited heads on fixture frames; the patched head changes the command-stream digest while the backbone weight digest and latent-cache keys are unchanged.
- [ ] `sense.causal-test` (`BD-119`) passes non-vacuously (every requested twin kind reaches `min_compared`) with `WorldModelController` as the actor on `diff-drive`; a ring buffer that survives an episode reset is caught as a `policy-state` failure.
- [ ] `assets/tasks/wm-driving-12/list.toml` carries the eight static scenarios as tasks passing `N24a-02`'s structural validation, the four moving-actor scenarios named as unrunnable before `BD-421`, and the computed status `partial` naming every missing item; `registries/task-families.toml` has no `wm-driving-12` row, and `N24a-23`'s `thirteen_families_listed` still passes.
- [ ] `wm.dream-vs-referee` computes per-horizon $\text{ADE}(h)$, $\text{FDE}(h)$ (best-of-$K$ and expected), heading and speed errors, friction-circle excess, feasibility gap (zero exactly for a feasible candidate) and trust horizon $h^*(\epsilon_{\text{tol}})$ by the first-violation rule against exact `f64` trajectories (verified against hand-calculated known answers), runs open loop on a recorded clip fixture with an observed future, reports `not-predicted` beyond the head's horizon and `label-limited` below the fix interval, labels training membership, scores only `held-out` clips, and reports `not-run: no-held-out-clips` when there are none.
- [ ] The script's `tier` stage runs `e2e_tier g1_known_answers GATE-WM-01 --mutations`, catches both registered controls, and leaves the tier-run receipt that `record_gate` cites for `GATE-WM-01`'s M1 part.
- [ ] `scripts/e2e/wm_controller_trust_horizon.sh` passes end-to-end and logs `STD-E2E` NDJSON.

## Test plan

### Unit tests
`cargo test -p frob-worldmodel` (integration targets `tests/controller.rs`, `tests/causal.rs`, `tests/task_list.rs`, `tests/dream_referee.rs`):
- `controller_save_load_reproduces_identical_commands_200_ticks`: on a synthetic fixture frame source, saves at tick 80, restores into a fresh `WorldModelController`, runs ticks 80..200, asserts a byte-identical command stream digest.
- `controller_hidden_state_control_fails_replay_digest`: negative control — a planted unsaved counter diverges after restore.
- `controller_short_ring_buffer_refuses_515_unless_pad_policy_declared`: asserts `FROB-REF-515` on tick 1 under `RefuseShort` and an explicit condition tag under `RepeatFirst`.
- `controller_window_from_manifest_refuses_512_when_field_absent`: a manifest without `input.fps_num` is refused with `FROB-REF-512` (pointer `/manifest/input.fps_num`); `input.num_frames = 16`, `input.fps_num/fps_den = 8/1`, `input.frame_stride = 1` gives a buffer of 16 and a vision period of exactly `1/8` s; stride 2 gives `1/4` s and takes every second source frame.
- `controller_proposed_cannot_bypass_action_filter`: type-level guarantee inherited from `N22a-01`.
- `action_head_f64_dense_layer_known_answer`: $W = \begin{pmatrix}1&2\\3&4\end{pmatrix}$, $b = (0.5, -1)$, $x = (1, -1)$ gives $y = (-0.5, -2)$ exactly; $\tanh(0) = 0$ exactly.
- `controller_applies_uwsp03_fwpatch_on_fixture_frames`: a `.fwpatch` edit changes the command-stream digest on a fixed fixture window while the backbone weight digest and `LatentCache` keys stay equal (the closed-loop braking half of the former `controller_applies_uwsp03_fwpatch_in_closed_loop` is `UWM-10`'s `rollout_fwpatch_increases_braking_margin_on_planted_head`).
- `controller_causal_test_passes_with_ring_buffer_state`: on `diff-drive`, `BD-119`'s comparison over `N20b-09`'s twins returns `pass` with every twin kind non-vacuous.
- `controller_causal_test_switchover_ackermann`: switch-over test, from M3: the same comparison with the Ackermann head on `ZOO-ackermann`.
- `controller_ring_buffer_surviving_reset_is_caught_policy_state`: negative control — a buffer carried across an episode reset is localized as `policy-state` at the first decision of the next episode.
- `task_list_wm_driving_12_four_unrunnable_and_partial`: the list loads, lists eight `TaskId`s that pass structural validation, names the four moving-actor scenarios with their reason, reports `partial` with the three missing items, and `registries/task-families.toml` holds no `wm-driving-12` row.
- `dream_vs_referee_hand_known_answer_trust_horizon`: constant-acceleration divergence $\epsilon(h) = \frac{1}{2} \Delta a \, h^2$ with $\Delta a = 2.0\text{ m/s}^2, \epsilon_{\text{tol}} = 4.0\text{ m} \Rightarrow h^* = 2.0\text{ s}$ exact to `1e-12`.
- `dream_vs_referee_trust_horizon_stops_at_first_violation`: buckets $\{0.5, 1, 2, 4, 6.4\}$ s with $\epsilon_{\text{phys}} = \{0.2, 0.5, 1.6, 1.2, 3.0\}$ m and $\epsilon_{\text{tol}} = 1.5$ m give $h^* = 1.0$ s (the largest bucket within tolerance, 4.0 s, is not the trust horizon); a first bucket above tolerance gives `none`.
- `dream_vs_referee_feasible_candidate_projects_to_zero`: a candidate feasible at every step gives $\epsilon_{\text{phys}}(h) = 0$ exactly at every bucket; a candidate whose step 5 needs $a_y = 4$ m/s² at $\mu = 0.25$ equals its projection before step 5 and differs from it from step 5 on.
- `dream_vs_referee_heading_and_speed_error_known_answer`: candidate points $(5k, 0)$ m at `dt_s` $= 0.5$ s give speed 10 m/s and heading 0 exactly; against an observed heading of 0.1 rad and speed of 12 m/s the errors are 0.1 rad and 2.0 m/s; headings 3.1 and −3.1 rad differ by $2\pi - 6.2 = 0.0831853$ rad after wrapping.
- `dream_vs_referee_friction_excess_known_answer`: $v = 20$ m/s, $\kappa = 0.01$ m⁻¹ gives $a_y = 4$ m/s²; at $\mu = 0.25$, $g = 9.80665$ the excess is $4 - 2.4516625 = 1.5483375$ m/s², compared as exact decimals.
- `dream_vs_referee_min_fde_and_expected_fde_known_answer`: two candidates with FDE 1.0 m ($p = 0.25$) and 3.0 m ($p = 0.75$) give minFDE 1.0 m and expected FDE 2.5 m exactly.
- `dream_vs_referee_open_loop_clip_fixture_not_predicted_and_label_limited`: on a recorded clip fixture whose head horizon is 4.0 s and whose GPS fix interval is 1.0 s, the 6.4 s bucket is `not-predicted`, the 0.5 s bucket is `label-limited`, a manifest that marks the clips as training data labels them `in-training`, and a run whose clips are all `in-training` or `training-membership-unknown` reports `not-run: no-held-out-clips` with no score.
- `inversions::worldmodel_controller_row_admitted` (in `xtask`): verifies the `ADR-WS-09` row passes `check-layers`.

### End-to-end script and logging
`scripts/e2e/wm_controller_trust_horizon.sh` (header: `bead=UWM-03 milestone=M1 labels=worldmodel,reflex,sensorium seed=1 needs=cpu plants=hidden-counter,reset-surviving-buffer`), on `SyntheticMockWorldModel` and a synthetic recorded-clip fixture by default (labelled `synthetic`), and live when `FROB_NEXAR_MODEL_DIR` and a real clip set are given. Steps:
1. `layers`: `cargo xtask check-layers`.
2. `controller`: `cargo test -p frob-worldmodel --test controller` (replay identity, `FROB-REF-512` / `FROB-REF-515`, `f64` heads, `.fwpatch` on fixture frames).
3. `causal`: `cargo test -p frob-worldmodel --test causal` (the `BD-119` receipt with ring-buffer state).
4. `list`: `cargo test -p frob-worldmodel --test task_list`.
5. `profiler`:
```bash
frob wm dream-vs-referee "$MODEL_ID" --clips "$CLIPS" --horizons 0.5,1.0,2.0,4.0,6.4 --tol-m 1.5 --key wm03-dvr-1 --json
frob wm dream-vs-referee "$MODEL_ID" --clips "$CLIPS" --horizons 0.5,1.0,2.0,4.0,6.4 --tol-m 1.5 --key wm03-dvr-2 --json
frob wm dream-vs-referee "$MODEL_ID" --clips "$SHORT_CLIPS" --horizons 0.5,1.0 --tol-m 1.5 --key wm03-dvr-short --json
frob wm dream-vs-referee "$MODEL_NO_TRAJ_HEAD" --clips "$CLIPS" --horizons 0.5 --tol-m 1.5 --key wm03-dvr-nohead --json
```
   The second call carries a distinct key so that the D2 digest comparison compares two computations (convention 16); the third is run through `e2e_expect_refusal FROB-REF-515`, the fourth (a manifest with no trajectory head) through `e2e_expect_refusal FROB-REF-512`.
6. `controls`: `e2e_expect_caught` for the planted unsaved counter and the reset-surviving buffer, each built alone under the `nc-<nnnn>` feature its control record registers directly in `crates/frob-conformance/registry/controls.toml` (convention 17).
7. `tier` (last): runs `e2e_tier g1_known_answers GATE-WM-01 --mutations` over the M1 part's entries with its two registered controls (built with `--features gauntlet-mutations,frob-worldmodel/nc-<nnnn>`, one control per build), asserts each caught with `e2e_expect_caught`, and emits the tier-run receipt that `GATE-WM-01`'s M1 part is recorded from with `record_gate`, by a session that did not implement the mechanism (conventions 9 and 18; the gate row is `UWM-11`'s).

Every step logs `start` and `end`; every command logs its inputs by digest (`model_weight_id`, manifest digest, clip-set digest, head weight digest, frame-source identity) and its outcome; every per-horizon ADE, FDE, $\epsilon_{\text{phys}}$ and $h^*$ is an `e2e_metric` line. NDJSON per `STD-E2E` to `target/e2e-logs/wm_controller_trust_horizon/<utc>.ndjson`.

### Known answers and negative controls
Known answers: parabolic divergence $\frac{1}{2} (2.0) h^2 = 4.0 \Rightarrow h^* = 2.0\text{ s}$ exact; first-violation trust horizon 1.0 s; $\epsilon_{\text{phys}} = 0$ exactly for a feasible candidate; heading and speed errors 0.1 rad and 2.0 m/s, wrapped heading error 0.0831853 rad; 200-tick replay command digests equal; dense layer $y = (-0.5, -2)$; friction excess $1.5483375$ m/s²; minFDE 1.0 m and expected FDE 2.5 m. These are the entries of `GATE-WM-01`'s M1 part. Negative controls: hidden unsaved counter fails replay; reset-surviving ring buffer caught as `policy-state`; short window without pad policy raises `FROB-REF-515`; missing manifest field raises `FROB-REF-512`; unlisted `impl Controller` in `frob-arena` fails `check-layers`. Determinism: D2 on repeated runs and checkpoint restore.

## Considerations

- Never let `WorldModelController` read the `truth` observation namespace (`N22a-01` rule 6): it reads strictly the frames of its frame source (and, in `UWM-04`, delivered proprioceptive belief packets) from `DeliveredObservation`.
- Record the exact `ControllerId` and vision decimation ratio inside `Chronicle` telemetry so that `Autopsy` (`UWM-04`) can fork cleanly at any tick.
- Fixture frames are prescribed, so the loop is open on the visual channel: replay identity, causality and head plumbing are proved here, closed-loop stability is not. That claim belongs to `UWM-10`, and through it to the domain-gap gate `UWM-09`.
- `wm-driving-12` is not an `N24a-23` family, so `N19b-24`'s census of registered families does not count it; it is evidence that census may cite (eight static driving scenarios whose closed loop needs an RGB policy camera). Making it a family would be an amendment of `N24a-23`'s table and its `thirteen_families_listed` test.
- The four moving-actor scenarios become runnable only with `BD-421` (M6); `UWM-10` reports them unrunnable until then and never runs them with stand-in actors.
- Trust horizons on real clips measure the model against the observed world and against the referee's feasibility; on clips that were in the model's training data they would be optimistic, which is why only `held-out` clips are scored and training membership is printed on every result.

## References

`BD-078`, `BD-119`, `BD-267`, `BD-421`, `N14-KA` (`KA-266`), `N14b-03`, `ZOO-ackermann`, `N14b-07`, `N19b-24`, `N20a-01`, `N20a-28`, `N20b-09`, `N20b-12`, `N22a-01`, `N24a-02`, `N24a-23`, `N33a-07`, `N33a-22`, `UWM-01`, `UWM-02`, `UWM-10`, `UWM-11` (`GATE-WM-01`), `UWSP-03`, `ADR-WS-09`, `ADR-SENS-01`, `ADR-SENS-06`, `NWM-REF`, `VERBS-wm`, `STD-E2E`, `STD-TEST`.
