# Crate Contract: `frob-foundry`

Layer 5, Rank 6 — Decision plane — Tier Frontier (`RCB-09`, `ADR-KILL-TOLERANCE-M5`, §31; scope cap 12,000 lines of Rust including tests).

## Purpose

`frob-foundry` enacts `ADR-KILL-TOLERANCE-M5` (worst-case interval/affine manufacturing tolerance boxes in place of refuted uncorrelated Gaussian RSS) and constructs manufacturing build packets whose every authorization flag is statically typed as `frob_core::auth::PacketAuthorization` (`execution_authorized = false`, `fabrication_released = false`, `hardware_safety_signoff = false`, `sim_to_real_certified = false`).

## Inputs

- Validated `frob-model::RobotModel` definitions and typed SI dimensional tolerance bands (`frob_core::qty::Length`).

## Outputs

- Worst-case interval tolerance envelopes (`WorstCaseToleranceBox`) and `FoundryBuildPacket` artifacts carrying unforgeable `frob_core::auth::PacketAuthorization::VALUE`.

## Invariants

- **Static `NoAuthorization` (`INV-SAFE-05`):** Every `FoundryBuildPacket` statically embeds `PacketAuthorization` (single-inhabitant `False`), making `authorized = true` or `fabrication_released = true` unrepresentable at compile time and rejected by `PacketAuthorization::parse_json` with `FROB-REF-816` at deserialization time.
- **ADR-KILL-TOLERANCE-M5 fallback:** Tolerance stack-up sums absolute worst-case half-widths ($\sum_i |\delta_i|$), never uncorrelated RSS ($\sqrt{\sum_i \delta_i^2}$), preventing optimistic clearance claims under correlated machining/assembly errors.
- **Workspace hygiene (L-1, L-6, L-7, L-11):** Layer 5, rank 6, decision plane; zero bare `f64` in public signatures; zero `unsafe` (`#![forbid(unsafe_code)]`); zero stdout/stderr printing.

## Refusals

No crate-local refusal codes at initial landing (`refusals = []`); tampered authorization JSON raises `frob-core` `FROB-REF-816`.

## Determinism class

`D0` (Exact) for tolerance interval arithmetic and canonical packet serialization.

## Evidence class of outputs

`Estimated` (build packets are engineering proposals, never safety authorizations or fabrication releases).

## Validity domain

- Finite positive `frob_core::qty::Length` tolerances and validated `RobotModel` structures.

## Oracles

- Static `authorized=false` AST/type verification + tampered-JSON `FROB-REF-816` rejection + worst-case vs RSS dominance test (`tests/authorized_false_ast.rs`).

## Known gaps

- STEP/DXF CAD kernel export and CNC fixture CAM generators land only after M5 owner sign-off.
