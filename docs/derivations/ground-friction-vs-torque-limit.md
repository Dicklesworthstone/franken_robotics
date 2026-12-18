+++
[[row]]
id = "KA-723"
carrier = "N30a-15, BD-390, N30a-19"
pending = "N30a-19"
tests = ["ground_ka_registry::ground_ka_arithmetic (N30-KA; binding bead: N30a-19)"]
+++

# ground-friction-vs-torque-limit (KA-723)

- **Section:** `§30.8, §30.21` | **Owner gate:** `GATE-GROUND-03` | **Due:** `M5`
- **Tier / sites:** `G1` · `host`
- **Carriers:** `N30a-15, BD-390, N30a-19`

## Derivation

With $k_t = 0.2\,\text{N}\cdot\text{m/A}$ and $r = 0.06\,\text{m}$, $k_t/r = 10/3 = 3.333\ldots\,\text{N/A}$. At $I = 1\,\text{A}, N = 30\,\text{N}$: $\min(10/3, 12) = \min(10/3, 24) = 3.33\,\text{N}$. At $I = 2\,\text{A}, N = 40\,\text{N}$: $\min(20/3, 16) = \min(20/3, 32) = 6.67\,\text{N}$. At $I = 3\,\text{A}, N = 10\,\text{N}$: $k_t I/r = 10\,\text{N}$, so $\min(10, 4) = 4\,\text{N}$ and $\min(10, 8) = 8\,\text{N}$ separate $\mu = 0.4$ from $\mu = 0.8$.
