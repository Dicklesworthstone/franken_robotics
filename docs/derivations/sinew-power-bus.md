+++
[[row]]
id = "KA-324"
carrier = "BD-075, N15b-30"
tests = ["frob-actuate::ceiling_value (BD-075)", "frob-actuate::operating_point (BD-075)", "scripts/e2e/sinew_power_path.sh (N15b-30)"]

[[row]]
id = "KA-325"
carrier = "BD-075, N15b-30"
tests = ["frob-actuate::brownout_100_of_100 (BD-075)", "frob-actuate::static_refusal_133 (BD-075)", "scripts/e2e/sinew_power_path.sh (N15b-30)"]

[[row]]
id = "KA-326"
carrier = "N15b-03, BD-075, N15b-30"
tests = ["frob-actuate::exhausted_supplies_nothing (N15b-03)", "frob-actuate::exhaustion_through_bus (BD-075)", "scripts/e2e/sinew_power_path.sh (N15b-30)"]

[[row]]
id = "KA-327"
carrier = "N15b-03, N15b-30"
tests = ["frob-actuate::step_drop_is_ir0 (N15b-03)", "frob-actuate::two_time_constants (N15b-03)", "scripts/e2e/sinew_power_path.sh (N15b-30)"]

[[row]]
id = "KA-328"
carrier = "N15b-03, N15b-30"
tests = ["frob-actuate::discharge_time (N15b-03)", "scripts/e2e/sinew_power_path.sh (N15b-30)"]
+++

# Shared Power Bus Ceiling, Brownout, and Two-RC Battery

## Power Bus Quadratic Operating Point (KA-324, KA-325)

A DC bus with open-circuit source voltage $E$ and total series resistance $R$ delivering power $P$
at terminal voltage $V$ satisfies $P = V\,I = V(E - V)/R$, or:

$$V^2 - E\,V + R\,P = 0 \implies V = \frac{E + \sqrt{E^2 - 4\,R\,P}}{2}.$$

Real solutions exist iff the discriminant is nonnegative:

$$P \le P_{\max} = \frac{E^2}{4\,R}.$$

With $E = 48\text{ V}$ and $R = 0.08\;\Omega$:
- Ceiling: $P_{\max} = 48^2 / (4 \times 0.08) = 2304 / 0.32 = 7{,}200\text{ W}$.
- At $P = 1{,}800\text{ W}$: $V = (48 + \sqrt{2304 - 576})/2 = (48 + \sqrt{1728})/2 = 44.7846\text{ V}$ (printed `44.8 V`);
  $I = 1800 / 44.7846 = 40.1924\text{ A}$ (printed `40.2 A`).
- Above $P_{\max}$ (KA-325): no real root exists; every trial ($100/100$) records a brownout event
  and never completes a step; stage 6 refuses with `FROB-REF-133`.

## Two-RC Battery Dynamics and Exhaustion (KA-326, KA-327, KA-328)

Terminal voltage under current $I$ with state of charge $z(t) = z_0 - \frac{1}{Q}\int_0^t I\,d\tau$:

$$V(t) = \operatorname{OCV}(z) - R_0\,I - V_1(t) - V_2(t), \qquad \dot{V}_k + \frac{V_k}{R_k C_k} = \frac{I}{C_k} \quad (k = 1, 2).$$

- **KA-326:** When $z$ reaches $z_{\min}$ (INV-SINEW-04), exhaustion is an event, further power
  requests refuse (`FROB-REF-135`), and $z$ is never silently clipped (`N15b-03:mutant-battery-clip-soc`).
- **KA-327:** A current step produces an immediate voltage drop $I\,R_0$ followed by two exponential
  polarizations with time constants $\tau_1 = R_1 C_1$ and $\tau_2 = R_2 C_2$ (within $1\%$, `GATE-SINEW-07`).
- **KA-328:** Constant-current discharge of available charge $Q$ at current $I$ reaches exhaustion at
  $t^* = Q/I$ (e.g., $36{,}000\text{ C} / 40\text{ A} = 900\text{ s}$; tolerance `to set`).

## Error Budget

- KA-324: within $0.1\%$ (`GATE-SINEW-07`). KA-325, KA-326: exact counts/verdict (G4 · all tiers).
- KA-327: drop and both time constants within $1\%$. KA-328: `to set`.
