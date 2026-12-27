# FrankenRobotics.com

The marketing site for FrankenRobotics, plus a reader for the plan in `../COMPREHENSIVE_PLAN_FOR_FRANKEN_ROBOTICS.md`. The home page shows what the lab does in six chapters with interactive figures. The reader at `/plan/` holds every section and appendix, cross-linked and searchable.

The home page sells the project: it says what FrankenRobotics does, in plain words, and that it is in design. Caveats, open questions and the evidence behind each number belong in the plan. Each figure opens with one line saying what to do with it and a tag, "Interactive" or "Worked example".

## Build and preview

Run these commands in `web/` with Bun installed.

```sh
bun install --frozen-lockfile
bun run dev
```

`bun run build` reads the plan, writes static pages to `out/`, indexes them with Pagefind, and then checks every internal link, the share cards, search coverage and the Markdown download. Pages can be read with JavaScript disabled. The story and construction catalogues are extracted from §7 and §10 while building, and the build stops if either section changes shape.

`bun run test` type-checks the site, runs the offline kitchen recording tests with Node.js 20 or newer, then runs the patrol, shift, figure and simulation tests with Bun. In `web/`, use `bun run test:recordings` for the recording tools, `bun run test:patrol` for the controller replay or `bun run test:shifts` for shift planning and analysis. All three run without Chrome or model weights.

The shift tests run a short world simulation, check that interrupted batches resume without losing results and verify which measured ranges apply to a partial shift. They also check multi-line commissary staffing and the wet-floor analysis. To run just the friction checks from the repository root, use `bun test ./tools/kitchen_demo/friction_sweep.test.ts`. These tests check the frozen results and exercise the analyzer on small constructed logs. A new world sweep is exploratory and leaves the original verdict unchanged.

The patrol tests cover docking, transfer and reducing a failing world replay to a smaller example. The controller tests feed two camera windows to the replay command and measure when the simulated robot first changes course. They also check that the command rejects stale, incomplete or mixed predictions. From the repository root, use `bun test ./tools/kitchen_demo/verify_control_response.test.ts`. Keep the leading `./` to select the file directly. On macOS with Bun 1.4.0, searching from the root by filename can fail with `EBADF` before the replay starts.

The replay tests use the December 12, 2026 simulator recordings in [fixtures/wm/kitchen](../fixtures/wm/kitchen/). They check the saved clearance labels against each service window and the merged wet-floor study against the measured pairs. They also check that a truncated recording publishes nothing and a duplicate batch leaves the previous report intact. Replaying these files does not run inference or validate physical robots.

With Google Chrome installed and a preview running, `bun run smoke` mounts every figure and exercises the controls, the palette, search, the share cards and the phone layout. Supply a URL to check a deployment.

## Run the kitchen with BADAS

[Open the 3D kitchen](https://frankenrobotics.com/kitchen/). On phones the kitchen uses WebGL 2 and starts the simulation and robot cameras with BADAS paused. If the scene won’t load, [open the live 2D patrol](https://frankenrobotics.com/kitchen/patrol/). It runs without WebGL or WebAssembly.

BADAS predictions require WebGPU. The interactive kitchen downloads about 936 MB of model data on first use (42 parts in schema `frob.badas.webgpu/3`, executed by a fused Pure-WGSL 40-layer ViT-g encoder with hardware 8×8×8 FP32 subgroup-matrix kernels and a portable WebGPU 1.0 fallback). Phones and browsers reporting Data Saver wait for **Load BADAS 3.0**. The kitchen runs during the download. **Pause BADAS** releases the worker and its GPU buffers. **Cancel download** keeps verified pieces for the next attempt. Start with `?badas=off` to run the kitchen without a model download.

To serve the same assets locally, install the site dependencies and run the launcher from the repository root.

```sh
tools/kitchen_demo/run_demo.sh --robot optimus
```

The browser download and the local build cache use separate storage. A cold build needs 4,114,473,074 bytes for the reference and notices, then 935,772,293 bytes for the compact Pure-WGSL export, plus room for the web files and runtime. Each installation checks free space on the cache and site volumes. The installer verifies cached files by SHA-256 and reuses intact pieces. A shared filesystem normally lets the site hard-link the cached files. Budget another 5.05 GB for copies on a separate volume or a filesystem without hard links.

Set `FROB_BROWSER_CHECKPOINT_CACHE` to the cache directory and `BIG_SCRATCH` to a volume with room for a fresh preview. To leave extra space free on each volume, set `FROB_CHECKPOINT_RESERVE_BYTES`. To serve a working build without installing anything, use `tools/kitchen_demo/run_demo.sh --site-root web/out --robot optimus`. An unsuccessful download leaves the old site in place. Successful normal builds retain the displaced output under `web/.wrangler/`.

The launcher rebuilds when its sources are newer than the built site. Use `--site-root PATH` to serve a specific build. Choose a body in **Robot catalog**, click **Add to kitchen**, then use **Inspect** for a close view or **Eye POV** to ride its camera. Clicking another robot switches the eye monitor, model display and actuator telemetry to that body. A newly installed body starts a fresh camera history.

### Native research bridge

The optional Rust research bridge uses the local Python checkpoint worker. Set `BADAS3_PYTHON` to the interpreter with the BADAS dependencies and `BADAS3_MODEL` to the released checkpoint directory. Select the compute device explicitly when needed:

```sh
tools/kitchen_demo/run_demo.sh --native-bridge --wm-mode nexar-hf --wm-device cuda:0
```

`--wm-device` overrides `BADAS3_DEVICE`; the default is `auto`, which chooses CUDA, then Apple MPS, then CPU according to PyTorch availability. The other accepted choices are `cpu`, `mps`, `cuda`, and `cuda:N`. Worker descriptions, predictions and `/api/health` report the actual device, including the CUDA ordinal. Native prediction sources are `badas3-cpu`, `badas3-mps`, or `badas3-cuda`. Synthetic mode always reports `synthetic` on CPU. These options apply only to the research bridge; the catalog kitchen continues to run BADAS on the visitor's device.

### Kitchen service

The family-service shift starts with minestrone and macaroni for 25 guests. Two FrankenSim cooks, Optimus Gen 2, a Unitree G1 and the arm-equipped quadruped work from raw storage. Choose **Minestrone and lemon broccoli** in **Menu** to add the side dish, or pass `--menu soup-and-broccoli` to the launcher. **Crew** starts a repeatable mixed or cooks-only shift. Expand **Stations, temperatures and labour** to see assignments, cooking temperatures and elapsed work. **Advance cooking** runs the food clock while the parked crew waits for an unattended process. It stops at the next actionable task.

Interactive browser sessions default to stock Three.js WebGL2 so the 3D scene runs smoothly alongside on-device BADAS WebGPU compute without contending for the WebGPU queue. Pass `?renderer=webgl` to use FrankenThreeD interactively (`?evaluation=lockstep` keeps FrankenThreeD by default for reproducible evaluation harnesses). [Follow Optimus in the kitchen](https://frankenrobotics.com/kitchen/?robot=optimus).

Minestrone includes chilled vegetables, washing and knife prep, separately cooked and drained pasta, three timed soup stages and five family serving dishes. The broccoli side starts with frozen florets, crosses the thawing transition, then steams, drains, receives fresh lemon dressing, and moves through hot holding. Labour times and estimated vessel heat losses are scenario parameters. Completed shifts of the same menu record paid crew time and the robot operating cost that would break even on saved cook hours. [USDA adult minestrone](https://fns-prod.azureedge.us/sites/default/files/resource-files/Minestrone%20Soup%20As%20Vegetable%2025%20Servings.pdf) · [Ohio lemon broccoli, page 25](https://web.archive.org/web/20240629030310id_/https://education.ohio.gov/getattachment/Topics/Other-Resources/Food-and-Nutrition/Resources-and-Tools-for-Food-and-Nutrition/Menus-that-Move/ES_Spring_Recipes.pdf.aspx#page=25)

The kitchen-lab chef assets each have 29 bones. The renderer poses each skin from the same accepted skeleton that supplies 15 moving collision capsules. The 3D contact layer sweeps robot links, staff, fixtures and payloads through each proposed step. When the chef draws the blade down into the raw carrots, its accepted motion drives FrankenSim’s carrot cut model. The service panel shows the stroke count, the model force on the latest cut, and the accumulated fracture work. The model uses a reference carrot cross-section. Bulk pot energy, robot base dynamics and geometric contact shapes also use approximations.

The pass has an 885 W thermostatic shelf. The seated pans share its available heat. The meal counter weighs each portion as it leaves the serving utensil. The crew divides the finished batch among 25 guests. The serving panel also shows how many 8½ oz adult soup portions that batch would yield. To watch plating from the first ladle pickup, select **Cooked pans at the pass** under **Starting inventory** and restart service. That shift begins with hot soup and macaroni at 65 °C, empty bowls and zero elapsed labour. The broccoli menu also starts with a pan of dressed florets. The comparison of paid crew hours uses shifts that start with **Raw ingredients in storage**. [Heated shelf specification, page 4](https://www.hatcocorp.com/cms/SPECSHEETS/000000025276887-00003-20170901.PDF#page=4)

Run these checks from the repository root. The first opens the built kitchen in Chrome and verifies a cold-storage delivery. The second watches the cook portion the three hot components into family bowls and return the ladle. The last runs the raw-start shift at 30 Hz with the same equipment, crew and contact geometry. Use `--mode human` for a cooks-only shift. Its hours come from the accepted shift. A service that stalls exits with its last assignments and contacts.

```sh
bun tools/kitchen_demo/verify_service_scene.ts --site web/out --job produce --seconds 35
bun tools/kitchen_demo/verify_service_scene.ts --site web/out --opening pass --complete --speed 2 --timeout 420
scripts/lib/envelope.sh run --class E0 --cores 2 --mem-gib 4 --wall-s 1500 -- \
  bun web/src/kitchen_service_mechanics.ts --complete --interval 90
```

To study robot sharing, run `bun tools/kitchen_demo/commissary_shift.ts` from the repository root.
Three 25-cover minestrone lines start 90 seconds apart. Each has its own pots and cooks.
Two supply robots share a receiving door. The recipe simulation uses thermal gates and floor routes
at 0.6 m/s. It omits articulated contact and traffic between workers.

Each JSON line pairs a cooks-only shift with a robot-assisted shift at the same assumed labour times.
Job and deployment timestamps use seconds from the first line’s start. The last record gives break-even
bands as percentages of one cook’s hourly cost across ten seeded labour draws and three bracket cases.
The staffed basis counts paid cook time. The active basis counts time on assignments, including travel
and delays. Both charge robots until they return to receiving. The continuous comparison charges the same
robots through the entire shift, including idle time. These ranges describe sensitivity to assumptions.

During service, the contact solver sweeps the shapes of every held pan, tray and utensil against the cook’s upper and lower torso between accepted poses. A cook can back away from contact and continue with the same grip. The mechanics replay independently measures clearance at the accepted poses and records the closest pair of shapes, recipe step and time for every held prop. Add `--check-torso-clearance` to fail the replay if penetration exceeds one micrometre. The final JSON includes the number of overlapping ticks even when the check fails.

Optimus Gen 2 uses the same articulated body on the landing page and in the kitchen. It has two head-mounted lenses and 11 moving joints in each hand. The renderer articulates 42 coordinates. FrankenSim steps the whole-body dynamics of Optimus, G1 and the arm-dog in the default kitchen. Link masses, actuator assignments and the 63 kg Optimus total are simulation parameters. The exterior follows Tesla’s Gen 2 demonstration and scale figure. [Gen 2 demonstration](https://www.youtube.com/watch?v=cpraXaw7dyc) · [Tesla scale figure](https://shop.tesla.com/product/tesla-bot-action-figure)

The Unitree G1 is drawn from Unitree’s own description of it: `g1_29dof_rev_1_0.urdf` and its meshes in [unitreerobotics/unitree_ros](https://github.com/unitreerobotics/unitree_ros/tree/de7f712acbe0b9dde77ca4e1c35183396c2a9b82/robots/g1_description) (BSD-3-Clause). Its 29 joints sit where the URDF puts them and stay inside its limits. `g1Card` in `src/figures/g1.ts` gives physics the URDF’s 33.3 kg of links, their centre of mass and yaw inertia, and each joint’s torque and speed limits. The meshes are simplified to within 0.7 mm into `static/figures/g1.bin`, with Unitree’s licence beside it, and load only when a G1 is shown. To bake them again from a checkout of unitree_ros, run `bun src/bake-g1.ts <unitree_ros>/robots/g1_description <commit>` in `web/`. It rewrites the pack, the licence and `src/figures/g1_model.ts`.

The worker uses `empiricearth/badas-3.0@3.10.0`. The site installer verifies the 42 original FP32 graphs, then packs the six large matrices in each of the 40 encoder layers into K-axis grouped asymmetric 7-bit weights (group size 128, FP16 min and scale) and compresses `stem.onnx` and `heads.onnx` with per-channel uint8 `DequantizeLinear` (schema `frob.badas.webgpu/3`, 935,740,312 graph bytes across 42 parts). All LayerNorms, biases, 3D RoPE, FlashAttention-2, exact GELU, residuals, stem and heads execute in FP32 precision.

The Pure-WGSL encoder (`web/static/kitchen/badas_wgsl_engine.mjs`) keeps all 40 layers resident on a dedicated WebGPU device, automatically uses hardware 8×8×8 FP32 `subgroup_matrix` kernels where supported (falling back to portable WebGPU 1.0 tiled FP32 kernels otherwise), yields every 5 layers to keep 3D rendering fluid, and sizes activation scratch for single-camera realtime mode (`B=1`, 147 MiB scratch) or multi-camera lockstep batches (`B<=4`). Schema `frob.badas.webgpu/2` (`badas_encoder.mjs`) and `frob.badas.webgpu/1` (FP32 reference) remain supported in the worker.

The corrected FP16 scale and minimum conversion changes the compact manifest to `a17eb567…`. A paired Chrome WebGPU replay on loopback compared this export with FP32 in separate fresh contexts. On 64 archived clips (`verify_badas_quantization.mjs --check-cache`), FP32 and Q7 took 35.95 s and 8.73 s to load, respectively. Median warm inference took 10.12 s and 1.00 s. Q7 reloaded from Cache Storage in 2.23 s without transferring weights and fetched only layer 2 after a one-byte corruption.

Both workers chose the same trajectory mode on all 64 clips and the same risk band on 63 (98.44% joint agreement). Selected paths differed by 7.30 mm on average over 6.4 s. Q7 retained all 139 FP32 visual brake requests. On the one divergent clip, risk rose from 0.629 to 0.657 across the 0.65 threshold, adding 63 brake steps.

On 24 further simulator clips with recorded future motion (`--check-motion`), Q7 matched all mode and risk decisions, retained all 72 FP32 brake requests and added two steps. Mean displacement error over 6.4 s was 0.3940 m for Q7 and 0.3924 m for FP32 (+0.41%). Constant body twist scored 0.3519 m on the same clips.

The first site build still needs the 4.11 GB reference. Set `FROB_BROWSER_CHECKPOINT_DIR` to the directory containing its pinned `manifest.json` and parts to work offline with runtime and license files already cached. The installer caches the compact release separately. `?badas=fp32` selects the reference in the browser. Existing `?evaluation=lockstep` URLs also use FP32. Use `?evaluation=lockstep&badas=webgpu` for the compact model on the same clock.

To reproduce the compact export separately, install the web dependencies and run `node tools/kitchen_demo/quantize_browser_badas.mjs --source "$FP32_DIR" --out "$COMPACT_DIR"` from the repository root. The output directory must be new. The default `--schema frob.badas.webgpu/3 --bits 7 --block 128` reproduces the manifest digest pinned in `web/src/kitchen/weighted_camera.ts`.

To check the application pin without using a cached compact model or writing another export, run `KITCHEN_COMPACT_TEST_SOURCE="$FP32_DIR" bun test web/src/weighted_camera.test.ts -t 'fresh FP32 export'` from the repository root. It repacks the reference and checks the manifest digest, precision, graph bytes and complete installed size.

The local BADAS worker takes 16 onboard RGB frames at 8 Hz of simulation time from each robot. At the final exposure it supplies that body's measured planar speed to BADAS with `speed_source="sensor"`. BADAS uses the current speed to integrate and rank six candidate paths. Each 100 ms interval of the selected mode supplies longitudinal acceleration and signed curvature. The kitchen controller uses the interval corresponding to the current simulation time, computes its forward-speed and heading references, and applies the robot's speed and contact limits. The road-trained trajectory head describes forward motion along a curve. Independent lateral translation and rotation in place are outside its motion model.

An articulated walker travelling at least 0.04 m/s blends a **slower** selected speed into its bounded SE(3) route command when visual risk is below 0.35 and acceleration is above −0.5 m/s². The weight starts at the selected mode’s probability and rises linearly to 100% at risk 0.35. This is a control heuristic for slow walking. A mode probability describes the vehicle trajectory head’s preference among six paths. It cannot establish whether walking is safe. Stronger braking and higher risk retain the full forward limit. An initially stationary robot can creep at up to 0.04 m/s on a clear zero-speed forecast. Precision docking uses its own stance controller.

Live cameras take turns. Each keeps its own speed, activation history and newest consecutive clip. A robot gets its result as soon as its own pass finishes. Selecting a robot shows its eye view, measured speed, six trajectory modes, selection probability and 16 groups of pooled channels. **Applied** identifies the input frame and first control tick that used the prediction. Switching views preserves the other robots’ histories and control. **Station camera** brings the cooler, cutting board and ranges into close view as the crew moves food through the kitchen.

BADAS receives onboard images and measured speed. The SE(3) navigation controller combines its selected forward motion with the route and fixed kitchen map. The independent safety shield uses the simulator’s dynamic geometry, including people and other robots. To measure what vision contributes, hold the route, roster and shield fixed and compare task completion, clearance, contacts and shield interventions with the camera proposal enabled and disabled. A transfer test needs synchronized real video and odometry, a calibrated camera mount, and a replay of the same path in the reconstructed scene.

The live shift uses nominal SE(3) control during startup, after a worker failure or when a prediction falls more than 32 frames behind its camera. **Retry model loading** reuses verified weights and starts a fresh clip for each robot. Lockstep evaluation waits for the model and every synchronized camera batch, including after a worker failure. The renderer badge shows frames per second and the measured ratio of simulated time to wall time.

To compare exports, supply the two digest-named directories from a built site and a recording from `capture_eye_trajectory.mjs`. The comparison runs both workers in fresh Chrome contexts with identical RGB frames and sensor readings. It checks clip identities, reports loading and inference times, path differences, speed and risk drift, and fails below 95% agreement on the combination of selected mode and risk band. Agreement measures fidelity to FP32. The trajectory tests below measure accuracy against executed motion.

```sh
node tools/kitchen_demo/verify_badas_quantization.mjs \
  --source "$FP32_DIR" --candidate "$COMPACT_DIR" --capture "$CLIPS" \
  --runtime "$SITE_ROOT/kitchen/badas-runtime" --check-cache
```

The test server counts the response bytes for each model part and reports the manifest size separately. With `--check-cache`, the test starts another worker in the same browser context and requires zero weight downloads. It then corrupts one cached layer in that isolated context and checks that the worker fetches just that layer. The comparison includes steering, acceleration, target speed and visual braking for all 64 steps of each selected plan. Each entry in `brakeChanges` identifies the clip (starting at 1), the step (starting at 0) and the risk and acceleration on both sides of the change.

For recordings made with `capture_eye_trajectory.mjs --world-safety`, add `--check-motion`. Repeat `--capture` for multiple files, up to 32 clips per batch. The Python 3 and NumPy reader from `score_eye_trajectory.py` validates each clip before inference. The test measures both exports and the constant body twist forecast against the same 64 accepted positions at 100 ms intervals. It reports the mix of motion types and fails if the compact model's mean displacement error exceeds the FP32 mean by more than 5%. Use `evaluation=lockstep&cameras=selected&cameraPolicy=observe` when recording a seeded patrol to keep the forecasts from changing the reference path.

To score the full schedule in one comparison, use `--check-patrol` with one `--capture` per robot and seed. This runs the motion checks with one four-clip batch per file. Before inference it checks all 27 runs for missing or repeated windows, changes to the world or camera, and signs that the robot used a forecast during the observation. The output includes agreement per robot and the overall score.

We replayed the [seeded patrol schedule](../tools/kitchen_demo/badas_baseline_plan_seeded_v3.json) with the compact export pinned above. Optimus, G1 and the arm dog each ran nine seeds. Each recording supplied four distinct clips ending at ticks 124, 396, 668 and 940. The 108 windows included 81 straight segments, 14 lateral movements, 10 turns and 3 stationary periods.

Headless Chrome 159 on an Apple M5 Ultra ran FP32 first and the compact model second, each in a fresh browser context. Each model loaded once over loopback and made 108 predictions. The first two timings are single observations. The warm timing is the median of the remaining 107 predictions. Internet bandwidth affects download time, and live rendering competes for the GPU.

| Measurement | FP32 | 7-bit weights |
| --- | ---: | ---: |
| Graph bytes fetched on first use | 4,114,094,731 | 935,740,312 |
| Weight and graph requests | 204 | 42 |
| Cold start to worker ready | 23.68 s | 7.86 s |
| First prediction | 8.91 s | 1.73 s |
| Subsequent prediction | 10.96 s | 1.25 s |
| Mean displacement error over 6.4 s | 0.5332 m | 0.5412 m |
| Mean endpoint error at 6.4 s | 1.088 m | 1.100 m |

Constant body twist was closer to the executed motion, with 0.377 m mean error and 0.792 m mean endpoint error. Quantization increased mean displacement error by 1.50%. The compact model matched the FP32 path choice and risk band on 104/108 patrol clips (96.3%). Optimus matched on 35/36 clips and the arm dog on 36/36. G1 matched on 33/36 (91.7%), below the 95% target for that subset.

The two models also agreed on 24/24 motion clips and 63/64 archived service and patrol clips. Across all 196 distinct clips they agreed on 192 path choices, 195 risk bands and 191 paired decisions (97.4%). The largest path change moved the selected path by 1.35 m on average.

Above 0.65 risk the controller checks for nonpositive acceleration before applying the visual braking limit to a robot carrying nothing. The compact model retained all 333 FP32 brake requests and added 67. One archived clip accounts for 63 of the additions. Its risk rose from 0.629 to 0.657, crossing the threshold. These are differences in the predicted plans. Actual braking also depends on when a plan arrives, whether it is still current and what the robot carries. The replays establish neither closed-loop control benefit nor safety.

With the launcher running, this check clicks through from the landing page in Chrome, follows two camera clips into the controller, and checks camera switching on the active service fleet.

```sh
node tools/kitchen_demo/verify_weighted_camera.mjs --from-catalog --robot optimus \
  --renderer WebGL2 --physics rust-wasm-delassus-frob-lie
```

Add `--live-start` to delay the first model request and verify that physics and the eye preview advance before the weights arrive. It also checks two fresh control applications per camera, pausing after inference, mobile cancellation, desktop Data Saver and the response to a corrupt manifest. Add `--peer quad-arm --video kitchen-camera.webm` to record Optimus, switch to the arm-dog, and watch a fresh prediction arrive through the dog's eye view.

To follow the arm-dog delivering soup base from the pantry, use the port printed by the local launcher. Chrome measures each robot’s camera frames and checkpoint outputs, the next control tick, the applied steering change, travel and motor power during the assignment.

```sh
bun tools/kitchen_demo/verify_service_scene.ts \
  --url 'http://127.0.0.1:18795/kitchen/?robot=quad-arm' \
  --checkpoint --job base --follow quad-arm-01 --timeout 550
```

The original patrol has a controlled physical replay. This command runs the same predictions through two initially identical patrol fleets on the same fixed clock, with the model disabled in one. It measures the first divergent tick and the largest physical position and heading differences. Supply the port printed by the launcher.

```sh
node tools/kitchen_demo/verify_weighted_camera.mjs --robot optimus \
  --url 'http://127.0.0.1:18795/kitchen/?scenario=patrol&robot=optimus' \
  --renderer WebGL2 --physics rust-wasm-delassus-frob-lie --compare-motion
```

For a closed-loop comparison, start the trained launcher and run the paired patrol. Each arm starts from the same pose and route. Both run the checkpoint on their own subsequent images. One arm observes the proposals, and the other applies them behind the same safety shield. The evaluator checks the first RGB clip and inference identities, then reports goal progress, minimum clearance, shield activity and sampled bumper force. Omit `--hazard` for the dry patrol, or choose `wet_floor` or `speedrack_aisle`. Eight windows span 16 simulated seconds.

```sh
node tools/kitchen_demo/evaluate_camera_policy.mjs \
  --url 'http://127.0.0.1:18795/kitchen/' --robot optimus --windows 8 --hazard wet_floor
```

The paired study in `tools/kitchen_demo/paired_study_plan.json` was registered before it ran: seeds 1 to 16 for each of three hazards, on planar physics with ground-truth speed. Four seeds start with a robot obstructed and are excluded by the plan's rule, which leaves 12 pairs per hazard. Differences are applied minus observed, with 95% bootstrap intervals.

| Hazard | Least clearance, observed | Least clearance, applied | Difference (m) | Goal progress difference (m) |
| --- | --- | --- | --- | --- |
| none | 0.077 m | 0.200 m | +0.122 [+0.051, +0.207] | -0.83 [-1.50, -0.33] |
| wet_floor | 0.008 m | 0.191 m | +0.183 [+0.106, +0.266] | -0.80 [-1.16, -0.46] |
| speedrack_aisle | 0.107 m | 0.162 m | +0.055 [+0.018, +0.106] | -0.25 [-0.41, -0.12] |

Applying the controls keeps more clearance over the same 16 seconds, and the robot gets less far. The study does not show that it avoids obstacles better over the same ground: a check added after the results changes sign depending on whether the two runs are matched by path driven or by goal progress. No effect on contact was detectable, and no robot fell. The negative control, which sends zero risk and full speed on the same schedule, had no detectable effect on least clearance. The three hazards reuse the same seeds, so they are not independent replications. These are simulation results and make no claim about a real robot.

A second run of the same plan, after the equipment dials were painted the same on every page load, repeated the none and wet_floor rows to the digits shown. Its speedrack_aisle batch stopped twice, at seeds 1 and 8, because the negative control's first images differed slightly from the other arms' (at seed 8, in one pixel of a distant robot's outline), and the runner refuses such a pair. The seven seeds it finished match the first run.

Open `/kitchen/?seed=3&robot=optimus&hazard=wet_floor` for a repeatable patrol. A seed selects
the robot starts, waypoint order, dispatch delays, rack and grease locations, and which fitted
door opens when you choose `hazard=door`. The hazard switch is independent of the seed, so
you can remove the hazard and repeat the same start. Reset restores the requested hazard.
The ranges in `src/kitchen/patrol_world_family.ts` are assumptions. A blocked start is
reported before the first camera frame and never resampled.

Pass the same unsigned 32-bit `--seed` to `evaluate_camera_policy.mjs` or
`capture_eye_trajectory.mjs`. Each patrol record includes the seed, active hazards and a SHA-256
hash of the family definition. Seeded runs step FrankenSim synchronously on the page to keep camera
timing reproducible. Omit the seed for the original patrol.

To measure what changes when an obstacle appears, run the following from the repository root
against the same trained kitchen. Use a new filename for each run.

```sh
node tools/kitchen_demo/capture_hazard_twins.mjs \
  --url 'http://127.0.0.1:18795/kitchen/' --out twins.jsonl \
  --robot optimus --seeds 0,1,3,7,8 --toggle-tick 16
```

For each seed the recorder reuses one clean patrol as the reference for the rack and the seeded
door. Use `--hazards speedrack_aisle,door,wet_floor` to include the contact-friction experiment.
The switch follows the exposure at the chosen tick. At tick 16 this leaves five identical input
frames, including tick zero. Each arm runs the trained checkpoint and applies its own prediction.
The recorder checks the images sent to the worker against the recorded bytes and rejects changes
to the physical or camera history through the switch.

Two adjacent `eye-trajectory.v1` lines share a `pair_id`. New pairs include the SHA-256 of the
world WASM loaded by the browser and its moving-contact capability in that ID. The recorder
rejects different world binaries across the two runs. Keep a seed together when splitting the
dataset. The origin's active hazards appear in `source.patrol_world`. The `counterfactual` object
records the switch, the first differing RGB tick (null if none), both risks, the selected 64-point
predictions in each robot's own frame and the hazard-minus-clean differences. The executed future
covers one second. Clearance and projected time to collision use floor footprints. A null TTC
means no projected intersection in 6.4 seconds, so the difference is null if either estimate is
absent. Collision counts use the simulator's 20 N non-self contact threshold. These labels
stay out of the model inputs. A risk change alone does not establish that
the controller improved.

Run `node tools/kitchen_demo/capture_hazard_twins.mjs --analyze twins.jsonl` to recheck
the recorded images and read the executed motion beside each prediction difference.
For the default switch the post-intervention metrics cover ticks 17–92. The analysis also
splits this into ticks 17–60 before prediction and 61–92 with the first prediction available.
The 6.4 s TTC projection extends past the one second of observed response. Patrol clearance
uses the accepted rack and door poses. TTC projects their measured motion to the travel
limit and holds a blocked fixture at its stop. Route planning reserves the full swept area.
The dashboard's **Shield gap** includes that reserved space. Each new pair checks camera
clearance against the world reading's disc clearance at every exposure after tick zero.
Negative values mean that the footprints overlap. Only a mismatch or invalid reading fails this check.
On replay, `camera_clearance` compares the nine saved labels per arm (the clip
origin and eight future frames) with those readings. Older images can carry the shield's
earlier estimate. Check `mismatch_ticks` and `max_error_m` before using their labels.
Replay leaves the recording intact and computes safety metrics from the mechanical ticks.
With `moving_box_support: true` native contacts follow the moving fixtures. With `false`
the legacy module inserts the destination or swept box immediately. Older recordings
without a captured binary report `null` for `world_sha256` and `moving_box_support` on replay.
Read `safety_scope` for the assumptions of each recording. The bumper field identifies
whether contact detection used an outer tick sample or the peak over substeps.
`model_samples` counts future camera samples using prediction 16 in the clean and hazard
runs respectively, out of eight each. The final offset measures the difference between
displacements in the two local body frames over one second. The obstacle can also affect
the safety controller, so this is a paired scene experiment, not a model ablation.

To save a training example, record the selected robot's eye and its subsequent executed motion. The recorder writes 16 RGB exposures at 8 Hz with a future trajectory in the chassis frame of the final exposure. Forward displacement, lateral displacement and yaw are independent labels. The default future horizon is one second. This example requests two seconds.

```sh
node tools/kitchen_demo/capture_eye_trajectory.mjs \
  --url 'http://127.0.0.1:18795/kitchen/?scenario=patrol&robot=optimus&renderer=webgl' \
  --robot-id optimus-01 --future-frames 16 --out kitchen-clips.jsonl
```

**Speed at exposure.** The default is ground truth, the horizontal speed accepted by the simulator. The camera HUD names the source. Both sources use the BADAS `sensor` input. For compatibility, a recording without `source.speed_source` means ground truth. The world scorer checks it against the recorded velocity at every exposure.

Use `?speed_source=odometry` in the browser or `--speed-source odometry` in the recorder to estimate speed on the same control path. With `--robot-id`, this selects one camera in lockstep. World-mode G1, Optimus and the arm dog estimate speed from loaded feet relative to the centre of mass, with heading compensation. The estimate can be wrong on a slipping floor. It holds the last supported speed for up to 125 ms of lost support and stops on a stale reading. Wheeled bases use simulated wheel travel including slip. Planar legged robots and snakes lack independent encoders. The recorder rejects those combinations. Add `--speed-noise-std-mps 0.05` to perturb each reading with repeatable Gaussian noise keyed by patrol seed (zero if absent), robot and tick, clipped at zero. Noise defaults to zero.

To measure sensitivity to speed alone, use the same pixels and the same recorded future for both forecasts.

```sh
node tools/kitchen_demo/capture_eye_trajectory.mjs \
  --url 'http://127.0.0.1:18795/kitchen/?scenario=patrol&robot=g1&renderer=webgl' \
  --world-safety --seed 3 --robot-id g1-01 --speed-source odometry --out g1-eye.jsonl
python tools/kitchen_demo/score_eye_trajectory.py --model-dir "$BADAS_MODEL_DIR" \
  --scratch-dir "$PRIVATE_SCRATCH" --device mps --compare-ground-truth-speed g1-eye.jsonl
```

Each window reports all 16 sensor readings, their signed errors (sensor minus truth) and mean absolute error in m/s. BADAS uses the last speed. The comparison reports the change in the selected mode’s mean displacement error over 64 future positions relative to using the true final speed. A positive fraction means a worse forecast. The fraction is null for a perfect reference. Constant twist always uses the simulator’s three velocity components. This paired replay tests forecast sensitivity. To evaluate navigation, run each controller from the same start and let its commands change the future.

Add `--calibration-dir private-clips` to also write each 16-frame input as a paired-replay JSON manifest and a local RGB8 NumPy array. The manifest names the kitchen scene's Z-up world frame and the accepted robot chassis frame `base_link`. Each exposure includes simulator odometry, its timestamp, and the moving optical mount in metres and XYZW quaternions. Pinhole intrinsics use pixel centres and right/down/forward camera axes. The manifest records the SHA-256 of the complete RGB file. Both files are private to the recording user.

The default manifest declares a simulated camera. When recording a replay of a specific reference, pass `--replay-of reference.json` to bind the replay to that reference's file digest. The paired reader in `scripts/workers/nexar_wm_paired_replay.py` checks the two captures' frames, clocks, intrinsics and poses. A physical comparison requires a separately calibrated, synchronized physical recording in the same frames.

Add `--world-safety --robot-id optimus-01` to record the executed 6.4-second path and safety observations after each of the 16 original RGB exposures. The recorder selects the synchronous FrankenSim world (`physics=world&worldThread=page`), which supports Optimus, G1 and the arm dog. Each 31.25 ms camera tick sends seven or eight whole 4 ms control periods to the world. Rounding the cumulative clock keeps the two within 2 ms after initial settling. Each `rounded-4ms` label retains both clocks and waits 205 ticks to cover the 6.4-second horizon. The scorer also accepts historical fixed-step clips, which typically needed 200 ticks. A change of clock, camera generation, world rebuild or gap discards the unfinished examples.

World captures report the safety specification in `label_spec.id` and `label_spec.b3` on each clip and in the command summary. The recorder restarts an unfinished window if either value changes and refuses to write two specifications to one file. The scorer checks all 16 frames against the clip and preserves the pair in each scored window. It also reads older clips with the same pair on every frame or with no specification anywhere. The latter stay unversioned. Recordings carry `reality: no-claim`.

The JSONL record's `world_safety.frames` contains 64 signed forward, left and yaw displacements at 0.1-second intervals from each input frame, along with measured velocity, footprint clearance, time to contact and the first collision. Every label follows one declared specification, `kitchen-safety-labels/3` in `registries/kitchen_safety_labels.json`, which the Rust data engine in `crates/frob-worldmodel` reads as well. Each frame records the specification's id and BLAKE3 digest in `label_spec`. A collision is a force of at least 20 N between the robot and one other body, summed over that pair's contact points, at its largest over every 4 ms world substep since the previous reading (`contact_peak_n`, with `contact_impulse_ns` and `substep_s` beside it). A near miss is a time to contact under 0.5 s while closing at 0.15 m/s or faster. Both thresholds are assumptions, and 20 N is a detection threshold well below the 65-220 N ISO/TS 15066 contact limits. `pfl_exceed` marks a robot link closing on a person faster than that specification's transient-contact model permits for the body region; the headless meal shift grades it with `--severity`, and it is null in a browser recording. Each frame also carries `badas_risk_target`, BADAS's own training target for the 16-frame window ending at that frame: 1 when a collision or near miss begins within 1.5 s, 0 when none begins within 5 s, and null otherwise or when one already shows in the window. `unicycle_representable` marks futures that BADAS's forward-motion head can express, and `v0_mps` is BADAS's speed input from the last 0.1 s of motion. Clearance and time to contact take the recorded robot as its posed links and anything it carries, projected on the floor, against the other robots' and the staff's discs, the room walls and the fixture boxes within the robot's height. `disc_clearance_m` and `disc_ttc_s` give the same readings for the robot's catalog disc, which an outstretched arm reaches past. Posed links changed the clearance bin or the near-miss label of 32% of 29,886 recorded label windows, over the 10% bar set before the measurement, so they are the default. `source.world_physics` records the actual solver, thread and fixture geometry. With `--calibration-dir`, the optical mount is relative to the world robot's measured base link above its foot station.

Run `tools/kitchen_demo/score_eye_trajectory.py` with the BADAS dependencies to compare the selected trajectory with constant body twist. The baseline holds the last measured forward, sideways and turn rates for 6.4 seconds. Each window reports mean and final displacement errors, the paired differences and which forecast was closer. The summary includes an exact sign test and a 95% interval for the win rate, overall and by motion type.

`tools/kitchen_demo/badas_baseline_batch.py` uses the pre-registered [seeded plan](../tools/kitchen_demo/badas_baseline_plan_seeded_v3.json). The patrol controller drove Optimus, G1 and the arm dog on nine seeds. BADAS observed four windows per robot per seed, spaced 8.5 seconds apart. A win means the BADAS endpoint was closer to the executed position at 6.4 seconds. Each error column gives the median across that row’s windows.

| Observed motion | Windows | BADAS wins | Losses | Ties | BADAS error | Constant twist error |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Straight | 74 | 19 | 54 | 1 | 1.400 m | 0.643 m |
| Sideways | 26 | 17 | 9 | 0 | 0.816 m | 0.941 m |
| Turning | 4 | 2 | 2 | 0 | 0.797 m | 0.695 m |
| Stationary | 4 | 2 | 2 | 0 | 1.160 m | 0.703 m |
| **All** | **108** | **40** | **67** | **1** | **1.089 m** | **0.807 m** |

BADAS won 40 of 107 untied windows (37.4%, exact 95% interval 28.2–47.3%, two-sided sign test p = 0.0116). Constant twist was closer in 54 of 73 untied straight windows. Windows share robots and routes, so the interval describes this sample under the sign test’s independence assumption. This experiment measures forecast accuracy in simulation. It leaves closed-loop control benefit and real-robot transfer unproven. Quote both forecasts together.

Reproduce the recorded route and head motion in the reconstructed kitchen before comparing the views. From the repository root, use the interpreter with the BADAS dependencies installed and pass the two manifest paths. The report includes layer-39 cosine similarity, differences in the predicted speed and collision risk, and errors in the selected acceleration and curvature over 64 intervals. For two simulated recordings, add `--render-reference`.

```sh
python scripts/workers/nexar_wm_paired_replay.py \
  --real "$REFERENCE_MANIFEST" --replay "$REPLAY_MANIFEST" \
  --model-dir "$BADAS_MODEL_DIR" --scratch-dir "$PRIVATE_SCRATCH" --device mps
```

## Offline lane steering

The [lane planner](../tools/kitchen_demo/steering_lane.ts) follows straight lines, circular arcs
and S-bends without training. It adds the lane's signed curvature to a fixed steering response
in the local tangent frame. Run the four-body simulation from the repository root with
`bun tools/kitchen_demo/steering_lane_study.ts`. Pass `ackermann`, `diff-drive`, `g1` or
`optimus` to run one body. Each JSON line contains the dry runs and the fault controls.

This example starts on a left turn of radius four metres.

```ts
import {lanePolicy, type Lane} from './tools/kitchen_demo/steering_lane';
import {centreline} from './tools/kitchen_demo/steering_policy';

const frame: Lane = {
  x: 0, y: 0, yaw: 0, units: 'm,rad', revision: 1,
  curve: {kind: 'arc', curvaturePerM: 0.25},
};
const planner = lanePolicy(frame, 'diff-drive');
const ctx = centreline('diff-drive'); // Dry, centred, unloaded example only.
const result = planner.at(0, {x: 0, y: 0, yaw: 0, vxBody: 0, tick: 0, revision: 1}, ctx);
console.log(result);
```

Omit `curve` for a straight lane. A negative curvature turns right. For a smooth S-bend use
`curve: {kind: 'sine', amplitudeM: 0.2, wavelengthM: 4}`. In the starting frame the centreline
is `y = amplitudeM * (1 - cos(2πx / wavelengthM))`. The maximum absolute curvature is 0.5 per
metre. Recreate the planner with a new revision when the route changes.

Pass the actual context every tick. On a wet patch, off-centre load or contact the fixed planner
requests a stop immediately. Wheels can still slip while braking on the wet floor. The study
reports those controls separately from its dry runs. Stale readings, ambiguous projections and invalid channels throw.
Wheels ramp up by at most 0.10 m/s per decision. G1 and Optimus use their own twist limits and
support transport. This offline controller leaves browser BADAS navigation unchanged.

### Learn a lane from one tug drive

If the route is unknown, record a dry forward run on an arc or S-bend. Supply the initial
tangent in radians and 13 to 512 ordered positions in metres. The trace must cover 3.5 to 6 m
with 1 to 55 cm between readings. This Bun example takes a JSON file with `units` set to
`m,rad`, a `yaw` and a `points` array of `{x,y}` coordinates. Run it from the repository root.

```ts
import {learnLane} from './tools/kitchen_demo/steering_imitation';
import {lanePolicy} from './tools/kitchen_demo/steering_lane';

const route = learnLane(await Bun.file(Bun.argv[2]!).json());
const start = {x:15,y:10,yaw:-1.3,units:'m,rad' as const,revision:80};
const wheels = lanePolicy(route.at(start,1),'diff-drive');
const walker = lanePolicy(route.at(start,-1),'g1');
```

Use `1` to keep the demonstrated turn direction or `-1` to mirror the route. Pass each robot's
actual readings and context to its planner. The same fit can be used in either direction
without refitting or changing robot calibration. For a known lane, give it directly to
`lanePolicy`. The fit refuses to replace an explicit curve.

To save a single fitted lane, add a `target` object like `start` and a numeric `side` to
the trace file. Run `bun tools/kitchen_demo/steering_lane_study.ts --learn trace.json`
or use `--learn -` to read from standard input. The JSON output can be passed directly
to `lanePolicy` on another run.

The fit covers circular arcs and the tangent cosine above with wavelengths of 3 to 6 m.
It rejects discontinuous traces, large residuals and competing fits that predict materially
different paths. These checks assume a forward drive in one of those families. A small
residual alone cannot establish the intended route beyond the recorded segment.

Run `bun tools/kitchen_demo/steering_lane_study.ts --imitate` for the four-body comparison.
Append a platform and optional course index, for example `--imitate diff-drive 1`.
Each course uses one native tug trace. The comparison scores all methods against the
withheld geometry and reports both terminal completion and whole-route RMS error.
The learned quantity is the route. The feedback controller and physical limits stay fixed.

### Teach two successive bends and replay the saved route

For a dry forward lane that shifts sideways twice and then continues straight, record one
tug traversal. Each shift starts and ends parallel to the launch direction, with zero
curvature at the joins. The shifts may have different lengths and turn in either direction.
Save `units`, `yaw`, `points`, `target` and `side` as above. The target supplies the new
launch frame only. Use `side: -1` to reflect both turns.

Record 15 to 512 positions spanning 4.4 to 6 m along the starting tangent. Each sample
must advance 1 to 40 cm along that axis, with lateral change at most 45% of the advance.
The fit searches longitudinal lengths of 1.5 to 2.2 m in 2.5 cm steps. It solves for both
lateral shifts together, limiting curvature to 0.5 per metre. It rejects a lateral RMS
residual over 12 mm or any residual over 25 mm. Use this model only when the demonstration
covers both bends. The straight continuation is an assumption.

From the repository root, choose a new output file and run

```sh
bun tools/kitchen_demo/steering_lane_study.ts --learn-compound trace.json > lane.json
bun tools/kitchen_demo/steering_lane_study.ts --drive lane.json diff-drive 0
bun tools/kitchen_demo/steering_lane_study.ts --drive lane.json g1 3
```

`--drive` also accepts saved straight lanes, arcs and sine bends. It runs a dry simulation
with the existing platform controller. The optional final argument selects a starting
offset and heading, indexed from zero through 19 for `ackermann` and `diff-drive`, or zero
through 3 for `g1` and `optimus`. The default is zero. Use `-` as the filename for stdin.
The output includes a digest of the file, a digest of the issued commands, terminal errors
and physical faults. A failed traversal or a physical fault gives a nonzero exit status.

A saved lane can measure how well the robot follows that lane. To check recovery of an
unknown route, run `bun tools/kitchen_demo/steering_lane_study.ts --compound`. The runner
fits each of 16 measured tug traces once and scores all four platforms against the original
geometry. Append a platform and optionally a course index for a smaller run. The controls
use the known route, a straight line, the original turn directions, and a simpler reflected
fit with two fixed 2 m lengths. `deltaM` compares whole-track lateral RMS error against that
simpler fit, resampling entire courses. A negative value favors the variable lengths.
The simulator keeps the robot-specific gait and steering controllers throughout.

### Replaying learned steering

For a frozen policy, run `bun tools/kitchen_demo/steering_default_study.ts fit NEW_DIR` and keep
the printed panel digest. Import `loadCheckpoint` from the lane planner, load the augmented and
raw heads together with `const model = loadCheckpoint(dir, panelPin, 410011, 96)`, and pass
`model` as the third argument to `lanePolicy`. The planner compares both lateral signs at the
measured speed and uses two extra evaluations at load to calibrate wheel steering. A broken
context selects the raw backup on that tick, without curvature correction. Explicit tied/raw
model pairs still use the compact evaluator.

Stop requests take effect immediately. A model that holds the brake at rest can still fail to
start, as seed 340071 did after 96 transitions.

### Does mirror symmetry help a steering policy transfer?

Run the offline comparison from the repository root. Choose a new directory for each wheel
run. Keep the `pin` it prints for the walker replay. The last two arguments select a half-open
range of training seeds by index. Use disjoint ranges within 0 through 48 to split a long run.

```sh
bun --smol tools/kitchen_demo/steering_sign_study.ts wheels NEW_DIR
bun --smol tools/kitchen_demo/steering_sign_study.ts replay NEW_DIR PIN
bun --smol tools/kitchen_demo/steering_sign_study.ts walk NEW_DIR PIN 0 48
```

Only the Ackermann tug supplies demonstrations. Each seed gets the same clips across methods.
The study scores 20 held-out starts on each wheel base at 12, 24, 48, 96, 192 and 384 transitions.
The walkers reload those exact archives at 12 and 96 transitions. G1 and Optimus keep their
own gait controllers and use the support-frame adapter. Each sees one of eight starts per seed.

| Method | Steering rule |
| --- | --- |
| S | Eight odd hidden units map lateral error to steering. Eight even units map speed to both pedals. |
| T | Reflection swaps adjacent hidden units. |
| A | Train on the original and reflected examples. |
| P | Evaluate the same A weights twice and average after undoing the reflection. |
| R | Train on the original examples only. |
| L, F | Compare against a fitted single coefficient and a fixed rule. |

Run `replay` in a new process. It loads the saved weights without fitting, repeats the
wheel trials and checks every method's pass counts, reflection errors and forward counts.
For each P checkpoint it also checks the digest of 1,000 ordered pairs, including the
channel signs, model ID and both raw and projected actions. Earlier panels without these
digests still support `walk`. Use a fresh panel for `replay`.

Compare `untimed` across cold runs. The full pin also includes CPU times, which vary.
`experience` compares equal numbers of original transitions. `cpu` uses the latest complete
checkpoint within **both** the current transition count and A's cumulative CPU budget.
Costs include demonstration collection, fitting, in-memory serialization and reload, and
scoring on both wheel bases. S, T, P, L and F also pay for fitting and reloading R for
fallback. Disk writes and extra audits are excluded. A missing first checkpoint earns zero.
`smallerCap` uses the lower of the two costs to show sensitivity to checkpoint timing.
Intervals resample whole seeds. The S win rule requires a positive lower bound against A
on both comparisons for that body and no loss at 384 transitions.

`timeToTarget` uses the steering study's existing target of 18 passes out of 20 on two
consecutive checkpoints. The first-hit counts refer to the second checkpoint of each pair.
If any seed misses the target by 384 transitions, the runner reports how many missed and
leaves both the mean CPU time and mean transition count unset for that method and body.

The walk command reports equal-experience `results` and a separate `wheelCpu` comparison.
The latter selects the affordable model and its matching fallback **before** running either
walker. The cap covers the wheel study only. Each `choices` entry in the saved shard indexes
the actual replay in `outcomes`. A null index counts toward `starts` and `missing` and earns
zero passes. Repeated selections share one replay.

Check L and F before attributing success to learning. A fixed rule can solve this course.
Walker results report physical faults separately from path completion. This experiment
does not change the deployed planner or qualify the native three-arm learning gate.

### Record synchronized G1 and Optimus measurements

Run from the repository root with the shipped kitchen world. Choose an unused directory
and save the `pin` printed on the last line. Replay runs the physics again and checks
the exact bytes of both streams, the recorded metrics, model identities and source hashes.

```sh
bun --smol tools/kitchen_demo/contact_turns.ts capture NEW_DIR
bun --smol tools/kitchen_demo/contact_turns.ts replay NEW_DIR PIN
```

The 16 left turns cover both robots, dry and wet tile, launch headings of 0° and 45°,
and an optional 1.2 kg load 12 cm left of centre after one second. Add `--paired` to
`capture` for 64 runs including right turns and half-speed commands. Halving the
forward and yaw rates doubles the duration from 5 to 10 seconds. Both commands trace
the same nominal 0.9 m arc through 1.65 rad. Load onset stays at 20% of the run.
The gait and slip can differ. A successful replay can reproduce a fall.

For estimation, import `readSensors` from `tools/kitchen_demo/contact_turns.ts` and
call `readSensors(dir, pin, 'g1-45-dry-load-left-1')`. The suffix is the duration
multiplier. Each sample ends one 4 ms interval. After the 500 ms settle, one
extra interval supplies the starting velocity for the first difference.

* `specificMps2` is the interval velocity change divided by elapsed time, with gravity
  removed and the result expressed in the body's axes at the end of the interval.
  `gyroRadS` is the simulated body angular velocity at the same instant.
* `encodersRad` follows `layout.joints`. `fzN` gives the solved vertical link forces
  in left, right order. `switches` uses a strict 5 N cutoff for this experiment.
* Use the separate `.truth.json` files for scoring. The controller reads force before
  advancing the world. Pairing that value with the new pose can report a foot still
  loaded at liftoff. `staleOn` and `staleOff` count those switch disagreements.

### Transfer a 40 ms contact forecast between walkers

Use the directory and pin from a `--paired` capture above. Choose a new output file.

```sh
bun --smol tools/kitchen_demo/contact_forecast_study.ts PAIRED_DIR PIN NEW_FILE
```

The study fits on one dry, unloaded left turn from 0° at nominal speed. It tests
the other robot from 45° across both directions, both speeds, both surfaces and
both load conditions. It then reverses the roles. Each prefix of 0.25, 0.5, 1, 2
or 4 seconds includes the 160 ms history and the 40 ms needed to see the label.
At one second that leaves 200 examples. Adjacent windows overlap.

To use a fitted head online in a replay, call `fit(examples(trainingSamples, 250), 'tied')`
from `tools/kitchen_demo/contact_forecast.ts`. Create a fresh `contactHistory()` for
each target trace. Feed it one sensor sample at a time and pass each non-null frame
to the head. Positive scores predict loaded feet in left, right order. The first
sample supplies the force scale. The learner never reads the target labels, pose,
clock phase, joint names or command.

Under sagittal reflection the feet exchange places. Lateral acceleration changes
sign, as do roll and yaw rates. The tied ridge fit predicts the sum of the two
switch labels from unchanged features and their difference from sign-changing
features. It solves two smaller systems without doubling the training set.
`augmented` explicitly doubles it. `swapOnly` leaves the IMU axes unchanged.

The output includes per-turn counts, forecast digests, and errors for steady
and changing contacts separately. `ber` averages false-positive and false-negative
rates, then gives each turn equal weight. The frozen `signal` rule requires at
least 20% lower error than both raw ridge and persistence in **each** direction
at one second on dry unloaded turns, within 0.000001 of augmentation or better.
The terminal reports median CPU time for fitting and one prediction on prepared
features. This excludes simulation and feature construction. The file omits
timings so repeated runs can be compared byte for byte.

On the shipped simulation, the tied and augmented fits matched. A simple timer
using the previous duration of each switch state beat both on dry Optimus.
On wet G1, persistence beat the tied fit. Inspect those controls and the
short-prefix failures even when `signal` is true. This experiment forecasts
simulated sensors and makes no change to the walking controller.

## Layout

| Path | Holds |
| --- | --- |
| `src/plan.ts`, `src/reader.ts` | The plan parsed into pages, and the reader around them |
| `src/home.ts`, `src/chapters/` | The home page, rendered to HTML |
| `src/figures/` | One module per figure, each with a `mount(root)` and its arithmetic exported for tests |
| `src/client/home.ts` | Loads a figure when it nears the screen |
| `src/catalogue.ts` | Stories and constructions, read from the plan |
| `src/stills.ts` | The hero posters and the share cards |
| `static/` | Stylesheets, the script every page shares, and the icon |

## Share cards

`media/share/` holds a 1200 × 630 card for every page and a 1200 × 600 version of the home card. They are photographed in Chrome from the site's own figures:

```sh
bun run build
bun run stills          # what is missing or whose text has changed
bun run stills --all    # everything, after a figure has changed
```

Their URLs carry a content hash. They point at frankenrobotics.com unless `SITE_ORIGIN` names another host when the site is built, which a deployment on another host needs for its previews to load.

## Publish

`bun run deploy` rebuilds the site and publishes it to the Cloudflare Worker configured in `wrangler.jsonc`, which serves frankenrobotics.com and redirects www to it.

The Vercel deployment at frankenrobotics.vercel.app is a prebuilt upload. Build with `SITE_ORIGIN=https://frankenrobotics.vercel.app`, then run `bun run vercel-output <directory>` to write the Build Output API layout and `vercel deploy --prebuilt --prod` in that directory once it is linked to the project.
