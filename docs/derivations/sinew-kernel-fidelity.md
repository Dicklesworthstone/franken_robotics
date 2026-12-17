+++
[[row]]
id = "KA-296"
carrier = "N15a-07, BD-151, N15b-35"
tests = ["frob-actuate::implicit_current_step_values (N15a-07)", "frob-conformance::sinew03_battery_kernels (BD-151)", "scripts/e2e/sinew_kernels_fidelity.sh (N15b-35)"]
+++

# Batched L1/L2 Kernel Fidelity Against Referee Components

## Model

The `batch-cpu`, CUDA, and Metal actuator kernels (`K-act-l1`, `K-act-l2`, `K-passive`, `K-act-bus`)
step the same implicit rational update laws as the referee components across a $10^4$-case
address-deterministic battery spanning all quadrants, stiff electrical ratios $h\,R/L$, and slow
thermal clocks (KA-296).

## Reference Update Law

For winding inductance $L$ and resistance $R$ over step $h$:

$$i_+ = \frac{i + (h/L)(v - k\,\omega)}{1 + h\,R/L}.$$

## Error Budget and Negative Control

- Fidelity tolerance (`GATE-SINEW-03`, M2, G2 · lockstep): relative error $\le 10^{-4}$ across
  comparable operating points (vertex hexagon-vs-circle conservatism separated by rule).
- Negative control (`BD-151:mutant-l2-explicit-euler`): replacing the implicit winding update with
  explicit Euler diverges on stiff cases ($h\,R/L = 10$).
