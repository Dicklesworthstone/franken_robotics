+++
rows = ["KA-706"]
carrier = "BD-345, BD-352"
+++

# KA-706: atelier-audit-bound (§28.12)

- **Owner gate:** `GATE-ATEL-09` | **Due:** `M4` | **Tier:** `G0` | **Label:** `DESIGN`
- **Case:** Screening-audit bound 1 - delta^(1/m) at delta = 0.05
- **Truth:** 30 audited discards bound false-discard rate at 0.0950 (9.5%); 59 audited discards bound it at 0.0495 (5.0%)
- **Negative control:** none stated

What the control gives (`N38b-33`, `KA-706`, `NC-2691`, `frob-conformance/nc-2691`, due `M4`): taking the false-discard bound as `1/m` reports `1/30 = 0.0333` (`3.3%`) instead of `1 - 0.05^(1/30) = 0.0950` (`9.5%`), understating the false-discard rate on the unsafe side.
