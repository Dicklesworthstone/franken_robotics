# `frob-worldmodel` Contract

## Purpose

`frob-worldmodel` (`Layer::Core(4)`, rank 9; admitted by `ADR-WS-09` and `WP-83`) is FrankenRobotics' hermetic video world-model integration and physics-audit engine. It provides:

1. **License, Manifest, and Zero-PII Quarantine Gate (`license`):** Verifies `model_license.toml` and `model_manifest.toml` (`frob.worldmodel/1`) with BLAKE3 checksums and constant-`false` `frob.authorization/1` flags (`FROB-REF-511`, `FROB-REF-512`), plus `private:*` redaction enforcement (`FROB-REF-518`).
2. **Two-Track Airlock Backend (`backend`):** Defines the pure-Rust `WorldModelBackend` trait with an in-process deterministic `SyntheticMockWorldModel` and a hermetic out-of-process Track-A worker (`SubprocessWorldModel` speaking `frob.wm.ipc/1` with wall-time watchdog `FROB-REF-513`, D2 repeat check `FROB-REF-514`, and frame-window guard `FROB-REF-515`). Zero Python or C++ runtimes are linked into Rust (`ADR-WM-01`).
3. **Content-Addressed `.npy` Latent Cache (`npy`):** Pure-Rust `.npy` v1.0 codec routed through `frob_weights::stride::ByteStrides` (`BD-036`) caching extracted layer activations by `(ModelWeightId, ClipDigest, FrameWindowSpec, TapLayers)`.
4. **Exact Ackermann & Friction-Circle Physics-Lawfulness Auditor (`physics_audit`):** Scores predicted ego-paths and candidate trajectories in exact `f64` against nonholonomic Ackermann curvature (`KA-266`: $R_{\min} = L / \tan\delta_{\max}$) and Coulomb friction limits ($\sqrt{a_x^2 + a_y^2} \le \mu g$), flagging `impossible-stop` and `phantom-cornering`.
5. **Leak-Free Clip-Grouped SVD/Ridge Latent Physics Prober (`probe`):** Answers which physical variables emerge in each latent layer via train-only standardization, clip-grouped splits, SVD ridge regression (`frob_weights::linalg::ridge_solve_svd`), shuffled-target null controls, and Tail Hypothesis T1 local yaw Procrustes equivariance.
6. **12-Scenario Euro NCAP & Split-$\mu$ Suite and Partner Audit Bundle Exporter (`scenarios`, `export`):** Evaluates `fixtures/wm/nexar_12_scenarios/suite.toml` and writes canonical privacy-safe `frob.nexar.audit/1` reports.

## Inputs

- Verified checkpoint directories containing `model_license.toml` and `model_manifest.toml` (`frob.worldmodel/1`).
- Contiguous RGB/feature frame windows (`FrameWindowInput`) tagged with explicit `DatasetScope` (`synthetic`, `public`, or `private:<name>`).
- Predicted ego-trajectories `(x_m, y_m, t_s)`, vehicle kinematic profiles (`VehicleKinematics`), and friction coefficients `mu` (`f64`).
- Cached `.npy` latent activation matrices and clip-tagged physical ground-truth targets for `wm.probe-latent`.

## Outputs

- Verified `LoadedWorldModel` descriptors carrying content-addressed `WeightId` and license metadata.
- `WorldModelOutput` (speed, collision risk, ego path, candidate trajectories, action command, cache hit flag, determinism class) and `.npy` `LatentTapBundle` artifacts.
- `PhysicsLawfulnessScore` (max/mean friction-circle excess in `m/s^2`, Ackermann curvature excess in `1/m`, stopping-distance excess in `m`, `impossible_stop` and `phantom_cornering` flags).
- `LatentProbeReport` (per-variable held-out `R^2`, RMSE, best ridge `alpha`, shuffled null-control `R^2`, and Tail Hypothesis T1 Procrustes yaw residual verdict).
- Reproducible `frob.nexar.audit/1` JSON and Markdown partner audit bundles with BLAKE3 digests and constant-`false` authorization metadata.

## Invariants

- Zero `unsafe` code (`#![forbid(unsafe_code)]`), zero Python runtime linked in Cargo, zero stdout/stderr prints from library functions (L-7).
- All three authorization flags (`execution_authorized`, `hardware_safety_signoff`, `sim_to_real_certified`) are permanently `false`; any `true` value refuses with `FROB-REF-512`.
- `private:*`-scoped datasets never emit raw pixel buffers, EXIF/GPS keys, or absolute host paths in exports or refusal messages (`FROB-REF-518`).
- `probe` enforces strict `train_clips ∩ test_clips == ∅` and train-only feature standardization.
- `.npy` stride handling crosses byte-to-element conversion strictly via `frob_weights::stride::ByteStrides` (`BD-036`).
- Child worker processes spawned by `SubprocessWorldModel` are always terminated on watchdog timeout or drop (`AGENTS.md` Rule 4).

## Refusals

All codes are registered in `registries/refusals.toml` (`NWM-REF`, §48.2, family `5xx`, exit `3`):

- `FROB-REF-511`: Missing/unapproved `model_license.toml` or checksum mismatch.
- `FROB-REF-512`: Malformed `frob.worldmodel/1` manifest or non-`false` authorization flag.
- `FROB-REF-513`: Track-A worker crash, watchdog timeout, or malformed `frob.wm.ipc/1` framing.
- `FROB-REF-514`: Repeated inference on identical inputs diverged beyond D2 tolerance.
- `FROB-REF-515`: Input frame window shorter than required temporal window without explicit pad policy.
- `FROB-REF-516`: Decoder check requested on encoder-only world-model bundle.
- `FROB-REF-517`: Track-B native layer or head parity diverged from Track-A G2 oracle.
- `FROB-REF-518`: Private-scoped export attempted to leak raw frames, EXIF/GPS PII, host paths, or private-derived tensors (`private-derived-tensor`).
- `FROB-REF-519`: Offline render set (`frob.wm.renderset/1`) failed import or check (`frame-count`, `label-misaligned`, `missing-identity`, `asset-licence`, `digest-mismatch`, `pair-noise-floor`).

## Determinism class

- `D0` (bit-exact deterministic) for manifest verification, `.npy` cache codec, Ackermann/friction-circle physics auditing, SVD/ridge probing, and `frob.nexar.audit/1` export.
- `D2` (tolerance-verified repeat determinism) for external Track-A worker inference (`FROB-REF-514`).

## Evidence class of outputs

- `Tested` (`reality: no-claim`) for all offline/synthetic and external-checkpoint physics audits and latent probes. No hardware safety or sim-to-real claim is ever emitted.

## Validity domain

- Planar Ackermann kinematics (`KA-266`) and isotropic Coulomb friction circle ($\sqrt{a_x^2 + a_y^2} \le \mu g$, flat road grade unless compensated); does not model banked turns, vertical aerodynamic downforce, or tire transient relaxation length.
- Linear SVD/ridge probes measure linear decodability only; low linear $R^2$ does not rule out nonlinearly encoded physical variables.

## Oracles

Testing follows `docs/testing/CONVENTIONS.md` and `STD-TEST`:
- Known-answer Ackermann circular arc (`KA-266`: $L = 0.50\text{ m}, \delta = 20^\circ \Rightarrow R = 1.373739\text{ m}$), tight-turn excess ($R = 0.40\text{ m} \Rightarrow 1.099585\text{ m}^{-1}$), wet impossible-stop excess ($v_0 = 20\text{ m/s}, d = 10\text{ m}, \mu = 0.25 \Rightarrow 17.5483375\text{ m/s}^2$), and phantom-cornering excess ($v = 15\text{ m/s}, R = 20\text{ m}, \mu = 0.85 \Rightarrow 2.9143475\text{ m/s}^2$).
- Exact SVD ridge regression known answer ($Z = \operatorname{diag}(2, 1), y = (4, 1), \alpha = 1 \Rightarrow \hat{w} = (1.6, 0.5)$) and shuffled-target null control ($R^2 \le 0.05$).
- Hermetic IPC worker roundtrip, cache-hit skip verification, and planted negative controls for `FROB-REF-511..518`.

## Known gaps

- Track-B native `FrankenTorch` 1B inference (`UWM-05`) waits on upstream device execution (`FD-FT-02`, `FD-FT-03`).
- Closed-loop `frob-dyn` + `frob-sense` visual rollouts (`UWM-03`) and latent-to-video decoder manipulation (`UWM-04`) are staged in subsequent beads under `WP-83`.
- Real Nexar 1B checkpoint ingestion awaits the ~Dec 2–3, 2026 Hugging Face open-weights drop (`ADR-WM-01`, `scripts/workers/nexar_wm_worker.py`).
