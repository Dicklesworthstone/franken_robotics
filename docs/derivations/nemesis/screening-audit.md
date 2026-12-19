+++
rows = ["KA-668"]
carrier = "BD-345, N26b-02, N26b-06, N26b-07"
+++

# KA-668: Screening-Audit Exact Binomial False-Discard Bound (§26.10, §26.14)

- **Owner gate:** `GATE-NEMESIS-07` | **Due:** `M4` | **Tier · site:** `G0 · host` | **Label:** `DESIGN`
- **Tolerance:** `printed-digits` (2 digits for the printed percentages `9.5%` and `5.0%`; exact verdict for planted-winner removal).
- **Negative control (`CX-293`, `N26b-06:nemesis-audit-mut-survivors-only`):** An unbiased screen passes; a survivors-only audit skips discarded strata and planted winners.

## 1. Exact One-Sided Binomial Upper Bound

If $m$ independently audited discarded designs contain zero top-$k$ winners ($k_{\text{missed}} = 0$), the exact Clopper–Pearson upper $(1 - \delta)$ confidence bound on the false-discard probability $p_{\text{fd}}$ satisfies $(1 - p_{\text{fd}})^m = \delta$:
$$p_{\text{upper}}(m, \delta) = 1 - \delta^{1/m}.$$

At confidence $1 - \delta = 0.95$ ($\delta = 0.05$):

1. **$m = 30$ audited discards:**
   $$p_{\text{upper}}(30, 0.05) = 1 - 0.05^{1/30} = 0.0950351\dots \approx 9.5\%.$$
   By contrast, the Poisson/log approximation $\ln(1/\delta)/m = \ln(20)/30 = 0.0998577\dots \approx 10.0\%$ is conservative and is **not** used.
2. **$m = 59$ audited discards:**
   $$p_{\text{upper}}(59, 0.05) = 1 - 0.05^{1/59} = 0.0495050\dots < 0.05 \quad (5.0\%\text{ bound achieved}).$$
   Verification at $m = 58$: $1 - 0.05^{1/58} = 0.0503363\dots > 0.05$, confirming $m = 59$ is the exact minimum sample size for a $5.0\%$ upper bound at $95\%$ confidence.
