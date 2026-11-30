# ADR-WSP-02: Tikhonov Soft Null-Space Projection and Incremental Anchor Bank

- **Status:** Accepted
- **Date:** 2026-11-29
- **Owner:** `frob-weights` (`UWSP-02`, `WP-82`)
- **Cross-references:** `ADR-WSP-01`, `NWSP-REF` (`FROB-REF-505`)

## Context

In realistic high-dimensional neural heads and 1B-parameter world models, the nominal activation covariance matrix $C_0 = \frac{1}{N}\sum_{i=1}^N h_i h_i^\top \in \mathbb{R}^{d \times d}$ rarely possesses a literal zero-eigenvalue null space. Instead, its spectrum decays smoothly (often obeying a power law). Naive hard null-space projection $I - U_r U_r^\top$ forces an arbitrary rank cutoff $r$ and either destroys edit expressiveness or leaks large perturbations along moderately small singular directions. Moreover, sequential patches ($P_1$, then $P_2$) can undo each other if $P_2$ treats $P_1$'s repaired failure cases as unconstrained directions.

## Decision

1. **Tikhonov Soft Null-Space Projector (`TikhonovProjector`):**
   Given symmetric positive semidefinite nominal covariance $C_0 = Q \operatorname{diag}(\sigma_1, \dots, \sigma_d) Q^\top$ (computed via deterministic cyclic Jacobi eigendecomposition in D0 `f64`), define for damping $\lambda \ge 0$:
   $$P_\lambda = Q \operatorname{diag}\!\left(\frac{\lambda}{\sigma_i + \lambda}\right) Q^\top.$$
   - For $\sigma_i \gg \lambda$ (high-variance nominal directions), $\frac{\lambda}{\sigma_i + \lambda} \to 0$, suppressing edits cleanly.
   - For $\sigma_i \ll \lambda$ (near-null directions), $\frac{\lambda}{\sigma_i + \lambda} \to 1$, preserving edit authority.
   - At $\lambda = 0$, $P_0$ recovers exact hard null-space projection onto $\{\sigma_i \le \text{tol}\}$.
2. **Empirical Leakage Gate (`FROB-REF-505`):**
   Every projected delta $\Delta W_{\text{safe}} = \Delta W \cdot P_\lambda$ is evaluated directly against every anchor vector $h_i \in \mathcal{A}$ in the `AnchorBank`:
   $$\max_{h_i \in \mathcal{A}} \|\Delta W_{\text{safe}} h_i\|_\infty \le \epsilon_{\text{leak}}.$$
   Exceeding $\epsilon_{\text{leak}}$ unconditionally refuses the patch with `FROB-REF-505` (exit 3).
3. **Incremental Anchor Bank (`AnchorBank`):**
   After any patch $P_k$ passes verification, the latent activations of its repaired failure scenarios (Minimal Counterexample Witness, MCW) are appended to the `AnchorBank` via `push_batch`. Subsequent patch $P_{k+1}$ projects against the cumulative bank $C_0^{(k)}$, mathematically preventing patch-on-patch regressions.

## Consequences

- Deterministic, zero-`unsafe`, closed-form stability without iterative projection heuristics.
- Composing sequences of independent surgical repairs becomes monotonic on previously fixed regimes.
