+++
[[row]]
id = "KA-185"
carrier = "SPEC-C-38"
tests = ["frob-actuate::laws_c38::ka_185_runaway"]
+++

# Thermal Runaway Critical Current — Construction Card (`thermal-runaway/construction-card`, KA-185)

- **Formula derivation:** [docs/derivations/formulas/thermal-critical-current.md](../formulas/thermal-critical-current.md) (`formula = "thermal-critical-current"`)
- **Section:** `C-38` | **Owner gate:** `GATE-SINEW-05` | **Due:** `M1`
- **Fixture identity:** `thermal-runaway/construction-card` (`same_as = ""`; distinct from Actuator chapter card `thermal-runaway/chapter-card`, `KA-308`, and adopted card `thermal-runaway-card2`, `KA-836`)

## Illustrative Card Constants (`DESIGN TARGET`)

- $G = 0.5\,\text{W/K}$
- $R_0 = 0.1\,\Omega$
- $\alpha = 0.0039\,\text{K}^{-1}$

## Card Arithmetic

Applying `docs/derivations/formulas/thermal-critical-current.md`:

$$I_{\text{crit}} = \sqrt{\frac{G}{R_0 \alpha}} = \sqrt{\frac{0.5}{0.1 \times 0.0039}} = \sqrt{\frac{0.5}{0.00039}} \approx 35.8057\,\text{A} \quad (\text{printed } 35.8\,\text{A}).$$

Below $I_{\text{crit}}$, temperature follows the closed-form approach to $T_{\text{amb}} + i^2 R_0 (1 + \alpha (T_{\text{amb}} - T_0)) / (G - i^2 R_0 \alpha)$; above $I_{\text{crit}}$, temperature grows exponentially at rate $(i^2 R_0 \alpha - G)/C$.

## Error Budget and Negative Control

- Tolerance: `rel 0.005` ($0.5\%$, `DESIGN TARGET` settled by `N10-KA3`, `GATE-SINEW-05`, G1 · referee).
- Negative control: mutant `constant_resistance` (`NC-1453`), which predicts a stable equilibrium instead of runaway at $40\,\text{A}$.
