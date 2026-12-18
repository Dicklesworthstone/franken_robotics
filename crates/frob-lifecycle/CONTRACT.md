# Crate Contract: `frob-lifecycle`

Layer 5, Rank 7 — Decision plane — Tier Moonshot (`RCB-09`, §31; scope cap 6,000 lines of Rust including tests).

## Purpose

`frob-lifecycle` estimates cumulative actuator and drivetrain mechanical fatigue (Palmgren–Miner linear damage accumulation) and thermal insulation aging (Arrhenius 10 K halving rule) over typed duty-cycle histories from `frob-actuate`, linked to a `frob-foundry::FoundryBuildPacket`. Every assessment is unconditionally wrapped in `frob-ground::GroundResult` (`EvidenceClass::Estimated`) and statically embeds `frob_core::auth::NoAuthorization::VALUE` alongside `"reality: no-claim"`.

## Inputs

- `LifecycleSpec` (rated reference torque, S-N slope exponent, reference life cycles, reference insulation temperature, doubling interval) and ordered `DutyCycleBin` records (`Torque`, `Temperature`, `Time`, cycle counts), optionally linked to a `FoundryBuildPacket` and `ThermalStepOutcome`.

## Outputs

- `GroundResult<LifecycleAssessment>` carrying cumulative Miner damage fraction (`Ratio`), thermal aging fraction (`Ratio`), combined damage fraction (`Ratio`), remaining-useful-life fraction (`Ratio`), retirement flag, `NoAuthorization::VALUE`, and `"reality: no-claim"`.

## Invariants

- **Monotonic non-negative wear accumulation:** Appending any duty bin never decreases cumulative mechanical or thermal damage (`D_mech >= 0`, `D_therm >= 0`, `D_total = D_mech + D_therm`).
- **Unconditional `Estimated` evidence (`ADR-GROUND-08`):** Wrapping outputs in `GroundResult::estimated` makes `Tested`/`Certified`/`Proved` lifecycle claims unrepresentable.
- **Static `NoAuthorization` (`INV-SAFE-05`):** Every `LifecycleAssessment` statically carries `NoAuthorization::VALUE` (`false` on all fields) and `"reality: no-claim"`.
- **Workspace hygiene (L-1, L-6, L-7, L-11):** Layer 5, rank 7, decision plane; zero bare `f64` in public signatures; zero `unsafe` (`#![forbid(unsafe_code)]`); zero stdout/stderr printing.

## Refusals

No crate-local refusal codes at initial landing (`refusals = []`).

## Determinism class

`D0` (Exact) over ordered duty-cycle bin sequences.

## Evidence class of outputs

`Estimated` (fleet wear and remaining useful life projections are strictly uncertified engineering estimates; `"reality: no-claim"`).

## Validity domain

- Positive reference torque, positive reference life cycles and reference rated hours, positive S-N Basquin exponent, and finite operating temperatures.

## Oracles

- Unit-load Miner identity (`n = N_ref` at `tau = tau_ref` yields `D_mech = 1.0`), Arrhenius 10 K doubling check (`T = T_ref + 10 K` doubles thermal wear rate), retirement trigger at `D >= 1.0`, `GroundResult` `Estimated` class, and static `NoAuthorization` check (`tests/conformance.rs`).

## Known gaps

- Fleet-wide Weibull Bayesian updating from physical hardware maintenance logs is deferred to post-M5 §31 beads.
