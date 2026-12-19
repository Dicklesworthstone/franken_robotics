# Crate Contract: `frob-algebra`

Layer 1, Rank 2 — Compute plane — Tier Solid (`RCB-07B`, §13, §34.2, §34.3; scope cap 14,000 lines of Rust including tests).

## Purpose

`frob-algebra` implements finite-group representations ($C_2$, $D_2$, $D_n$), Reynolds isotypic projectors $P_\chi = \frac{d_\chi}{|G|} \sum_{g \in G} \chi(g^{-1}) \rho(g)$, block-diagonal linear solves, runtime equivariance defect detection ($\delta_{\text{sym}} = \max_{g \in G} \|M \rho(g) - \rho(g) M\|_F / \max(1, \|M\|_F)$), and a dense fallback when symmetry is broken.

## Inputs

- Finite groups (`FiniteGroup` variants `C2`, `D2`, `Dn`) and signed permutation actions (`GroupAction`, `SignedPermOp`). Signed images map each source index to its destination. Klein order is `e,lr,fb,diag`. Dihedral order is rotations then reflected rotations $r^j s$, so `Dn(2)` uses `e,diag,lr,fb`.
- Symmetric positive-definite / linear system matrices `DenseMatrix` and right-hand-side vectors `Vec<f64>`.

## Outputs

- Orthogonal `IsotypicProjector`s with positive rank and `IsotypicBlockSolve` with an explicit `ReynoldsMode`. The former Dn label `complement_2d` splits into `alternating` and `alternating-det` for even orders of rotation and `plane-k` for each frequency $1 \leq k < n/2$ present in the action.

## Invariants

- **Projector idempotence and partition of unity:** $P_\chi^2 = P_\chi$, $P_\chi P_{\chi'} = 0$ ($\chi \neq \chi'$), and $\sum_\chi P_\chi = I$ to $< 10^{-12}$.
- **Equivariance defect bypass:** Whenever $\delta_{\text{sym}} > 10^{-11}$ (for example asymmetric left/right mass or unequal leg inertia), the solver transparently falls back to exact dense Gaussian elimination with partial pivoting and tags `ReynoldsMode::DenseBypass { delta_sym }`.
- **Workspace hygiene (L-1, L-7, L-11):** Layer 1, rank 2, compute plane; zero `unsafe` (`#![forbid(unsafe_code)]`); zero stdout/stderr printing.

## Refusals

Singular matrices return `AlgebraError::SingularMatrix` and invalid group sizes return `AlgebraError::InvalidGroupOrder`. Invalid dimensions, signed permutations, group products and requests exceeding the dense workspace limit return `DimensionMismatch` or `InvalidRepresentation`.

## Determinism class

`D0` (Exact) for group tables, linear character tables and signed permutation algebra. The real plane characters, projectors and solves use floating point. Their tests compare numerical errors within tolerance.

## Evidence class of outputs

`Tested` for verified symmetry decompositions and solves against dense linear-system oracles; never `Certified` or `Proved` without an independent offline certificate.

## Validity domain

- Finite groups $C_2$, $D_2$, and $D_n$ ($n \ge 2$) acting by orthogonal signed permutations, including quotient actions.
- Finite non-singular linear systems $A x = b$.

## Oracles

- Exact residual equivalence $\|x_{\text{reynolds}} - x_{\text{dense}}\|_\infty < 10^{-12}$ on $C_2$- and $D_2$-equivariant systems (`tests/reynolds_sym.rs`).
- Asymmetric mass negative control ($\delta_{\text{sym}} > 10^{-11}$) proving automatic dense bypass (`tests/reynolds_sym.rs`).
- Six-site, three-channel Fourier projector comparison and signed regular representations for $n=2,3,4,5,6$ (`tests/reynolds_sym.rs`).

## Known gaps

- Plane characters use trigonometric evaluation. Exact character arithmetic and the `algebra.irreps` verb remain separate work.
