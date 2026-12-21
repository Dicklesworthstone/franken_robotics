# Short Plan: Rotor Port for Flight (`BD-419`, Moonshot `[M]`, M6)

**Epic:** `BD-419` (parent `WP-74`, tier Moonshot `[M]`, milestone `M6`, Moonshot queue position 3, off critical path)
**Pilot:** `PILOT-SINEW-03` (`N15b-22`, `docs/pilots/sinew-rotor-hover.md`)
**Kill gate:** `KILL-SINEW-ROTOR` (decided by `N15b-23`; fallback: rotor port and hybrid variant withdrawn)
**Known answer:** `KA-334` (`docs/derivations/sinew-rotor-hover.md`)
**Restated benefit ceiling (before measurement):** Opens the aerial-terrestrial hybrid variant; zero speed benefit and zero effect on terrestrial designs.

## 1. Element

A lumped rotor port of radius $r$ and disc area $A = \pi r^2$ turning at angular speed $\Omega$ in air of density $\rho$ produces axial thrust
$$T = c_T\,\rho\,A\,(\Omega r)^2$$
along its rotor axis and an opposing aerodynamic reaction torque $Q_{\text{aero}}$ about its axis. Both thrust coefficient $c_T$ and figure of merit $\text{FM}$ (or torque coefficient $c_Q$) are actuator-card fields carrying provenance and uncertainty (`Estimated` unless bench-calibrated). Each rotor is driven by a standard motor element of actuator level L1 or L2 through its shaft port.

## 2. Ports and Energy Ledger

- **Shaft port:** $(\Omega, \tau)$ driven by the motor element.
- **Mechanical body port:** applies thrust $T$ and reaction torque $Q_{\text{aero}}$ along/about the rotor axis on the rigid body.
- **Air port:** exports induced and profile power to the airflow so the First Law stays closed.
- **Hover known answer (`KA-334`):** At steady hover of mass $m$ on $n_r$ equal rotors, total thrust equals weight ($n_r T = m g$), ideal induced velocity is $v_i = \sqrt{T / (2\rho A)}$, and ideal induced power is $P_i = T v_i = T^{3/2} / \sqrt{2\rho A}$.
- **Per-step energy balance (axial momentum theory):**
  $$W_{\text{shaft}} = W_{\text{thrust on body}} + E_{\text{exported to air}} + \Delta E_{\text{rotor}} + \text{residual},$$
  where in axial motion at body climb speed $v_c$, induced velocity solves $v_i(v_i + v_c) = T/(2\rho A)$, ideal shaft power is $T(v_c + v_i)$, and profile loss adds $(1/\text{FM} - 1) T v_{i,\text{hover}}$.

## 3. Tiers

- **Referee (`L4` / G1) first:** implemented and verified against `KA-334` and port-balance closure (`N15b-36`) before any batched implementation.
- **Batched kernel second:** added only after referee known answers pass; the thrust law $c_T \rho A (\Omega r)^2$ is polynomial in $\Omega$ and needs no transcendental calls.

## 4. Consumer

The aerial-terrestrial hybrid variant of the archetype catalog (behind feature `variant-aerial`, `N14bp1-02`, rotor ports mounted on a legged or wheeled chassis, with a named hover/step-climb task family in `N15bp2-01`). If no consumer exists at the M6 decision point, `KILL-SINEW-ROTOR` fires under its second clause.

## 5. Known Answers

1. **Hover thrust and induced power (`KA-334`):** settled thrust within $10^{-6}$ relative of weight; settled induced and shaft power within $10^{-5}$ relative of $P_i$ and $P_i/\text{FM}$.
2. **Port balance for a hovering and climbing body (`KA-334`):** accumulated energy-ledger residual over a hover-plus-climb rollout at most $10^{-6}$ of total shaft energy in double precision.
3. **Counter-rotating pair torque balance (`N15b-36`):** opposite-spin rotor pairs at equal speed produce net zero yaw reaction torque on the body.

## 6. Out of Scope and Safety Notice

- Excluded: ground effect, blade flapping, forward-flight oblique inflow, vortex-ring state (descent faster than $v_{i,\text{hover}}/2$ is refused), rotor-rotor wake interaction, aeroelasticity, and full aircraft flight dynamics.
- Every output carries the program's three no-authorization flags (`false`) and `Estimated` provenance where $c_T$/$\text{FM}$ are not calibrated; no figure constitutes a flight-performance or airworthiness claim.

## 7. Kill Gate, Order of Work, and Fallback

- **Gate:** `KILL-SINEW-ROTOR` (mode `exit`, decided `M6`, `reads = ["PILOT-SINEW-03"]` via `AMD-0027`).
- **Trigger:** the hover known answer or port balance fails, or the hybrid variant has no consumer when frontier physics is funded.
- **Fallback:** the rotor port element and the aerial-terrestrial hybrid variant are withdrawn and reported as withdrawn; terrestrial actuator levels L1–L3 are unaffected.
- **Order of work:** `N15b-22` (this plan + `PILOT-SINEW-03` registration and run) $\to$ `N15b-23` (`KILL-SINEW-ROTOR` decision) $\to$ admitting branch only: `N15b-36` (element + referee bench) $\to$ `N14bp1-02` (`variant-aerial` template) $\to$ `N15bp2-01` (`frob sim run` hover E2E).
