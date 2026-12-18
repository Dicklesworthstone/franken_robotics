+++
[[row]]
id = "KA-424"
carrier = "BD-154"
pending = "BD-154"
tests = ["traction_known_answers::ka_traction_registry_complete (N18-KA; carriers: BD-154)"]
+++

# Four-Dimensional Friction Cone Projection Identities (KA-424)

- **Section:** `§18.15 (PO-TRAC-01)` | **Owner gate:** `GATE-TRAC-04` | **Due:** `M2`
- **Tier / sites:** `G0` · `host`
- **Carriers:** `BD-154`

## Derivation

Under diagonal scaling $D = \mathrm{diag}(1, 1, 1/r_{\text{eff}}, \mu)$, the 4D coupled slide-spin friction cone $\sqrt{\lambda_{t1}^2 + \lambda_{t2}^2 + (\lambda_s/r_{\text{eff}})^2} \le \mu\lambda_n$ is a linear image of the standard Lorentz cone $\mathcal{Q}_4$; orthogonal projection obeys Moreau's decomposition $x = \Pi_K(x) + \Pi_{K^\circ}(x)$, $\langle \Pi_K(x), \Pi_{K^\circ}(x)\rangle = 0$, and $r_{\text{eff}} = 0$ masks $\lambda_s$ to recover the 3D Coulomb cone (`PO-TRAC-01`, `exact`).
Control remains `none stated` (`obligation: control`, owed by BD-154).
