# Crate Contract: `frob-learn`

Layer 4, Rank 5 — Decision plane — Tier Solid / Frontier (`RCB-08`, §23; scope cap 18,000 lines of Rust including tests).

## Purpose

`frob-learn` provides pure-Rust, deterministic reinforcement-learning rollout storage, neural and linear policy forward inference, and Generalized Advantage Estimation (GAE). Policies emit untrusted `frob_core::m1_contracts::Proposed<TorqueCmd>` that must pass through `frob-control::GaloisActuatorShield` or `frob-shield` before actuation, and rollouts track reward-free `frob-spec::VerdictKind` task status alongside training signals (`INV-ARENA-01`).

## Inputs

- Dimensionless observation vectors, transition tuples, neural network weights (`MlpPolicy`, `LinearPolicy`), discount factor `gamma`, and trace decay `lambda`.
- Optional `policy::orbit` ridge fits use ordered, finite source clips and held-out source calibration orbits. Signed channel actions name the same elements in the same order and preserve units and scale. The feature map is either identity or a frozen, structurally verified affine map followed by coordinatewise tanh.
- `policy::augmentation` accepts an observation group discovered from the robot layout, a finite weighted joint law of terrain, gravity, commands and support, a diagonal latent Gaussian with actuator limits, and the original on-policy transitions. The actor and scalar critic observe the same channels.

## Outputs

- `RolloutBuffer` trajectories tagged with `frob_spec::VerdictKind`, `Proposed<TorqueCmd>` action proposals, and `GaeTrajectory` (TD errors, unnormalized advantages, normalized advantages, and discounted returns).
- Each CPU PPO update reports the used and dropped elements, mean relative symmetry error, original and synthetic sample counts, physical steps and durations, and separate forward and backward counts. The update multiplier compares network evaluations against the ordinary update. Wall times are diagnostic.
- `Report::write_augmentation` adds the canonical `augmentation` block to a receipt or status object. A missing nonidentity comparison produces JSON null, with the drop reasons retained.
- `ckpt::PolicyManifest` captures the native velocity model, training split and trajectory digests, normalized roles, physical limits, sign, rate and selected augmentation. A policy can replay against the built-in plant only through a matching canonical binding. A reordered target gathers input and scatters latent commands by role. The `frob-weights` offline adapter supplies the SafeTensors interchange layer.

## Invariants

- **Shield-separated proposals:** `LinearPolicy::forward` returns numbers in the declared output channels. A torque-labelled policy can issue an untrusted `Proposed<TorqueCmd>` via `propose_torques`. Only a shield may certify it.
- **Prefix fits:** A successful update extracts each original once. Failed updates leave both moments and count unchanged. Ordinary ridge uses those original moments. Orbit ridge averages the two moments, adds the physical count times the fixed penalty once, then solves with either full Cholesky or checked `frob-algebra` factors. The optional free intercept requires a positive definite system. All orbit outputs must satisfy the weight and bias transformation laws. Elapsed times are diagnostic only.
- **Reward-free task separation (`INV-ARENA-01`):** Every transition carries a separate `VerdictKind` alongside scalar shaping reward so task pass/fail verdicts never conflate with reward magnitude.
- **Deterministic GAE recurrence (`D0`):** Reverse-time GAE accumulation resets strictly at episode termination (`done == true`) and matches exact closed-form geometric returns when `lambda = 1` and `V = 0`.
- **Symmetry in law.** The admitted action must preserve the whole joint law, diagonal noise scales and signed bounds. Original channel first and second moments can revoke an element before training. A closed subgroup of the survivors acts on latent commands and both observations. This permission gives no authority to reduce a controller within an individual world.
- **Frozen denominators.** Each image uses the collection actor's log density at its own transformed latent command. Only original samples contribute GAE and normalization statistics. A clipped PPO step and both branches of the actor and value symmetry losses update Adam state and weights atomically. Ordinary training uses the identity and the same optimizer. Neither mode imposes weight tying.
- **Workspace hygiene (L-1, L-6, L-7, L-11):** Layer 4, rank 5, decision plane; all dimensionless learning math exemptions declared in `[api.float_ok]`; zero `unsafe`; zero stdout/stderr printing.

## Refusals

No crate-local refusal codes at initial landing (`refusals = []`). Dimension mismatches return `LearnError::DimensionMismatch`.

N23-REF's worded `tying-group-trivial` refusal carries the excluded elements.
The native example exits 3 and offers `--tying none` before the design analysis
repair. Stale values and log densities, nonfinite training arithmetic and
unconverged physical contacts stop the affected operation.

## Determinism class

`D0` (Exact) for rollout indexing, dense matrix-vector policy forward passes, and reverse-time GAE accumulation.

The CPU velocity comparison targets D2 on one backend. Model and trajectory
digests exclude timing. Seeds address training, validation, held-out tests and
controls independently. All training checkpoints are frozen before testing.

## Evidence class of outputs

`Estimated` (learned policies and advantage estimates carry no formal safety certification until evaluated through `frob-arena` / `frob-shield`).

## Validity domain

- Finite observations and weights, `gamma` and `lambda` in `[0.0, 1.0]`, matching layer dimensions (`in_dim`, `hidden_dim`, `out_dim`).

## Oracles

- Exact closed-form discounted return check (`lambda = 1, V = 0`), episode boundary truncation check, finite `tanh` MLP torque proposal + `GaloisActuatorShield` certification composition (`tests/conformance.rs`).
- `tests/orbit.rs` compares streamed C2, D2 and signed D6 fits with a literal augmented Householder QR solve on withheld orbits and exercises calibration rejection, split isolation, atomicity and replay.
- `tests/augmentation.rs` drives the same PPO implementation with and without augmentation. The native `learn_symmetry_augmentation` example accepts `--seed 5 --tying augmentation`, `--tying none`, `--dry-run` and `--left-only`. The e2e script checks the held-out residual ratio, tracking target, slippery-side crossing, controls and costs on the paired seed.

## Native velocity diagnostic

The fixed-height planar body moves under contact impulses from two alternating
diagonal pairs of feet. Each support uses the Lorentz contact solver with a
share of the chassis inertia. Every 0.2 s decision spans 80 physical substeps.
The mounted front beam intersects a fixed plane and the two mounted traction
probes sample the friction field at their current positions. The policy also
observes body motion, support, tilt and target twist. The train split samples both sides of the slippery
patch. A crossing requires measured contact there and at least 0.25 m forward
displacement. Tracking uses body-frame velocity errors after two startup
decisions, divided by 0.12 m/s, 0.10 m/s and 0.30 rad/s respectively. Score is
the exponential of minus half the mean squared normalized error. A trial
passes on all three absolute errors at most one, no overloads and at least
0.25 m forward displacement. The native target requires mean score and pass
fraction both at least 0.60.

These measurements concern one fixed-height model, prescribed support and a
per-foot contact approximation. Free-base falls, coupled contact, cross-robot
transfer and the registered reference job require separate evidence.

## Known gaps

- GPU batched PPO/SAC optimizers and `frob-worldmodel` imagination rollouts are deferred to later §23 beads.
