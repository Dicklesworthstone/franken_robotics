+++
rows = ["KA-980", "KA-981"]
carrier = "N25e-42, N25e-44, N25e-43"
+++

# augur-pack-fixed-point (KA-980, KA-981)

- **KA-980** (`GATE-AUGUR-35`, `M4`, `DESIGN`): Pack fixed point iteration to 100 kg -> Fixed point 100 kg (within 1 g); increment-stopping rule stops prematurely at 99.5 kg after 527 steps of 5 g where F(99.5) = 99.505. Control: Increment-stopping rule reports 99.5 kg as converged (N25e-42, N25e-44).
- **KA-981** (`GATE-AUGUR-35`, `M4`, `DESIGN`): Builds (0, 6), (4, 4), (6, 0) -> (4, 4) minimizes no weighted sum; a budget constraint of 4 selects it. Control: Weighted-sum scalarization drops unsupported Pareto point (4, 4) (N25e-43, N25e-44).
