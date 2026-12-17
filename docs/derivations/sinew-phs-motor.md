+++
[[row]]
id = "KA-293"
carrier = "N15a-05"
tests = ["frob-actuate::motor_axis_rows_ka293 (N15a-05)", "frob-actuate::structure_exact_rational (N15a-05)"]
+++

# Brushed / q-Axis Motor in Port-Hamiltonian Form

## Model

State vector $x = (\varphi, p)^\top$ with flux linkage $\varphi = L\,i$ and rotor angular
momentum $p = J_r\,\omega$. Stored energy:

$$H(\varphi, p) = \frac{\varphi^2}{2L} + \frac{p^2}{2J_r}, \qquad \nabla H(x) = \begin{pmatrix} i \\ \omega \end{pmatrix}.$$

Interconnection and dissipation matrices with input $u = (v, -\tau_{\text{load}})^\top$ and
collocated port output $y = \nabla H = (i, \omega)^\top$:

$$J = \begin{pmatrix} 0 & -k \\ k & 0 \end{pmatrix} = -J^\top, \qquad R = \operatorname{diag}(R_w, b) \succeq 0.$$

## Exact Polynomial Identity (KA-293)

Evaluating $\dot{x} = (J - R)\nabla H + u$ row by row yields:

1. Electrical row: $L\,\frac{di}{dt} = v - R_w\,i - k\,\omega$.
2. Mechanical row: $J_r\,\frac{d\omega}{dt} = k\,i - b\,\omega - \tau_{\text{load}}$.
3. Power balance: because $\nabla H^\top J \nabla H = -k\,i\,\omega + k\,\omega\,i = 0$ identically,

$$\dot{H} = \nabla H^\top (J - R)\nabla H + u^\top y = v\,i - \tau_{\text{load}}\,\omega - R_w\,i^2 - b\,\omega^2.$$

## Error Budget and Negative Control

- Tolerance: exact rational/polynomial identity on host (G0 · host).
- Negative control (N15a-05): breaking gyrator reciprocity ($\tau = k\,i$, $e = 0.9\,k\,\omega$)
  breaks $J = -J^\top$ and injects $+0.1\,k\,i\,\omega$ of unphysical power.
