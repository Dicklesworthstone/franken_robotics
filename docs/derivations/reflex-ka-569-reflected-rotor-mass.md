+++
rows = ["KA-569"]
tests = ["frob-conformance::cx_reflex::cx_239_reflected_rotor_mass"]
pending = "N22b-11"
carrier = "N22b-11, N22b-18, BD-337"
+++

# Reflex Known Answer `KA-569` (`reflex-ka-569-reflected-rotor-mass`)

- **Section:** §22.11, §22.16
- **Owner gate:** GATE-SHIELD-01
- **Tier / sites:** `G1` · host
- **Due:** `M4`
- **Carrying beads:** N22b-11, N22b-18, BD-337

## Case and Truth

- **Case:** Reflected rotor mass: rotor inertia 5e-5 kg*m^2, reduction 50:1, wheel radius 0.05 m
- **Truth:** 50
- **Negative control:** none stated

## Derivation

Exact rational reflected mass: $m_{\text{eff}} = N^2 J_r / r^2 = 50^2 \times (5 \times 10^{-5}) / (5 \times 10^{-2})^2 = 2500 \times 5 \times 10^{-5} / (2.5 \times 10^{-3}) = 0.125 / 0.0025 = 50\,\text{kg}$. Control stays `none stated` until N38b-33.

What the control gives (`N38b-33`, `KA-569`, `NC-2660`, `frob-conformance/nc-2660`, due `M4`): using `N` instead of `N^2` in reflected rotor mass `N^2 I_r / r^2` reports `50 * 5e-5 / 0.05^2 = 1 kg` instead of the exact `50 kg`.
