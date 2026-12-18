# ADR-WSP-03: Dual Symmetry Equivariance Modes (Exact Group, Empirical Procrustes, Output Reynolds)

- **Status:** Accepted
- **Date:** 2026-11-29
- **Owner:** `frob-weights` (`UWSP-02`, `WP-82`)
- **Cross-references:** `ADR-WSP-01`, `NWSP-REF` (`FROB-REF-509`), `UWM-02` (Tail Hypothesis T1)

## Context

Physical vehicle and robot policies obey left/right mirror symmetry (and other finite group symmetries $G$, e.g., $C_2$ steering reflection). When a surgical patch fixes a left-turn failure without enforcing equivariance, it can introduce an asymmetric steering bias on right turns. However, while synthetic or structured low-dimensional state inputs have an exact known permutation/sign representation $\rho_{\text{in}}(g)$, a pretrained video world model's internal latent space $z \in \mathbb{R}^d$ has NO guaranteed coordinate-level mirror permutation: horizontally flipping a dashcam video maps $z(v) \mapsto z(\operatorname{flip}(v))$ through an unknown learned linear or nonlinear operator!

## Decision

`frob-weights::project::SymmetryMode` mandates explicit selection among three distinct, honest modes:

1. **`SymmetryMode::ExactGroup(GroupRep)`:** Used ONLY when exact finite-group representations $\rho_{\text{in}}(g), \rho_{\text{out}}(g)$ are known (e.g., Ackermann kinematic inputs `[lat_err, speed]`, quadruped bilateral joint layouts). Applies exact Reynolds averaging:
   $$\Pi_G(\Delta W) = \frac{1}{|G|}\sum_{g \in G} \rho_{\text{out}}(g)^{-1}\,\Delta W\,\rho_{\text{in}}(g).$$
2. **`SymmetryMode::EmpiricalProcrustes`** uses `fit_mirror_intertwiner`. For dimension $d$, supply at least $4d$ distinct fit clips in `z_pairs`, `z_flip_pairs`, `fit_clip_ids` and at least two other clips in `z_held_out`, `z_flip_held_out`, `held_out_clip_ids`. Each row represents one clip. Center each view with its own fit mean, including during held-out scoring. For $M=\tilde Z_{\rm flip}^T\tilde Z$, diagonalize $(M+M^T)/2=Q\Lambda Q^T$ and use $R=Q\operatorname{sign}(\Lambda)Q^T$. Eigenvalues within $10^{-12}$ of zero relative to the largest magnitude receive sign $+1$ and count as ties.
   The `mirror_fit` result reports fit, held-out and shuffled defects, ties and involution errors. The control permutes partners independently within each split and refits, using `shuffle_seed` (default 0). The unrestricted SVD fit remains diagnostic because a rotation may fit perfectly. Only the held-out residual $\|\tilde Z_{\rm held}R^T-\tilde Z_{\rm held,flip}\|_F/\|\tilde Z_{\rm held,flip}\|_F$ is compared with `max_defect` (default 0.05). Exceeding it refuses the edit with **`FROB-REF-509`**.
3. **`SymmetryMode::OutputReynolds`** evaluates the same head on both views and returns $a_{\rm sym}(v)=\tfrac12(a(v)+\rho_{\rm out}^{-1}a(\operatorname{flip}(v)))$. This leaves the weights unchanged. All channels still require an admissible action. At M0 a camera or its latents cannot supply that action.

## Consequences

- Eliminates the epistemic trap of assuming learned video embeddings have exact signed-coordinate mirror symmetry.
- Directly tests and guards against Tail Hypothesis T1 before any world-model weight edit is attempted.
