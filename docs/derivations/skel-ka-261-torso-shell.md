+++
rows = ["KA-261"]
carrier = "BD-062, N14a-27"
+++

# Skeleton Known Answer `KA-261` (`skel-ka-261-torso-shell`)

- **Section:** §14.5
- **Owner gate:** GATE-SKEL-07
- **Tier / sites:** `G1` · host
- **Due:** `M1`
- **Carrying beads:** BD-062, N14a-27

## Case and Truth

- **Case:** Torso box 0.42 x 0.20 x 0.10 m at 2,700 kg/m^3 read as solid vs 2.5 mm shell
- **Truth:** Solid 567/25 = 22.68 kg (k_z^2 = 0.018033 m^2); shell 153819/80000 = 1.9227375 kg (k_z^2 = 0.023566 m^2, +31% larger); solid is 11.8x too heavy
- **Negative control:** Solid default fill or density rescaled to shell mass while leaving inertia wrong (BD-062, N14a-27)

## Derivation

Solid volume $0.42 \times 0.20 \times 0.10 = 0.0084\,\text{m}^3$, mass $0.0084 \times 2700 = 567/25 = 22.68\,\text{kg}$. Inner cavity $(0.42 - 0.005)(0.20 - 0.005)(0.10 - 0.005) = 0.415 \times 0.195 \times 0.095 = 0.007687875\,\text{m}^3$, shell volume $0.000712125\,\text{m}^3$, mass $153819/80000 = 1.9227375\,\text{kg}$. Vertical-axis $k_z^2 = (0.42^2 + 0.20^2)/12 = 0.018033\,\text{m}^2$ solid vs $0.023566\,\text{m}^2$ shell (ratio $1.307$); mass ratio $22.68/1.9227375 = 11.796$.
