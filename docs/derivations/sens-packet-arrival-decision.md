+++
[[row]]
id = "KA-476"
carrier = "N20a-06"
tests = ["frob-conformance::registry_ka_sens::sens_rows_complete", "frob-sense::packet_delivery_before_decision"]
+++

# KA-476: Packet arrival at the decision instant

- **Section:** §20.4.3, §20.20
- **Owner gate:** `GATE-SENS-04`
- **Tier / sites:** `G1` · `host, referee, strict, lockstep, cuda, metal`
- **Label / due:** `DESIGN` · `M3`
- **Carrying bead(s):** N20a-06
- **Stated truth:** A packet arriving at t is visible to the decision at t (a zero-latency loop is legal); a packet arriving one quantum after t cannot influence the command decided at t
- **Negative control:** Evaluating the controller before delivery

## Derivation

Delivery at `t` precedes controller evaluation at `t`, so `t_arrive <= t` is visible and `t_arrive = t + 1 quantum` is excluded (`GATE-SENS-04`). Control: evaluating the controller before packet delivery hides packets arriving at `t`.
