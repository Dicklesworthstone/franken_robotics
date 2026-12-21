+++
pilot = "PILOT-SINEW-03"

[[row]]
id = "KA-334"
carrier = "N15b-22, N15b-36"
tests = ["frob-conformance::sinew_rotor_pilot_hand_values (N15b-22)", "frob-conformance::ka_334_tolerances_set (N15b-22)", "frob-actuate::hover_bench_settles (N15b-36)", "scripts/e2e/pilot_sinew_rotor_hover.sh (N15b-22)", "scripts/e2e/sinew_rotor_port.sh (N15b-36)"]
+++

# Rotor Port Hover Momentum Theory and Air Port Ledger (Moonshot)

## Model (KA-334)

A hovering rotor of disk area $A = \pi r^2$ in air of density $\rho$ producing thrust $T$ equal to
its share of body weight $m g / n_r$ accelerates air through the disk at ideal induced velocity:

$$v_i = \sqrt{\frac{T}{2\,\rho\,A}}, \qquad P_i = T\,v_i = \frac{T^{3/2}}{\sqrt{2\,\rho\,A}}.$$

With figure of merit $\text{FM} \in (0, 1]$, required shaft power is $P_{\text{shaft}} = P_i / \text{FM}$
and profile loss is $P_{\text{prof}} = P_{\text{shaft}} - P_i \ge 0$. In axial climb at rate $v_c$,
momentum theory satisfies $v_i(v_i + v_c) = T/(2\rho A)$, exporting mechanical energy through the
air port so the body+rotor energy ledger closes.

Illustrative pilot inputs (`N15b-22`, `N15b-36`: $m = 2.0\text{ kg}$, 4 rotors so $T = 4.905\text{ N}$/rotor,
$r = 0.10\text{ m}$, $\rho = 1.225\text{ kg/m}^3$, $\text{FM} = 0.70$, $g = 9.81\text{ m/s}^2$):
- $A = 0.0314159\text{ m}^2$, $v_i = 7.983\text{ m/s}$, $P_i = 39.156\text{ W}$, $P_{\text{shaft}} = 55.937\text{ W}$.

## Error Budget and Negative Controls (Review Note #893)

- Tolerances (`KILL-SINEW-ROTOR`, M6, G1 · referee; registered by pilot `PILOT-SINEW-03` / `N15b-22`, receipt `blake3:0fbda828e1d45e8e7f5b113bf8167608ba6dfebd936cb7713fc08367f91f2ff1`):
  - Settled thrust within `1e-6` relative of body weight $m g$ (primary registry tolerance `rel 1e-6`).
  - Settled ideal induced power $P_i$ and shaft power $P_i / \text{FM}$ within `1e-5` relative of their exact hover values.
  - Accumulated body+rotor+air-port energy ledger residual over the 10 s hover-and-climb run at most `1e-6` of total shaft energy in double precision.
- Negative controls (`(set: N15b-36)`): `N15b-36:mutant-rotor-no-air-port` (ledger shows deficit
  equal to exported air-port energy, $+2236.11\text{ J}$) and `N15b-36:mutant-rotor-hover-only-inflow` (hover inflow
  formula during a climb leaves a residual of about $-3.924\text{ J}$).
