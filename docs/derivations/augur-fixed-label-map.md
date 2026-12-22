+++
rows = ["KA-645"]
carrier = "N25c-37, N25c-38, BD-363, N25d-38"
+++

# augur-fixed-label-map (KA-645)

- **KA-645** (`GATE-AUGUR-16`, `M4`, `DESIGN`): Three variants, three readings -> Two labels per reading; three for a fixed label map across histories. Control: none stated.
  - Derivation: DESIGN proposed control (N25-KA/N38b-33): solver minimizing labels per reading answers 2 where fixed map across histories needs 3.

What the control gives (`N38b-33`, `KA-645`, `NC-2674`, linked owner `N25-KA`/`N25d-38`, `frob-conformance/nc-2674`, due `M4`): reusing the per-reading minimum (`2` labels) as a fixed label map across histories claims `2` labels suffice against the exact union-graph chromatic number `3`.
