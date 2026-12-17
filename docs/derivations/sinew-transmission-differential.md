+++
[[row]]
id = "KA-322"
carrier = "N15a-18, BD-074"
tests = ["frob-actuate::differential_reflected_inertia_unequal (N15a-18)", "frob-actuate::differential_reflected_inertia (BD-074)"]
+++

# Symmetric Differential Reflected Inertia and Power Conservation

## Derivation (KA-322)

A symmetric differential relates motor angles $\theta = (\theta_1, \theta_2)^\top$ to joint angles
$q = (q_1, q_2)^\top$ via:

$$q = T\,\theta, \qquad T = \frac{1}{2}\begin{pmatrix} 1 & 1 \\ 1 & -1 \end{pmatrix}, \qquad T^{-1} = \begin{pmatrix} 1 & 1 \\ 1 & -1 \end{pmatrix} = T^{-\top}.$$

1. **Power conservation:** With $\dot{q} = T\,\dot{\theta}$ and $\tau_{\text{actuator}} = T^\top \tau_{\text{joint}}$:

   $$\tau_{\text{actuator}}^\top \dot{\theta} = (T^\top \tau_{\text{joint}})^\top \dot{\theta} = \tau_{\text{joint}}^\top (T\,\dot{\theta}) = \tau_{\text{joint}}^\top \dot{q}.$$

2. **Reflected rotor inertia:** Kinetic energy $\frac{1}{2}\dot{\theta}^\top \operatorname{diag}(J_1, J_2)\dot{\theta} = \frac{1}{2}\dot{q}^\top M_r \dot{q}$ gives:

   $$M_r = T^{-\top}\operatorname{diag}(J_1, J_2)\,T^{-1} = \begin{pmatrix} 1 & 1 \\ 1 & -1 \end{pmatrix}\begin{pmatrix} J_1 & 0 \\ 0 & J_2 \end{pmatrix}\begin{pmatrix} 1 & 1 \\ 1 & -1 \end{pmatrix} = \begin{pmatrix} J_1 + J_2 & J_1 - J_2 \\ J_1 - J_2 & J_1 + J_2 \end{pmatrix}.$$

   Equal rotors ($J_1 = J_2$) yield diagonal $2J_1 I_2$ (decoupled); unequal rotors ($J_1 \ne J_2$)
   yield nonzero off-diagonal coupling $J_1 - J_2$.

## Error Budget and Negative Control

- Tolerance: exact rational matrix equality (`GATE-SINEW-08`, G1 · host).
- Negative control: dropping off-diagonal reflected inertia (`BD-074:mutant-reflect-diagonal`).
