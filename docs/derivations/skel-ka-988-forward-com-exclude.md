+++
rows = ["KA-988"]
carrier = "N14b-29, N14b-32"
+++

# Skeleton Known Answer `KA-988` (`skel-ka-988-forward-com-exclude`)

- **Section:** §14.16
- **Owner gate:** GATE-SKEL-10
- **Tier / sites:** `G1` · host
- **Due:** `M1`
- **Carrying beads:** N14b-29, N14b-32

## Case and Truth

- **Case:** Same 16 kg assembly with CoM shifted 0.05 m forward on (+-0.2, +-0.2) m stance
- **Truth:** 981/10
- **Negative control:** Composing with twist map instead of wrench map loses moment arm and falsely admits 98.1 N > 80 N (N14b-29, N14b-32)

## Derivation

Exact rational: forward CoM $+0.05\,\text{m}$ on $\pm 0.20\,\text{m}$ wheelbase puts fraction $(0.20 + 0.05)/0.40 = 5/8 = 0.625$ on front pair: $(5/8)(3924/25) = 981/10 = 98.1\,\text{N} > 2 \times 40 = 80\,\text{N}$ (excluded).
