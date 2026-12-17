+++
[[row]]
id = "sinew-late-01"
carrier = "N15b-10, N15b-13"
tests = ["frob-actuate::one_rotor_generator (N15b-10)", "frob-actuate::one_rotor_membership (N15b-10)", "scripts/e2e/sinew_coupled_transmissions.sh (N15b-13)"]

[[row]]
id = "sinew-late-02"
carrier = "N15b-11, N15b-13"
tests = ["frob-actuate::one_rotor_reflected_inertia (N15b-11)", "frob-actuate::one_rotor_energies (N15b-11)", "scripts/e2e/sinew_coupled_transmissions.sh (N15b-13)"]
+++

# Coupled One-Rotor Transmission Table (§15.15, GATE-SINEW-10)

## Fixture Constants (DESIGN, illustrative)

One base-mounted rotor driving two revolute joints $(q_1, q_2)$ with linear coupling map:

$$\theta = C\,q = 10\,(q_1 + q_2), \qquad C = \begin{pmatrix} 10 & 10 \end{pmatrix}, \qquad \tau_{\max} = 0.1\text{ N}\cdot\text{m}, \qquad J_r = 0.01\text{ kg}\cdot\text{m}^2.$$

## 1. Feasible Joint-Torque Set (§15.15 First Row)

Virtual work gives $\tau_{\text{joint}} = C^\top \tau_{\text{motor}} = (10, 10)^\top \tau_{\text{motor}}$.
With $|\tau_{\text{motor}}| \le 0.1\text{ N}\cdot\text{m}$, the feasible joint-torque zonotope has
a single generator:

$$g = C^\top \tau_{\max} = (10 \times 0.1,\; 10 \times 0.1)^\top = (1, 1)\text{ N}\cdot\text{m}.$$

Thus the deliverable joint-torque set is $\{(t, t) : |t| \le 1\text{ N}\cdot\text{m}\}$. The
antisymmetric command $\tau = (1, -1)\text{ N}\cdot\text{m}$ lies strictly outside $\operatorname{im}(C^\top)$
with separating hyperplane $y = (1, -1)$ ($y^\top \tau = 2 > 0 = h(y)$) and is refused with
`FROB-REF-131`.

Negative control: per-joint box limits $[-1, 1]^2$ (`N15b-10:mutant-torque-box`) wrongly admit
$(1, -1)\text{ N}\cdot\text{m}$.

## 2. Reflected Inertia and Rotor Kinetic Energy (§15.15 Second Row)

Pulling back rotor inertia through $C$:

$$M_r = C^\top J_r C = 0.01\begin{pmatrix} 10 \\ 10 \end{pmatrix}\begin{pmatrix} 10 & 10 \end{pmatrix} = \begin{pmatrix} 1 & 1 \\ 1 & 1 \end{pmatrix}\text{ kg}\cdot\text{m}^2.$$

Rotor kinetic energy $E_r(\dot{q}) = \frac{1}{2}\,\dot{q}^\top M_r \dot{q} = \frac{1}{2}J_r(10(\dot{q}_1 + \dot{q}_2))^2$:
- At $\dot{q} = (1, -1)\text{ rad/s}$: $\dot{\theta} = 0$, $E_r = \frac{1}{2}(1, -1)\begin{pmatrix}1 & 1\\1 & 1\end{pmatrix}(1, -1)^\top = 0\text{ J}$.
- At $\dot{q} = (1, 1)\text{ rad/s}$: $\dot{\theta} = 20\text{ rad/s}$, $E_r = \frac{1}{2}(1, 1)\begin{pmatrix}1 & 1\\1 & 1\end{pmatrix}(1, 1)^\top = 2\text{ J}$.

Negative control (diagonal mutant `N15b-11:mutant-rotor-diagonal`): taking
$M_{\text{diag}} = \operatorname{diag}(1, 1)\text{ kg}\cdot\text{m}^2$ reports
$\frac{1}{2}(1^2 + (-1)^2) = 1\text{ J}$ and $\frac{1}{2}(1^2 + 1^2) = 1\text{ J}$ at the two rates.

## Error Budget

- Both §15.15 rows are exact rational identities on host (`GATE-SINEW-10`, M1, G1 · host).
