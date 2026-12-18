# Crate Contract: `frob-shield`

Layer 5, Rank 1 — Decision plane — Tier Frontier (`RCB-19`, `RCB-09`, §22; scope cap 8,000 lines of Rust including tests).

## Purpose

`frob-shield` is the Layer-5 runtime Control Barrier Function (CBF) supervisor sitting directly above `frob-control` (Layer 4, rank 2). It guards warm-started log-domain Sinkhorn–Knopp Schrödinger-Bridge policy morphs (`frob_control::log_sinkhorn_morph`) with a discrete-time barrier condition `h(x_{t+1}) >= (1 - alpha) * h(x_t)`, fails closed to a certified zero-torque `CbfSafeStopFallback` whenever either the Sinkhorn solver exhausts its budget or the barrier invariant cannot be maintained, and seals all torque outputs through `frob_control::GaloisActuatorShield` while statically embedding `frob_core::auth::NoAuthorization::VALUE` (`INV-SAFE-05`).

## Inputs

- Source and target policy probability marginals, row-major transport cost matrix, `MorphPolicyConfig`, discrete CBF state `(h_current, h_predicted, alpha)`, candidate action basis, and `GaloisActuatorShield`.

## Outputs

- `ShieldedMorphReport` carrying either `ShieldedMorphDecision::CertifiedMorph` or `ShieldedMorphDecision::SafeStopFallback`, a sealed `Checked<TorqueCmd>`, static `NoAuthorization::VALUE`, and `"reality: no-claim"`.

## Invariants

- **Fail-closed Sinkhorn guard (`RCB-19`):** Any `MorphOutcome::CbfSafeStopFallback` from `frob-control` (e.g., `K = 1` budget exhaustion or non-finite input) unconditionally forces `ShieldedMorphDecision::SafeStopFallback` with zero-torque safe stop.
- **Discrete CBF forward invariance:** A morphed action is accepted only when `h_predicted >= (1 - alpha) * h_current` with finite `alpha in (0, 1]`; barrier violations trigger deterministic CBF fallback.
- **Static `NoAuthorization` (`INV-SAFE-05`):** Every `ShieldedMorphReport` embeds `NoAuthorization::VALUE` (compile-time constant `false`).
- **Workspace hygiene (L-1, L-6, L-7, L-11):** Layer 5, rank 1, decision plane; zero `unsafe` (`#![forbid(unsafe_code)]`); zero stdout/stderr printing.

## Refusals

No crate-local refusal codes at initial landing (`refusals = []`); actuator envelope certification failures surface `frob-core::refusal::Refusal`.

## Determinism class

`D1` (Replay-exact floating point across identical targets matching `frob-control::schrodinger_morph`).

## Evidence class of outputs

`Tested` (runtime shield enforcement verified against negative controls and barrier violations; carries `reality: no-claim` until real-world grounding).

## Validity domain

- Finite positive probability marginals, finite cost matrix, `alpha` in `(0.0, 1.0]`, and valid `MotorEnvelope` definitions.

## Oracles

- Converged `eps = 1e-3` safe morph certification, `K = 1` fail-closed `cbf-safe-stop-fallback` verification, discrete CBF violation interception, and static `NoAuthorization` JSON audit (`tests/conformance.rs`).

## Known gaps

- Multi-step quadratic-program CBF-QP active-set solver and hardware watchdog integration are deferred to later §22 beads.
