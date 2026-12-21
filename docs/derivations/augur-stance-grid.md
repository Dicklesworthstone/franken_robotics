+++
rows = ["KA-625"]
pilot = "PILOT-PT-01"
carrier = "N25c-12, BD-130, BD-042, N25a-08, N25d-37"
+++

# augur-stance-grid (KA-625)

- **KA-625** (`GATE-AUGUR-01`, `M1`, `FACT: planning pilot BD-042 stance grid (to be re-run before a gate cites it)`): Stance grid: u, v in {2, 3, 4} per metre, ratings in {0, 80, 160, 240}^4 N, four vertices and centroid -> 2,254 of 11,520 states feasible; 114 of 2,304 bodies cover the mission. Control: The weak screen falsely accepts 1,596 bodies (N25c-12, BD-130, BD-042).
  - Derivation: 9 geometries x 256 rating vectors x 5 loads = 11,520 states -> 2,254 feasible, 114/2,304 bodies cover all 5 loads; weak sum>=400 screen accepts 190*9 = 1,710 bodies (1,596 false positives).
