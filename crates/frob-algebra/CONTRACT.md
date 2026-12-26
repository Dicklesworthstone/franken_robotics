# Crate Contract: `frob-algebra`

Layer 1, Rank 2 — Compute plane — Tier Solid (`RCB-07B`, §13, §34.2, §34.3; scope cap 14,000 lines of Rust including tests).

## Purpose

The Solid `order` module (BD-052, C-12) computes least resource
requirements for monotone maps. It also reduces sets of alternatives to
their Pareto frontiers. The calling model supplies the physical equations.

`frob-algebra` implements finite-group representations ($C_2$, $D_2$, $D_n$), Reynolds isotypic projectors $P_\chi = \frac{d_\chi}{|G|} \sum_{g \in G} \chi(g^{-1}) \rho(g)$, block-diagonal linear solves, runtime equivariance defect detection ($\delta_{\text{sym}} = \max_{g \in G} \|M \rho(g) - \rho(g) M\|_F / \max(1, \|M\|_F)$), and a dense fallback when symmetry is broken.

## Inputs

- `order` accepts an explicit relation on up to 4,096 indices, total
  chains with a lower endpoint, their products and opposite orders.
  Iteration takes a bottom, a monotone map, an admitted bound and a
  maximum number of map evaluations. Continuous scalar iteration takes
  a `Rational` or finite `f64`, with an optional witness or contraction
  constant in [0, 1).
- The Solid `field` module takes rational coefficients and a size budget from
  `frob_core::exact`. The order for an n-fold rotation is lcm(n,4).
- Finite groups (`FiniteGroup` variants `C2`, `D2`, `Dn`) and signed permutation actions (`GroupAction`, `SignedPermOp`). Signed images map each source index to its destination. Klein order is `e,lr,fb,diag`. Dihedral order is rotations then reflected rotations $r^j s$, so `Dn(2)` uses `e,diag,lr,fb`.
- Symmetric positive-definite / linear system matrices `DenseMatrix` and right-hand-side vectors `Vec<f64>`.

## Outputs

- `kleene` and `try_kleene` return `FixedPoint`, `LeftBound` or `Budget`.
  A first exit contains the full chain from bottom and the first offending
  zero-based coordinate. Budget exhaustion gives the last lower bound.
  `bracket` reports the scalar arithmetic mode and either a checked upper
  witness or the label `lower-bound-only`.
- Minimal and maximal antichains generate up-sets and down-sets. An
  intersection uses the whole finite carrier, including incomparable
  common bounds. `one_minimal` checks only immediate predecessors.
- `CyclotomicField<M>` supplies canonical elements of ℚ(ζₘ), exact inverses,
  real signs, embeddings into common multiples and enclosing complex intervals.
  `ExactIsometry` verifies orthogonality and determinant ±1 on real coordinates.
  Translations affect points, polar vectors use P, and axial vectors use det(P)P.
- Orthogonal `IsotypicProjector`s with positive rank and `IsotypicBlockSolve` with an explicit `ReynoldsMode`. The former Dn label `complement_2d` splits into `alternating` and `alternating-det` for even orders of rotation and `plane-k` for each frequency $1 \leq k < n/2$ present in the action.
- `PreparedAction` retains an orthonormal basis across matrices. `PreparedSolve` borrows one immutable matrix, reuses its pivoted factors across right-hand sides and reports backward error and any dense fallback reason. `block_dims` reports the isotypic ranks. `factor_dims()` reports the actual numeric factor sizes, including a dense backup after first use.

## Invariants

- The sequence starts at bottom. Every step must ascend. The iteration
  count is the number of strict advances, with a further equality check
  required for a fixed point. A bound violation stops at its first edge.
- Under the resource order, A ⊑ B means every member of B lies above a
  member of A. Each step on antichains reduces its entire image. Sorting
  fixes the encoding independently of the partial order.
- Every proposed upper bound U must cover the lower iterate and satisfy
  f(U) ≤ U on a fresh evaluation, even for a contraction proposal.
- Equality is coefficient equality after reduction modulo Φₘ. Conjugation maps
  ζₘ to ζₘ⁻¹. Only ordering uses the distinguished primitive root and outward
  intervals, after an exact test for zero. Checked short coefficients promote
  to the shared integer kernel before any overflowing operation.
- **Projector idempotence and partition of unity:** $P_\chi^2 = P_\chi$, $P_\chi P_{\chi'} = 0$ ($\chi \neq \chi'$), and $\sum_\chi P_\chi = I$ to $< 10^{-12}$.
- **Equivariance defect bypass:** Whenever $\delta_{\text{sym}} > 10^{-11}$ (for example asymmetric left/right mass or unequal leg inertia), the solver transparently falls back to exact dense Gaussian elimination with partial pivoting and tags `ReynoldsMode::DenseBypass { delta_sym }`.
- On a real dihedral plane, pair the reflection-even basis with its image under $(R-R^{-1})/(2\sin(2\pi k/n))$. Verify both generator actions, orthogonality and $M Q_i=Q_i A$ for each family before sharing one multiplicity factor. Retain every component of the right-hand side. This rule concerns a linear solve only.
- Measure reconstruction relative to $\|M\|_F$ even for small matrices. Guard conditioning across all factors and check $\|Mx-b\|_2/(\|M\|_F\|x\|_2+\|b\|_2)\le 10^{-11}$ on each solution, defining zero over zero as zero. Retry the original dense problem if the reduction fails. The caller selects `BlockPolicy::ReferenceOnly` when KILL-MARROW-BLOCKS is active.
- **Workspace hygiene (L-1, L-7, L-11):** Layer 1, rank 2, compute plane; zero `unsafe` (`#![forbid(unsafe_code)]`); zero stdout/stderr printing.

## Refusals

The order constructor names the missing reflexive index, antisymmetry
pair or transitivity triple. Capacity errors report requested and
permitted counts for relations and antichains (65,536 members).
`NotAscending` identifies the first failing step and both values.
Malformed bounds, values outside the carrier, invalid contraction
constants and arithmetic failures are errors. BD-103 owns FROB-REF-116.

Mechanical discovery refuses unsupported finite groups with FROB-REF-214.
The reply includes the order, generators, a supported subgroup and the
ranked repairs for the unsupported-family trigger.

The default 4,096-bit budget applies to reduced numerators and denominators.
FROB-REF-215 reports the expression, input ranges, observed need and declared
cap. No approximate value is substituted. A dense field workspace exceeding
the 64 MiB admission estimate fails with `InvalidShape` before allocating Φ.

Singular matrices return `AlgebraError::SingularMatrix` and invalid group sizes return `AlgebraError::InvalidGroupOrder`. Invalid dimensions, signed permutations, group products and requests exceeding the dense workspace limit return `DimensionMismatch` or `InvalidRepresentation`.
An unrepresentable norm or a failed original-equation check after dense fallback returns `UnreliableSolve`.

## Determinism class

Exact order operations are D0. The antichain digest streams the
`frob.antichain/1` tag and a zero byte, member count, then each canonical
member's length and bytes in lexical order. Counts and lengths are
little-endian u64. The caller must supply a deterministic, injective
member encoding. Floating brackets carry the `continuous-f64` label.

`D0` (Exact) for group tables, linear character tables and signed permutation algebra. The real plane characters, projectors and solves use floating point. Their tests compare numerical errors within tolerance.

## Evidence class of outputs

### Resource orders

Finite fixed points are `Tested` on the supplied maps. A checker can
replay each edge of a `LeftBound` witness or evaluate f(U) directly.
The general theorem belongs to T-12. No iteration count establishes proof.

### Mechanical symmetry

`SymmetryInput::discover` checks tree incidence, central inertia colours,
joint screws, reflected limits, transmissions, bus edges and loop labels.
It expresses all permutations and signs in the caller's original numbering.
Replaying the complete witness with `MechGroup::verify_against` checks
the multiplication table, characters and first mismatches. Exact and
constructor-verified witnesses qualify for `Certified`. Imported results
record the positive tolerance and remain `Tested`. A continuous axis
admits only the finite subgroup generated by checked declarations.

The tree check for constructor-backed grid layouts uses unit point
measures only to verify incidence, with geometry and physical properties
identified by each module's card. It returns the original checked action
for subsequent observation and task restriction. Mechanical symmetry
alone never authorizes policy reuse.

### Linear solves

`Tested` for verified symmetry decompositions and solves against dense linear-system oracles; never `Certified` or `Proved` without an independent offline certificate.

BD-325 remains Frontier (opt-in). [PILOT-MARROW-01](../../docs/delivery/pilots/marrow-blocks-review.md)
matched six hand counts and detected both planted errors. GATE-MARROW-04
still governs the layer. The learning comparison is separate.

### Observation-equivariant layers

With `frontier-blocks`, pass `EquivariantLinear::new` an `ObsGroup` and two
signed channel actions in its element order. Both must respect all generator
products. `LayerCache` holds one decomposition per instance. Reuse requires
the same observation key (including the model), subgroup and ordered actions.
Use one cache per layer to retain several decompositions.

Frobenius reciprocity reduces each orbit to the signed eigenspace of its
stabilizer. Applying the same irrep matrices to those directions aligns
copies across both spaces. In the real case the free matrix acts on copy
indices. A complex pair has two real coordinates per pair of copies, for
the identity and a quarter turn. `parameter_count` counts weights alone.
`num_params` also counts one bias per fixed output direction. The basis
maps have unit Frobenius norm, so `transpose` is both the gradient pullback
and the coordinate map for orthogonal projection. `apply_blocks` applies
the linear part. Add `expand_bias` separately.

For canonical presentations, `Presentation::audit` checks the full column
Gram matrices and every unit map under the generators. It compares the
dimension with a separate count of signed matrix-unit orbits whose
stabilizers preserve sign. This audit confers no authority to tie a policy.
The 49 presentations cover Cn and Dn for n from 1 through 12, their
products with C2, and S4. Unsupported and quaternionic cases are refused
with FROB-REF-214. Exact sums reduce modulo the cyclotomic polynomial of
order 4n with a 63-bit magnitude budget (FROB-REF-215). Ordered spaces
have 1 to 1,024 channels each and the dense workspace limit is 64 MiB.
The construction uses exact phases and integral axes. Normalization,
expansion, application and the idempotence-checked `reynolds_layer`
reference path use finite binary64 (D2). These results are `Tested`.

## Validity domain

- The exclusion argument requires monotonicity on the full domain.
  `check_monotone` takes a complete finite enumeration. A check on the
  visited orbit alone can miss a decrease elsewhere. Finite height
  guarantees stationarity or a bound exit given enough evaluations.
  The continuous interpretation assumes a least fixed point and the
  monotone, Scott-continuous maps of §25.21.1.
- The exact mechanical policy covers 1 through 12 folds. The field accepts
  other positive orders subject to the same size and dense storage checks.
  Integral character tables retain their separate, narrower arithmetic limit.
- Finite groups $C_2$, $D_2$, and $D_n$ ($n \ge 2$) acting by orthogonal signed permutations, including quotient actions.
- Finite non-singular linear systems $A x = b$.

## Oracles

- `tests/order.rs` checks the exact spiral, a discrete catalogue with two
  fixed points, the pack and the KA-262 fill error. In `frob-conformance`,
  `oracle_cross_check_d5_kleene` compares 1,000 finite products with the
  exhaustive D.5 solver. The C-12 budget suite in `frob-design` binds both
  the reference and this implementation to B1–B4.
- `tests/cyclotomic.rs` compares computed real minimal polynomials against
  the seven N13-13 rows and signs against independent fixed-point root
  bisection. It checks reciprocal, rotation order, mirror parity, refusal
  and near-zero cases without consulting the floating-point solver.
- A seeded periodic 18-coordinate system compares four shared 3 by 3 factors with independently pivoted Gaussian elimination and a cached full LU on 1,000 different inputs. An asymmetric single-site load must invalidate the reduction. The test reports preparation and checked application time without inferring a speedup from dimensions.

- Exact residual equivalence $\|x_{\text{reynolds}} - x_{\text{dense}}\|_\infty < 10^{-12}$ on $C_2$- and $D_2$-equivariant systems (`tests/reynolds_sym.rs`).
- Asymmetric mass negative control ($\delta_{\text{sym}} > 10^{-11}$) proving automatic dense bypass (`tests/reynolds_sym.rs`).
- Six-site, three-channel Fourier projector comparison and signed regular representations for $n=2,3,4,5,6$ (`tests/reynolds_sym.rs`).

## Known gaps

- A small increment never certifies a continuous fixed point. Floating
  comparisons describe the evaluated map and provide no exact certificate
  for a physical model. Nonmonotone alternatives, shared-resource timing
  and catalogue coverage remain the consumer's responsibility.
- The dense solver evaluates plane characters numerically. The opt-in layer
  checks character products exactly for its supported presentations.
