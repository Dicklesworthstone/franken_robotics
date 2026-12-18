+++
[[row]]
id = "KA-725"
carrier = "N30a-13, N30a-15, N30a-14"
pending = "N30a-14"
tests = ["ground_ka_registry::ground_ka_arithmetic (N30-KA; binding bead: N30a-14)"]
+++

# ground-delay-vs-offset (KA-725)

- **Section:** `§30.7, §30.21` | **Owner gate:** `GATE-GROUND-02` | **Due:** `M5`
- **Tier / sites:** `G1` · `host`
- **Carriers:** `N30a-13, N30a-15, N30a-14`

## Derivation

Without a shared hardware mark, actuator delay $d = +8\,\text{ms}$ and clock offset $a = -8\,\text{ms}$ enter every response timestamp only through their sum $d + a = 0\,\text{ms}$. Only the sum is identifiable; any card delay update without an independent clock mark is refused.
