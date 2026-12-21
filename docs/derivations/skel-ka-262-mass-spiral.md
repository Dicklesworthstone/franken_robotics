+++
rows = ["KA-262"]
carrier = "N14a-10"
+++

# Skeleton Known Answer `KA-262` (`skel-ka-262-mass-spiral`)

- **Section:** §14.5
- **Owner gate:** GATE-SKEL-07
- **Tier / sites:** `G1` · host
- **Due:** `M1`
- **Carrying beads:** N14a-10

## Case and Truth

- **Case:** Mass spiral applied to fill error (GB-03): kappa = 2943/5000 (0.59), fill error 20.7572625 kg (Round-4 Note #1: set exact rational by N14a-10)
- **Truth:** Loop multiplier 1/(1 - kappa) = 5000/2057 (~2.4307, printed 2.4); 20.7572625 kg fill error -> 50.455 kg of robot (printed ~50 kg)
- **Negative control:** Mass-spiral gain kappa taken as 0 (no spiral) fails the mass-budget amplification check (N14a-10)

## Derivation

Round-4 Note #1 (`N14a-10`): exact rational mass-spiral gain $\kappa = 2943/5000 = 0.5886$ (printed $0.59$), multiplier $1/(1-\kappa) = 5000/2057 = 2.430724$ (printed $2.4$), fill error $\Delta m = 567/25 - 153819/80000 = 1660581/80000 = 20.7572625\,\text{kg} \implies 20.7572625 \times 5000/2057 = 50.455\,\text{kg}$ (printed ~50 kg). Tolerance closed exact in rationals by `N14a-10`.

What the control gives (`N38b-30`): `NC-1897` (owner `N14a-10`, `κ = 0`) returns multiplier `1` (`20.757 kg`); `NC-1898` (second record, first-order `1 + κ`) returns `7943/5000 = 1.5886` (printed `1.59 kg/kg` against `2.44 kg/kg` at `0.59`, exact `5000/2057`).
