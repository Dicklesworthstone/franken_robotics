# Crate Contract: `frob-learn`

Layer 4, Rank 5 — Decision plane — Tier Solid / Frontier (`RCB-08`, §23; scope cap 18,000 lines of Rust including tests).

## Purpose

`frob-learn` provides pure-Rust, deterministic reinforcement-learning rollout storage, neural and linear policy forward inference, and Generalized Advantage Estimation (GAE). Policies emit untrusted `frob_core::m1_contracts::Proposed<TorqueCmd>` that must pass through `frob-control::GaloisActuatorShield` or `frob-shield` before actuation, and rollouts track reward-free `frob-spec::VerdictKind` task status alongside training signals (`INV-ARENA-01`).

## Inputs

- Dimensionless observation vectors, transition tuples, neural network weights (`MlpPolicy`, `LinearPolicy`), discount factor `gamma`, and trace decay `lambda`.

## Outputs

- `RolloutBuffer` trajectories tagged with `frob_spec::VerdictKind`, `Proposed<TorqueCmd>` action proposals, and `GaeTrajectory` (TD errors, unnormalized advantages, normalized advantages, and discounted returns).

## Invariants

- **Shield-separated proposals:** Policy forward passes return `Proposed<TorqueCmd>` (never `Checked<TorqueCmd>`), preserving the compile-time safety-shield boundary.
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

## Known gaps

- GPU batched PPO/SAC optimizers and `frob-worldmodel` imagination rollouts are deferred to later §23 beads.
