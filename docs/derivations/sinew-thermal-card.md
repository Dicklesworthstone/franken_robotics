+++
[[row]]
id = "KA-304"
carrier = "N15a-14, BD-072"
tests = ["frob-actuate::factor_one_over_one_minus_s_over_g (N15a-14)", "frob-actuate::stepped_equilibrium_matches_closed_form (BD-072)"]

[[row]]
id = "KA-305"
carrier = "N15a-14, BD-072"
tests = ["frob-actuate::one_node_20a (N15a-14)", "frob-actuate::stepped_equilibrium_matches_closed_form (BD-072)"]

[[row]]
id = "KA-306"
carrier = "N15a-14, BD-072"
tests = ["frob-actuate::one_node_20a (N15a-14)", "frob-actuate::stepped_time_to_limit (BD-072)"]

[[row]]
id = "KA-307"
carrier = "N15a-14"
tests = ["frob-actuate::i_cont (N15a-14)"]

[[row]]
id = "KA-308"
carrier = "N15a-14"
tests = ["frob-actuate::i_crit (N15a-14)"]

[[row]]
id = "KA-309"
carrier = "N15a-14, BD-072"
tests = ["frob-actuate::one_node_35a (N15a-14)", "frob-actuate::stepped_runaway_growth (BD-072)"]

[[row]]
id = "KA-310"
carrier = "N15a-14"
tests = ["frob-actuate::torque_hold_tangency_closed_form (N15a-14)", "frob-actuate::torque_hold_limit_current (N15a-14)", "frob-actuate::slope_estimate_is_not_conservative (N15a-14)"]

[[row]]
id = "KA-311"
carrier = "N15a-14"
tests = ["frob-actuate::two_node_condition_property (N15a-14)"]

[[row]]
id = "KA-312"
carrier = "N15a-15, BD-072"
tests = ["frob-actuate::cold_rise_in_20s_ka312 (N15a-15)", "frob-actuate::stepped_equilibrium_matches_closed_form (BD-072)"]

[[row]]
id = "KA-313"
carrier = "BD-072, N15a-26"
tests = ["frob-actuate::static_check_flips (BD-072)", "scripts/e2e/sinew_static_sizing.sh (N15a-26)"]
+++

# Static and Stepped Thermal Worked Card (GB-11)

## Worked Card Constants (DESIGN, illustrative)

$$R_0 = 0.20\;\Omega \text{ at } T_0 = 25\,^\circ\text{C}, \quad \alpha = 0.00393\text{ K}^{-1}, \quad G = 0.80\text{ W/K}, \quad C = 120\text{ J/K}, \quad T_{\text{amb}} = 25\,^\circ\text{C}, \quad T_{\text{lim}} = 155\,^\circ\text{C}.$$

Let $u = T - T_{\text{amb}}$ ($u_{\text{lim}} = 130\text{ K}$). With temperature-dependent copper
resistance $R(T) = R_0(1 + \alpha u)$, at constant current $I$ let $P_{\text{amb}} = I^2 R_0$
and $s = I^2 R_0 \alpha$. The one-node ODE is:

$$C\,\dot{u} = P_{\text{amb}} - (G - s)\,u.$$

## Row-by-Row Derivations (KA-304 to KA-313)

- **KA-304 ($s < G$):** Equilibrium $u_{\text{eq}} = P_{\text{amb}}/(G - s)$, time constant
  $\tau = C/(G - s)$; both exceed constant-resistance $P_{\text{amb}}/G$ and $C/G$ by $1/(1 - s/G)$.
- **KA-305 ($I = 20\text{ A}$):** $P_{\text{amb}} = 400 \times 0.20 = 80.0\text{ W}$;
  $s = 80 \times 0.00393 = 0.3144\text{ W/K}$ (printed `0.314 W/K`);
  $G - s = 0.4856\text{ W/K}$;
  $u_{\text{eq}} = 80/0.4856 = 164.745\text{ K}$ (printed `164.7 K`), so $T_{\text{eq}} = 189.745\,^\circ\text{C}$ (printed `190 °C`, outside limit);
  $P_{\text{eq}} = 80(1 + 0.00393 \times 164.745) = 131.80\text{ W}$ (printed `132 W`);
  $\tau = 120/0.4856 = 247.12\text{ s}$ (printed `247 s`).
  Constant resistance ($\alpha = 0$): $u = 80/0.80 = 100\text{ K}$, $125\,^\circ\text{C}$, $\tau = 120/0.80 = 150\text{ s}$.
- **KA-306 (time to $155\,^\circ\text{C}$ at $20\text{ A}$):**
  $t_{\text{lim}} = -\tau\,\ln(1 - 130/164.745) = 384.61\text{ s}$ (printed `385 s`; constant resistance never reaches $155\,^\circ\text{C}$).
- **KA-307 (continuous current for $155\,^\circ\text{C}$):**
  Constant resistance: $I_{\text{cr}} = \sqrt{0.80 \times 130 / 0.20} = \sqrt{520} = 22.804\text{ A}$ (printed `22.8 A`).
  Temperature-dependent: $I_{\text{cont}} = 22.804/\sqrt{1 + 0.00393 \times 130} = \sqrt{520/1.5109} = 18.552\text{ A}$ (printed `18.6 A`, $18.65\%$ $\approx 19\%$ lower).
- **KA-308 (runaway threshold):** Equilibrium vanishes at $s = G$:
  $I_{\text{crit}} = \sqrt{G/(R_0\alpha)} = \sqrt{0.80/0.000786} = 31.903\text{ A}$ (printed `31.9 A`).
  (Distinct from C-38's `35.8 A` fixture with $G = 0.5\text{ W/K}$ per §4.)
- **KA-309 ($I = 35\text{ A}$):** $P_{\text{amb}} = 245\text{ W}$, $s = 0.96285\text{ W/K} > G$;
  growth rate $(s - G)/C = 0.16285/120 = 0.001357\text{ s}^{-1}$ (printed `0.00136 s⁻¹`);
  $t_{\text{lim}} = \frac{120}{0.16285}\ln(1 + 130 \times 0.16285 / 245) = 61.07\text{ s}$ (printed `61 s`).
  Constant resistance: $u_{\text{eq}} = 245/0.80 = 306.25\text{ K}$ (printed `306 K`),
  $t_{\text{lim}} = -150\ln(1 - 130/306.25) = 82.87\text{ s}$ (printed `83 s`).
- **KA-310 (holding torque, $\alpha_B = -0.0011\text{ K}^{-1}$):**
  $P(u) = I_0^2 R_0 (1 + \alpha u)/(1 + \alpha_B u)^2 = G u$.
  At $u = 130\text{ K}$: $I_{0,\text{lim}} = \sqrt{0.80 \cdot 130 \cdot (1 - 0.143)^2 / (0.20 \cdot 1.5109)} = 15.899\text{ A}$ (printed `15.9 A`, $30.3\% \approx 30\%$ below `22.8 A`).
  Tangency maximizes $u(1 + \alpha_B u)^2/(1 + \alpha u)$, solving $2\alpha\alpha_B u^2 + 3\alpha_B u + 1 = 0$:
  $u^* = 199.13\text{ K}$, $I_0^* = 16.508\text{ A}$ (printed `16.5 A`).
  Naive slope estimate at $T_0$: $\sqrt{G/(R_0(\alpha - 2\alpha_B))} = \sqrt{0.80/(0.20 \times 0.00613)} = 25.545\text{ A}$ (printed `25.5 A`, non-conservative).
- **KA-311 (two-node network):** Conductance matrix
  $K - \operatorname{diag}(s, 0) = \begin{pmatrix} G_{wh} - s & -G_{wh} \\ -G_{wh} & G_{wh} + G_{ha} \end{pmatrix}$
  is positive definite iff $G_{wh} - s > 0$ and $\det = G_{wh}G_{ha} - s(G_{wh} + G_{ha}) > 0$, i.e.,
  $s < \frac{G_{wh}G_{ha}}{G_{wh} + G_{ha}}$.
- **KA-312 ($20\text{ s}$ from cold at $20\text{ A}$):**
  $\Delta T(20\text{ s}) = 164.745\,(1 - e^{-20/247.12}) = 12.808\text{ K}$ (printed `12.8 K`).
  Tolerance: `to set` (proposed $1\%$ by `N15a-15`/`BD-072`).
- **KA-313 (static verdict flip at $20\text{ A}$):** Constant-resistance check predicts $125\,^\circ\text{C} < 155\,^\circ\text{C}$ (admitted); corrected check predicts $190\,^\circ\text{C} > 155\,^\circ\text{C}$ and refuses with `FROB-REF-132`.

## Error Budget

- KA-304..KA-309: within $0.5\%$ (`GATE-SINEW-05`). KA-310: tangency within $1\%$.
- KA-311, KA-313: exact condition / verdict. KA-312: `to set`.
