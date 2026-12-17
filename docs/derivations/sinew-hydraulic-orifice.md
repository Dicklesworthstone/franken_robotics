+++
[[row]]
id = "KA-336"
carrier = "N15b-21"
tests = ["frob-conformance::sinew_hydraulic_pilot_hand_values (N15b-21)", "scripts/e2e/pilot_sinew_hydraulic.sh (N15b-21)"]
+++

# Hydraulic Cylinder Through an Orifice (Moonshot Pilot)

## Derivation (KA-336)

A single hydraulic cylinder of piston area $A_p$ moving against external load $F$ supplied from
source pressure $p_s$ through a sharp-edged turbulent orifice of discharge coefficient $C_d$, area
$A_o$, and fluid density $\rho$ has steady chamber pressure $p = F/A_p$ (for $p_s > F/A_p$).
Equating volumetric flow $Q = A_p\,v$ to the orifice law $Q = C_d\,A_o\,\sqrt{2(p_s - p)/\rho}$:

$$v = \frac{C_d\,A_o}{A_p}\,\sqrt{\frac{2\,(p_s - F/A_p)}{\rho}}.$$

Steady port power balance: supplied hydraulic power $p_s\,Q$ splits into mechanical work
$F\,v = p\,Q$ plus orifice thermal dissipation $(p_s - p)\,Q \ge 0$.

## Error Budget and Negative Controls

- Tolerance: `to set` (G1 · referee, M6; set by pilot `N15b-21`, proposed $0.5\%$ speed and
  $10^{-9}$ per-step balance residual).
- Negative controls (`(set: N15b-21)`): `N15b-21:mutant-hydraulic-explicit-pressure` and
  `N15b-21:mutant-hydraulic-reverse-sign`.
