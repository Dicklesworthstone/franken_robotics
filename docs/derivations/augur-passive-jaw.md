+++
rows = ["KA-634"]
carrier = "N25b-28, BD-290, N25d-38"
+++

# augur-passive-jaw (KA-634)

- **KA-634** (`GATE-AUGUR-10`, `M3`, `DESIGN`): Passive jaw: k = 1 and 4 N/mm, force bands [2, 4] and [7, 9] N, stroke 6 mm -> Feasible iff max{2(c + 1), 7(c + 1/4)} <= x <= min{4(c + 1), 9(c + 1/4), 6}; K >= 28/17 N/mm; K >= 4/3 N/mm without the stroke cap. Control: Dropping the stroke cap (N25b-28, BD-290).
  - Derivation: Without stroke cap: 7(c+1/4) <= 4(c+1) => c <= 3/4 => K >= 4/3; with x <= 6: 7(c+1/4) <= 6 => c <= 17/28 => K >= 28/17.
