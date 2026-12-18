+++
rows = ["KA-703"]
carrier = "BD-309"
+++

# KA-703: atelier-dc09-queue (§28.19, §28.22)

- **Owner gate:** `GATE-ATEL-13` | **Due:** `M3` | **Tier:** `G1` | **Label:** `DESIGN`
- **Case:** DC-09 worked queue: one device at utilization 0.7; 90% of jobs take 10 s, 10% take 30 min
- **Truth:** Waits of 2,000.6 s FCFS (lambda*E[S^2]/(2*(1-rho))), 621 s (620.9 s) non-preemptive priority, 0.2 s plus one quantum preempt-resume
- **Negative control:** none stated
