+++
rows = ["KA-651"]
carrier = "N25a-08, N25c-43, N25c-45, N25d-39"
+++

# augur-bracket-reachability (KA-651)

- **KA-651** (`GATE-AUGUR-20`, `M6`, `DESIGN`): x_dot = u, u in [0, 1] -> Bracket rank one; negative x is unreachable from zero. Control: Bracket rank read as reachability (N25a-08, N25c-43, N25c-45).
  - Derivation: Control sign constraint u >= 0 makes x < 0 unreachable despite Lie bracket rank 1.
