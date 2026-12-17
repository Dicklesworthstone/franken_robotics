+++
[[row]]
id = "KA-294"
carrier = "N15a-23, N15b-32, BD-069"
tests = ["frob-conformance::passivity_smoke_1e4 (N15a-23)", "scripts/e2e/sinew_cards.sh (N15b-32)", "frob-actuate::single_multiplier_refused (BD-069)"]
+++

# Four-Quadrant Passivity and Second-Law Battery

## Model

Every Sinew actuator and transmission element is evaluated across all four shaft quadrants
$(\operatorname{sgn}(\tau), \operatorname{sgn}(\omega)) \in \{\pm 1\}^2$ and all three regeneration
policies (`to-battery`, `shunt`, `clip`) over $10^6$ deterministic operating points (KA-294).

## Invariants

1. **Passivity (INV-SINEW-01):** Every elementary dissipation term (copper $R_w\,i^2$, viscous
   $b\,\omega^2$, iron loss $P_{\text{fe}}$, gear loss $P_{\text{gear}}$) is strictly nonnegative:
   $P_{\text{loss}} \ge 0$.
2. **Second law (INV-SINEW-03):** With winding temperature $T_w > 0$ K and ambient $T_{\text{amb}} > 0$ K,
   entropy production per step satisfies:

   $$\sigma = \frac{P_{\text{loss}}}{T_w} + \frac{G\,(T_w - T_{\text{amb}})^2}{T_w\,T_{\text{amb}}} \ge 0.$$

3. **Catalog admissibility:** Every generic catalog `.fcard` passes `actuator.check`.

## Error Budget and Negative Control

- Tolerance: exact sign predicate ($\ge 0$; `GATE-SINEW-08`, G0 · all tiers).
- Negative control: the single-multiplier gear fixture (`BD-074:mutant-gear-single-eta`) generates
  $2.5\text{ W}$ in back-driven quadrants and refuses under `FROB-REF-130`.
