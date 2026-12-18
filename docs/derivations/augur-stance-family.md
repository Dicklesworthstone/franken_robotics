+++
rows = ["KA-624"]
carrier = "BD-130, N25c-10, N25a-21, N25d-37"
+++

# augur-stance-family (KA-624)

- **KA-624** (`GATE-AUGUR-01`, `M1`, `DESIGN`): Stance family: load 400 N, feet at (+-1/3, +-b) m, 160 N ratings, centre-of-mass rectangle 150 mm x 75 mm -> Admitted iff b >= 3/14 m; forces (160, 130, 110, 0) N at the (60, 30) N*m vertex; 165 N needed at b = 1/5 m. Control: The support-polygon-plus-total-capacity screen; a perturbed dual multiplier at b = 1/5 m (BD-130, N25c-10).
  - Derivation: u = 3, v = 1/b, r = (W + u*P_x)/2 = 290, s = (W + v*P_y)/2 = 200 + 15*v; binding pair 90 + 15*v <= 160 gives v <= 14/3, b >= 3/14 m; at v = 14/3 forces (160, 130, 110, 0) N; at v = 5 (++ foot) needs 165 N.
