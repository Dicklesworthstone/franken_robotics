+++
[[row]]
id = "KA-295"
carrier = "BD-076, N15a-07"
tests = ["frob-actuate::motor_axis_balance_closes (BD-076)", "frob-actuate::double_count_caught (BD-076)", "frob-actuate::lagged_resistance_no_residual (N15a-07)"]
+++

# Actuator Port Energy Balance

## Model

Over any simulation step $k \to k+1$ on an actuator element or composite axis (KA-295):

$$W_{\text{elec}} = W_{\text{shaft}} + \Delta H_{\text{mag}} + \Delta H_{\text{mech}} + \Delta H_{\text{therm}} + Q_{\text{amb}} + r_k.$$

Internal copper, iron, friction, and transmission losses enter the thermal node as stored thermal
energy $\Delta H_{\text{therm}}$ and leave the system only via heat flow to ambient $Q_{\text{amb}}$
or mechanical work $W_{\text{shaft}}$.

## Residual Definition and Error Budget

Normalized per-step residual:

$$\rho_{\text{step}} = \frac{|r_k|}{\max\left(\sum |W_{\text{port}}| + |\Delta H| + |Q_{\text{amb}}|,\; 10^{-12}\text{ J}\right)}.$$

- Referee tier (M1, `GATE-SINEW-02`): $\rho_{\text{step}} \le 10^{-9}$ relative.
- Single-precision batched tiers (M2): $\le 10^{-4}$ relative per episode.
- Negative control: counting stored thermal heat as an external loss double-books heat and creates
  a false deficit (`N15b-05:mutant-ledger-double-heat`).
