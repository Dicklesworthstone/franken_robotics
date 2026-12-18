+++
[[row]]
id = "KA-415"
carrier = "N18b-12, N18b-13, BD-366"
pending = "N18b-12"
tests = ["traction_known_answers::ka_traction_registry_complete (N18-KA; carriers: N18b-12, N18b-13, BD-366)", "traction_known_answers::ka_traction_truths_recompute (N18-KA)"]
+++

# Bekker Soft-Soil Plate Sinkage (KA-415)

- **Section:** `§18.10, §18.16` | **Owner gate:** `GATE-TRAC-08` | **Due:** `M4`
- **Tier / sites:** `G1` · `strict, lockstep`
- **Carriers:** `N18b-12, N18b-13, BD-366`

## Derivation

Inverting $p = (k_c/b + k_\phi) z^n$ gives $z = (p/(k_c/b + k_\phi))^{1/n}$.
For $b = 0.1\,\mathrm{m}$, $k_c = 1\,\mathrm{kPa/m^{n-1}}$, $k_\phi = 1500\,\mathrm{kPa/m^n}$, $n = 1.1$, $p = 20\,\mathrm{kPa}$:
$k_c/b + k_\phi = 1510$, $z = (20/1510)^{1/1.1} = 0.0196228\,\mathrm{m} = 19.62\,\mathrm{mm} \approx 19.6\,\mathrm{mm}$.
Tolerance: law $10^{-6}$ in `f64`; simulated sinkage 2% (`GATE-TRAC-08`).
Owner-set negative control (N18b-32): mistranscribing the exponent $n$.
