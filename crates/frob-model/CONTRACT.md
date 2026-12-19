# Crate Contract: `frob-model`

Layer 2, Rank 3 — Compute plane — Tier Solid (`RCB-07A`, §14, `C-03`; scope cap 16,000 lines of Rust including tests).

## Purpose

`frob-model` owns the validated articulated rigid-body kinematic tree (`RobotModel`), physical inertia-cone `C-03` enforcement (rejecting negative mass, non-SPD inertia, and triangle-inequality violations $I_x + I_y \le I_z$), compile-time symmetry group detection ($C_2$ for `cart-2wd`/`g1-29dof`, $D_2$ for `quadruped-12dof`), and deterministic content-addressed `ModelId` derivation.

## Inputs

- A-01 compiles a directed tree and explicit closure joints from the kinematic design. Tangent half-angle coordinates and signed travel define ordered elementary motions. A graph is usable only after its tree reaches each chord endpoint and every joint passes exact dimension and Lie-bracket checks.

- Link and joint descriptions (`LinkSpec`, `JointSpec`) constructed directly or lowered from `frob-design` `.fbot` documents and `frob-io` importers.

## Outputs

- Validated `RobotModel` structures carrying canonical `ModelId`, verified `C-03` inertia certificates, and `SymmetryGroupTag` (`C2`, `D2`, `None`).

## Invariants

- The acyclic robot tree stays acyclic. The kinematic graph stores each extra edge separately, cancels shared path prefixes and transforms all instantaneous screws into one frame. Exact assembly compares all twelve rotation and translation entries. A nonzero helical rotation is outside the rational pose evaluator.

- **Physical inertia cone `C-03`:** Every body satisfies $m > 0$, $I_x, I_y, I_z > 0$, and strict triangle inequalities $I_x + I_y > I_z$, $I_y + I_z > I_x$, $I_z + I_x > I_y$.
- **Acyclic kinematic tree:** Every non-root link references an existing parent link with zero cycles.
- **Exact symmetry detection:** Left-right symmetric pairs yield `C2`, four-quadrant symmetric legs yield `D2`, and any mass/inertia mismatch breaks symmetry cleanly to `None`.
- **Workspace hygiene (L-1, L-6, L-7, L-11):** Layer 2, rank 3, compute plane; zero `unsafe` (`#![forbid(unsafe_code)]`); zero stdout/stderr printing.

## Refusals

No crate-local refusal codes at initial landing (`refusals = []`); invalid bodies/trees return structured `ModelError` diagnostics.

## Determinism class

`D0` (Exact) for tree validation, inertia cone checks, symmetry classification, and `ModelId` hashing.

## Evidence class of outputs

`Tested` for validated robot models and symmetry tags.

## Validity domain

- Finite positive masses (`frob_core::qty::Mass`), finite SPD principal inertia triples, and finite acyclic link/joint topologies.

## Oracles

- Negative controls rejecting negative mass, non-SPD inertia, and `I_x + I_y <= I_z` violations plus `cart-2wd` ($C_2$), `quadruped-12dof` ($D_2$), and `g1-29dof` ($C_2$) symmetry checks (`tests/conformance.rs`).

## Known gaps

- Full off-diagonal $3 \times 3$ inertia tensor eigenvalue decomposition lands in follow-on Skeleton beads; principal-axis inertia triples enforce exact `C-03` conditions directly.
