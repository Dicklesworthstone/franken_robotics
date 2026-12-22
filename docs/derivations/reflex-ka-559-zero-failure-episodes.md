+++
rows = ["KA-559"]
tests = ["frob-conformance::cx_reflex::cx_245_sampling_controller_acceptance_episodes"]
pending = "N22a-24"
carrier = "N22a-24, BD-252"
+++

# Reflex Known Answer `KA-559` (`reflex-ka-559-zero-failure-episodes`)

- **Section:** §22.8, §22.16
- **Owner gate:** GATE-REFLEX-06
- **Tier / sites:** `G1` · host
- **Due:** `M3`
- **Carrying beads:** N22a-24, BD-252

## Case and Truth

- **Case:** Episodes needed to bound a failure rate at 1% with zero failures at 95% confidence
- **Truth:** 299
- **Negative control:** none stated

## Derivation

Exact zero-failure binomial bound: $0.99^n \le 0.05 \iff n \ge \ln(0.05)/\ln(0.99) = 298.0729 \implies \lceil 298.0729 \rceil = 299$ episodes ($0.99^{298} = 0.050036 > 0.05$, $0.99^{299} = 0.049536 \le 0.05$). Control stays `none stated` until N38b-33.

What the control gives (`N38b-33`, `KA-559`, `NC-2657`, `frob-conformance/nc-2657`, due `M3`): rounding `ln(0.05) / ln(0.99)` down via `floor` reports `298` episodes instead of `299`, leaving `0.99^298 = 0.050036 > 0.05` (strictly fewer episodes, unsafe side).
