---
key: "UWM-12"
title: "frob-worldmodel render sets: labelled, counterfactual dashcam-style clips rendered offline by franken_threed's WebGPU route or the plain Three.js bundle in the pinned headless browser, imported as synthetic datasets and never as observations (wm.render-set)"
type: "task"
priority: 1
milestone: "M2"
labels: ["m2", "worldmodel", "frob-worldmodel", "nexar", "renderset", "franken_threed", "viewer", "frontier", "test"]
parent: "WP-83"
deps: ["UWM-01", "UWM-02", "UWM-08", "VERBS-wm", "NWM-REF", "N14-KA", "N32b-13", "N32b-44", "N33a-07", "N33b-01", "N33c-09", "STD-E2E", "STD-TEST"]
needs: []
related: ["UWM-04", "UWM-09", "UWM-10", "BET-WM-01", "N33c-24", "FD-F3D-01", "N32b-10", "N20a-28", "N19b-23", "N19b-24", "N19bp2-01", "BD-420", "BD-421", "N14b-03", "ZOO-ackermann", "N33a-02"]
gates: []
plan_refs: ["§6.3", "§20.9", "§32", "§33.15", "§38.5", "KA-266"]
---
## Background

The open-loop world-model work needs clips that the real corpus cannot supply:
- UWM-02's probes need exact labels, and labels at chosen values, not only where real driving happens to sit.
- UWM-08's interchange interventions need minimal pairs: two clips that differ in one physical quantity and agree in everything else.
- UWM-09's domain-gap gate needs a render set to compare against real clips.
- UWM-04's visual head needs counterfactual pairs whose visual latents actually differ.

Dashcam clips have labels from GNSS and IMU with their own noise, no counterfactuals, and nuisances (light, weather, traffic) confounded with the quantities a probe reads.

The plan's own pixels come late. FACT (bead graph):
- The policy RGB camera `N20a-28` is M6 and exists only if `N19bp2-01` funds it.
- The simulator has no road scenes, no car-like design before M3 (`N14b-03`, `ZOO-ackermann`), and no moving people or vehicles before M6 (`BD-421`).

FrankenThreeD (`FD-F3D` in `franken-stack.lock`, posture `pattern` and `subprocess`, `cargo = "never"`) exists now. It is already the planned optional renderer route of the replay page (`N32b-13`'s hook, pilot `N33c-24`, gate `INT-F3D-01`). FACT (its README and renderer docs at the pin):
- It routes an ordinary Three.js r186 app's `WebGPURenderer` to its own WebGPU backend for an admitted feature subset, and fails explicitly on anything outside it.
- The subset covers PBR materials, shadows, environment maps, fog, skinned meshes and tone mapping.
- On a host without a WebGPU adapter, a routed constructor builds the stock Three.js renderer instead ("exact-backend compatibility, not new-renderer execution"). So a frame from the route is not necessarily drawn by FrankenThreeD's backend, and the capture must check which backend drew it.
- It runs only in a browser, and evidence so far comes from headless Chromium on a software rasterizer.
- It has no native offscreen path; no lens, rolling-shutter, motion-blur or sensor-noise model; and no published frame rate.
- It promises no bit-identical GPU results.

A render set is the combination:
- this repository computes the kinematics and every label exactly in `f64`;
- a small Three.js scene app written here puts the camera and the actors where the plan says;
- FrankenThreeD's route, or the plain vendored Three.js bundle as the fallback the lock names, renders the frames in `N32b-44`'s pinned headless browser;
- `frob-worldmodel` imports the frames as a `synthetic` dataset with a digest, like any other clip set.

**What a render set is not (DESIGN; `ADR-WM-06`).**
- It is not an observation. ADR-SENS-01 says observations never come from a renderer or a viewer. Here nothing in a simulation (physics, sensor, policy, controller or shield) reads a render set, and a render set never enters a model identity.
- It touches no habitat. INV-HAB-02 governs the model identity's results, and the render-set assets are not a habitat's visual mesh.
- It claims no photorealism (NONGOAL-01). How close these frames come to real clips is exactly the quantity `UWM-09` measures.
- It decides nothing about closed loop. Feeding frames to a policy at every tick remains the owner's pixel-source decision (`N19b-23`, `N19b-24`, `N19bp2-01`). See Considerations.

Why now: a domain-gap reading on render sets at M2 tells the owner whether Three.js-class rendering is near enough for this backbone. That evidence would otherwise arrive at M6.

## Scope

In:
- `frob_worldmodel::renderset`:
  - planning: trajectories, labels, actor paths, the minimal-pair table and the scene specification;
  - import: frame reading, the degradation chain, alignment checks, digests and the manifest `frob.wm.renderset/1`;
  - checking a written set.
- The handler of verb `wm.render-set`, with modes `plan`, `import` and `check` (its row in `VERBS-wm`).
- Development-only Node tools, outside every Cargo build graph:
  - `tools/wm_render/scene.mjs`, the scene app. It reads the plan and draws frame `k` on request.
  - `tools/wm_render/capture.mjs`, the capture driver. It uses `N32b-44`'s launcher `viewer/build/browser.mjs`.
  - Two routes:
    - `plain`: the vendored Three.js r186 of `N32b-13`, `viewer/vendor/three-r186/`.
    - `f3d`: FrankenThreeD's `node tools/ingest/cli.mjs <app.html> --build-app <out> --route-webgpu-renderer --pack-html <set.html>`, run as a subprocess in its own checkout at the lock's revision.
- Frozen inputs in `fixtures/wm/renderset/`:
  - `families.toml`;
  - `camera.toml`: mount pose, field of view, wheelbase L, and the target model's input facts `width`, `height`, `fps_num`, `fps_den`, `num_frames` and `frame_stride`, copied from that model's `wm.load` manifest (`UWM-01`'s `input.*`) and recorded in the set manifest, so a set is rendered for one model's window;
  - `degrade.toml`;
  - the procedural asset kit `kit/`, generated in code: a road plane with a lane-marking texture, box cars and capsule pedestrians;
  - `assets.toml`, one licence record per optional public asset.
- This use's admission record of FrankenThreeD under `N33a-07`: a development-only subprocess renderer for render sets. An admission is never inherited, so `INT-F3D-01`'s record does not cover this use.
- `docs/adr/ADR-WM-06-render-sets-are-data.md`.
- `FROB-REF-519` `wm-renderset-invalid`, in `NWM-REF`'s registry.
- Unit tests and `scripts/e2e/wm_render_set.sh`.

Out:
- The policy camera (`N20a-28`) and any binding of frames to a sensor or a policy.
- The closed loop (`UWM-10`).
- The domain-gap verdict (`UWM-09`, which reads render sets).
- The probe and causal statistics (`UWM-02`, `UWM-08`). This bead's e2e runs them on a render set as a consumer.
- Any change in FrankenThreeD (upstream `FD-F3D-…` items).
- A dynamic ego before `ZOO-ackermann` (M3), simulated actors before `BD-421` (M6), and Gaussian splats (an option weighed in `N19b-24`).

## Technical approach

1. **Plan: families and exact labels** (`frob wm render-set --mode plan --families <file> --camera <file> --seed <u64> --out <dir> --key <k> --json`).
   - **Families:**
     - `cruise`: straight, v ∈ {2, 4, …, 40} m/s.
     - `turn`: v ∈ {5, 10, 15, 20} m/s with steer δ, radius R = L/tan δ (`KA-266`'s formula, wheelbase L from `camera.toml`).
     - `brake`: v₀ ∈ {10, 15, 20, 25} m/s, a_x ∈ {−2, −4, −6, −8} m/s², clamped at the stop.
     - `hazard`: a cruise with one crossing actor (car or pedestrian) on a constant-velocity path whose time to collision (TTC) is one of {1, 2, 3, 4, 6} s. TTC is the first time the actor's footprint enters the ego's swept corridor (ego width plus a frozen margin) with both velocities held constant. For an actor crossing perpendicularly at speed u from lateral offset y₀ toward a corridor of half-width w, while the ego at speed v is a distance x₀ from the crossing line, the actor enters at t = (|y₀| − w − r_a)/u (r_a the actor's radius); the plan places it so that this time equals the ego's arrival x₀/v and the TTC value. The collinear case (an actor standing 30 m ahead of an ego at 15 m/s) gives x₀/v = 2 s.
     - `static`: a cruise with no actor and no time input, used by the identity checks.
   - **Kinematics** are computed in `f64`, in one fixed operation order. Arc length is s_k = (v·k)/f with f = `fps_num`/`fps_den` from `camera.toml`; the pose is the closed-form arc of s_k at radius R (a line when δ = 0).
   - **Labels** per frame: pose, v, yaw rate ψ̇ = v/R, curvature κ, a_x, a_y = v²κ, actor poses, TTC, family and factor values.
   - **Feasibility:** combinations with |a_y| > 0.9·g, where g = 9.80665 m/s² (UWM-01's constant), are not planned and are logged as `infeasible`.
   - The plan is deterministic: the same inputs and seed give the same bytes.
2. **Minimal pairs.**
   - A pair is (base, variant). The two are identical in every frozen field except one factor.
   - `physics` pairs change `speed_scale`, `brake_ax` or `ttc`.
   - `nuisance` pairs change `sun_elevation`, `fog_density`, `surface_look` (dry or wet: roughness and clearcoat only, kinematics unchanged) or `actor_skin`.
   - The pair table is part of the plan.
3. **Scene app and routes.**
   - `scene.mjs` builds the scene from the plan and the kit with fixed render settings:
     - canvas at `camera.toml`'s `width` × `height`;
     - device pixel ratio 1 and antialiasing off;
     - no random source;
     - no time input except the plan's scene time.
   - The plan is inlined into the page as a JSON script block before packing, with its digest recorded; nothing is fetched (`N32b-44`'s launcher loads `file://` pages with networking off).
   - The capture driver awaits `window.__frobRenderSet.render(k)`, which resolves once frame `k` is drawn, then reads the pixels back and writes them as raw RGBA8 with a JSON header (`frob.wm.rawframe/1`: width, height, frame index, route, backend). No PNG is written, so the Rust side needs no image decoder: `import` reads the raw frames with a bounded reader (header ≤ 4 KiB, byte count = width × height × 4 exactly).
   - Both routes build the same scene graph. `scene.mjs` builds it renderer-agnostically and a small per-route shim constructs the renderer: `WebGLRenderer` from the vendored r186 bundle for `plain`, `WebGPURenderer` from `three.webgpu.js` for `f3d`. The shim fixes tone mapping, output colour space and exposure to the same values on both routes. Each set records the scene-graph digest (the serialised graph after load, before the first draw), and the two routes' digests for one plan must be equal.
   - On a feature outside FrankenThreeD's admitted subset, the `f3d` subprocess exits non-zero. The set records `route = "f3d"`, `f3d_refused = "<feature>"` and no frames.
   - The capture driver reads back which backend drew each frame (`backend = "f3d-webgpu"` or `"source-fallback"`, from the route's own report). If any frame of an `f3d` set was drawn by the source renderer, for example because the software rasterizer offers no WebGPU adapter, the set records `f3d_unavailable = "<reason>"` and no frames. The route never falls back silently.
4. **Capture.**
   - `N32b-44`'s launcher checks the binary hash, turns networking off, forces the software rasterizer and opens a fresh profile.
   - Each set records:
     - the browser name, version and hash, and the `tools/browsers.lock` digest;
     - the platform;
     - the route and the FrankenThreeD revision;
     - the scene-app and kit digests.
   - Motion blur: frame `k` is the average of `S` sub-frame captures at evenly spaced times inside the exposure. `S = 1` means no blur. Sub-frames are kept as captured; they are averaged on import.
5. **Import and degradation** (`frob wm render-set --mode import --frames <dir> --plan <dir> --degrade <file> --out <dir> --key <k> --json`; Rust).
   - Each step is optional, and its parameters are recorded:
     - the sub-frame average;
     - Brown–Conrady radial distortion r_d = r(1 + k₁r² + k₂r⁴). For each output pixel at distorted radius r_d, the undistorted radius r is found by safeguarded Newton iteration (Newton steps kept inside a bisection bracket, stop at |Δr| ≤ 1e-12), which converges because a (k₁, k₂) whose polynomial is not strictly increasing on the image's radius range is refused before any frame is read (`FROB-REF-802`, naming the field); the source is then sampled bilinearly;
     - keyed Poisson–Gaussian sensor noise, with key BLAKE3(set seed ‖ clip id ‖ k).
   - The steps run in `f64` in the order average, distortion, noise, with one final round-half-even to the integers 0..255.
   - Each clip is written as an `<f4` array of shape (T, H, W, 3) holding those integers, through `UWM-01`'s `.npy` codec, whose dtype allowlist is `<f4` and `<f8`. The integers 0..255 are exact in `<f4`, so a cast back to `u8` is lossless.
   - The set's `DatasetScope` is `synthetic`. Its licence set is the union of the asset licences, so `UWM-01`'s `WmMark` joins them into everything derived.
6. **Checks** (on import, and again by `frob wm render-set --mode check <set> --key <k> --json`). Each refuses with `FROB-REF-519` and the reason shown:
   - frame count differs from the plan: `frame-count`;
   - a label row or timestamp is misaligned: `label-misaligned`;
   - a renderer identity field is missing: `missing-identity`;
   - an asset has no admitted licence record: `asset-licence`;
   - a digest differs: `digest-mismatch`;
   - a pair's base frame, rendered twice in one session, is not byte-identical: `pair-noise-floor`.

   A clip shorter than a model's window is refused later by `wm.infer` with `FROB-REF-515`.
7. **Reproducibility record** (measured, never assumed; recorded as FACT on the set).
   - `bytes_reproducible_same_host`: a frozen sample of frames, re-rendered in a fresh session on the same platform.
   - `bytes_reproducible_cross_platform`: the same sample on the second platform of `tools/browsers.lock`, when that platform is available.
   - `pose_identity_bytes`: in a `static` clip with `S = 1`, the raw capture of frame k at speed 2v is byte-identical to the raw capture of frame 2k at speed v (before any degradation step, whose noise key depends on the clip and k). The poses are equal in `f64` by construction, because (2v·k)/f = (v·2k)/f exactly.

   A set whose same-host flag is false may still be read as a plain dataset, but its pairs are refused (`pair-noise-floor`). The identity of a set is its digest, whether or not it can be regenerated.
8. **Consumers, run by the e2e script on a render set** (`source = "render:<set digest>"`; no claim about real clips, which is `UWM-09`'s job):
   - `wm.infer` with the loaded release weights, or `UWM-02`'s fixture backend in CI;
   - `wm.probe-latent --mode decode` with exact labels. The label-noise variance is 0, so the reliability ceiling is 1.
   - Nuisance invariance: on each nuisance pair, the decoded-speed difference and its interval are reported;
   - `wm.probe-latent --mode causal` (`UWM-08`) with physics pairs as interchange sources.
9. **Switch-overs** (`related`).
   - M3: the ego can be a dynamic `ZOO-ackermann` episode. Its labels come from the `sim.run` transcript, under the same manifest. Test: `renderset_dynamic_ego_labels_from_transcript`.
   - M6: actors can be `BD-421` capsule actors.
   - If `N19bp2-01` funds `N20a-28`, its frames form a separate source and are never mixed into a render set.

## Acceptance criteria

- [ ] `wm.render-set --mode plan` is deterministic and its labels match their closed forms:
      - turn radius L/tan δ to 1e-9 relative (`KA-266`; L = 2.70 m, δ = 5° gives R = 30.861141 m);
      - braking from 20 m/s at −5 m/s² stops in 40.000000 m and 4.000000 s;
      - an actor 30 m ahead of an ego at 15 m/s gives TTC = 2.000000 s;
      - infeasible combinations are absent and logged.
- [ ] Every pair differs from its base in exactly one frozen field.
- [ ] The degradation chain:
      - with every step off, it is the byte identity;
      - distortion with k₁ = −0.2 and k₂ = 0.05 maps r = 0.5 to 0.4765625 exactly;
      - averaging constant sub-frames {0, 4, 8, 12} gives 6;
      - noise is reproducible under one key and changes under another.
- [ ] Every check in step 6 refuses its planted case with `FROB-REF-519` and the stated reason. A short clip is refused by `wm.infer` with 515.
- [ ] Both routes render the CI set on the pinned browser with equal scene-graph digests, or the `f3d` route records `f3d_refused` or `f3d_unavailable` without frames; an `f3d` set never holds a frame whose backend is `source-fallback`.
- [ ] The reproducibility record carries the three measured flags with the browser, platform and route identities.
- [ ] The manifest carries scope `synthetic` and the joined licence set.
- [ ] `cargo xtask check-deps` (`N33c-09`) passes with no FrankenThreeD crate in any graph.
- [ ] `ADR-WM-06` states the four "is not" rules of the Background.
- [ ] The admission record for this use validates under `N33a-07`.
- [ ] The e2e script passes, logging every step.

## Test plan

Unit tests in `crates/frob-worldmodel/tests/renderset.rs`, names fixed:
- `renderset_plan_is_deterministic`
- `renderset_turn_radius_matches_ka266`
- `renderset_brake_stop_closed_form`
- `renderset_hazard_ttc_closed_form`
- `renderset_infeasible_combinations_not_planned`
- `renderset_pairs_differ_in_one_field`
- `renderset_stride_poses_equal_exactly`: f64 equality over 20,000 random (v, f, k).
- `renderset_degrade_identity_chain_is_byte_identity`
- `renderset_distortion_known_point`
- `renderset_distortion_inverse_round_trip`: forward then Newton inverse returns r within 1e-9 over r ∈ [0, r_max] for the frozen k₁, k₂; a non-monotone (k₁, k₂) is refused.
- `renderset_frames_are_exact_f4_integers`: an imported clip read back through `UWM-01`'s codec and cast to `u8` equals the rounded `f64` result byte for byte.
- `renderset_rawframe_reader_bounds`: a header over 4 KiB, a byte count not equal to width × height × 4, and a frame index out of order are each refused.
- `renderset_camera_copies_model_input_facts`: `camera.toml`'s window, rate, stride and size equal the target manifest's `input.*`, and a mismatch is refused by `UWM-09`'s check as that bead states.
- `renderset_motion_blur_average_exact`
- `renderset_noise_keyed_reproducible_and_key_sensitive`
- `renderset_import_refuses_frame_count_519`
- `renderset_import_refuses_label_misaligned_519`
- `renderset_manifest_missing_identity_519`
- `renderset_asset_without_licence_519`
- `renderset_pair_noise_floor_519`: negative control, a planted 1-LSB jitter in a re-rendered base.
- `renderset_scope_synthetic_and_licences_join`
- `renderset_has_no_sensor_or_policy_path`: `cargo metadata` shows that `frob-worldmodel` depends on no sensing, control or simulation crate and on no image-decoding crate, and no public function returns an observation type.
- `renderset_dynamic_ego_labels_from_transcript`: switch-over test, from M3.

Node tests: `tools/wm_render/tests/*.test.mjs`. The scene app draws the same pixels for the same plan in one session, and the capture driver refuses a binary whose hash differs from the lock.

E2E: `scripts/e2e/wm_render_set.sh`.
- Header: `bead=UWM-12 milestone=M2 labels=worldmodel,renderset seed=1 needs=cpu,node,browser plants=frame-count,label-shift,pair-jitter,missing-licence`.
- The script sources `scripts/e2e/lib.sh`.
- Steps, each one NDJSON line with the step name, input digests, command, exit code and outcome:
  - `plan`
  - `capture-plain`
  - `capture-f3d` (or `f3d-refused` or `f3d-unavailable`)
  - `scene-graph-digests-equal`
  - `import`
  - `check`
  - `pose-identity`
  - `reproducible-same-host`
  - `reproducible-cross-platform` (or `platform-unavailable`)
  - `infer`
  - `probe-decode`
  - `nuisance-invariance`
  - `causal-pairs`
  - one step per plant, each expecting its refusal
  - `summary`
- The CI set is 2 clips of 16 frames each per family at 256 × 144.
- Exit 0 only when every expectation holds.

## Considerations

- **Rules.**
  - The four "is not" rules of the Background bind everything this bead writes. A render set never feeds a simulation, and nothing here is described as photorealistic.
  - FrankenThreeD stays a subprocess in its own checkout, on its own lockfile. `cargo = "never"` holds.
- **First use is M2, earlier than the lock row's `first_needed = "M3"`** (FACT: `franken-stack.lock` and `N33a-02` say M3 for `FD-F3D`). This bead changes the lock row's `first_needed` to `"M2"` in the same commit as its admission record, and `N33b-01`'s consistency test of the lock against the admissions must pass.
- **Gaps of the route are handled here or measured, not hidden.**
  - Lens distortion, motion blur and sensor noise come from step 5.
  - Rolling shutter and video compression are not modelled. HYPOTHESIS: dashcam compression is part of the gap. `UWM-09` measures the total gap, and an ablation over the degradation steps is cheap.
- **Cost.** A software rasterizer is slow. Set sizes are fixed in `families.toml`, and the full sets are run offline.
- **The two routes are also an ablation.** The same plan renders on both, so `UWM-09` can say whether the WebGPU route's shading narrows the gap.
- **Closed loop stays the owner's decision.** A render set is the first evidence for it. The options, for `N19b-23` and `N19bp2-01`:
  - (a) the plan's `N20a-28` at M6;
  - (b) FrankenThreeD as the rasterizer behind `N20a-28`'s declared exception. This holds only if it meets that bead's byte-determinism contract, and step 7's record is the first measurement of that.
  - (c) an external-camera lane whose frames are recorded by digest in the transcript. This needs an amendment of ADR-SENS-01 and is not assumed anywhere.

  Each option has a floor of about M3–M4: no car-like design exists before M3, and `N20a-28` needs M4 work.

## References

`UWM-01`, `UWM-02`, `UWM-04`, `UWM-08`, `UWM-09`, `UWM-10`, `VERBS-wm`, `NWM-REF`; `N14-KA` (`KA-266`),
`N14b-03`, `ZOO-ackermann`; `N32b-10`, `N32b-13`, `N32b-44`, `N33c-24` (`INT-F3D-01`), `N33a-02`, `N33a-07`, `N33c-09`,
`FD-F3D-01`; `N20a-28`, `N19b-23`, `N19b-24`, `N19bp2-01`, `BD-420`, `BD-421`; ADR-SENS-01, ADR-SENS-06, ADR-HAB-04,
INV-HAB-02, NONGOAL-01; FrankenThreeD `README.md` and `tools/ingest/THREE_RENDERER.md` at the lock's revision.
