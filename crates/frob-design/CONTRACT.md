# Crate Contract: `frob-design`

Layer 2, Rank 2 — Compute plane — Tier Solid (`RCB-07A`, §14, §6.2, §34.2; scope cap 18,000 lines of Rust including tests).

## Purpose

`frob-design` owns the `.fbot` robot description DSL parser, SI dimensional checker, canonical serializer, and algebraic bidirectional typed-edit lens engine (`lens.rs`) satisfying `GetPut` and `PutGet` laws across parameter edits.

## Inputs

- The A-01 kinematic projection reads the JSON view with an explicit root, joints, closures and samples. Axes and points use the common home frame. Lengths are metres. Rational coefficients are signed integer strings or ratios. A rotation coordinate is the tangent of the half-angle divided by the axis norm. The reader rejects duplicate and unknown fields.

- `.fbot` source strings declaring robot name, symmetry family, dimensional scalar fields (e.g., `wheel_radius = 60 mm`, `mass = 4.5 kg`, `max_torque = 1.2 N*m`), and link/joint sections.
- Typed field edit operations (`FieldPath`, `FieldValue`) for bidirectional lens updates.

## Outputs

- Validated `FbotDocument` ASTs with SI-normalized typed quantities (`frob_core::qty`), canonical `.fbot` text, and structured `DesignDiagnostic` errors carrying exact line number, field name, expected dimension, and observed dimension on any unit mismatch.

## Invariants

- **Dimensional safety (L-6):** Every dimensional field is validated against its declared physical dimension (`Length`, `Mass`, `Torque`, `Force`, `Angle`, `Inertia`, `Dimensionless`); unit mismatches such as `wheel_radius = 60 kg` fail deterministically with line/field/expected/observed diagnostics.
- **Bidirectional lens laws (`§6.2`):** `put(s, get(s)) == s` (`GetPut`) and `get(put(s, v)) == v` (`PutGet`) hold for every valid editable field, rejecting dimension-mismatched edits without mutating the document.
- **Workspace hygiene (L-1, L-7, L-11):** Layer 2, rank 2, compute plane; zero `unsafe` (`#![forbid(unsafe_code)]`); zero stdout/stderr printing.

## Refusals

No crate-local refusal codes registered at initial landing (`refusals = []`); dimensional and syntax failures return structured `DesignDiagnostic` values.

## Determinism class

`D0` (Exact) for parsing, dimensional checking, canonical formatting, and lens application.

## Evidence class of outputs

`Tested` for parsed/checked design ASTs and lens round-trip proofs.

## Validity domain

- UTF-8 `.fbot` documents with finite numeric literals and supported SI unit suffixes (`m`, `mm`, `cm`, `kg`, `g`, `N`, `N*m`, `rad`, `deg`, `kg*m^2`, `1`).

## Oracles

- Dimensional mismatch negative control (`wheel_radius = 60 kg`) and `GetPut`/`PutGet` algebraic lens law tests (`tests/fbot_and_units.rs`).
- `tests/conformance.rs` enforcing Rule L-6 and contract completeness.

## Known gaps

- Full nested articulated sub-assembly include graphs and macro expansion land in follow-on Skeleton beads; flat link/joint parameter blocks cover Threshold Cart, Quadruped, and G1 descriptions.
