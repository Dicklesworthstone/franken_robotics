# Crate Contract: `frob-design`

Layer 2, Rank 2 — Compute plane — Tier Solid (`RCB-07A`, §14, §6.2, §34.2; scope cap 18,000 lines of Rust including tests).

## Purpose

`frob-design` owns the `.fbot` robot description DSL parser, SI dimensional checker, canonical serializer, and algebraic bidirectional typed-edit lens engine (`lens.rs`) satisfying `GetPut` and `PutGet` laws across parameter edits.

## Inputs

- `Design::from_bytes` reads a canonical `frob.design/1` template application. `Design::read_with` also reads an import and obtains the links, original contact guesses and loss report from the source inspector. The file embeds the resolved XML, its digest, the digests of referenced meshes and the changed values. `Design::migrate` reads a flat design and returns its assumptions separately.

- The A-01 kinematic projection reads the JSON view with an explicit root, joints, closures and samples. Axes and points use the common home frame. Lengths are metres. Rational coefficients are signed integer strings or ratios. A rotation coordinate is the tangent of the half-angle divided by the axis norm. The reader rejects duplicate and unknown fields.

- `.fbot` source strings declaring robot name, symmetry family, dimensional scalar fields (e.g., `wheel_radius = 60 mm`, `mass = 4.5 kg`, `max_torque = 1.2 N*m`), and link/joint sections.
- Typed field edit operations (`FieldPath`, `FieldValue`) for bidirectional lens updates.

## Outputs

- The design ID is the domain-separated digest of the canonical term. Names of files, locations of blobs and edit history do not enter it. The template compiler returns a `frob_fsim::model::Robot` with inertias, geometry, joints, controls, a payload site and field provenance. Body quantities and SVG projections describe the initial pose. Reach is the largest horizontal distance from the centre of mass to a projected bounding corner. Stance area is the convex hull of the bottom contact centres.

- Validated `FbotDocument` ASTs with SI-normalized typed quantities (`frob_core::qty`), canonical `.fbot` text, and structured `DesignDiagnostic` errors carrying exact line number, field name, expected dimension, and observed dimension on any unit mismatch.

## Invariants

- Document quantities retain their exact decimal SI values through 18 fractional places. Edits validate together and report before and after values. A template writes all defaults. The import form omits edits equal to original values. A mission supplies its own load, so the compiler includes the rated load only for a standalone robot. All three authorization flags must be false.

- **Dimensional safety (L-6):** Every dimensional field is validated against its declared physical dimension (`Length`, `Mass`, `Torque`, `Force`, `Angle`, `Inertia`, `Dimensionless`); unit mismatches such as `wheel_radius = 60 kg` fail deterministically with line/field/expected/observed diagnostics.
- **Bidirectional lens laws (`§6.2`):** `put(s, get(s)) == s` (`GetPut`) and `get(put(s, v)) == v` (`PutGet`) hold for every valid editable field, rejecting dimension-mismatched edits without mutating the document.
- **Workspace hygiene (L-1, L-7, L-11):** Layer 2, rank 2, compute plane; zero `unsafe` (`#![forbid(unsafe_code)]`); zero stdout/stderr printing.

## Refusals

The flat parser returns `DesignDiagnostic`. The document reader and compiler return `DesignError` with the field, observed value, requirement and refusal code. Codes 102, 103, 111, 125 and 816 cover units, malformed or unmapped fields, range and geometry conflicts, schema mismatch and authorization respectively.

## Determinism class

`D0` (Exact) for parsing, dimensional checking, canonical formatting, and lens application.

## Evidence class of outputs

`Tested` for parsed/checked design ASTs and lens round-trip proofs.

## Validity domain

- UTF-8 `.fbot` documents with finite numeric literals and supported SI unit suffixes (`m`, `mm`, `cm`, `kg`, `g`, `N`, `N*m`, `rad`, `deg`, `kg*m^2`, `1`).

## Oracles

- `tests/design_document.rs` checks identities, inverses, parameter conflicts, mirror symmetry, contacts, provenance and migration. The referee consumer exercises 1,000 samples per family and compares engine mass, support, turning and MJCF replay in `crates/frob-verbs/tests/design_document.rs`.

- Dimensional mismatch negative control (`wheel_radius = 60 kg`) and `GetPut`/`PutGet` algebraic lens law tests (`tests/fbot_and_units.rs`).
- `tests/conformance.rs` enforcing Rule L-6 and contract completeness.

## Known gaps

- Full nested articulated sub-assembly include graphs and macro expansion land in follow-on Skeleton beads; flat link/joint parameter blocks cover Threshold Cart, Quadruped, and G1 descriptions.
