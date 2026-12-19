# Crate Contract: `frob-algebra`

Layer 1, Rank 2 — Compute plane — Tier Solid (`RCB-07B`, §13, §34.2, §34.3; scope cap 14,000 lines of Rust including tests).

## Purpose

`frob-algebra` implements finite-group representations ($C_2$, $D_2$, $D_n$), Reynolds isotypic projectors $P_\chi = \frac{d_\chi}{|G|} \sum_{g \in G} \chi(g^{-1}) \rho(g)$, block-diagonal linear solves, runtime equivariance defect detection ($\delta_{\text{sym}} = \max_{g \in G} \|M \rho(g) - \rho(g) M\|_F / \max(1, \|M\|_F)$), and a dense fallback when symmetry is broken.

## Inputs

- Finite groups (`FiniteGroup` variants `C2`, `D2`, `Dn`) and signed permutation actions (`GroupAction`, `SignedPermOp`). Signed images map each source index to its destination. Klein order is `e,lr,fb,diag`. Dihedral order is rotations then reflected rotations $r^j s$, so `Dn(2)` uses `e,diag,lr,fb`.
- Symmetric positive-definite / linear system matrices `DenseMatrix` and right-hand-side vectors `Vec<f64>`.

## Outputs

- Orthogonal `IsotypicProjector`s with positive rank and `IsotypicBlockSolve` with an explicit `ReynoldsMode`. The former Dn label `complement_2d` splits into `alternating` and `alternating-det` for even orders of rotation and `plane-k` for each frequency $1 \leq k < n/2$ present in the action.
- `PreparedAction` retains an orthonormal basis across matrices. `PreparedSolve` borrows one immutable matrix, reuses its pivoted factors across right-hand sides and reports backward error and any dense fallback reason. `block_dims` reports the isotypic ranks. `factor_dims()` reports the actual numeric factor sizes, including a dense backup after first use.

## Invariants

- **Projector idempotence and partition of unity:** $P_\chi^2 = P_\chi$, $P_\chi P_{\chi'} = 0$ ($\chi \neq \chi'$), and $\sum_\chi P_\chi = I$ to $< 10^{-12}$.
- **Equivariance defect bypass:** Whenever $\delta_{\text{sym}} > 10^{-11}$ (for example asymmetric left/right mass or unequal leg inertia), the solver transparently falls back to exact dense Gaussian elimination with partial pivoting and tags `ReynoldsMode::DenseBypass { delta_sym }`.
- On a real dihedral plane, pair the reflection-even basis with its image under $(R-R^{-1})/(2\sin(2\pi k/n))$. Verify both generator actions, orthogonality and $M Q_i=Q_i A$ for each family before sharing one multiplicity factor. Retain every component of the right-hand side. This rule concerns a linear solve only.
- Measure reconstruction relative to $\|M\|_F$ even for small matrices. Guard conditioning across all factors and check $\|Mx-b\|_2/(\|M\|_F\|x\|_2+\|b\|_2)\le 10^{-11}$ on each solution, defining zero over zero as zero. Retry the original dense problem if the reduction fails. The caller selects `BlockPolicy::ReferenceOnly` when KILL-MARROW-BLOCKS is active.
- **Workspace hygiene (L-1, L-7, L-11):** Layer 1, rank 2, compute plane; zero `unsafe` (`#![forbid(unsafe_code)]`); zero stdout/stderr printing.

## Refusals

Singular matrices return `AlgebraError::SingularMatrix` and invalid group sizes return `AlgebraError::InvalidGroupOrder`. Invalid dimensions, signed permutations, group products and requests exceeding the dense workspace limit return `DimensionMismatch` or `InvalidRepresentation`.
An unrepresentable norm or a failed original-equation check after dense fallback returns `UnreliableSolve`.

## Determinism class

`D0` (Exact) for group tables, linear character tables and signed permutation algebra. The real plane characters, projectors and solves use floating point. Their tests compare numerical errors within tolerance.

## Evidence class of outputs

`Tested` for verified symmetry decompositions and solves against dense linear-system oracles; never `Certified` or `Proved` without an independent offline certificate.

BD-325 remains Frontier (opt-in). [PILOT-MARROW-01](../../docs/delivery/pilots/marrow-blocks-review.md)
matched six hand counts and detected both planted errors. GATE-MARROW-04
still governs the layer. The learning comparison is separate.

## Validity domain

- Finite groups $C_2$, $D_2$, and $D_n$ ($n \ge 2$) acting by orthogonal signed permutations, including quotient actions.
- Finite non-singular linear systems $A x = b$.

## Oracles

- A seeded periodic 18-coordinate system compares four shared 3 by 3 factors with independently pivoted Gaussian elimination and a cached full LU on 1,000 different inputs. An asymmetric single-site load must invalidate the reduction. The test reports preparation and checked application time without inferring a speedup from dimensions.

- Exact residual equivalence $\|x_{\text{reynolds}} - x_{\text{dense}}\|_\infty < 10^{-12}$ on $C_2$- and $D_2$-equivariant systems (`tests/reynolds_sym.rs`).
- Asymmetric mass negative control ($\delta_{\text{sym}} > 10^{-11}$) proving automatic dense bypass (`tests/reynolds_sym.rs`).
- Six-site, three-channel Fourier projector comparison and signed regular representations for $n=2,3,4,5,6$ (`tests/reynolds_sym.rs`).

## Known gaps

- Plane characters use trigonometric evaluation. Exact character arithmetic and the `algebra.irreps` verb remain separate work.
