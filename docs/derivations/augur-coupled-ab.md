+++
rows = ["KA-641"]
carrier = "N25c-24, N25c-26, BD-359, N25d-38"
+++

# augur-coupled-ab (KA-641)

- **KA-641** (`GATE-AUGUR-15`, `M3`, `DESIGN`): Coupled A/B on z in [0, 1]: A succeeds iff z >= 3/5, B iff z >= 2/5 -> Outcome (1, 0) is unreachable; B gains on [2/5, 3/5). Control: Outcomes enclosed separately: (0, 0) and (1, 1) project onto {0, 1} for both and hide (1, 0) (N25c-24, N25c-26, BD-359).
  - Derivation: (1, 0) requires z >= 3/5 and z < 2/5, impossible.
