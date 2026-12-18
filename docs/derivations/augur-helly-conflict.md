+++
rows = ["KA-644"]
carrier = "BD-363, N25c-38, N25a-08, N25d-38"
+++

# augur-helly-conflict (KA-644)

- **KA-644** (`GATE-AUGUR-16`, `M4`, `DESIGN`): Three variants on commands (x, y) in [0, 1]^2: x >= 2/3, y >= 2/3, x + y <= 1 -> Every pair intersects; the triple does not (x + y >= 4/3 against x + y <= 1). Two labels suffice, (2/3, 2/3) and (0, 0); one is impossible. Control: Pairwise compatibility taken as joint (BD-363, N25c-38).
  - Derivation: Pairs meet at (2/3, 2/3), (2/3, 0), (0, 2/3); triple requires 4/3 <= x+y <= 1.
