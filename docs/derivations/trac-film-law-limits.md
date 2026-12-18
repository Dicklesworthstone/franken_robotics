+++
[[row]]
id = "KA-407"
carrier = "BD-230"
pending = "BD-230"
tests = ["traction_known_answers::ka_traction_registry_complete (N18-KA; carriers: BD-230)"]
+++

# Film-Law Boundary and Continuity Limits (KA-407)

- **Section:** `§18.8 (INV-TRAC-07, GATE-TRAC-05)` | **Owner gate:** `GATE-TRAC-05` | **Due:** `M3`
- **Tier / sites:** `G1` · `strict, lockstep`
- **Carriers:** `BD-230`

## Derivation

Across $10^4$ randomized contact states: boundary regime ($h \le \sigma$) yields wet boundary friction $\mu_b$; full-film regime ($h \ge 3\sigma$) yields pure Couette drag; transition is continuous on $[\sigma, 3\sigma]$; and a squeezed film recovers to $\mu_b$, never dry $\mu_d$.
Tolerance remains `to-set` (`obligation: tolerance`, owned by BD-230).
Owner-set negative control (BD-230): returning $\mu_d$ after film squeeze.
