+++
[[row]]
id = "KA-416"
carrier = "N18b-12, N18b-13, BD-366"
pending = "N18b-12"
tests = ["traction_known_answers::ka_traction_registry_complete (N18-KA; carriers: N18b-12, N18b-13, BD-366)", "traction_known_answers::ka_traction_truths_recompute (N18-KA)"]
+++

# Janosi-Hanamoto Track Thrust vs. Slip (KA-416)

- **Section:** `§18.10, §18.16` | **Owner gate:** `GATE-TRAC-08` | **Due:** `M4`
- **Tier / sites:** `G1` · `strict, lockstep`
- **Carriers:** `N18b-12, N18b-13, BD-366`

## Derivation

Integrating $\tau(x) = (c + \sigma\tan\phi)(1 - e^{-i x/K})$ over two tracks of length $L = 0.5\,\mathrm{m}$ and width $0.1\,\mathrm{m}$ ($A = 0.1\,\mathrm{m^2}$, $W = 500\,\mathrm{N}$, $c = 1\,\mathrm{kPa}$, $\phi = 30^\circ$, $K = 0.025\,\mathrm{m}$):
- Asymptotic limit: $F_{\max} = A c + W\tan 30^\circ = 100 + 500/\sqrt{3} = 388.675\,\mathrm{N} \approx 389\,\mathrm{N}$.
- At $i = 0.20$: $i L / K = 4$, factor $1 - (1 - e^{-4})/4 = 0.754579$, $F = 293.286\,\mathrm{N} \approx 293\,\mathrm{N}$.
Tolerance: law $10^{-6}$ in `f64`; drawbar pull 2% (`GATE-TRAC-08`).
Owner-set negative control (N18b-32): ignoring shear displacement returns the asymptotic limit 388.7 N at all slips.
