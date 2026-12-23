# Crate Contract: `frob-weights`

Layer 4, Rank 8 — Decision plane — Tier Frontier (`WP-82`, `ADR-WS-09`, `UWSP-01`..`UWSP-04`).

## Purpose

`frob-weights` implements FrankenRobotics's offline Algebraic Weight-Space Programming (WSP) studio. It provides content-addressed SafeTensors checkpoint and `.fwpatch` (`frob.weightpatch/1`) storage, typed byte-stride to element-stride conversion (`BD-036`), exact IEEE-754 `bf16`/`fp16`/`f32` ULP fidelity checks, counterfactual latent X-Ray briefs (`<= 4096` bytes), stratified multi-regime neuron dormancy receipts, Tikhonov Soft Null-Space Projectors with incremental protected-anchor banks, Dual Symmetry Projectors (exact finite-group Reynolds averaging plus empirical mirror-paired Procrustes intertwiners and output-level paired anti-symmetrization), and five typed surgical edit operators including zero-data analytical physics compilers.

## Inputs

- Canonical SafeTensors checkpoints and `.fwpatch` (`frob.weightpatch/1`) artifacts with `frob.digests/1` and `frob.authorization/1` metadata.
- Paired failing and passing activation traces (`f64` matrices), stratified multi-regime activation sweeps, paired horizontally-flipped visual latent samples, and cosmetic-twin / physical-safe twin sets.
- For `weights xray --spec xray.json`, `fail_traces` and `pass_traces` are nonempty JSON matrices of equal shape. Each row is one sample. Optional `--cosmetic-twins twins.safetensors` supplies exactly one tensor named `activations`, shaped `[twins, samples, channels]`. Each twin must align with the same physical failure and passing samples. Use at least one twin. The reader checks the shape and values. The caller establishes physical alignment.
- Typed `PatchSpec` requests selecting one of the five surgical operators (`DormantNeuronInject`, `SafeResidualSlot`, `RankKCausalEdit`, `NeuronSteerClamp`, `AnalyticalWeightCompile`).

## Outputs

- Content-addressed `WeightId` (`w:<64-hex>`) and `PatchId` (`wp:<64-hex>`) identities, canonical SafeTensors `.fwpatch` and patched checkpoint bytes, `UlpFidelityReport`, `AgentSurgeryBrief` (`<= 4096` UTF-8 bytes), `DormancyReceipt`, `ProjectionReport`, and `BisectReport`.
- All outputs carry constant-`false` no-authorization flags (`execution_authorized = false`, `hardware_safety_signoff = false`, `sim_to_real_certified = false`) and `reality: no-claim`.
- With cosmetic twins, the singular values describe the mean of the twin-minus-pass matrices. The original failed trace still sets the evaluation point of the head Jacobian. For each reported right singular vector `v`, the brief gives each twin's deviation `‖(Dᵢ − mean D)v‖₂` over samples, where `Dᵢ` is twin `i` minus the passing trace. `cosmetic_twin_spread` is the root mean square of these deviations across all `cosmetic_twin_count` twins. `cosmetic_twin_deviations` previews the first `cosmetic_twins_returned` twins in file order, up to eight rows. Its columns follow `top_singular_values`.

## Invariants

- **Offline steering fits.** Enable `--features offline-orbit` for the `steering_orbit_fit` example and the native cases in `--test steering_fit`. This keeps the learner out of the default binaries. `steering::orbit` freezes the seed's tied tanh features and fits the last affine layer with `frob-learn` on validated Ackermann samples. The supervisor checks every command interval for sensor, load, goal, terrain, contact, channel and teacher agreement. It rejects a whole clip before either checkpoint advances on failure. The native panel requires an external pin, the prefix source digest and the independently fitted raw backup. The paired evaluator and steering defaults are separate.
- **No LLM in real-time control loops (§6.3):** Frontier agents interact with `frob-weights` strictly offline; only deterministic patched weights execute at runtime.
- **Canonical content addressing (D0):** `WeightId` and `PatchId` hash sorted tensor names, dtypes, shapes, and canonical little-endian bytes via BLAKE3 (`frob-core::id::hash_blob`); tensor insertion order never changes an identity.
- **Typed stride boundary (`BD-036`):** No raw stride tuple crosses the byte-stride / element-stride conversion boundary; negative strides materialize or refuse cleanly.
- **Zero `unsafe` (`#![forbid(unsafe_code)]`)** and zero direct dependency on `frob-fsim` or `frob-worldmodel`.
- **Fail-closed authorization flags:** Any SafeTensors metadata carrying `execution_authorized = true`, `hardware_safety_signoff = true`, or `sim_to_real_certified = true` is refused immediately.
- **Native velocity policies.** With the existing `offline-orbit` feature, `policy::export_velocity` serializes the two trained inference heads as eight F64 tensors. The admitted metadata keys are `frob.policy/1`, `frob.authorization/1` and `frob.digests/1`. The manifest digest covers canonical bytes. The weights digest is the raw digest of the existing ordered tensor layout. The policy ID hashes their concatenated 32-byte values. Both the memory and streaming readers verify these commitments and constant-false authorization. Generic weight archives retain their existing digest encoding.
- **Replay.** A native policy load requires a separately supplied `PolicyId`, exact shapes, explicit roles and the velocity normalizer. `tests/augmentation_checkpoint.rs` compares reloaded policies on withheld scenes, reorders joints and sensors, and corrupts the metadata and payload independently. These inference archives omit optimizer state and cannot resume training.

## Refusals

- `FROB-REF-503` (`weight-digest-mismatch`): SafeTensors digest or metadata mismatch against `WeightId` / `.fwpatch` parent hash.
- `FROB-REF-504` (`patch-ulp-underflow`): Surgical delta rounds to zero or loses > 50% Frobenius norm under target dtype (`bf16`, `fp16`, `f32`).
- `FROB-REF-505` (`anchor-leakage-exceeded`): Empirical nominal-anchor action deviation exceeds tolerance after Tikhonov projection.
- `FROB-REF-506` (`patch-conflict-detected`): Composed `.fwpatch` edits collide on overlapping non-orthogonal subspaces.
- `FROB-REF-507` (`dormancy-regime-unverified`): `DormantNeuronInject` targets a neuron lacking a verified multi-regime dormancy receipt.
- `FROB-REF-508` (`trigger-cosmetic-overfit`): Candidate WSP trigger fails cosmetic-twin invariance or false-triggers on physical-safe twins.
- `FROB-REF-509` (`symmetrization-unsupported`): Requested symmetrization (`ExactGroup`, `EmpiricalProcrustes`, `OutputReynolds`) is unsupported for this head (checked in order: `undeclared-channel`, `chiral-channel`, `signed-representation-on-relu-layer`, `underdetermined`, `defect-over-tolerance`).
- `FROB-REF-510` (`wsp-backbone-banned-after-kill`): Direct backbone edit attempted while `KILL-WSP-BRICK` is active.

## Determinism class

`D0` for canonical SafeTensors serialization, BLAKE3 hashing, ULP rounding, diff, and patch bisection; `D2` for `f64` Jacobi SVD/eigendecomposition, Tikhonov projection, Procrustes intertwiner fitting, and MLP forward/Jacobian evaluation (with sign-canonicalized singular vectors).

## Evidence class of outputs

`Tested` — surgical edits and benchmark results are model-level evidence carrying `reality: no-claim` and constant-`false` authorization flags. Offline proof bundles (`weight-patch-audit`, `UWSP-04`) certify only mathematical and procedural compliance of the audit predicate.

## Validity domain

- Finite IEEE-754 binary64/binary32/bf16/f16 weight and activation tensors with non-empty consistent shapes.
- Positive finite Tikhonov damping (`lambda >= 0.0`), positive leakage and symmetry thresholds, and at least two named strata for stratified dormancy receipts.

## Oracles

- Hand-calculated known answers: `bf16` ULP at `1.0` (`2^-7 = 0.0078125`), `BD-036` 2x2 `f32` element-3 vs element-12 stride fixture, 2D Tikhonov $C_0 = \operatorname{diag}(4, 0), \lambda = 1 \Rightarrow P_\lambda = \operatorname{diag}(0.2, 1.0)$, exact `torque-thermal-barrier` midpoint `0.5 * tau_max`, `KA-266` Ackermann steering limit (`35 deg`, `R_min = 0.714074 m`), conservative 16-gon `friction-circle` bound `<= mu * g`, and finite-difference Jacobian verification (`< 1e-6`).
- Negative controls for all eight refusal codes (`FROB-REF-503`..`510`) and `BET-WSP-01` / `KILL-WSP-BRICK`.

## Known gaps

- `UWSP-04` (M1 5-stage anti-bricking gauntlet integration with `frob-cert` std-only `weight-patch-audit` and `gauntlet-mutations`) and `BET-WSP-01` (M1 pre-registered bet decision) land in M1.
- Optional direct `frankentorch` (`ft-serialize`/`ft-nn`/`ft-autograd`) and `franken_numpy` (`fnp-linalg`/`fnp-io`) feature delegation switches on once `franken-stack.lock` admits `frob-weights` in their confinement lists.
