+++
[[row]]
id = "KA-721"
carrier = "N30a-11, N30a-13, N30a-14"
pending = "N30a-14"
tests = ["ground_ka_registry::ground_ka_arithmetic (N30-KA; binding bead: N30a-14)"]
+++

# ground-clock-recovery (KA-721)

- **Section:** `§30.7, §30.21` | **Owner gate:** `GATE-GROUND-02` | **Due:** `M5`
- **Tier / sites:** `G1` · `referee`
- **Carriers:** `N30a-11, N30a-13, N30a-14`

## Derivation

Two independent clock marks with jitter $\sigma_m = 50\,\mu\text{s}$ separated by $\Delta t = 10\,\text{s}$ give skew standard error $\sigma_s = \sqrt{2}\,\sigma_m / \Delta t = 7.071\,\text{ppm}$ ($3\sigma_s = 21.2\,\text{ppm}$). On synthetic rehearsal logs (`origin = "synthetic"`), recovered skew lies within $21\,\text{ppm}$ of the planted $100\,\text{ppm}$ and aligned instants cover truth in $\ge 99\%$ of 1,000 resamples (`GATE-GROUND-02`).
