+++
[[row]]
id = "KA-329"
carrier = "BD-070, N15a-24"
tests = ["frob-actuate::stall_torque_current_limited (BD-070)", "frob-actuate::stall_torque_voltage_limited (BD-070)", "scripts/e2e/sinew_referee_dynamics.sh (N15a-24)"]

[[row]]
id = "KA-330"
carrier = "BD-070, N15a-24"
tests = ["frob-actuate::no_load_speed (BD-070)", "scripts/e2e/sinew_referee_dynamics.sh (N15a-24)"]

[[row]]
id = "KA-331"
carrier = "BD-071, N15a-24"
tests = ["frob-actuate::electrical_time_constant_dc_ref_a (BD-071)", "scripts/e2e/sinew_referee_dynamics.sh (N15a-24)"]

[[row]]
id = "KA-332"
carrier = "BD-070, N15a-24"
tests = ["frob-actuate::mechanical_time_constant (BD-070)", "scripts/e2e/sinew_referee_dynamics.sh (N15a-24)"]

[[row]]
id = "KA-333"
carrier = "BD-071, N15a-06, N15a-24"
tests = ["frob-actuate::thermal_rise_constant_r (BD-071)", "frob-actuate::node_steady_state_ka333 (N15a-06)", "scripts/e2e/sinew_referee_dynamics.sh (N15a-24)"]
+++

# DC Motor Reference Card Known Answers (GATE-SINEW-01)

## Closed Forms (KA-329 to KA-333)

For a geared DC motor with torque constant $k_t$, back-EMF constant $k_e$, winding resistance $R$,
inductance $L$, rotor inertia $J$, gear ratio $N$, efficiency $\eta$, current cap $I_{\max}$,
voltage limit $V_{\text{lim}}$, and constant-resistance thermal conductance $G = 1/R_{\text{th}}$:

1. **Stall torque (KA-329):** At $\omega = 0$, $i_{\text{stall}} = \min(I_{\max}, V_{\text{lim}}/R)$,
   so $\tau_{\text{stall}} = \eta\,N\,k_t\,\min(I_{\max}, V_{\text{lim}}/R)$.
   On `dc-ref-a` ($\eta = 0.9$, $N = 10$, $k_t = k_e = 0.05$, $R = 0.5\;\Omega$, $I_{\max} = 40\text{ A}$,
   $V_{\text{lim}} = 24\text{ V}$): $\tau_{\text{stall}} = 0.9 \times 10 \times 0.05 \times 40 = 18.0\text{ N}\cdot\text{m}$.
2. **No-load speed (KA-330):** Zero torque occurs when $k_e N \omega_{\text{nl}} = V_{\text{lim}}$,
   giving $\omega_{\text{nl}} = V_{\text{lim}}/(k_e N)$ ($24/(0.05 \times 10) = 48\text{ rad/s}$).
3. **Electrical time constant (KA-331):** With rotor locked ($\omega = 0$), $L\,\dot{i} + R\,i = V$
   yields $\tau_{\text{elec}} = L/R$ ($1\text{ mH}/0.5\;\Omega = 2\text{ ms}$; C-38 card $10\text{ mH}/1\;\Omega = 10\text{ ms}$).
4. **Mechanical time constant (KA-332):** Neglecting $L$ ($i = (v - k_e\omega)/R$),
   $J\,\dot{\omega} + (k_t k_e / R)\,\omega = (k_t/R)\,v$ yields $\tau_{\text{mech}} = J\,R/(k_t k_e)$
   ($10^{-4} \times 0.5 / 0.0025 = 20\text{ ms}$).
5. **Constant-resistance thermal steady state (KA-333):** With constant loss $P$ into conductance $G$,
   $\Delta T = P/G = P\,R_{\text{th}}$ ($80\text{ W}/0.80\text{ W/K} = 100\text{ K}$).

## Error Budget and Negative Controls

- Tolerance: all five rows within $1\%$ (`GATE-SINEW-01`, G1 · all tiers).
- Negative controls: `BD-070:mutant-l1-no-backemf`, `BD-071:mutant-l2-drop-winding-dynamics`,
  `N15a-06:mutant-thermal-negated-copper-loss`.
