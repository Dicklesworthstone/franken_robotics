# PILOT-SINEW-03: Rotor-Port Hover and Axial-Climb Energy Ledger (Frozen Protocol)

**Pilot ID:** `PILOT-SINEW-03`
**Bead:** `N15b-22` (epic / work package `BD-419`, milestone `M6`, tier `M` — Moonshot)
**Epic short plan:** `docs/epics/rotor-port.md`
**Known answer:** `KA-334` (`docs/derivations/sinew-rotor-hover.md`)
**Kill gate:** `KILL-SINEW-ROTOR` (`registries/gates.toml`, `reads = ["PILOT-SINEW-03"]` bound via `AMD-0027` prior to execution)
**Frozen date:** `2026-12-21` (`ledger_seq = "0001"`)

> **Immutability notice (N38a-09 Rule 6):** This protocol is frozen before any stepped run is recorded. Its BLAKE3 digest is pinned in `crates/frob-conformance/registry/pilots.toml`. Measured outputs, residuals, receipts, and verdicts live strictly in `docs/pilots/sinew-rotor-hover-results.md`, `receipts/pilots/<hash>.json`, `crates/frob-conformance/registry/pilots.toml`, and `docs/provenance/review_log.toml`.

## 1. Pre-Measurement Benefit Ceiling and Fallback

- **Benefit ceiling (restated before any measurement):** Opens the aerial-terrestrial hybrid variant; zero speed benefit and zero effect on terrestrial designs.
- **Fallback (tier `S`):** No rotor port; the hybrid variant is withdrawn (`KILL-SINEW-ROTOR`).
- **Precondition note:** Pilot survival does not establish a consumer; the consumer clause of `KILL-SINEW-ROTOR` is decided separately in `N15b-23`.

## 2. Registered Inputs and Hand Predictions (Illustrative, None Measured)

- Body mass $m = 2.0\text{ kg}$, gravitational acceleration $g = 9.81\text{ m/s}^2$, $n_r = 4$ identical rotors.
- Rotor radius $r = 0.10\text{ m}$, disc area $A = \pi r^2 = 0.03141593\text{ m}^2$, air density $\rho = 1.225\text{ kg/m}^3$, thrust coefficient $c_T = 0.012$, figure of merit $\text{FM} = 0.70$, rotor spin inertia $J_{\text{rotor}} = 2.0 \times 10^{-5}\text{ kg}\cdot\text{m}^2$.
- **Predicted hover hand values (per rotor / total):**
  - Hover thrust per rotor: $T = m g / 4 = 4.905\text{ N}$ (total $19.620\text{ N}$).
  - Rotor speed: $\Omega = \sqrt{T / (c_T \rho A r^2)} = 1,030.59\text{ rad/s}$ ($\approx 1,031\text{ rad/s}$), tip speed $\Omega r = 103.06\text{ m/s}$.
  - Induced velocity: $v_i = \sqrt{T / (2\rho A)} = 7.9829\text{ m/s}$ ($\approx 7.98\text{ m/s}$).
  - Ideal induced power: $P_i = T v_i = T^{3/2}/\sqrt{2\rho A} = 39.156\text{ W}$ per rotor ($156.624\text{ W}$ total).
  - Shaft power at $\text{FM} = 0.70$: $P_{\text{shaft}} = P_i/\text{FM} = 55.937\text{ W}$ per rotor ($223.749\text{ W}$ total); profile loss $16.781\text{ W}$ per rotor.
  - Reaction torque per rotor: $Q_{\text{aero}} = P_{\text{shaft}} / \Omega = 0.054277\text{ N}\cdot\text{m}$ ($\approx 0.0543\text{ N}\cdot\text{m}$).
  - Rotor kinetic energy at hover: $\tfrac{1}{2} J_{\text{rotor}} \Omega^2 = 10.621\text{ J}$ per rotor ($42.485\text{ J}$ total).

## 3. Stepped Model, Control Loops, and Discrete Ledger (DESIGN)

- **Rollout:** 1D vertical body + 4 identical rotors, step $h = 2\text{ ms}$ ($1/500\text{ s}$), total duration $T_{\text{run}} = 10.0\text{ s}$ (5,000 steps), starting in exact hover ($z_0 = 0, \dot{z}_0 = 0, \Omega_0 = \Omega_{\text{hover}}$), with a $+0.2\text{ m}$ altitude-reference step at $t = 2.0\text{ s}$.
- **Altitude PD loop:** $T_{\text{cmd}} = \max(0, m g + k_p(z_{\text{ref}} - z_n) - k_d \dot{z}_n)$ with $k_p = m \omega_n^2 = 32\text{ N/m}$, $k_d = 2\zeta \omega_n m = 16\text{ N}\cdot\text{s/m}$ ($\omega_n = 4\text{ rad/s}, \zeta = 1$), $\Omega_{\text{cmd}} = \sqrt{T_{\text{cmd}} / (4 c_T \rho A r^2)}$.
- **Rotor speed loop:** $k_\Omega = 200\text{ s}^{-1}$, $\Omega_{n+1} = \Omega_n + k_\Omega (\Omega_{\text{cmd}} - \Omega_n) h$, step-average $\bar{\Omega} = (\Omega_n + \Omega_{n+1})/2$, torque $\tau = Q_{\text{aero}} + J_{\text{rotor}} k_\Omega (\Omega_{\text{cmd}} - \Omega_n)$.
- **Body update:** $T_n = c_T \rho A (\Omega_n r)^2$, $a_n = (4 T_n - m g)/m$, $v_{n+1} = v_n + a_n h$, $\bar{v} = (v_n + v_{n+1})/2$, $z_{n+1} = z_n + \bar{v} h$ (exact body work $4 T_n \Delta z = \Delta(\tfrac{1}{2} m v^2 + m g z)$).
- **Axial-flow air port:** induced velocity solves $v_i (v_i + \bar{v}) = T_n / (2\rho A)$ ($v_i = -\bar{v}/2 + \sqrt{(\bar{v}/2)^2 + T_n/(2\rho A)}$, refusing vortex-ring descent $\bar{v} < -v_{i,\text{hover}}/2$); profile power $P_{\text{prof}} = (1/\text{FM} - 1) T_n v_{i,h}$; aerodynamic power $P_{\text{aero}} = T_n \bar{v} + T_n v_i + P_{\text{prof}}$; reaction torque $Q_{\text{aero}} = P_{\text{aero}} / \bar{\Omega}$.
- **Step-average ledger per rotor:**
  $$W_{\text{shaft}} = \tau \bar{\Omega} h = \underbrace{T_n \Delta z}_{\text{thrust work on body}} + \underbrace{(T_n v_i + P_{\text{prof}}) h}_{\text{air-port export}} + \underbrace{\tfrac{1}{2} J_{\text{rotor}}(\Omega_{n+1}^2 - \Omega_n^2)}_{\Delta E_{\text{rotor}}} + \text{residual}.$$

## 4. Falsifier, KA-334 Tolerances, and Negative Controls

- **Falsifier:** Accumulated ledger residual over the 10 s run above $10^{-6}$ of total shaft energy for the axial-flow model in double precision.
- **KA-334 tolerances registered by this pilot (replacing `to set` on survival):**
  1. Settled thrust (last 2 s, $t \in [8\text{ s}, 10\text{ s}]$): within $10^{-6}$ relative of weight $m g$.
  2. Settled induced and shaft power (last 2 s): within $10^{-5}$ relative of $P_i$ and $P_i/\text{FM}$ evaluated at weight.
  3. Accumulated energy-ledger residual over the 10 s rollout: at most $10^{-6}$ of total shaft energy.
- **Negative controls (both must be caught):**
  1. `hover-only-inflow`: aerodynamic power booked using hover-only $P_i/\text{FM}$ without axial climb work leaves an accumulated residual of about $-m g \Delta h \approx -3.924\text{ J}$ ($\approx 1.75 \times 10^{-3}$ of $\approx 2,237\text{ J}$ shaft energy, failing $10^{-6}$ by three orders of magnitude).
  2. `no-air-port`: omitting the air-port export line leaves a deficit equal to nearly all of the exported air-port energy ($\approx +2,237\text{ J}$, $\approx 99.8\%$ of shaft energy).
