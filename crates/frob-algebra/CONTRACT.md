# Crate Contract: `frob-algebra`

Layer 1, Rank 2 — Compute plane — Tier Solid (`RCB-07B`, §13, §34.2, §34.3; scope cap 14,000 lines of Rust including tests).

## Purpose

`frob-algebra` implements finite-group symmetry representation theory ($C_2$, $D_2$, $D_n$), Reynolds isotypic projectors $P_\chi = \frac{d_\chi}{|G|} \sum_{g \in G} \chi(g) \rho(g)$, block-diagonal isotypic linear solves, runtime equivariance defect detection ($\delta_{\text{sym}} = \max_{g \in G} \|M \rho(g) - \rho(g) M\|_F / \|M\|_F$), and an exact dense linear-solver fallback whenever symmetry is broken ($\delta_{\text{sym}} > 10^{-11}$).

## Inputs

- Finite symmetry group specifications (`FiniteGroup`: `C2`, `D2`, `Dn`) and signed permutation representations (`SignedPermutationMatrix`).
- Symmetric positive-definite / linear system matrices `DenseMatrix` and right-hand-side vectors `Vec<f64>`.

## Outputs

- Orthogonal Reynolds isotypic projectors (`IsotypicDecomposition`), symmetry-reduced block-diagonal linear solutions, and explicit `ReynoldsSolveOutcome` tagging whether isotypic reduction ran or transparently bypassed to the dense fallback due to equivariance defect.

## Invariants

- **Projector idempotence and partition of unity:** $P_\chi^2 = P_\chi$, $P_\chi P_{\chi'} = 0$ ($\chi \neq \chi'$), and $\sum_\chi P_\chi = I$ to $< 10^{-12}$.
- **Equivariance defect bypass:** Whenever $\delta_{\text{sym}} > 10^{-11}$ (for example asymmetric left/right mass or unequal leg inertia), the solver transparently falls back to exact dense Gaussian elimination with partial pivoting and tags `ReynoldsMode::DenseBypass { delta_sym }`.
- **Workspace hygiene (L-1, L-7, L-11):** Layer 1, rank 2, compute plane; zero `unsafe` (`#![forbid(unsafe_code)]`); zero stdout/stderr printing.

## Refusals

No crate-local refusal codes at initial landing (`refusals = []`); singular matrices return structured `AlgebraError::SingularMatrix` and invalid group sizes return `AlgebraError::InvalidGroupOrder`.

## Determinism class

`D0` (Exact) for group tables, character tables, and signed permutation algebra; `D1` (deterministic IEEE-754) for dense and isotypic floating-point solves.

## Evidence class of outputs

`Tested` for verified symmetry decompositions and solves against dense linear-system oracles; never `Certified` or `Proved` without an independent offline certificate.

## Validity domain

- Finite groups $C_2$, $D_2$, and $D_n$ ($n \ge 2$) acting faithfully by orthogonal signed permutations on finite-dimensional coordinate spaces.
- Finite non-singular linear systems $A x = b$.

## Oracles

- Exact residual equivalence $\|x_{\text{reynolds}} - x_{\text{dense}}\|_\infty < 10^{-12}$ on $C_2$- and $D_2$-equivariant systems (`tests/reynolds_sym.rs`).
- Asymmetric mass negative control ($\delta_{\text{sym}} > 10^{-11}$) proving automatic dense bypass (`tests/reynolds_sym.rs`).

## Known gaps

- Higher-order non-abelian 2D irrep splitting for $D_n$ ($n \ge 5$) currently projects cleanly onto 1D irreps plus the orthogonal complement block (preserving exact solution equivalence with dense solve); full 2D irrep block-splitting lands downstream.
