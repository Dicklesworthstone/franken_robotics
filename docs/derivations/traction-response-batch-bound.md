+++
[[row]]
id = "KA-940"
carrier = "N18b-40, N18b-42"
pending = "N18b-40"
tests = ["traction_known_answers::ka_traction_registry_complete (N18-KA; carriers: N18b-40, N18b-42)", "traction_known_answers::ka_traction_late_rows_recompute (N18-KA)"]
+++

# Response-Batch Residual Error Bound at Equality (KA-940)

- **Section:** `§18.19` | **Owner gate:** `GATE-TRAC-11` | **Due:** `M4`
- **Tier / sites:** `G1` · `host`
- **Carriers:** `N18b-40, N18b-42`

## Derivation

For $H = \begin{pmatrix} 2 & 1 \\ 1 & 2 \end{pmatrix}$ (eigenvalues $\lambda_{\min} = 1$, $\lambda_{\max} = 3$), $b = (3, 3)^T$, exact solution $x^* = (1, 1)^T$, and candidate $\hat{x} = (1.01, 0.99)^T$:
- Error $e = \hat{x} - x^* = (0.01, -0.01)^T$, $\|e\|_2 = \sqrt{2}/100 = 0.0141421356\ldots$.
- Residual $\hat{r} = b - H\hat{x} = (-0.01, 0.01)^T$, $\|\hat{r}\|_2 = \sqrt{2}/100 = 0.0141421356\ldots$.
- Bound $\|\hat{r}\|_2 / \lambda_{\min} = \|e\|_2$ holds with exact equality.
- Negative control: using $\lambda_{\max} = 3$ claims $\sqrt{2}/300 = 0.0047140452 < \|e\|_2$, violating the bound (`GATE-TRAC-11`).
