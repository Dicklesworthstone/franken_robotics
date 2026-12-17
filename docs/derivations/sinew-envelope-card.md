+++
[[row]]
id = "KA-314"
carrier = "N15a-02, N15a-16"
tests = ["frob-actuate::vlim_inscribed_circle (N15a-02)", "frob-actuate::closed_forms_illustrative_card (N15a-16)"]

[[row]]
id = "KA-315"
carrier = "N15a-16, BD-073"
tests = ["frob-actuate::closed_forms_illustrative_card (N15a-16)", "frob-conformance::d4_voltage_limit_oracle (BD-073)"]

[[row]]
id = "KA-316"
carrier = "N15a-16, BD-073"
tests = ["frob-actuate::closed_forms_illustrative_card (N15a-16)", "frob-actuate::no_field_weakening_zero_above_no_load (N15a-16)", "frob-conformance::d4_voltage_limit_oracle (BD-073)"]

[[row]]
id = "KA-317"
carrier = "N15a-16, BD-073"
tests = ["frob-actuate::closed_forms_illustrative_card (N15a-16)", "frob-actuate::reference_currents_field_weakening (BD-073)"]

[[row]]
id = "KA-318"
carrier = "N15a-16, BD-073"
tests = ["frob-actuate::closed_forms_illustrative_card (N15a-16)", "frob-conformance::d4_voltage_limit_oracle (BD-073)"]

[[row]]
id = "KA-319"
carrier = "N15a-16, BD-073"
tests = ["frob-actuate::circle_inside_hexagon_property (N15a-16)", "frob-actuate::clamp_hexagon_vs_circle (BD-073)"]
+++

# Field-Weakening and dq Voltage Envelope Worked Card (GB-12)

## Worked Card Constants (DESIGN, illustrative)

$$\lambda = 0.010\text{ V}\cdot\text{s}, \qquad L = 100\;\mu\text{H} = 10^{-4}\text{ H}, \qquad I_{\max} = 40\text{ A}, \qquad V_{\text{bus}} = 48\text{ V}.$$

In power-invariant dq coordinates for a lossless non-salient PMSM, the voltage and current circles are:

$$(\omega_e L i_q)^2 + (\omega_e(\lambda + L i_d))^2 \le V_{\text{lim}}^2, \qquad i_d^2 + i_q^2 \le I_{\max}^2.$$

## Row-by-Row Derivations (KA-314 to KA-319)

- **KA-314 (inscribed voltage limit):** In power-invariant Clarke–Park scaling, the largest circle
  inscribed in the six-step voltage hexagon has radius

  $$V_{\text{lim}} = \frac{V_{\text{bus}}}{\sqrt{2}} = \frac{48}{\sqrt{2}} = 33.9411\text{ V} \quad (\text{printed } 33.9\text{ V}).$$

- **KA-315 (base speed):** Setting $i_d = 0$, $i_q = I_{\max}$ on the voltage boundary:

  $$\omega_{\text{base}} = \frac{V_{\text{lim}}}{\sqrt{\lambda^2 + (L I_{\max})^2}} = \frac{33.9411}{\sqrt{10^{-4} + 1.6 \times 10^{-5}}} = \frac{33.9411}{0.01077033} = 3151.35\text{ rad/s} \quad (\text{printed } 3{,}151\text{ rad/s}).$$

- **KA-316 (no-load speed without field weakening):** At $i_d = i_q = 0$:

  $$\omega_{\text{nl}} = \frac{V_{\text{lim}}}{\lambda} = \frac{33.9411}{0.010} = 3394.11\text{ rad/s} \quad (\text{printed } 3{,}394\text{ rad/s}).$$

- **KA-317 (currents at $\omega_e = 1.5\,\omega_{\text{base}} = 4727.03\text{ rad/s}$):**
  Intersecting the current circle and voltage circle:

  $$i_d = \frac{(V_{\text{lim}}/\omega_e)^2 - \lambda^2 - (L I_{\max})^2}{2\lambda L} = \frac{5.15556 \times 10^{-5} - 1.16 \times 10^{-4}}{2 \times 10^{-6}} = -32.222\text{ A} \quad (\text{printed } -32.2\text{ A}),$$

  $$i_q = \sqrt{I_{\max}^2 - i_d^2} = \sqrt{1600 - 1038.27} = 23.701\text{ A} \quad (\text{printed } 23.7\text{ A}),$$

  delivering $i_q / I_{\max} = 23.701 / 40 = 59.25\%$ (printed `59%`) of peak torque with field
  weakening, and $0\%$ without it since $1.5\,\omega_{\text{base}} > \omega_{\text{nl}}$.

- **KA-318 (top speed with field weakening):** At $i_d = -I_{\max}$, $i_q = 0$:

  $$\omega_{\text{top}} = \frac{V_{\text{lim}}}{\lambda - L I_{\max}} = \frac{33.9411}{0.010 - 0.004} = \frac{33.9411}{0.006} = 5656.85\text{ rad/s} \quad (\text{printed } 5{,}657\text{ rad/s}).$$

- **KA-319 (inscribed circle vs. exact hexagon):** A regular hexagon of apothem $r = V_{\text{bus}}/\sqrt{2}$
  has circumradius $R = r / (\sqrt{3}/2) = \sqrt{2/3}\,V_{\text{bus}}$. For every angle $\theta$,
  $r \le r_{\text{hex}}(\theta) \le R$, with worst-case shortfall at vertices:

  $$1 - \frac{r}{R} = 1 - \frac{\sqrt{3}}{2} = 0.133975 \quad (\text{printed } 13.4\%).$$

## Error Budget

- KA-314..KA-318: within $0.5\%$ (`GATE-SINEW-06`, G1 · host).
- KA-319: exact inequality over $10^4$ random points (`GATE-SINEW-06`, G0 · all tiers).
