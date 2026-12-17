+++
[[row]]
id = "KA-297"
carrier = "N15a-12"
tests = ["frob-conformance::expected_values (N15a-12)", "scripts/e2e/sinew_joint_rows.sh (N15a-12)"]

[[row]]
id = "KA-298"
carrier = "N15a-12"
tests = ["frob-conformance::expected_values (N15a-12)", "scripts/e2e/sinew_joint_rows.sh (N15a-12)"]

[[row]]
id = "KA-299"
carrier = "N15a-08, N15a-12"
tests = ["frob-actuate::creep_rate_formula (N15a-08)", "frob-actuate::frozen_within_solve (N15a-08)", "scripts/e2e/sinew_joint_rows.sh (N15a-12)"]
+++

# Joint Stiction Rows: Breakaway, Coulomb Decay, and Convex Creep

## Model

Joint stiction is represented as a convex potential row $\psi_\varepsilon(v)$ with a Stribeck
bound $\tau_b$ frozen per solve (`N15a-08`), reducing to exact stick–slip on the referee tier.

## Hand Derivations

1. **Torque ramp breakaway (KA-297):** Under $\tau(t) = r\,t$ starting from rest with static
   breakaway torque $\tau_s$, the joint remains stuck while $r\,t < \tau_s$ and initiates slip at

   $$t_{\text{break}} = \frac{\tau_s}{r}.$$

   Tolerance: within one step (`GATE-SINEW-04`, exact on referee). Negative control: setting
   breakaway equal to Coulomb friction $\tau_c < \tau_s$ triggers early motion (`N15a-12:mutant-breakaway-equals-coulomb`).

2. **Spring–mass with Coulomb friction (KA-298):** A mass-inertia on a spring of stiffness $k$
   released from displacement $x_0$ with Coulomb torque $\tau_c$ shifts its equilibrium by
   $\pm \tau_c/k$ on each half-cycle, losing $2\,\tau_c/k$ per half-cycle and

   $$\Delta A_{\text{cycle}} = \frac{4\,\tau_c}{k}$$

   per full cycle. Motion terminates at rest inside the static deadband $|x_{\text{end}}| \le \tau_s/k$.
   Tolerance: loss per cycle within $2\%$ (`GATE-SINEW-04`).

3. **Held load creep bound (KA-299):** On a convex tier with smoothing scale $\varepsilon$ and
   frozen bound $\tau_b$, balancing $h\,\tau_b\,v/\varepsilon = h\,\tau$ for $|\tau| < \tau_b$
   yields steady creep velocity

   $$v_{\text{creep}} = \varepsilon\,\frac{\tau}{\tau_b}, \qquad |\Delta q(t)| \le \varepsilon\,t.$$

   Tolerance: bound (`GATE-SINEW-04`, G1 · lockstep). Negative control: explicit velocity-force
   friction (`N15a-12:mutant-stiction-prev-velocity`) chatters and drifts without bound.
