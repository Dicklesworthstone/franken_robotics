# Crate Contract: `frob-learn`

Layer 4, Rank 5 — Decision plane — Tier Solid / Frontier (`RCB-08`, §23; scope cap 18,000 lines of Rust including tests).

## Purpose

`frob-learn` provides pure-Rust, deterministic reinforcement-learning rollout storage, neural and linear policy forward inference, and Generalized Advantage Estimation (GAE). Policies emit untrusted `frob_core::m1_contracts::Proposed<TorqueCmd>` that must pass through `frob-control::GaloisActuatorShield` or `frob-shield` before actuation, and rollouts track reward-free `frob-spec::VerdictKind` task status alongside training signals (`INV-ARENA-01`).

## Inputs

- Dimensionless observation vectors, transition tuples, neural network weights (`MlpPolicy`, `LinearPolicy`), discount factor `gamma`, and trace decay `lambda`.
- Optional `policy::orbit` ridge fits use ordered, finite source clips and held-out source calibration orbits. Signed channel actions name the same elements in the same order and preserve units and scale. The feature map is either identity or a frozen, structurally verified affine map followed by coordinatewise tanh.

## Outputs

- `RolloutBuffer` trajectories tagged with `frob_spec::VerdictKind`, `Proposed<TorqueCmd>` action proposals, and `GaeTrajectory` (TD errors, unnormalized advantages, normalized advantages, and discounted returns).

## Invariants

- **Shield-separated proposals:** `LinearPolicy::forward` returns numbers in the declared output channels. A torque-labelled policy can issue an untrusted `Proposed<TorqueCmd>` via `propose_torques`. Only a shield may certify it.
- **Prefix fits:** A successful update extracts each original once. Failed updates leave both moments and count unchanged. Ordinary ridge uses those original moments. Orbit ridge averages the two moments, adds the physical count times the fixed penalty once, then solves with either full Cholesky or checked `frob-algebra` factors. The optional free intercept requires a positive definite system. All orbit outputs must satisfy the weight and bias transformation laws. Elapsed times are diagnostic only.
- **Reward-free task separation (`INV-ARENA-01`):** Every transition carries a separate `VerdictKind` alongside scalar shaping reward so task pass/fail verdicts never conflate with reward magnitude.
- **Deterministic GAE recurrence (`D0`):** Reverse-time GAE accumulation resets strictly at episode termination (`done == true`) and matches exact closed-form geometric returns when `lambda = 1` and `V = 0`.
- **Workspace hygiene (L-1, L-6, L-7, L-11):** Layer 4, rank 5, decision plane; all dimensionless learning math exemptions declared in `[api.float_ok]`; zero `unsafe`; zero stdout/stderr printing.

## Refusals

No crate-local refusal codes at initial landing (`refusals = []`). Dimension mismatches return `LearnError::DimensionMismatch`.

## Determinism class

`D0` (Exact) for rollout indexing, dense matrix-vector policy forward passes, and reverse-time GAE accumulation.

## Evidence class of outputs

`Estimated` (learned policies and advantage estimates carry no formal safety certification until evaluated through `frob-arena` / `frob-shield`).

## Validity domain

- Finite observations and weights, `gamma` and `lambda` in `[0.0, 1.0]`, matching layer dimensions (`in_dim`, `hidden_dim`, `out_dim`).

## Oracles

- Exact closed-form discounted return check (`lambda = 1, V = 0`), episode boundary truncation check, finite `tanh` MLP torque proposal + `GaloisActuatorShield` certification composition (`tests/conformance.rs`).
- `tests/orbit.rs` compares streamed C2, D2 and signed D6 fits with a literal augmented Householder QR solve on withheld orbits and exercises calibration rejection, split isolation, atomicity and replay.

## Known gaps

- GPU batched PPO/SAC optimizers and `frob-worldmodel` imagination rollouts are deferred to later §23 beads.
