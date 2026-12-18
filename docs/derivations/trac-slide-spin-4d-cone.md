+++
[[row]]
id = "KA-399"
carrier = "BD-154"
pending = "BD-154"
tests = ["traction_known_answers::ka_traction_registry_complete (N18-KA; carriers: BD-154)", "traction_known_answers::ka_traction_truths_recompute (N18-KA)"]
+++

# Coupled Slide-Spin 4D Friction Cone (KA-399)

- **Section:** `§18.6, §18.16` | **Owner gate:** `GATE-TRAC-04` | **Due:** `M2`
- **Tier / sites:** `G1` · `strict, lockstep`
- **Carriers:** `BD-154`

## Derivation

Maximum dissipation over the 4D second-order cone $\sqrt{\|\lambda_t\|^2 + (\lambda_s/r_{\text{eff}})^2} \le \mu\lambda_n$ yields tangential force
$\|F_t\| = \mu N \frac{v}{\sqrt{v^2 + (r_{\text{eff}}\omega)^2}}$. At $v = r_{\text{eff}}\omega$, $\|F_t\| = \mu N / \sqrt{2} = 0.707107\,\mu N$.
Tolerance: 0.5% of $\mu N / \sqrt{2}$ (`GATE-TRAC-04`).
Negative control: decoupled slide and spin limits return $\mu N$ on each axis ($\sqrt{2} = 1.4142$, +41.4% excess).
