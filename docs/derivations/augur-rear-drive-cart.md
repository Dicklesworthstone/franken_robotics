+++
rows = ["KA-970", "KA-971"]
carrier = "N25e-18, N25e-20, N25e-21"
+++

# augur-rear-drive-cart (KA-970, KA-971)

- **KA-970** (`GATE-AUGUR-29`, `M3`, `DESIGN`): Rear-drive cart, wheelbase 1 m, 15 kg at 0.5 m + 5 kg battery at x_b, mu = 1/2, g = 981/100 m/s^2 -> At 3 m/s^2 feasible iff x_b <= 35/654 m; max accel 3.066 m/s^2; at 4 m/s^2 infeasible with traction dual; AWD feasible up to 4.905 m/s^2. Control: Static weight-transfer ignored admits x_b > 35/654 m (N25e-18, N25e-20, N25e-21).
- **KA-971** (`GATE-AUGUR-29`, `M3`, `DESIGN`): tau^2 / N^2 convexity counterexample -> 1/4 > 2/9 at the midpoint: tau^2 / N^2 is not convex. Control: Convex envelope assumed for tau^2/N^2 admits midpoint (N25e-18, N25e-20).
