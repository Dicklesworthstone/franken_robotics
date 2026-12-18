+++
rows = ["KA-964", "KA-965"]
carrier = "N25e-01, N25e-02, N25e-05"
+++

# augur-transport-reversal (KA-964, KA-965)

- **KA-964** (`GATE-AUGUR-25`, `M3`, `DESIGN`): Two-outcome reversal: sum eps = 0.98 -> Transported bound is 0.01; the claim is refused. Control: Transport that ignores accumulated step errors accepts the claim (N25e-01, N25e-05).
- **KA-965** (`GATE-AUGUR-25`, `M3`, `DESIGN`): Ten-step chain with eps = 0.003 per step -> A claim of 0.99 transports to at least 0.96. Control: Chain composer omitting step eps loss reports 0.99 (N25e-01, N25e-05).
