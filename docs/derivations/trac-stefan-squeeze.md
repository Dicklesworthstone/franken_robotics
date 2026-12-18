+++
[[row]]
id = "KA-404"
carrier = "BD-230"
pending = "BD-230"
tests = ["traction_known_answers::ka_traction_registry_complete (N18-KA; carriers: BD-230)", "traction_known_answers::ka_traction_truths_recompute (N18-KA)"]
+++

# Stefan Squeeze-Film Thinning Times (KA-404)

- **Section:** `§18.8, §18.16 (PO-TRAC-02)` | **Owner gate:** `GATE-TRAC-05` | **Due:** `M3`
- **Tier / sites:** `G1` · `strict, lockstep`
- **Carriers:** `BD-230`

## Derivation

Integrating $\frac{dh}{dt} = -\frac{2 N h^3}{3\pi\eta a^4}$ from a thick film ($h_0 \gg h$) to $h = 10\,\mu\mathrm{m}$ yields $t = \frac{3\pi\eta a^4}{4 N h^2}$:
- Water ($\eta = 1\,\mathrm{mPa\cdot s}$), $a = 2\,\mathrm{cm}$, $N = 100\,\mathrm{N}$: $t = 0.037699\,\mathrm{s} \approx 0.038\,\mathrm{s}$.
- Oil ($\eta = 60\,\mathrm{mPa\cdot s}$), $a = 2\,\mathrm{cm}$, $N = 100\,\mathrm{N}$: $t = 2.26195\,\mathrm{s} \approx 2.3\,\mathrm{s}$.
- Water ($\eta = 1\,\mathrm{mPa\cdot s}$), $a = 6\,\mathrm{cm}$, $N = 400\,\mathrm{N}$: $t = 0.763407\,\mathrm{s} \approx 0.76\,\mathrm{s}$.
Tolerance: 2% (`GATE-TRAC-05`). Negative control: constant per-texel friction coefficient.
