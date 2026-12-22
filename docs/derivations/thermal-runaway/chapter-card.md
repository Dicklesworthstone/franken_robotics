+++
[[row]]
id = "KA-308"
carrier = "N15a-14"
tests = ["frob-actuate::i_crit (N15a-14)"]
+++

# Thermal Runaway Critical Current — Chapter Card (`thermal-runaway/chapter-card`, KA-308)

- **Formula derivation:** [docs/derivations/formulas/thermal-critical-current.md](../formulas/thermal-critical-current.md) (`formula = "thermal-critical-current"`)
- **Section:** `§15.7` | **Owner gate:** `GATE-SINEW-05` | **Due:** `M1`
- **Fixture identity:** `thermal-runaway/chapter-card` (`same_as = ""`; distinct from construction card `thermal-runaway/construction-card`, `KA-185`, and adopted card `thermal-runaway-card2`, `KA-836`)

## Illustrative Card Constants (`DESIGN`)

- $G = 0.80\,\text{W/K}$
- $R_0 = 0.20\,\Omega$
- $\alpha = 0.00393\,\text{K}^{-1}$

## Card Arithmetic

Applying `docs/derivations/formulas/thermal-critical-current.md`:

$$I_{\text{crit}} = \sqrt{\frac{G}{R_0 \alpha}} = \sqrt{\frac{0.80}{0.20 \times 0.00393}} = \sqrt{\frac{0.80}{0.000786}} \approx 31.9032\,\text{A} \quad (\text{printed } 31.9\,\text{A}).$$

## Error Budget and Negative Control

- Tolerance: within $0.5\%$ (`GATE-SINEW-05`, G1 · host).
- Negative control: constant-resistance model (`N15a-14:mutant-thermal-const-r`), which has $s = 0$ and predicts no finite critical runaway current.
