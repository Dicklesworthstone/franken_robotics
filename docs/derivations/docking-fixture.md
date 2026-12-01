+++
[[row]]
id = "KA-023"
tests = ["ka_part0_8::docking_rows_recompute (N00-KA)", "docking_packet_on_time (NS-22)", "docking_bundle_verify (BD-129)"]
carrier = "NS-22, BD-129"
owing = "N00p1-13"

[[row]]
id = "KA-024"
tests = ["ka_part0_8::docking_rows_recompute (N00-KA)", "docking_tolerable_sensor_error (NS-22)", "docking_sensor_error_verify (BD-129)"]
carrier = "NS-22, BD-129"
owing = "N00p1-13"

[[row]]
id = "KA-025"
tests = ["docking_packet_late_infeasible (NS-22)", "docking_late_packet_verify (BD-134)"]
carrier = "NS-22, BD-134"
owing = "N00p1-13"

[[row]]
id = "KA-026"
tests = ["ka_part0_8::docking_rows_recompute (N00-KA)", "docking_third_gain_aliasing (NS-22)", "docking_third_gain_verify (BD-129)"]
carrier = "NS-22, BD-129"
owing = "N00p1-13"
+++

# North-Star Active-Probing Docking Fixture (`docking-fixture`, KA-023 to KA-026)

- **Authority:** §7 `NS-22`, Appendix M.5, `N00-KA`, `N10b-08`.

## Dynamics and exact rational solution (DESIGN arithmetic)

A 1-D cart starts at `(x_0, v_0) = (0, 0)` and advances for three one-second ticks under
`x_{k+1} = x_k + v_k + (1/2) g u_k`, `v_{k+1} = v_k + g u_k` with unknown gain `g ∈ {1, 2}` and
bounded commands `|u_k| ≤ U`. Exact terminal docking `(x_3, v_3) = (1, 0)` requires:

```text
v_3 = g·(u_0 + u_1 + u_2) = 0             ⇒  u_2 = −u_0 − u_1
x_3 = g·((5/2) u_0 + (3/2) u_1 + (1/2) u_2) = g·(2 u_0 + u_1) = 1
```

Therefore, once `g` is identified after tick 1, the unique terminal commands are:

```text
u_1(g) = 1/g − 2 u_0,    u_2(g) = u_0 − 1/g.
```

## Exact truths (`KA-023` to `KA-026`)

- **`KA-023` (packet on time, `U = 3/4`):** Choosing `u_0 = 1/4` produces distinct velocity readings
  `v_1 = 1/4` (`g = 1`) and `v_1 = 1/2` (`g = 2`), followed by:
  - `g = 1`: `(u_0, u_1, u_2) = (1/4, 1/2, −3/4)`, giving `(x_3, v_3) = (1, 0)` with `max |u_k| = 3/4 ≤ U`.
  - `g = 2`: `(u_0, u_1, u_2) = (1/4, 0, −1/4)`, giving `(x_3, v_3) = (1, 0)` with `max |u_k| = 1/4 ≤ U`.
- **`KA-024` (tolerable sensor error `ε`):** Separating `v_1(1) = u_0` and `v_1(2) = 2 u_0` under
  bounded sensor error `|e| ≤ ε` requires `2 ε < |2 u_0 − u_0| = u_0`, i.e., `ε < u_0 / 2`.
  Actuator feasibility `|u_1(2)| = |1/2 − 2 u_0| ≤ U` restricts `u_0 ≤ (U + 1/2)/2`, so
  `ε < (U + 1/2)/4` is necessary and sufficient. At `U = 3/4`:
  - Fixed probe `u_0 = 1/4` tolerates `ε < 1/8`.
  - Jointly chosen probe `u_0 = (3/4 + 1/2)/2 = 5/8` (`g=1: (5/8, −1/4, −3/8)`, `g=2: (5/8, −3/4, 1/8)`)
    raises the tolerable error from `1/8` to `5/16`.
- **`KA-025` (packet late):** Without `v_1`, any causal controller emits identical `(u_0, u_1, u_2)` in
  both worlds, forcing `x_3(2) = 2·x_3(1)`, which cannot satisfy `x_3(1) = x_3(2) = 1`.
- **`KA-026` (third gain `g = 33/32` admitted):** The velocity gap between `g = 1` and `g = 33/32`
  is `|v_1(33/32) − v_1(1)| = (1/32) u_0`. At error radius `ε = 1/64`, `2 ε = 1/32 ≥ (1/32) u_0`
  for every `u_0 ≤ 1`, so `g = 1` and `g = 33/32` alias on `v_1`, exact docking becomes impossible,
  and every previously feasible label reverses.

## Obligation status

- `KA-023` to `KA-026` have `control = none stated`; `N00p1-13` supplies their controls at M1.
