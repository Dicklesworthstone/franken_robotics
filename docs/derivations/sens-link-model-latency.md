+++
[[row]]
id = "KA-521"
carrier = "N20a-08"
tests = ["frob-conformance::registry_ka_sens::owner_set_cells", "frob-sense::link_model_min_latency"]
+++

# KA-521: Link model: latency, jitter, loss, duplication, reordering

- **Section:** §20.8, §20.19
- **Owner gate:** `GATE-SENS-14`
- **Tier / sites:** `G1` · `host, referee, strict, lockstep, cuda, metal`
- **Label / due:** `DESIGN` · `M3`
- **Carrying bead(s):** N20a-08
- **Stated truth:** A packet is never delivered before its latency (INV-SENS-02)
- **Negative control:** (set: N20a-08) a link that delivers at t_exposure regardless of latency (plan-time: none stated)

## Derivation

For every delivered packet, `t_deliver >= t_exposure + latency_min` (`INV-SENS-02`, `GATE-SENS-14`). Control (set: `N20a-08`): delivering at `t_exposure` ignores latency.
