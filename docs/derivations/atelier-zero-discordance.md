+++
rows = ["KA-694"]
carrier = "N28a-19"
+++

# KA-694: atelier-zero-discordance (§28.6, §28.22)

- **Owner gate:** `GATE-ATEL-06` | **Due:** `M1` | **Tier:** `G0` | **Label:** `DESIGN`
- **Case:** Zero discordances in 64 pairs
- **Truth:** One-sided 95% bound 1 - 0.05^(1/64) = 0.04573
- **Negative control:** none stated

What the control gives (`N38b-33`, `KA-694`, `NC-2688`, `frob-conformance/nc-2688`, due `M1`): using `n + 1 = 65` in the exponent `1 - 0.05^(1/(n + 1))` reports `0.04504` (`0.0450`) instead of `0.04573`, understating the discordance upper bound on the unsafe side.
