# ADR-WSP-03: Dual Symmetry Equivariance Modes (Exact Group, Empirical Procrustes, Output Antisymmetry)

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
2. **`SymmetryMode::EmpiricalProcrustes { r_flip, rho_out_flip, max_defect }`:** Used on learned video world-model latents ONLY after empirically fitting the orthogonal mirror intertwiner $R_{\text{flip}} \in O(d)$ via SVD Procrustes on paired `(v, hflip(v))` clips (`fit_procrustes_intertwiner`) and verifying that the normalized residual defect
   $$\delta_{\text{sym}} = \frac{\|Z_{\text{flip}} - R_{\text{flip}} Z\|_F}{\|Z_{\text{flip}}\|_F} \le \delta_{\max}.$$
   If $\delta_{\text{sym}} > \delta_{\max}$, `apply_symmetry_projection` refuses with **`FROB-REF-509`** rather than silently corrupting weights with a broken symmetry assumption.
3. **`SymmetryMode::OutputAntisym { out_flip_signs }`:** Universal fallback when a world model's latent space is nonlinearly twisted (Tail Hypothesis T1). Evaluates the action head symmetrically on paired views $a_{\text{sym}}(v) = \tfrac{1}{2}(a(v) + S_{\text{out}}\,a(\operatorname{flip}(v)))$ without modifying latent geometry.

## Consequences

- Eliminates the epistemic trap of assuming learned video embeddings have exact signed-coordinate mirror symmetry.
- Directly tests and guards against Tail Hypothesis T1 before any world-model weight edit is attempted.
