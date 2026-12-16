+++
[[row]]
id = "KA-836"
tests = [
  "adopted_rows_host::ka_836_thermal_runaway_times (N38-KA)",
  "adopted_rows_host::ka_836_controls (N38-KA)",
]
carrier = "N38b-40"
+++

# KA-836 — Thermal Runaway, Second Card (`thermal-runaway-card2`)

- **Section:** §38.17 (owner gate `GATE-FID-09`, subsystem §15.7)
- **Tier / sites:** `G1 · host, referee`
- **Tolerance:** `abs 0.1` (0.1 s; 0.1 W; 0.1 K; rates to four significant figures)
- **Label:** `DESIGN`
- **Due:** `M1`
- **Negative control:** Reading $R_0$ as referenced to $25\,^\circ\text{C}$ gives $34.08\,\text{s}$; the constant-resistance model (frozen at $25\,^\circ\text{C}$) gives $39.92\,\text{s}$; both fall outside $0.1\,\text{s}$. Plant `N38b-40:cx-385` (`NC-0572`).

## Model and Derivation

Inputs: constant current $I = 25.4\,\text{A}$, winding resistance $R_0 = 0.54\,\Omega$ referenced to $T_0 = 20\,^\circ\text{C}$, temperature coefficient $\alpha = 0.00393\,\text{K}^{-1}$, heat capacity $C = 140\,\text{J/K}$, thermal conductance to ambient $G = 1/2.2\,\text{W/K} = 0.454545\ldots\,\text{W/K}$, initial and ambient temperature $T_{\text{amb}} = 25\,^\circ\text{C}$, thermal limit $T_{\text{lim}} = 120\,^\circ\text{C}$ ($\theta_{\text{lim}} = 95\,\text{K}$).

Copper loss at temperature $T$ is
$$P(T) = I^2 R_0 \bigl(1 + \alpha (T - T_0)\bigr),$$
giving $P(20\,^\circ\text{C}) = 348.3864\,\text{W} \approx 348.4\,\text{W}$ and $P(120\,^\circ\text{C}) = 485.3023\,\text{W} \approx 485.3\,\text{W}$.

Writing $\theta = T - T_{\text{amb}}$, the ODE is
$$C \dot{\theta} = P_{\text{amb}} + (s - G)\theta,$$
where
- $s = I^2 R_0 \alpha = 1.369159\,\text{W/K} \approx 1.369\,\text{W/K}$,
- $P_{\text{amb}} = I^2 R_0 (1 + 5\alpha) = 355.2322\,\text{W} \approx 355.2\,\text{W}$.

Because $s > G = 0.454545\,\text{W/K}$, there is no equilibrium; the growth rate is $\lambda = (s - G)/C = 0.00653295\,\text{s}^{-1} \approx 0.006533\,\text{s}^{-1}$, and
$$\theta(t) = \frac{P_{\text{amb}}}{s - G}\bigl(e^{\lambda t} - 1\bigr) \implies t_{\text{lim}} = \frac{1}{\lambda} \ln\!\left(1 + \frac{95(s - G)}{P_{\text{amb}}}\right) = 33.4934\,\text{s} \approx 33.49\,\text{s}.$$

### Regearing at Equal Output Torque

- **Ratio $12 \to 16$:** current scales by $12/16 = 3/4$; copper loss drops by $1 - (12/16)^2 = 43.75\%$; $s_{16} = 0.770152\,\text{W/K} > G$; $\lambda_{16} = 0.00225433\,\text{s}^{-1} \approx 0.002254\,\text{s}^{-1}$ (runaway remains).
- **Ratio $12 \to 22$:** current scales by $12/22 = 6/11$; $s_{22} = 0.407353\,\text{W/K} < G$; $\lambda_{22} = -0.00033709\,\text{s}^{-1} \approx -0.000337\,\text{s}^{-1}$; equilibrium rise $\theta_{\text{eq}} = P_{\text{amb},22}/(G - s_{22}) = 2239.5\,\text{K} \approx 2240\,\text{K}$; at $45\,\text{s}$ the winding is $58.72\,^\circ\text{C} \approx 58.7\,^\circ\text{C}$ and reaches $120\,^\circ\text{C}$ at $128.59\,\text{s} \approx 128.6\,\text{s}$.

### Negative Controls (`N38b-40:cx-385`)

1. Reading $R_0$ as referenced to $25\,^\circ\text{C}$ replaces $P_{\text{amb}}$ by $I^2 R_0 = 348.3864\,\text{W}$, yielding $t = 34.0834\,\text{s} \approx 34.08\,\text{s}$ ($+0.59\,\text{s} > 0.1\,\text{s}$).
2. Freezing resistance at $25\,^\circ\text{C}$ ($s = 0$) gives $t = -(C/G)\ln(1 - 95 G / P_{\text{amb}}) = 39.9190\,\text{s} \approx 39.92\,\text{s}$ ($+6.43\,\text{s} > 0.1\,\text{s}$).

```python
import math
I, R0, T0, alpha, C, G, Tamb, Tlim = 25.4, 0.54, 20.0, 0.00393, 140.0, 1.0/2.2, 25.0, 120.0
s = I*I*R0*alpha
P20 = I*I*R0
P120 = I*I*R0*(1 + alpha*(120.0 - T0))
Pamb = I*I*R0*(1 + alpha*(Tamb - T0))
lam = (s - G)/C
t_lim = math.log(1.0 + (Tlim - Tamb)*(s - G)/Pamb)/lam
s16 = (I*12/16)**2 * R0 * alpha
lam16 = (s16 - G)/C
I22 = I*12/22
s22 = I22**2 * R0 * alpha
Pamb22 = I22**2 * R0 * (1 + alpha*(Tamb - T0))
lam22 = (s22 - G)/C
theta_eq22 = Pamb22/(G - s22)
T45 = Tamb + theta_eq22*(1.0 - math.exp(lam22*45.0))
t22 = math.log(1.0 - (Tlim - Tamb)/theta_eq22)/lam22
t_ref25 = math.log(1.0 + (Tlim - Tamb)*(s - G)/P20)/lam
t_const = -(C/G)*math.log(1.0 - (Tlim - Tamb)*G/Pamb)
assert abs(P20 - 348.4) < 0.1 and abs(P120 - 485.3) < 0.1
assert abs(t_lim - 33.49) < 0.01 and abs(lam - 0.006533) < 1e-6
assert abs(lam16 - 0.002254) < 1e-6 and abs(lam22 + 0.000337) < 1e-6
assert abs(T45 - 58.7) < 0.1 and abs(t22 - 128.6) < 0.1
assert abs(t_ref25 - 34.08) < 0.01 and abs(t_const - 39.92) < 0.01
print(f"KA-836 OK t={t_lim:.2f} ref25={t_ref25:.2f} constR={t_const:.2f}")
```
