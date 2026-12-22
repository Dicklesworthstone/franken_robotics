+++
rows = ["KA-703"]
carrier = "BD-309"
+++

# KA-703: atelier-dc09-queue (§28.19, §28.22)

- **Owner gate:** `GATE-ATEL-13` | **Due:** `M3` | **Tier:** `G1` | **Label:** `DESIGN`
- **Case:** DC-09 worked queue: one device at utilization 0.7; 90% of jobs take 10 s, 10% take 30 min
- **Truth:** Waits of 2,000.6 s FCFS (lambda*E[S^2]/(2*(1-rho))), 621 s (620.9 s) non-preemptive priority, 0.2 s plus one quantum preempt-resume
- **Negative control:** none stated

What the control gives (`N38b-33`, `KA-703`, due `M3`): `NC-2689` (owner `N28cp1-02` first control, `frob-conformance/nc-2689`, using `E[S]^2` for `E[S^2]`) drops the FCFS wait to `220.5 s` against `2,000.6 s`; `NC-2690` (second record, `frob-conformance/nc-2690`, serving short jobs in FCFS instead of shortest estimated work) makes the short job wait `2,621 s` against `0.2 s`.
