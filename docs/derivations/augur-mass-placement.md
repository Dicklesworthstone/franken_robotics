+++
rows = ["KA-652"]
carrier = "N25d-07, N25d-08, N25d-38"
+++

# augur-mass-placement (KA-652)

- **KA-652** (`GATE-AUGUR-17`, `M4`, `DESIGN`): Mass placement: 1 kg inside a ball of radius 1/10 m with principal moments 1/125 kg*m^2 -> No placement: mean squared radius 3/250 m^2 is needed and at most 1/100 m^2 is available. Control: none stated.
  - Derivation: tr(I) = 2*m*<r^2> = 3/125 => <r^2> = 3/250 = 0.012 > (1/10)^2 = 1/100 = 0.01. DESIGN proposed control (N25-KA/N38b-33): synthesizer dropping ball support places masses at sqrt(3/250) ~= 0.1095 m.

What the control gives (`N38b-33`, `KA-652`, due `M4`): `NC-2677` (owner `N25-KA`/`N25d-38` first control, `frob-conformance/nc-2677`, dropping the support constraint) places masses at `sqrt(3/250) = 0.1095 m > 0.10 m`; `NC-2678` (second record, `frob-conformance/nc-2678`, checking support on the first moment only) wrongly admits an infeasible placement inside the `r = 1/10 m` ball.
