+++
[[row]]
id = "KA-943"
carrier = "N18b-43, N18b-45"
pending = "N18b-43"
tests = ["traction_known_answers::ka_traction_registry_complete (N18-KA; carriers: N18b-43, N18b-45)", "traction_known_answers::ka_traction_late_rows_recompute (N18-KA)"]
+++

# Swept-Arc Sagitta and Path-Length Dilation Bound (KA-943)

- **Section:** `§18.20` | **Owner gate:** `GATE-TRAC-12` | **Due:** `M1`
- **Tier / sites:** `G1` · `host, referee`
- **Carriers:** `N18b-43, N18b-45`

## Derivation

An arm of radius $R = 1\,\mathrm{m}$ sweeps $\Delta\theta = 120^\circ$ from $-60^\circ$ to $+60^\circ$ with tip sphere radius $r = 0.05\,\mathrm{m}$ and obstacle at $(1, 0)\,\mathrm{m}$:
- Endpoints: $A = (0.5, -\sqrt{3}/2) = (0.5, -0.866025)\,\mathrm{m}$, $B = (0.5, +0.866025)\,\mathrm{m}$, chord length $\|B - A\|_2 = \sqrt{3}\,\mathrm{m}$.
- Padded chord reaches $x = 0.5 + 0.05 = 0.55\,\mathrm{m} < 1.0\,\mathrm{m}$ (misses obstacle).
- Exact arc sagitta: $s = R(1 - \cos(\Delta\theta/2)) = 1(1 - 0.5) = 0.5\,\mathrm{m}$; sagitta-padded bound reaches $x = 0.5 + 0.5 + 0.05 = 1.05\,\mathrm{m} > 1.0\,\mathrm{m}$ (encloses obstacle).
- Path-length bound: $L = 2\pi/3\,\mathrm{m}$, dilation $\frac{1}{2}\sqrt{L^2 - \|B-A\|^2} = \frac{1}{2}\sqrt{\frac{4\pi^2}{9} - 3} = 0.588747\,\mathrm{m} \approx 0.589\,\mathrm{m} \ge 0.5\,\mathrm{m}$.
Tolerance: exact verdict, lengths $10^{-9}\,\mathrm{m}$ in `f64` (`GATE-TRAC-12`). Negative control: chord-only bound misses the obstacle.
