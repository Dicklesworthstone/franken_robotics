# Crate Contract: `frob-phylum`

Layer 3, Rank 4 — Compute plane — Tier Solid+Frontier (`RCB-08`, §17; scope cap 10,000 lines of Rust including tests).

## Purpose

`frob-phylum` classifies validated `frob-model::RobotModel` instances into canonical locomotion and manipulation morphology phyla (`WheeledCart`, `Quadruped`, `BipedHumanoid`, `FixedManipulator`, `Custom`) with symmetry-group and contact-footprint invariants used by Mondrian CRC strata (`RCB-17`) and batched GPU phylum dispatch (`RCB-08`).

## Inputs

- Validated `frob-model::RobotModel` instances.

## Outputs

- Canonical `PhylumRecord { phylum, canonical_tag, nominal_contact_points, symmetry }` with deterministic `D0` classification.

## Invariants

- **Canonical phylum tags:** `cart-2wd` maps to `wheeled-cart`, `quadruped-12dof` maps to `quadruped`, and `g1-29dof` maps to `biped-humanoid`.
- **Workspace hygiene (L-1, L-6, L-7, L-11):** Layer 3, rank 4, compute plane; zero bare `f64` in public signatures; zero `unsafe` (`#![forbid(unsafe_code)]`); zero stdout/stderr printing.

## Refusals

No crate-local refusal codes at initial landing (`refusals = []`).

## Determinism class

`D0` (Exact) for morphology classification and phylum tag generation.

## Evidence class of outputs

`Tested` for morphology classification tests across `cart-2wd`, `quadruped-12dof`, and `g1-29dof`.

## Validity domain

- Any validated `frob-model::RobotModel`.

## Oracles

- Phylum classification & Mondrian parent-phylum tag consistency tests (`tests/conformance.rs`).

## Known gaps

- GPU phylum warp-packing schedule lowers inside `spark/frob-spark-*` annexes once E1/E2 hardware parity runs.
