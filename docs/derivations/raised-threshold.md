+++
rows = ["KA-265"]
carrier = "BD-245, BD-109"
+++

# Skeleton Known Answer `KA-265` (`raised-threshold`)

- **Section:** §14.10
- **Owner gate:** GATE-SKEL-06
- **Tier / sites:** `G1` · host
- **Due:** `M1`
- **Carrying beads:** BD-245, BD-109

## Case and Truth

- **Case:** Raised threshold: wheel radii r = 0.060 m and 0.075 m at lip h = 0.012 m
- **Truth:** Lever arm sqrt(2rh - h^2) = 36.0 mm and 40.693980 mm (40.7 mm); push/load ratio = 0.750 and 0.645936 (0.646)
- **Negative control:** Wheel edit judged by only one of its two effects (CX-134; BD-245, BD-109)

## Derivation

Set by `BD-109` ($10^{-9}$ relative against closed form): horizontal lever arm $\sqrt{2rh - h^2}$ at $h = 0.012\,\text{m}$ gives $\sqrt{0.001296} = 0.036\,\text{m}$ ($36.0\,\text{mm}$) for $r = 0.060\,\text{m}$ and $\sqrt{0.001656} = 0.040693980\,\text{m}$ ($40.7\,\text{mm}$) for $r = 0.075\,\text{m}$; push/load ratio $\sqrt{2rh-h^2}/(r-h) = 36/48 = 3/4 = 0.750$ and $40.693980/63 = 0.645936$ ($0.646$).
