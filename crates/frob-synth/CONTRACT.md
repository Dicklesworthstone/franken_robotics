# Crate Contract: `frob-synth`

Layer 5, Rank 5 — Decision plane — Tier Frontier / Moonshot (`RCB-09`, §25, §28; scope cap 10,000 lines of Rust including tests).

## Purpose

`frob-synth` performs deterministic, bounded morphology + controller co-synthesis over `.fbot` designs. For each candidate `(wheel_radius, axle_torque, PdGains)` tuple within declared SI bounds, it applies typed bidirectional edits via `frob-design`, validates the kinematic/inertia model via `frob-model`, runs the 8-stage `frob-analyze::run_design_check_8_stage` pipeline, and ranks feasible co-designs by minimum actuator torque while embedding static `frob_core::auth::NoAuthorization::VALUE` (`INV-SAFE-05`).

## Inputs

- Base `.fbot` source text, `MotorEnvelope`, discrete SI candidate grids (`Length`, `Torque`), lip height (`Length`), front axle load (`Force`), friction coefficient (`FrictionCoefficient`), and `PdGains` candidates.

## Outputs

- `CoSynthesisReport` containing ranked `CoDesignCandidate` entries, best feasible canonical `.fbot` document + `ModelId` + `PdGains`, static `NoAuthorization::VALUE`, and `"reality: no-claim"`.

## Invariants

- **Deterministic exhaustive grid search (`D0`):** Candidates are evaluated in canonical deterministic order with tie-breaking by minimum `axle_torque`, then minimum `wheel_radius`, then index.
- **Full 8-stage verification:** No candidate is marked feasible unless `run_design_check_8_stage` reports `overall_pass == true` and `threshold_cart_model` succeeds.
- **Static `NoAuthorization` (`INV-SAFE-05`):** Every `CoSynthesisReport` statically embeds `NoAuthorization::VALUE`.
- **Workspace hygiene (L-1, L-6, L-7, L-11):** Layer 5, rank 5, decision plane; zero bare `f64` in public signatures; zero `unsafe` (`#![forbid(unsafe_code)]`); zero stdout/stderr printing.

## Refusals

No crate-local refusal codes at initial landing (`refusals = []`). Parse or lens errors return `SynthError`.

## Determinism class

`D0` (Exact) over finite deterministic candidate grids.

## Evidence class of outputs

`Estimated` (co-synthesized design proposals require downstream arena verification and real-world grounding before hardware fabrication or deployment).

## Validity domain

- Valid `.fbot` source with `wheel_radius`, `chassis_mass`, and `axle_torque` parameters; finite positive candidate radii, torques, and loads.

## Oracles

- Infeasible 60 mm cart co-synthesized into feasible 75 mm cart passing all 8 `design check` stages, deterministic ranking, and static `NoAuthorization` check (`tests/conformance.rs`).

## Known gaps

- Continuous gradient-based / evolutionary topology optimization and `frob-opt` bilevel solvers are deferred to later §28 beads.
