# Crate Contract: `frob-io`

Layer 2, Rank 4 — Compute plane — Tier Solid (`RCB-07A`, §14, `GATE-SKEL-01`; scope cap 10,000 lines of Rust including tests).

## Purpose

`frob-io` implements deterministic URDF and MJCF robot importers converting external XML robot descriptions into validated `frob-model::RobotModel` instances together with complete `GATE-SKEL-01` `ImportLossReport` records ensuring zero silent drops of unsupported tags or attributes.

## Inputs

- UTF-8 URDF (`<robot>`) or MJCF (`<mujoco>`) XML descriptions.

## Outputs

- `ImportOutcome { model: RobotModel, loss_report: ImportLossReport }` where every unconsumed XML element (e.g., `<gazebo>`, `<material>`, `<visual>`, `<sensor>`, `<tendon>`) is explicitly listed in `loss_report.entries`.

## Invariants

- **Zero silent drops (`GATE-SKEL-01`):** Every recognized XML element not translated into `RobotModel` is recorded in `ImportLossReport` with exact tag name, source line, and loss severity (`VisualOnly`, `DynamicsApproximated`, `UnsupportedTag`).
- **C-03 inertia & topology validation:** Every imported link passes `frob_model::RobotModel::build`, rejecting invalid inertia or cyclic joints.
- **Workspace hygiene (L-1, L-6, L-7, L-11):** Layer 2, rank 4, compute plane; zero `unsafe` (`#![forbid(unsafe_code)]`); zero bare `f64` in public signatures; zero stdout/stderr printing.

## Refusals

No crate-local refusal codes at initial landing (`refusals = []`); malformed XML or C-03 violations return structured `ImportError` diagnostics.

## Determinism class

`D0` (Exact) for URDF/MJCF parsing, `RobotModel` construction, and `ImportLossReport` ordering.

## Evidence class of outputs

`Tested` for imported robot models and loss-report completeness audits.

## Validity domain

- Well-formed URDF (`<robot>`) and MJCF (`<mujoco>`) XML subsets describing rigid links, masses, diagonal principal inertias, and tree joints.

## Oracles

- URDF and MJCF round-trip imports plus unsupported-tag loss-report completeness tests (`tests/conformance.rs`).

## Known gaps

- Mesh geometry decoding (`.stl`/`.obj`/`.dae`) and off-diagonal inertia rotation frames land in follow-on Skeleton beads; all unconsumed mesh/visual tags are explicitly itemized in `ImportLossReport`.
