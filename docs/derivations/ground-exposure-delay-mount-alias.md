+++
[[row]]
id = "KA-944"
carrier = "N30b-29, N30b-30"
pending = "N30b-30"
tests = ["ground_ka_registry::ground_ka_supporting_values (N30-KA; binding bead: N30b-30)"]
+++

# ground-exposure-delay-mount-alias (KA-944)

- **Section:** `§30.24` | **Owner gate:** `GATE-GROUND-11` | **Due:** `M5`
- **Tier / sites:** `G1` · `referee`
- **Carriers:** `N30b-29, N30b-30`

## Derivation

Along a straight pass $y(t) = L - v(t + \delta) - b$, the combined shift is $v\delta + b$. At $v = +2\,\text{m/s}$, $(\delta=20\,\text{ms}, b=0)$ and $(\delta=0, b=40\,\text{mm})$ both give $v\delta + b = 0.04\,\text{m}$ (bit-equal). Reversing to $v = -2\,\text{m/s}$ separates them by $0.04 - (-0.04) = 0.08\,\text{m}$ ($80\,\text{mm}$, to $10^{-9}$), and $v = +1\,\text{m/s}$ gives $0.04 - 0.02 = 0.02\,\text{m}$ ($20\,\text{mm}$). Controls: `N30b-29:cx-556` (reusing `CX-556` / `CX-G-01`) and `N30b-29:ground-alias9-speed-only`.
