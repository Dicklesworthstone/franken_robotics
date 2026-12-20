+++
rows = ["KA-560"]
tests = ["frob-conformance::reflex_fixture_pack::pack_rimless_two_instances", "frob-conformance::reflex_fixture_pack::pack_rimless_no_fixed_point_uphill"]
pending = "BD-333"
carrier = "BD-333, N22a-33, N22a-38, BD-334, N22a-39"
+++

# Reflex Known Answer `KA-560` (`reflex-ka-560-rimless-wheel`)

- **Section:** §22.9, §22.16
- **Owner gate:** GATE-GAIT-01
- **Tier / sites:** `G1` · referee
- **Due:** `M4`
- **Carrying beads:** BD-333, N22a-33, N22a-38, BD-334, N22a-39

## Case and Truth

- **Case:** Rimless wheel on slope gamma with spoke half-angle alpha and length l; c = cos(2*alpha), b = (4g/l)*sin(alpha)*sin(gamma)
- **Truth:** z -> c^2*(z + b), omega*^2 = c^2*b/(1 - c^2), multiplier c^2 (8-spoke l=0.5m, gamma=4deg: c^2=0.5, b=omega*^2=2.094996, omega*=1.447410, pre=2.046947, d/dgamma=29.95984, d/dl=-4.189992; 6-spoke c^2=0.25; l=1m gamma=0.08rad: 1.20004)
- **Negative control:** An uphill slope (b < 0) has no periodic fixed point (BD-333, N22a-33, N22a-38, BD-334, N22a-39)

## Derivation

Rimless wheel return map $z \mapsto c^2(z+b)$ with $c = \cos(2\alpha)$, $b = (4g/l)\sin\alpha\sin\gamma$, fixed point $\omega^{*2} = c^2 b/(1-c^2)$, multiplier $c^2$. For 8 spokes ($\alpha=\pi/8$), $l=0.5\,\text{m}$, $\gamma=4^\circ$, $g=9.81$: $c^2 = 1/2$, $b = \omega^{*2} = 2.094996\,\text{s}^{-2}$, $\omega^* = 1.447410\,\text{rad/s}$, pre-impact $\sqrt{2b} = 2.046947\,\text{rad/s}$, $d\omega^{*2}/d\gamma = 29.95984\,\text{s}^{-2}/\text{rad}$, $d\omega^{*2}/dl = -4.189992\,\text{s}^{-2}/\text{m}$. Six spokes ($\alpha=\pi/6$): $c^2 = 1/4$. Fixture-7 ($l=1$, $\gamma=0.08\,\text{rad}$, $\alpha=\pi/8$): $b = \omega^{*2} = 1.20004$.
