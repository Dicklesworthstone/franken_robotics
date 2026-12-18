# Crate Contract: `frob-contact`

Layer 3, Rank 2 — Compute plane — Tier Solid+Frontier (`RCB-07B`, §18, §7.2; scope cap 22,000 lines of Rust including tests).

## Purpose

`frob-contact` implements exact isotropic 3D Lorentz-cone Coulomb friction projection (`cone.rs`), Semismooth-Newton / Alart–Curnier Lorentz SOCP contact solving (`socp_newton.rs`), Sherman–Morrison–Woodbury active-set Delassus maintenance (`delassus_woodbury.rs`), contact dissipation accounting (`event.rs`), and Cache-Oblivious Van Emde Boas broadphase BVH (`veb_bvh.rs`, `<16`-body brute-force fallback).

## Inputs

- Local contact kinematics (`v_free`, Delassus compliance matrices, restitution $e \in [0, 1]$, friction coefficient $\mu \ge 0$).
- Axis-aligned bounding boxes (`Aabb3`) for rigid-body broadphase culling.

## Outputs

- Exact Lorentz-cone impulses $(f_n, f_{t1}, f_{t2})$ satisfying Signorini–Coulomb complementarity, updated inverse Delassus matrices, non-negative frictional/impact dissipation totals, and canonical sorted overlapping body pairs.

## Invariants

- **True isotropic Lorentz cone (no friction pyramid):** Tangential impulse norm $\sqrt{f_{t1}^2 + f_{t2}^2} \le \mu f_n$ is rotationally invariant to $< 10^{-12}$ across all heading angles.
- **Non-negative contact dissipation:** Frictional work loss $D_{\text{fric}} \ge 0$ and impact dissipation $D_{\text{impact}} \ge 0$ never inject energy.
- **Exact broadphase equivalence:** `veb_bvh` produces the exact same sorted overlapping pair list as $O(N^2)$ brute-force testing, falling back to brute-force below 16 bodies.
- **Workspace hygiene (L-1, L-6, L-7, L-11):** Layer 3, rank 2, compute plane; zero `unsafe` (`#![forbid(unsafe_code)]`); zero stdout/stderr printing.

## Refusals

No crate-local refusal codes at initial landing (`refusals = []`); invalid parameters (negative $\mu$, non-SPD Delassus) return `ContactError`.

## Determinism class

`D1` (deterministic IEEE-754) for iterative contact solves and broadphase pair sorting.

## Evidence class of outputs

`Tested` for verified Lorentz isotropy, Woodbury equivalence, and vEB BVH parity.

## Validity domain

- Finite Delassus compliance matrices with strictly positive diagonals, $\mu \ge 0$, $e \in [0, 1]$, and finite AABBs.

## Oracles

- 36-heading circular friction cone isotropy test, Woodbury vs direct dense inversion `< 1e-12`, and 40-body vEB BVH vs brute-force exact pair parity (`tests/socp_woodbury.rs`).

## Known gaps

- Multi-contact rolling/torsional 4D elliptic friction cones and GPU batched contact islands land in M2 (`frob-spark-*`).
