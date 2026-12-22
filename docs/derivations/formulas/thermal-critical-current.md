# Formula Derivation: Critical Current of Thermal Runaway (`thermal-critical-current`)

Formula shared by distinct illustrative fixture cards (`N38b-48`, `ADR-GAUNT-06`, Appendix M.37):

- Actuator chapter card: `KA-308` (`thermal-runaway/chapter-card`, `docs/derivations/thermal-runaway/chapter-card.md`)
- Actuator construction card: `KA-185` (`thermal-runaway/construction-card`, `docs/derivations/thermal-runaway/construction-card.md`)

A third card of the same formula is the adopted corrected fixture (`KA-836`, `thermal-runaway-card2`, out of scope of `N38b-48`, owned by `N38b-40`), which likewise keeps its own fixture identity. Both `N38b-48` cards serve this one physical formula with different design constants and keep separate fixture identities with empty `same_as`.

## Physical Model

Consider a single-node winding with heat capacity $C > 0$, thermal conductance to ambient $G > 0$, ambient temperature $T_{\text{amb}}$, and linear temperature-dependent copper winding resistance referenced to $T_0$:

$$R(T) = R_0\bigl(1 + \alpha (T - T_0)\bigr), \qquad R_0 > 0,\quad \alpha > 0.$$

At constant current $I$, writing $\theta = T - T_{\text{amb}}$ and $P_{\text{amb}} = I^2 R_0 \bigl(1 + \alpha (T_{\text{amb}} - T_0)\bigr)$, the Joule heating rate is

$$P(T) = P_{\text{amb}} + s\,\theta, \qquad s = I^2 R_0 \alpha.$$

The thermal energy balance is therefore

$$C\,\dot{\theta} = P_{\text{amb}} - (G - s)\,\theta.$$

### Equilibrium Loss and Critical Current

- For $s < G$, the system approaches a finite steady-state rise $\theta_{\text{eq}} = P_{\text{amb}} / (G - s)$ with effective time constant $\tau = C / (G - s)$.
- For $s \ge G$, the net damping $(G - s) \le 0$ vanishes or reverses sign, so **no finite thermal equilibrium exists** (thermal runaway: linear growth at $s = G$, exponential growth at rate $\lambda = (s - G)/C > 0$ for $s > G$).

Setting $s = G$ yields the critical runaway current:

$$I_{\text{crit}}^2 R_0 \alpha = G \implies I_{\text{crit}} = \sqrt{\frac{G}{R_0 \alpha}}.$$

Because $I_{\text{crit}}$ depends only on $(G, R_0, \alpha)$, a constant-resistance model ($\alpha = 0$) has $s = 0$ and predicts no finite critical runaway current.

## Distinct Cards Served

- `thermal-runaway/chapter-card` (`KA-308`, §15.7): $G = 0.80\,\text{W/K}$, $R_0 = 0.20\,\Omega$, $\alpha = 0.00393\,\text{K}^{-1}$ $\Rightarrow I_{\text{crit}} = 31.903\,\text{A} \approx 31.9\,\text{A}$.
- `thermal-runaway/construction-card` (`KA-185`, C-38): $G = 0.5\,\text{W/K}$, $R_0 = 0.1\,\Omega$, $\alpha = 0.0039\,\text{K}^{-1}$ $\Rightarrow I_{\text{crit}} = 35.806\,\text{A} \approx 35.8\,\text{A}$.
- Adopted corrected card (`KA-836`, `thermal-runaway-card2`, `N38b-40`): $G = 1/2.2\,\text{W/K}$, $R_0 = 0.54\,\Omega$, $\alpha = 0.00393\,\text{K}^{-1}$ $\Rightarrow I_{\text{crit}} = 14.635\,\text{A} \approx 14.6\,\text{A}$ (at $I = 25.4\,\text{A}$, $s = 1.369\,\text{W/K} > G$).
