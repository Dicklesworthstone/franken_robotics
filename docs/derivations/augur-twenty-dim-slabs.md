+++
rows = ["KA-972", "KA-973"]
carrier = "N25e-23, N25e-24, N25e-25"
+++

# augur-twenty-dim-slabs (KA-972, KA-973)

- **KA-972** (`GATE-AUGUR-30`, `M3`, `DESIGN`): On [0, 1]^20 with m = (1/19)*sum_{i=2..20}(2*x_i - 1), delta = 0.01*m^2, x_1 + delta <= 0.8 and 0.2 + delta <= x_1 -> Five slabs along x_1: 0.58 inner ([0.21, 0.79]), 0.40 excluded, 0.02 unresolved. Control: Unweighted coordinate split leaves volume unresolved (N25e-23, N25e-24, N25e-25).
- **KA-973** (`GATE-AUGUR-30`, `M3`, `DESIGN`): Negative control sum x_i - 10 <= 0 on [0, 1]^20 -> Unresolved for the whole box after one enclosure and no bisection. Control: Active-set solver reporting inner/excluded without bisection (N25e-23, N25e-24, N25e-25).
