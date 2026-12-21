+++
pilot = "PILOT-SINEW-02"

[[row]]
id = "KA-336"
carrier = "N15b-21"
tests = ["frob-conformance::sinew_hydraulic_pilot_hand_values (N15b-21)", "frob-conformance::ka_336_expression_and_tolerance_set (N15b-21)", "scripts/e2e/pilot_sinew_hydraulic.sh (N15b-21)"]
+++

# Hydraulic Cylinder Through an Orifice (Moonshot Pilot)

## Derivation (KA-336)

A single hydraulic cylinder of piston area $A_p$ moving against external load $F$ supplied from
source pressure $p_s$ through a sharp-edged turbulent orifice of discharge coefficient $C_d$, area
$A_o$, and fluid density $\rho$ has steady chamber pressure $p = F/A_p$ (for $p_s > F/A_p$).
Equating volumetric flow $Q = A_p\,v$ to the orifice law $Q = C_d\,A_o\,\sqrt{2(p_s - p)/\rho}$:

$$v = \frac{C_d\,A_o}{A_p}\,\sqrt{\frac{2\,(p_s - F/A_p)}{\rho}}.$$

Steady port power balance: supplied hydraulic power $p_s\,Q$ splits into mechanical work
$F\,v = p\,Q$ plus orifice thermal dissipation $(p_s - p)\,Q \ge 0$. For variable chamber volume
$V(x) = A_p(x + x_0)$ with constant bulk modulus $\beta$, exact open-control-volume closure pairs
Helmholtz elastic energy $U(M, V) = \beta[M/\rho_0 - V(1 + \ln(M/(\rho_0 V)))]$ with specific
hydraulic enthalpy $h(p) = (\beta/\rho_0)(1 - e^{-p/\beta})$ so $-\partial U/\partial V = p$ and
$\partial U/\partial M = h(p)$.

## Error Budget and Negative Controls

- Tolerance: relative $0.005$ ($0.5\%$ steady speed, G1 · referee, M6; set by pilot `PILOT-SINEW-02`
  / `N15b-21`), paired with settled per-step port-balance residual $\le 10^{-9}$ and accumulated
  residual $\le 10^{-6}$ of throughput energy.
- Negative controls (`(set: N15b-21)`): `N15b-21:mutant-hydraulic-explicit-pressure`,
  `N15b-21:mutant-hydraulic-reverse-sign`, `supply-pressure-loss`, and `laminar-orifice`.
