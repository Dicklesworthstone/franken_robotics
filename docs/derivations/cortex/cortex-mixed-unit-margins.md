+++
rows = ["KA-581"]
carrier = "N23a-05, BD-255"
+++

# Cortex Known Answer `KA-581` (`cortex-mixed-unit-margins`)

- **Section:** §23.5, §23.21
- **Owner gate:** GATE-CORTEX-10
- **Tier / sites:** `G1` · host
- **Due:** `M2`
- **Carrying beads:** N23a-05, BD-255

## Case and Truth

- **Case:** Mixed-unit requirement: clearance 0.05 m (scale 0.10 m) and thermal margin 12 K (scale 10 K; unit discrepancy from source degC recorded in kelvin)
- **Truth:** Scaled margins 0.5 and 1.2; clearance binds in every unit system
- **Negative control:** Unscaled minimum is 0.05 in metres and 12 when clearance is written as 50 mm (N23a-05, BD-255)

## Derivation

Discrepancy note: the plan source table prints degrees Celsius ($12\,^\circ\text{C}$ / $10\,^\circ\text{C}$), whereas §23.5 specifies that a temperature margin is a temperature difference written in kelvin ($12\,\text{K}$ / $10\,\text{K}$); this registry row uses kelvin. Dimensionless scaled margins: $0.05/0.10 = 1/2 = 0.5$ (clearance, binding) and $12/10 = 6/5 = 1.2$ (thermal), invariant to unit conversion.
